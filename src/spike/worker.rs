use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use luna_phase_zero::{Result, window::wide};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile};
use windows::Win32::Security::{
    FreeSid, GetTokenInformation, PSID, SECURITY_CAPABILITIES, TOKEN_QUERY, TokenIsAppContainer,
};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::*;
use windows::core::{BOOL, PCWSTR, PWSTR};

const MIB: usize = 1024 * 1024;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Sandbox {
    name: Vec<u16>,
    sid: PSID,
    removed: bool,
}

impl Sandbox {
    fn create(name: &str) -> Result<Self> {
        let name = wide(name);
        let label = PCWSTR(name.as_ptr());
        let sid =
            unsafe { CreateAppContainerProfile(label, label, label, None) }.map_err(|error| {
                format!("Could not create the disposable AppContainer profile: {error}")
            })?;
        Ok(Self {
            name,
            sid,
            removed: false,
        })
    }

    fn grant_read_execute(&self, path: &Path) -> Result<()> {
        let mut raw = PWSTR::null();
        let sid = unsafe {
            ConvertSidToStringSidW(self.sid, &mut raw)?;
            let sid = raw.to_string();
            let _ = LocalFree(Some(HLOCAL(raw.0.cast())));
            sid?
        };
        let status = Command::new("icacls.exe")
            .arg(path)
            .arg("/grant")
            .arg(format!("*{sid}:(RX)"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(
                "Could not grant the disposable AppContainer access to its probe copy".into(),
            );
        }
        Ok(())
    }

    fn cleanup(mut self) -> Result<()> {
        unsafe { DeleteAppContainerProfile(PCWSTR(self.name.as_ptr()))? };
        self.removed = true;
        Ok(())
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        unsafe {
            if !self.removed {
                let _ = DeleteAppContainerProfile(PCWSTR(self.name.as_ptr()));
            }
            let _ = FreeSid(self.sid);
        }
    }
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

fn child(exe: &Path, sandbox: &Sandbox, port: u16) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let executable: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut command = wide(&format!("luna-worker-probe --worker {port}"));
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sandbox.sid,
        ..Default::default()
    };
    unsafe {
        let mut size = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        if size == 0 {
            return Err("Windows returned no startup attribute space".into());
        }
        let mut backing = vec![0usize; size.div_ceil(size_of::<usize>())];
        let attrs = LPPROC_THREAD_ATTRIBUTE_LIST(backing.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(attrs), 1, None, &mut size)?;
        let attributes = Attributes(attrs);
        UpdateProcThreadAttribute(
            attributes.0,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            Some((&capabilities as *const SECURITY_CAPABILITIES).cast()),
            size_of_val(&capabilities),
            None,
            None,
        )?;
        let cwd: Vec<u16> = exe
            .parent()
            .unwrap()
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let mut startup = STARTUPINFOEXW {
            lpAttributeList: attributes.0,
            ..Default::default()
        };
        startup.StartupInfo.cb = size_of_val(&startup) as u32;
        let mut process = PROCESS_INFORMATION::default();
        let job = Handle(CreateJobObjectW(None, PCWSTR::null())?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limits.JobMemoryLimit = 64 * MIB;
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )?;
        // Supply Windows profile variables that CreateProcess rewrites for AppContainer.
        // No application variables or inheritable handles cross the boundary.
        let mut environment = Vec::new();
        for name in [
            "APPDATA",
            "LOCALAPPDATA",
            "SystemRoot",
            "TEMP",
            "TMP",
            "USERPROFILE",
            "WINDIR",
        ] {
            let value = std::env::var_os(name)
                .ok_or_else(|| format!("Windows environment variable {name} is required"))?;
            environment.extend(
                name.encode_utf16()
                    .chain(['=' as u16])
                    .chain(value.encode_wide())
                    .chain([0]),
            );
        }
        environment.push(0);
        CreateProcessW(
            PCWSTR(executable.as_ptr()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT,
            Some(environment.as_ptr().cast()),
            PCWSTR(cwd.as_ptr()),
            &startup.StartupInfo,
            &mut process,
        )
        .map_err(|error| format!("Could not start the AppContainer process: {error}"))?;
        let process_handle = Handle(process.hProcess);
        let thread_handle = Handle(process.hThread);
        if let Err(error) = AssignProcessToJobObject(job.0, process_handle.0) {
            let _ = TerminateProcess(process_handle.0, 1);
            let _ = WaitForSingleObject(process_handle.0, 2_000);
            return Err(error.into());
        }
        let mut member = BOOL::default();
        IsProcessInJob(process_handle.0, Some(job.0), &mut member)?;
        if !member.as_bool() || ResumeThread(thread_handle.0) == u32::MAX {
            return Err("The job member could not start".into());
        }
        if WaitForSingleObject(process_handle.0, 12_000) != WAIT_OBJECT_0 {
            return Err("The synthetic worker did not exit before its deadline".into());
        }
        let mut code = 0;
        GetExitCodeProcess(process_handle.0, &mut code)?;
        if code != 0 {
            return Err(
                format!("Synthetic worker or child failed with exit code {code:#x}").into(),
            );
        }
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        QueryInformationJobObject(
            Some(job.0),
            JobObjectBasicAccountingInformation,
            (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
            size_of_val(&accounting) as u32,
            None,
        )?;
        // Windows may account for helper processes in this same job.
        if accounting.TotalProcesses < 2 {
            return Err(format!(
                "Expected at least two processes in the job, observed {}",
                accounting.TotalProcesses
            )
            .into());
        }
        println!(
            "Job Object accounted for {} total processes",
            accounting.TotalProcesses
        );
    }
    Ok(())
}

fn worker(port: u16, spawn_child: bool) -> std::result::Result<(), i32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).map_err(|_| 10)?;
        let token = Handle(token);
        let mut app_container = 0u32;
        let mut size = 0;
        GetTokenInformation(
            token.0,
            TokenIsAppContainer,
            Some((&mut app_container as *mut u32).cast()),
            size_of_val(&app_container) as u32,
            &mut size,
        )
        .map_err(|_| 11)?;
        if app_container == 0 {
            return Err(12);
        }
        let mut in_job = BOOL::default();
        IsProcessInJob(GetCurrentProcess(), None, &mut in_job).map_err(|_| 13)?;
        if !in_job.as_bool() {
            return Err(14);
        }
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        match TcpStream::connect_timeout(&address, Duration::from_millis(750)) {
            Err(error)
                if matches!(error.raw_os_error(), Some(10013 | 5))
                    || error.kind() == std::io::ErrorKind::TimedOut => {}
            Err(error) => return Err(0x10000 | error.raw_os_error().unwrap_or(0)),
            Ok(_) => return Err(15),
        }
        let large = VirtualAlloc(None, 96 * MIB, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if !large.is_null() {
            let _ = VirtualFree(large, 0, MEM_RELEASE);
            return Err(16);
        }
        let small = VirtualAlloc(None, 4 * MIB, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if small.is_null() {
            return Err(17);
        }
        VirtualFree(small, 0, MEM_RELEASE).map_err(|_| 18)?;
    }
    if spawn_child {
        let exe = std::env::current_exe().map_err(|_| 19)?;
        let child = Command::new(exe)
            .arg("--child")
            .arg(port.to_string())
            .creation_flags(CREATE_NO_WINDOW.0)
            .status()
            .map_err(|_| 20)?;
        if !child.success() {
            return Err(child.code().unwrap_or(21));
        }
    }
    Ok(())
}

struct ProbeCopy(PathBuf);

impl Drop for ProbeCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("worker.exe"));
        let _ = fs::remove_dir(&self.0);
    }
}

pub fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, port] = args.as_slice() {
        if mode == "--worker" || mode == "--child" {
            std::process::exit(worker(port.parse()?, mode == "--worker").err().unwrap_or(0));
        }
    }
    if !args.is_empty() {
        return Err("Usage: luna-worker-probe".into());
    }
    let server = TcpListener::bind(("127.0.0.1", 0))?;
    let address = server.local_addr()?;
    let control = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    drop(server.accept()?);
    drop(control);
    server.set_nonblocking(true)?;
    let name = format!(
        "Luna.PhaseZero.{}.{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis()
    );
    let parent = std::env::current_dir()?.join("evidence");
    fs::create_dir_all(&parent)?;
    let dir = parent.join(&name);
    fs::create_dir(&dir)?;
    let copy = ProbeCopy(dir);
    let exe = copy.0.join("worker.exe");
    fs::copy(std::env::current_exe()?, &exe)?;
    let sandbox = Sandbox::create(&name)?;
    sandbox.grant_read_execute(&copy.0)?;
    sandbox.grant_read_execute(&exe)?;
    child(&exe, &sandbox, address.port())?;
    if !matches!(server.accept(), Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock)
    {
        return Err("Loopback listener observed an unexpected connection".into());
    }
    sandbox.cleanup()?;
    println!(
        "Worker and child: AppContainer token, no connection accepted by the loopback control listener, 4 MiB commit allowed, 96 MiB commit denied under the 64 MiB Job Object cap"
    );
    Ok(())
}
