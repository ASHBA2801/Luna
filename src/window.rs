use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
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

pub fn create(title: &str) -> windows::core::Result<HWND> {
    let title = wide(title);
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6 as _),
            lpszClassName: w!("LunaPhaseZero"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            740,
            460,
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
    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0).0 } {
            -1 => return Err(windows::core::Error::from_thread()),
            0 => return Ok(()),
            _ if handle(&message) => return Ok(()),
            _ => unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
}
