use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const APPROVE_ID: usize = 1;
pub const APPROVE_MESSAGE: u32 = WM_APP + 1;
pub const COMMAND_MESSAGE: u32 = WM_APP + 2;

pub fn wide(value: &str) -> Vec<u16> {
    value
        .replace('\0', "\u{fffd}")
        .encode_utf16()
        .chain([0])
        .collect()
}

pub fn launch_provider(hwnd: HWND, provider: crate::providers::Provider) -> bool {
    let destination = wide(provider.destination());
    let result = unsafe {
        ShellExecuteW(
            Some(hwnd),
            w!("open"),
            PCWSTR(destination.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    result.0 as isize > 32
}

pub fn create(title: &str) -> windows::core::Result<HWND> {
    create_host(
        title,
        w!("LunaPhaseZero"),
        Some(procedure),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        (740, 460),
    )
}

pub fn create_host(
    title: &str,
    class_name: PCWSTR,
    callback: WNDPROC,
    style: WINDOW_STYLE,
    size: (i32, i32),
) -> windows::core::Result<HWND> {
    let title = wide(title);
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: callback,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6 as _),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            PCWSTR(title.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            size.0,
            size.1,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND if wparam.0 == APPROVE_ID => {
                let _ = PostMessageW(Some(hwnd), APPROVE_MESSAGE, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            WM_COMMAND if lparam.0 != 0 && wparam.0 >> 16 == 0 => {
                let _ = PostMessageW(
                    Some(hwnd),
                    COMMAND_MESSAGE,
                    WPARAM(wparam.0 & 0xffff),
                    LPARAM(0),
                );
                LRESULT(0)
            }
            WM_CLOSE => {
                // Exit the loop before the owner closes its reader and destroys the window.
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

pub fn message_loop(mut handle: impl FnMut(&MSG) -> bool) -> windows::core::Result<()> {
    message_loop_filtered(|message| handle(message).then_some(true))
}

pub fn message_loop_filtered(
    mut handle: impl FnMut(&MSG) -> Option<bool>,
) -> windows::core::Result<()> {
    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0).0 } {
            -1 => return Err(windows::core::Error::from_thread()),
            0 => return Ok(()),
            _ => match handle(&message) {
                Some(true) => return Ok(()),
                Some(false) => (),
                None => unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                },
            },
        }
    }
}
