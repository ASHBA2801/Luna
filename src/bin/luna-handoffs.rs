#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    use luna_phase_zero::{providers::Provider, window};
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::*};
    use windows::core::{PCWSTR, w};

    let hwnd = window::create("Luna - official agent handoffs")?;
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!("Local research: not available yet. Choose an official provider below."),
            WS_CHILD | WS_VISIBLE,
            16,
            15,
            690,
            30,
            Some(hwnd),
            None,
            None,
            None,
        )?;
        for (index, provider) in Provider::ALL.into_iter().enumerate() {
            let label = window::wide(provider.label());
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                PCWSTR(label.as_ptr()),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                16,
                50 + index as i32 * 50,
                690,
                38,
                Some(hwnd),
                Some(HMENU((index + 100) as _)),
                None,
                None,
            )?;
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            w!(
                "External clients manage their own accounts and data. Protected browsing is not enabled."
            ),
            WS_CHILD | WS_VISIBLE,
            16,
            315,
            690,
            40,
            Some(hwnd),
            None,
            None,
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        window::message_loop(|message| {
            if message.message == window::COMMAND_MESSAGE
                && let Some(provider) = message
                    .wParam
                    .0
                    .checked_sub(100)
                    .and_then(|i| Provider::ALL.get(i))
                    .copied()
            {
                let destination = window::wide(provider.destination());
                // No command-line parameters, working directory, or browser state are supplied.
                let result = ShellExecuteW(
                    Some(hwnd),
                    w!("open"),
                    PCWSTR(destination.as_ptr()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
                if result.0 as isize <= 32 {
                    let _ = MessageBoxW(
                        Some(hwnd),
                        w!(
                            "Could not open the system browser. Check your default browser settings."
                        ),
                        w!("Luna"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            false
        })?;
        DestroyWindow(hwnd)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Official handoffs currently require Windows.");
}
