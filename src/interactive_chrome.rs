//! Bundled, offline browser chrome. Site controllers never receive this message handler.
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

fn configure_chrome_page(
    page: &ICoreWebView2,
    owner: HWND,
    notify_msg: u32,
    pending: Rc<RefCell<VecDeque<String>>>,
    max_message_len: usize,
) -> Result<()> {
    let first = Cell::new(true);
    unsafe {
        let settings = page.Settings()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsZoomControlEnabled(false)?;
        settings.SetIsStatusBarEnabled(false)?;
        let _ = settings
            .cast::<ICoreWebView2Settings9>()?
            .SetIsNonClientRegionSupportEnabled(true);
        page.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                let uri = web_string(|out| args.Uri(out));
                args.SetCancel(
                    !(first.replace(false)
                        && (uri == "about:blank" || uri.starts_with("data:text/html"))),
                )
            })),
            &mut 0,
        )?;
        page.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                    .SetHandled(true)
            })),
            &mut 0,
        )?;
        page.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                if web_string(|out| args.Source(out)) == "about:blank" {
                    let value = web_string(|out| args.TryGetWebMessageAsString(out));
                    if value.len() <= max_message_len && pending.borrow().len() < 64 {
                        pending.borrow_mut().push_back(value);
                        let _ = PostMessageW(Some(owner), notify_msg, WPARAM(0), LPARAM(0));
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

pub(super) struct AgentPanel {
    host: Host,
    pub controller: ICoreWebView2Controller,
    page: ICoreWebView2,
    pub pending: Rc<RefCell<VecDeque<String>>>,
    pub visible: bool,
    pub width_dip: i32,
}

impl Drop for AgentPanel {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

unsafe extern "system" fn popover_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CLOSE => {
            if let Ok(owner) = unsafe { GetWindow(hwnd, GW_OWNER) }
                && !owner.is_invalid()
            {
                let _ =
                    unsafe { PostMessageW(Some(owner), SHIELDS_CLOSE_MSG, WPARAM(0), LPARAM(0)) };
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn create_popover_window(
    owner: HWND,
    class_name: PCWSTR,
    title: PCWSTR,
    width_dip: i32,
    height_dip: i32,
) -> Result<HWND> {
    let instance = unsafe {
        let h = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?.0;
        let class = WNDCLASSW {
            lpfnWndProc: Some(popover_procedure),
            hInstance: windows::Win32::Foundation::HINSTANCE(h),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6 as _),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&class);
        windows::Win32::Foundation::HINSTANCE(h)
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name,
            title,
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            width_dip,
            height_dip,
            Some(owner),
            None,
            Some(instance),
            None,
        )?
    };
    unsafe {
        let preference = windows::Win32::Graphics::Dwm::DWMWCP_ROUND;
        let _ = windows::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const preference).cast(),
            std::mem::size_of_val(&preference) as u32,
        );
    }
    Ok(hwnd)
}

struct PopoverPlacement {
    visible: bool,
    width_dip: i32,
    desired_height: i32,
    min_h: i32,
    max_h: i32,
    top_dip: i32,
    anchor_right_dip: Option<i32>,
}

fn place_popover_window(
    hwnd: HWND,
    controller: &ICoreWebView2Controller,
    owner: HWND,
    placement: PopoverPlacement,
) {
    unsafe {
        let mut client = RECT::default();
        if !placement.visible
            || GetClientRect(owner, &mut client).is_err()
            || client.bottom <= 0
            || IsIconic(owner).as_bool()
        {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = controller.SetIsVisible(false);
            return;
        }
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let top_px = (placement.top_dip * dpi + 48) / 96;
        let width = (placement.width_dip * dpi / 96).min((client.right - 16 * dpi / 96).max(260));
        let max_height = (client.bottom - top_px - 12 * dpi / 96).max(placement.min_h);
        let height = (placement
            .desired_height
            .clamp(placement.min_h, placement.max_h)
            * dpi
            / 96)
            .min(max_height);
        let right_px = match placement.anchor_right_dip {
            Some(r) => (r * dpi + 48) / 96,
            None => client.right - 12 * dpi / 96,
        };
        let x =
            (right_px - width).clamp(8 * dpi / 96, (client.right - width - 8 * dpi / 96).max(8));
        let mut origin = windows::Win32::Foundation::POINT {
            x,
            y: top_px - 2 * dpi / 96,
        };
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut origin);
        let _ = SetWindowPos(
            hwnd,
            None,
            origin.x,
            origin.y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        });
        let _ = controller.SetIsVisible(true);
        let _ = controller.NotifyParentWindowPositionChanged();
        let _ = ShowWindow(hwnd, SW_SHOWNA);
    }
}

impl AgentPanel {
    pub fn open(owner: HWND, environment: &ICoreWebView2Environment) -> Result<Self> {
        let host = Host(unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("Static"),
                w!("Luna Agent Panel"),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(owner),
                None,
                None,
                None,
            )?
        });
        let controller = create_controller(host.0, environment, true, true)?;
        let page = unsafe { controller.CoreWebView2()? };
        let pending = Rc::new(RefCell::new(VecDeque::new()));
        configure_chrome_page(
            &page,
            owner,
            AGENT_PANEL_MSG,
            Rc::clone(&pending),
            MAX_ADDRESS * 8,
        )?;
        unsafe {
            controller.SetIsVisible(false)?;
            page.NavigateToString(PCWSTR(
                window::wide(include_str!("interactive_agent.html")).as_ptr(),
            ))?;
        }
        Ok(Self {
            host,
            controller,
            page,
            pending,
            visible: false,
            width_dip: 380,
        })
    }

    pub fn send(&self, value: serde_json::Value) {
        let data = window::wide(&value.to_string());
        let _ = unsafe { self.page.PostWebMessageAsJson(PCWSTR(data.as_ptr())) };
    }

    pub fn focus_prompt(&self) {
        let _ = unsafe {
            self.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
        self.send(json!({"focusPrompt": true}));
    }

    pub fn place(&self, bounds: RECT) {
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        let visible = self.visible && width > 0 && height > 0;
        unsafe {
            if visible {
                let _ = SetWindowPos(
                    self.host.0,
                    Some(HWND_TOP),
                    bounds.left,
                    bounds.top,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = self.controller.SetBounds(RECT {
                    right: width,
                    bottom: height,
                    ..Default::default()
                });
                let _ = self.controller.NotifyParentWindowPositionChanged();
            } else {
                let _ = ShowWindow(self.host.0, SW_HIDE);
            }
            let _ = self.controller.SetIsVisible(visible);
        }
    }
}

pub(super) struct ShieldsPopover {
    pub hwnd: HWND,
    pub controller: ICoreWebView2Controller,
    pub page: ICoreWebView2,
    pub pending: Rc<RefCell<VecDeque<String>>>,
    pub visible: bool,
    pub desired_height: i32,
    pub anchor_right_dip: Option<i32>,
}

impl Drop for ShieldsPopover {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

impl ShieldsPopover {
    pub fn open(owner: HWND, environment: &ICoreWebView2Environment) -> Result<Self> {
        let hwnd = create_popover_window(
            owner,
            w!("LunaShieldsPopover"),
            w!("Luna Shields"),
            310,
            320,
        )?;
        let controller = create_controller(hwnd, environment, true, true)?;
        let page = unsafe { controller.CoreWebView2()? };
        let pending = Rc::new(RefCell::new(VecDeque::new()));
        configure_chrome_page(
            &page,
            owner,
            SHIELDS_POPOVER_MSG,
            Rc::clone(&pending),
            MAX_ADDRESS,
        )?;
        unsafe {
            controller.SetIsVisible(false)?;
            page.NavigateToString(PCWSTR(
                window::wide(include_str!("interactive_shields.html")).as_ptr(),
            ))?;
        }
        Ok(Self {
            hwnd,
            controller,
            page,
            pending,
            visible: false,
            desired_height: 320,
            anchor_right_dip: None,
        })
    }

    pub fn send(&self, value: serde_json::Value) {
        let data = window::wide(&value.to_string());
        let _ = unsafe { self.page.PostWebMessageAsJson(PCWSTR(data.as_ptr())) };
    }

    pub fn set_visible(&mut self, visible: bool, owner: HWND, top_dip: i32) {
        self.visible = visible;
        self.place(owner, top_dip);
        if visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.hwnd);
                let _ = self
                    .controller
                    .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
    }

    pub fn place(&self, owner: HWND, top_dip: i32) {
        place_popover_window(
            self.hwnd,
            &self.controller,
            owner,
            PopoverPlacement {
                visible: self.visible,
                width_dip: 310,
                desired_height: self.desired_height,
                min_h: 200,
                max_h: 560,
                top_dip,
                anchor_right_dip: self.anchor_right_dip,
            },
        );
    }
}

pub(super) struct Shell {
    pub controller: ICoreWebView2Controller,
    pub page: ICoreWebView2,
    pub pending: Rc<RefCell<VecDeque<String>>>,
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

impl Shell {
    pub fn open(owner: HWND, environment: &ICoreWebView2Environment) -> Result<Self> {
        let controller = create_controller(owner, environment, true, true)?;
        let page = unsafe { controller.CoreWebView2()? };
        let pending = Rc::new(RefCell::new(VecDeque::new()));
        configure_chrome_page(
            &page,
            owner,
            SHELL_MESSAGE,
            Rc::clone(&pending),
            MAX_ADDRESS + 8,
        )?;
        unsafe {
            controller.SetIsVisible(true)?;
            page.NavigateToString(PCWSTR(
                window::wide(
                    &include_str!("interactive_shell.html")
                        .replace(
                            "/*SETTINGS_SCRIPT*/",
                            include_str!("interactive_settings.js"),
                        )
                        .replace("/*SETTINGS_SCHEMA*/", preferences::SCHEMA)
                        .replace(
                            "/*PROFILES_SCRIPT*/",
                            include_str!("interactive_profiles.js"),
                        ),
                )
                .as_ptr(),
            ))?;
        }
        Ok(Self {
            controller,
            page,
            pending,
        })
    }

    pub fn send(&self, value: serde_json::Value) {
        let data = window::wide(&value.to_string());
        let _ = unsafe { self.page.PostWebMessageAsJson(PCWSTR(data.as_ptr())) };
    }
}
