use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use luna_phase_zero::{Document, FIXTURE_URL, Result, window};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::Win32::Foundation::{CloseHandle, E_POINTER, HANDLE, HWND, RECT, WAIT_OBJECT_0};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PCWSTR, PWSTR, w};

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Profile {
    root: PathBuf,
    _lease: File,
}

impl Profile {
    fn acquire() -> Result<Self> {
        let root = std::env::current_dir()?.join("evidence");
        fs::create_dir_all(&root)?;
        if fs::symlink_metadata(&root)?.file_attributes() & 0x400 != 0 {
            return Err("The evidence directory cannot be a reparse point".into());
        }
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join("webview-probe.lock"))?;
        let profile = Self {
            root: root.canonicalize()?.join("webview-probe-profile"),
            _lease: lease,
        };
        if profile.root.try_exists()? {
            profile.cleanup()?;
            println!("Retried stale profile cleanup successfully");
        }
        fs::create_dir(&profile.root)?;
        Ok(profile)
    }

    fn cleanup(&self) -> Result<()> {
        let profile = &self.root;
        if fs::symlink_metadata(profile)?.file_attributes() & 0x400 != 0
            || profile.canonicalize()? != *profile
        {
            return Err("Refusing to remove a redirected probe profile".into());
        }
        let start = Instant::now();
        loop {
            match fs::remove_dir_all(profile) {
                Ok(()) => return Ok(()),
                Err(error) if start.elapsed() >= Duration::from_secs(8) => return Err(error.into()),
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }
}

fn inventory(directory: &Path) -> Result<(u64, u64)> {
    let mut files = 0;
    let mut bytes = 0;
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if metadata.file_attributes() & 0x400 != 0 {
            continue;
        }
        if metadata.is_dir() {
            let (count, size) = inventory(&entry.path())?;
            files += count;
            bytes += size;
        } else if metadata.is_file() {
            files += 1;
            bytes += metadata.len();
            println!(
                "profile file: {} ({})",
                entry.file_name().to_string_lossy(),
                metadata.len()
            );
        }
    }
    Ok((files, bytes))
}

struct View {
    hwnd: HWND,
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
    loaded: Rc<Cell<bool>>,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = self.controller.Close();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn environment(profile: &Profile) -> Result<ICoreWebView2Environment> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = profile.root.as_os_str().encode_wide().chain([0]).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(path.as_ptr()),
                None,
                &handler,
            )
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |status, environment| {
            let _ = tx.send(status.and_then(|_| environment.ok_or_else(|| E_POINTER.into())));
            Ok(())
        }),
    )?;
    Ok(rx.recv()??)
}

impl View {
    fn open(environment: &ICoreWebView2Environment, html: &[u16]) -> Result<Self> {
        let hwnd = window::create("Luna — synthetic WebView2 experiment")?;
        unsafe {
            let environment10 = environment.cast::<ICoreWebView2Environment10>()?;
            let options = environment10.CreateCoreWebView2ControllerOptions()?;
            options.SetIsInPrivateModeEnabled(true)?;
            let (tx, rx) = std::sync::mpsc::channel();
            CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| {
                    environment10
                        .CreateCoreWebView2ControllerWithOptions(hwnd, &options, &handler)
                        .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(move |status, controller| {
                    let _ =
                        tx.send(status.and_then(|_| controller.ok_or_else(|| E_POINTER.into())));
                    Ok(())
                }),
            )?;
            let controller = rx.recv()??;
            let webview = controller.CoreWebView2()?;
            let view = Self {
                hwnd,
                controller,
                webview,
                loaded: Rc::new(Cell::new(false)),
            };
            let profile = view.webview.cast::<ICoreWebView2_13>()?.Profile()?;
            let mut private = BOOL::default();
            profile.IsInPrivateModeEnabled(&mut private)?;
            if !private.as_bool() {
                return Err("WebView2 did not start an InPrivate profile".into());
            }
            view.configure(environment)?;
            let mut bounds = RECT::default();
            GetClientRect(hwnd, &mut bounds)?;
            view.controller.SetBounds(bounds)?;
            view.controller.SetIsVisible(true)?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            view.webview.NavigateToString(PCWSTR(html.as_ptr()))?;
            Ok(view)
        }
    }

    fn configure(&self, environment: &ICoreWebView2Environment) -> Result<()> {
        unsafe {
            let settings = self.webview.Settings()?;
            settings.SetIsScriptEnabled(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            let settings4 = settings.cast::<ICoreWebView2Settings4>()?;
            settings4.SetIsGeneralAutofillEnabled(false)?;
            settings4.SetIsPasswordAutosaveEnabled(false)?;

            let blocked =
                environment.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?;
            let interception = self.webview.cast::<ICoreWebView2_22>()?;
            for pattern in [w!("http://*"), w!("https://*"), w!("ws://*"), w!("wss://*")] {
                interception.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    pattern,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            }
            self.webview.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                        .SetResponse(&blocked)?;
                    println!("Blocked an intercepted WebView2 resource request");
                    Ok(())
                })),
                &mut 0,
            )?;

            let mut initial = true;
            self.webview.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    let allow =
                        initial && (uri == "about:blank" || uri.starts_with("data:text/html"));
                    initial = false;
                    if !allow {
                        println!(
                            "Denied WebView2 navigation with scheme {}",
                            uri.split(':').next().unwrap_or_default()
                        );
                    }
                    args.SetCancel(!allow)
                })),
                &mut 0,
            )?;
            self.webview.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                        .SetHandled(true)
                })),
                &mut 0,
            )?;
            let loaded = self.loaded.clone();
            self.webview.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    let mut success = BOOL::default();
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    args.IsSuccess(&mut success)?;
                    loaded.set(success.as_bool());
                    if !success.as_bool() {
                        let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                        args.WebErrorStatus(&mut status)?;
                        println!("Synthetic navigation failed: status={}", status.0);
                    } else {
                        println!("Synthetic navigation success=true");
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
        }
        Ok(())
    }

    fn suspend(&self) -> Result<()> {
        unsafe {
            self.controller.SetIsVisible(false)?;
            self.webview.cast::<ICoreWebView2_3>()?.TrySuspend(
                &TrySuspendCompletedHandler::create(Box::new(|status, suspended| {
                    println!("Suspend status={status:?} suspended={suspended}");
                    status
                })),
            )?;
        }
        Ok(())
    }
}

fn process_inventory(environment: &ICoreWebView2Environment) -> Result<BTreeMap<u32, String>> {
    let mut processes = BTreeMap::new();
    unsafe {
        let list = environment
            .cast::<ICoreWebView2Environment8>()?
            .GetProcessInfos()?;
        let mut count = 0;
        list.Count(&mut count)?;
        if count == 0 {
            return Err("WebView2 returned an empty process inventory".into());
        }
        for index in 0..count {
            let process = list.GetValueAtIndex(index)?;
            let mut pid = 0;
            let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
            process.ProcessId(&mut pid)?;
            process.Kind(&mut kind)?;
            processes.insert(pid as u32, format!("WebView2 kind={}", kind.0));
        }
    }
    Ok(processes)
}

fn sample(stage: &str, mut processes: BTreeMap<u32, String>) -> Result<()> {
    processes.insert(std::process::id(), "Rust probe and native chrome".into());
    let mut working = 0;
    let mut private = 0;
    let mut incomplete = false;
    for (pid, name) in processes {
        let measured = (|| -> windows::core::Result<PROCESS_MEMORY_COUNTERS_EX> {
            let handle =
                Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)? });
            let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = std::mem::size_of_val(&counters) as u32;
            counters.cb = size;
            unsafe {
                GetProcessMemoryInfo(
                    handle.0,
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                    size,
                )?
            };
            Ok(counters)
        })();
        match measured {
            Ok(counters) => {
                working += counters.WorkingSetSize;
                private += counters.PrivateUsage;
                println!(
                    "{stage}: pid={pid} {name} working_bytes={} private_bytes={}",
                    counters.WorkingSetSize, counters.PrivateUsage
                );
            }
            Err(error) => {
                incomplete = true;
                eprintln!("{stage}: PID {pid} unavailable: {error}");
            }
        }
    }
    let mut memory = MEMORYSTATUSEX::default();
    memory.dwLength = std::mem::size_of_val(&memory) as u32;
    unsafe { GlobalMemoryStatusEx(&mut memory)? };
    println!(
        "{stage}: working_bytes={working} private_bytes={private} incomplete={incomplete} total_physical_bytes={} available_physical_bytes={}",
        memory.ullTotalPhys, memory.ullAvailPhys
    );
    Ok(())
}

fn experiment(profile: &Profile, interrupt: bool) -> Result<()> {
    sample("shell_baseline", BTreeMap::new())?;
    let env = environment(profile)?;
    let mut version = PWSTR::null();
    let mut data_folder = PWSTR::null();
    unsafe {
        env.BrowserVersionString(&mut version)?;
        env.cast::<ICoreWebView2Environment7>()?
            .UserDataFolder(&mut data_folder)?;
    }
    println!("WebView2 {}", take_pwstr(version));
    if PathBuf::from(take_pwstr(data_folder)).canonicalize()? != profile.root {
        return Err("WebView2 did not use the disposable profile directory".into());
    }
    let html = Document::parse_bounded(
        include_str!("../../fixtures/reading.html"),
        &FIXTURE_URL.parse()?,
    )?
    .inert_html();
    let html = window::wide(&html);
    let first = View::open(&env, &html)?;
    let mut second = None;
    let mut step = 0;
    let mut outcome: Result<()> = Ok(());
    if unsafe { SetTimer(Some(first.hwnd), 1, 2500, None) } == 0 {
        return Err("Could not start WebView2 sample timer".into());
    }
    window::message_loop(|message| {
        if message.message != WM_TIMER || message.hwnd != first.hwnd || message.wParam.0 != 1 {
            return false;
        }
        step += 1;
        outcome = (|| {
            match step {
                1 => {
                    if !first.loaded.get() {
                        return Err("The first synthetic document did not finish loading".into());
                    }
                    sample("one_view", process_inventory(&env)?)?;
                    if interrupt {
                        std::process::exit(9);
                    }
                    second = Some(View::open(&env, &html)?);
                }
                2 => {
                    if !second.as_ref().unwrap().loaded.get() {
                        return Err("The second synthetic document did not finish loading".into());
                    }
                    sample("two_views", process_inventory(&env)?)?;
                    second.as_ref().unwrap().suspend()?;
                }
                3 => {
                    sample("one_suspended", process_inventory(&env)?)?;
                    drop(second.take());
                }
                4 => sample("one_closed", process_inventory(&env)?)?,
                _ => {}
            }
            Ok(())
        })();
        outcome.is_err() || step == 4
    })?;
    outcome?;
    if step != 4 {
        return Err("The WebView2 probe was closed before the samples completed".into());
    }
    let _ = unsafe { KillTimer(Some(first.hwnd), 1) };
    let measured = process_inventory(&env)?;
    let mut handles = Vec::new();
    for &pid in measured.keys() {
        handles.push(Handle(unsafe {
            OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?
        }));
    }
    drop(second);
    drop(first);
    drop(env);
    let deadline = Instant::now() + Duration::from_secs(12);
    for handle in handles {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if unsafe { WaitForSingleObject(handle.0, remaining.as_millis() as u32) } != WAIT_OBJECT_0 {
            return Err("WebView2 processes were still running after controller closure".into());
        }
    }
    let (files, bytes) = inventory(&profile.root)?;
    println!("After process exit, profile files={files}, profile bytes={bytes}");
    profile.cleanup()?;
    println!("Disposable profile removed");
    sample("all_closed", BTreeMap::new())
}

pub fn run() -> Result<()> {
    if [
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    ]
    .iter()
    .any(|variable| std::env::var_os(variable).is_some())
    {
        return Err("Unset WebView2 runtime overrides to run the synthetic probe".into());
    }
    let interrupt = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [flag] if flag == "--interrupt" => true,
        _ => return Err("Usage: luna-webview-probe [--interrupt]".into()),
    };
    let profile = Profile::acquire()?;
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = experiment(&profile, interrupt);
    unsafe { CoUninitialize() };
    result
}
