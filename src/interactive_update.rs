use luna_phase_zero::{Result, window};
use ring::{digest, rand};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr,
    sync::mpsc,
    time::{Duration, Instant},
};
use url::Url;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM},
        Networking::WinHttp::*,
        System::Threading::{
            DETACHED_PROCESS, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
            PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            QueryFullProcessImageNameW, WaitForSingleObject,
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowThreadProcessId, PostMessageW, PostThreadMessageW,
            SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_CLOSE, WM_COPYDATA,
        },
    },
    core::{BOOL, PCWSTR, PWSTR, w},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MANIFEST_LIMIT: usize = 64 * 1024;
const SETUP_LIMIT: usize = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    exe_url: String,
    sha256: String,
    #[serde(default)]
    release_notes: String,
}

#[derive(Clone)]
struct Release {
    version: Version,
    url: Url,
    hash: [u8; 32],
    notes: String,
}

fn update_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw)?;
    let secure =
        url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    if !secure || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some()
    {
        return Err("Update URL must use HTTPS without credentials or fragments".into());
    }
    Ok(url)
}

fn parse_release(body: &[u8], feed: &Url, current: &Version) -> Result<Option<Release>> {
    let manifest: Manifest = serde_json::from_slice(body)?;
    let version = Version::parse(&manifest.version)?;
    if !version.pre.is_empty() || version.cmp_precedence(current).is_le() {
        return Ok(None);
    }
    if !version.build.is_empty() {
        return Err("Unexpected build suffix on Windows update".into());
    }
    let url = update_url(&manifest.exe_url)?;
    let expected_name = format!("LunaBrowserSetup-{version}.exe");
    if url.origin() != feed.origin()
        || url.path_segments().and_then(|mut s| s.next_back()) != Some(&expected_name)
    {
        return Err(
            "The update installer must come from the release origin with its versioned filename"
                .into(),
        );
    }
    if manifest.sha256.len() != 64 || !manifest.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The update manifest has an invalid SHA-256 value".into());
    }
    let mut hash = [0; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&manifest.sha256[i * 2..i * 2 + 2], 16)?;
    }
    Ok(Some(Release {
        version,
        url,
        hash,
        notes: manifest.release_notes.chars().take(1800).collect(),
    }))
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(Self(handle))
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn transfer(
    url: &Url,
    limit: usize,
    mut chunk: impl FnMut(&[u8], usize, Option<usize>) -> Result<()>,
) -> Result<()> {
    let host = window::wide(url.host_str().ok_or("Update URL has no host")?);
    let mut path = url.path().to_owned();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let path = window::wide(&path);
    let tls = url.scheme() == "https";
    unsafe {
        let session = HttpHandle::new(WinHttpOpen(
            w!("LunaBrowserUpdater"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5_000, 8_000, 10_000, 15_000)?;
        let connection = HttpHandle::new(WinHttpConnect(
            session.0,
            PCWSTR(host.as_ptr()),
            url.port_or_known_default()
                .ok_or("Update URL has no port")?,
            0,
        ))?;
        let request = HttpHandle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            if tls {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            },
        ))?;
        let redirect = if tls {
            WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        } else {
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER
        };
        for (option, value) in [
            (WINHTTP_OPTION_REDIRECT_POLICY, redirect),
            (WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES),
            (
                WINHTTP_OPTION_AUTOLOGON_POLICY,
                WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
            ),
        ] {
            WinHttpSetOption(Some(request.0), option, Some(&value.to_ne_bytes()))?;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;
        let mut status: u32 = 0;
        let mut len = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut len,
            ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(format!("The update server returned HTTP {status}").into());
        }
        let mut size: u32 = 0;
        let mut len = 4;
        let expected = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut size as *mut u32).cast()),
            &mut len,
            ptr::null_mut(),
        )
        .is_ok()
        .then_some(size as usize);
        if expected.is_some_and(|size| size > limit) {
            return Err("The update transfer exceeds its size limit".into());
        }
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0;
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let mut count = 0;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut count,
            )?;
            if count == 0 {
                break;
            }
            total += count as usize;
            if total > limit || Instant::now() >= deadline {
                return Err("The update transfer exceeded its size or time limit".into());
            }
            chunk(&buffer[..count as usize], total, expected)?;
        }
        if total == 0 || expected.is_some_and(|size| total != size) {
            return Err("The update transfer was incomplete".into());
        }
    }
    Ok(())
}

struct Installer {
    path: PathBuf,
    keep: bool,
}

impl Installer {
    fn allocate(version: &Version) -> Result<Self> {
        let root = std::env::temp_dir().join("LunaBrowserUpdate");
        fs::create_dir_all(&root)?;
        let random = rand::generate::<[u8; 16]>(&rand::SystemRandom::new())
            .map_err(|_| "Could not allocate an update download")?;
        let folder = root.join(format!("{:032x}", u128::from_be_bytes(random.expose())));
        fs::create_dir(&folder)?;
        Ok(Self {
            path: folder.join(format!("LunaBrowserSetup-{version}.exe")),
            keep: false,
        })
    }

    fn download(release: &Release, mut progress: impl FnMut(usize, Option<usize>)) -> Result<Self> {
        let installer = Self::allocate(&release.version)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&installer.path)?;
        let mut hash = digest::Context::new(&digest::SHA256);
        transfer(&release.url, SETUP_LIMIT, |data, total, expected| {
            file.write_all(data)?;
            hash.update(data);
            progress(total, expected);
            Ok(())
        })?;
        file.sync_all()?;
        if hash.finish().as_ref() != release.hash {
            return Err("Installer checksum mismatch. The installer was discarded".into());
        }
        Ok(installer)
    }

    fn launch(&mut self, release: &Release) -> Result<()> {
        // Deny writers and deletion during revalidation and process creation.
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&self.path)?;
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut buffer = [0u8; 64 * 1024];
        let mut total = 0;
        let mut magic = [0; 2];
        file.read_exact(&mut magic)?;
        if &magic != b"MZ" {
            return Err("The downloaded file is not a Windows installer".into());
        }
        hash.update(&magic);
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total += count;
            if total > SETUP_LIMIT {
                return Err("The cached installer exceeds its size limit".into());
            }
            hash.update(&buffer[..count]);
        }
        if hash.finish().as_ref() != release.hash {
            return Err("The cached installer checksum changed".into());
        }
        Command::new(&self.path)
            .args(["/S", "/RELAUNCH"])
            .current_dir(self.path.parent().ok_or("Missing installer folder")?)
            .creation_flags(DETACHED_PROCESS.0)
            .spawn()?;
        self.keep = true;
        Ok(())
    }
}

impl Drop for Installer {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
            if let Some(folder) = self.path.parent() {
                let _ = fs::remove_dir(folder);
            }
        }
    }
}

enum Event {
    Checked(std::result::Result<Option<Release>, String>),
    Progress(usize, Option<usize>),
    Downloaded(std::result::Result<Installer, String>),
}

pub struct Updater {
    feed: Option<Url>,
    thread: u32,
    message: u32,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    stage: &'static str,
    checking: bool,
    manual: bool,
    status: String,
    release: Option<Release>,
    installer: Option<Installer>,
}

impl Updater {
    pub fn new(message: u32) -> Self {
        let feed = std::env::current_exe()
            .ok()
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("LunaBrowser.exe"))
            })
            .and_then(|path| path.parent().map(|dir| dir.join("uninstall.exe")))
            .filter(|uninstaller| uninstaller.is_file())
            .and_then(|_| {
                std::env::var("LUNA_UPDATE_URL")
                    .ok()
                    .or_else(|| option_env!("LUNA_COMPILED_UPDATE_URL").map(str::to_owned))
            })
            .and_then(|raw| update_url(&raw).ok());
        let (tx, rx) = mpsc::channel();
        Self {
            feed,
            thread: unsafe { GetCurrentThreadId() },
            message,
            tx,
            rx,
            stage: "",
            checking: false,
            manual: false,
            status: String::new(),
            release: None,
            installer: None,
        }
    }

    fn worker(&self) -> impl Fn(Event) + Send + 'static {
        let (tx, thread, message) = (self.tx.clone(), self.thread, self.message);
        move |event| {
            if tx.send(event).is_ok() {
                let _ = unsafe { PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0)) };
            }
        }
    }

    pub fn check(&mut self, manual: bool) {
        if matches!(self.stage, "downloading" | "ready") {
            return;
        }
        let Some(feed) = self.feed.clone() else {
            if manual {
                self.status = format!(
                    "Luna {VERSION}. Updates are available in installed builds with a release feed."
                );
            }
            return;
        };
        self.manual |= manual;
        if manual {
            self.stage = "checking";
            self.status = "Checking for updates…".into();
        }
        if self.checking {
            return;
        }
        self.checking = true;
        let send = self.worker();
        std::thread::spawn(move || {
            let check = (|| -> Result<Option<Release>> {
                let mut body = Vec::new();
                transfer(&feed, MANIFEST_LIMIT, |chunk, _, _| {
                    body.extend_from_slice(chunk);
                    Ok(())
                })?;
                parse_release(&body, &feed, &Version::parse(VERSION)?)
            })();
            send(Event::Checked(check.map_err(|e| e.to_string())));
        });
    }

    pub fn action(&mut self) -> bool {
        match self.stage {
            "available" => {
                let Some(release) = self.release.clone() else {
                    return false;
                };
                self.stage = "downloading";
                self.status = "Downloading update…".into();
                let send = self.worker();
                std::thread::spawn(move || {
                    let mut next = Instant::now();
                    let download = Installer::download(&release, |total, size| {
                        if Instant::now() >= next {
                            send(Event::Progress(total, size));
                            next = Instant::now() + Duration::from_millis(100);
                        }
                    });
                    send(Event::Downloaded(download.map_err(|e| e.to_string())));
                });
            }
            "ready" => {
                if let (Some(installer), Some(release)) = (&mut self.installer, &self.release) {
                    match installer.launch(release) {
                        Ok(()) => return true,
                        Err(error) => {
                            self.installer = None;
                            self.stage = "available";
                            self.status = format!("Download failed. {error}");
                        }
                    }
                }
            }
            _ => (),
        }
        false
    }

    pub fn receive(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Checked(result) => {
                    self.checking = false;
                    let manual = std::mem::take(&mut self.manual);
                    match result {
                        Ok(Some(release)) => {
                            self.status = format!("Luna {} is available", release.version);
                            self.stage = "available";
                            self.release = Some(release);
                        }
                        Ok(None) => {
                            self.stage = "";
                            self.status = if manual {
                                format!("Luna {VERSION} is up to date")
                            } else {
                                String::new()
                            };
                        }
                        Err(error) => {
                            self.stage = "";
                            self.status = if manual {
                                format!("Update check failed. {error}")
                            } else {
                                String::new()
                            };
                        }
                    }
                }
                Event::Progress(total, size) => {
                    self.status = match size {
                        Some(size) if size > 0 => {
                            format!("Downloading {}%", (total * 100 / size).min(100))
                        }
                        _ => format!("Downloading {:.1} MB", total as f64 / 1_048_576.0),
                    };
                }
                Event::Downloaded(Ok(installer)) => {
                    self.installer = Some(installer);
                    self.stage = "ready";
                    self.status = "Update verified".into();
                }
                Event::Downloaded(Err(error)) => {
                    self.stage = "available";
                    self.status = format!("Download failed. {error}");
                }
            }
        }
    }

    pub fn view(&self) -> Value {
        json!({
            "stage":self.stage, "status":self.status, "version":VERSION,
            "failed": self.status.starts_with("Download failed."),
            "notes":self.release.as_ref().map(|r| r.notes.as_str()).unwrap_or(""),
        })
    }
}

fn browser_pid(hwnd: HWND) -> Option<u32> {
    let mut class = [0; 48];
    let count = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    if String::from_utf16_lossy(&class[..count]) != "LunaInteractiveBrowser" {
        return None;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid != 0 && pid != unsafe { GetCurrentProcessId() }).then_some(pid)
}

fn open_matching_process(pid: u32, exe: &Path) -> Option<HANDLE> {
    use std::os::windows::ffi::OsStringExt;
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
        .ok()?
    };
    let mut path = vec![0; 32768];
    let mut len = path.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    };
    if result.is_ok()
        && fs::canonicalize(std::ffi::OsString::from_wide(&path[..len as usize]))
            .is_ok_and(|path| path == exe)
    {
        Some(process)
    } else {
        let _ = unsafe { CloseHandle(process) };
        None
    }
}

const LINK_TAG: usize = 0x4c55_4e41;

#[repr(C)]
struct CopyData {
    tag: usize,
    len: u32,
    bytes: *const u8,
}

pub fn forward_link(local: &Path, url: &str) -> Result<bool> {
    struct Link<'a> {
        exe: PathBuf,
        payload: &'a [u8],
        delivered: bool,
    }
    unsafe extern "system" fn deliver(hwnd: HWND, arg: LPARAM) -> BOOL {
        let link = unsafe { &mut *(arg.0 as *mut Link<'_>) };
        if let Some(process) =
            browser_pid(hwnd).and_then(|pid| open_matching_process(pid, &link.exe))
        {
            let _ = unsafe { CloseHandle(process) };
            let packet = CopyData {
                tag: LINK_TAG,
                len: link.payload.len() as u32,
                bytes: link.payload.as_ptr(),
            };
            let mut received = 0;
            let sent = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM((&packet as *const CopyData) as isize),
                    SMTO_ABORTIFHUNG,
                    1500,
                    Some(&mut received),
                )
            };
            link.delivered = sent.0 != 0 && received == 1;
        }
        (!link.delivered).into()
    }
    let payload = format!("{}\0{url}", local.display());
    let mut link = Link {
        exe: fs::canonicalize(std::env::current_exe()?)?,
        payload: payload.as_bytes(),
        delivered: false,
    };
    let _ = unsafe { EnumWindows(Some(deliver), LPARAM((&mut link as *mut Link<'_>) as isize)) };
    Ok(link.delivered)
}

// Windows has copied the packet into this process for the duration of WM_COPYDATA.
pub unsafe fn read_forwarded_link(arg: LPARAM) -> Option<String> {
    if arg.0 == 0 {
        return None;
    }
    let data = unsafe { &*(arg.0 as *const CopyData) };
    if data.tag != LINK_TAG || data.len > 16_384 || data.bytes.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.bytes, data.len as usize) };
    let (local, url) = std::str::from_utf8(bytes).ok()?.split_once('\0')?;
    if std::env::var("LOCALAPPDATA").ok().as_deref() != Some(local) {
        return None;
    }
    Some(url.to_owned())
}

pub fn setup_close() -> Result<()> {
    struct Search {
        exe: PathBuf,
        processes: Vec<(u32, HANDLE)>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, arg: LPARAM) -> BOOL {
        let search = unsafe { &mut *(arg.0 as *mut Search) };
        let Some(pid) = browser_pid(hwnd) else {
            return true.into();
        };
        if search
            .processes
            .iter()
            .any(|(existing, _)| *existing == pid)
        {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            return true.into();
        }
        if let Some(process) = open_matching_process(pid, &search.exe) {
            search.processes.push((pid, process));
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        true.into()
    }
    let mut search = Search {
        exe: fs::canonicalize(std::env::current_exe()?)?,
        processes: Vec::new(),
    };
    unsafe { EnumWindows(Some(visit), LPARAM((&mut search as *mut Search) as isize))? };
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stopped = true;
    for (_, process) in search.processes {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        stopped &= unsafe { WaitForSingleObject(process, timeout) } == WAIT_OBJECT_0;
        let _ = unsafe { CloseHandle(process) };
    }
    if !stopped {
        return Err("Luna is still running".into());
    }
    Ok(())
}

pub fn setup_delete_data() -> Result<()> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or("Windows Local App Data is unavailable")?;
    let root = Path::new(&local).join("Luna");
    super::profiles::remove_directory(&root)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_feed_requires_a_newer_stable_version_and_a_scoped_installer() -> Result<()> {
        let feed = update_url("https://example.com/latest.json")?;
        let current = Version::parse("0.9.0")?;
        let mut manifest = json!({
            "version":"0.10.0",
            "exe_url":"https://example.com/LunaBrowserSetup-0.10.0.exe",
            "sha256":"ab".repeat(32),
        });
        let release = parse_release(&serde_json::to_vec(&manifest)?, &feed, &current)?
            .ok_or("missing update")?;
        assert_eq!(release.version.to_string(), "0.10.0");
        assert_eq!(release.hash, [0xab; 32]);
        manifest["exe_url"] = json!("https://elsewhere.example/LunaBrowserSetup-0.10.0.exe");
        assert!(parse_release(&serde_json::to_vec(&manifest)?, &feed, &current).is_err());
        manifest["version"] = json!("0.9.0+repack");
        assert!(parse_release(&serde_json::to_vec(&manifest)?, &feed, &current)?.is_none());
        manifest["version"] = json!("2.0.0-beta");
        assert!(parse_release(&serde_json::to_vec(&manifest)?, &feed, &current)?.is_none());
        assert!(update_url("http://example.com/latest.json").is_err());
        assert!(update_url("https://me:secret@example.com/latest.json").is_err());
        assert!(update_url("http://127.0.0.1:9876/latest.json").is_ok());
        Ok(())
    }
}
