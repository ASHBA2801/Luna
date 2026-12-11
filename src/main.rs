#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    use luna_phase_zero::{FIXTURE_URL, FixtureApproval, window};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{PCWSTR, w};

    let mut args = std::env::args_os().skip(1);
    let cert_path = args
        .next()
        .ok_or("Usage: luna-phase-zero <fixture certificate> [--smoke]")?;
    let smoke = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(flag), None) if flag == "--smoke" => true,
        _ => return Err("Invalid option".into()),
    };
    let hwnd = window::create("Luna — protected HTTPS fixture")?;
    let label = window::wide(&format!("Approve one HTTPS GET to {FIXTURE_URL}"));
    let mut outcome = None;
    unsafe {
        let approve = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            PCWSTR(label.as_ptr()),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            16,
            16,
            690,
            32,
            Some(hwnd),
            Some(HMENU(window::APPROVE_ID as _)),
            None,
            None,
        )?;
        let reader = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            w!("EDIT"),
            w!("Waiting for approval"),
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
            16,
            62,
            690,
            330,
            Some(hwnd),
            None,
            None,
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        if smoke {
            log_native_memory("native_shell")?;
            PostMessageW(Some(approve), BM_CLICK, WPARAM(0), LPARAM(0))?;
        }
        window::message_loop(|message| {
            if message.message != window::APPROVE_MESSAGE || outcome.is_some() {
                return false;
            }
            let result = (|| -> luna_phase_zero::Result<()> {
                let roots = std::fs::read(&cert_path)?;
                let document = FixtureApproval::approve_exact_fixture().fetch(&roots)?;
                let text = window::wide(&document.native_text());
                SetWindowTextW(reader, PCWSTR(text.as_ptr()))?;
                let mut displayed = vec![0; text.len()];
                let length = GetWindowTextW(reader, &mut displayed);
                if length as usize + 1 != text.len()
                    || displayed != text
                    || !IsWindowVisible(reader).as_bool()
                {
                    return Err("Native reading control did not display the fixture".into());
                }
                println!(
                    "Native reading control displayed the approved fixture and {} link(s)",
                    document.links.len()
                );
                if smoke {
                    log_native_memory("native_shell_and_broker_after_load")?;
                }
                Ok(())
            })();
            if let Err(error) = &result {
                let status = window::wide(&format!("Fixture load failed: {error}"));
                let _ = SetWindowTextW(reader, PCWSTR(status.as_ptr()));
            }
            outcome = Some(result);
            smoke
        })?;
        DestroyWindow(hwnd)?;
    }
    outcome.unwrap_or(Ok(()))
}

#[cfg(windows)]
fn log_native_memory(stage: &str) -> windows::core::Result<()> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;

    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&counters) as u32;
    counters.cb = size;
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size,
        )?;
    }
    println!(
        "{stage}: working_bytes={} peak_working_bytes={} private_bytes={}",
        counters.WorkingSetSize, counters.PeakWorkingSetSize, counters.PrivateUsage
    );
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This spike requires Windows.");
}
