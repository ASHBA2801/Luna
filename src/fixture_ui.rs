//! Native chrome for the development-only, network-free fixture controller.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLIP_DEFAULT_PRECIS, ClientToScreen, CreateFontW, DEFAULT_CHARSET, DEFAULT_QUALITY,
    DeleteObject, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::SystemServices::SS_NOPREFIX;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SCROLLCARET, EM_SETCUEBANNER, EM_SETSEL};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

use crate::fixture_browser::{Browser, HOME, MAX_ADDRESS, SCENARIOS, Status, display_destination};
use crate::window::{self, wide};

const RELAYOUT: u32 = WM_APP + 3;
const VISIBLE_TABS: usize = 7;
const TAB: usize = 100;
const CLOSE_TAB: usize = 110;
const ALL_TABS: usize = 120;
const NEW: usize = 121;
const BACK: usize = 122;
const FORWARD: usize = 123;
const RELOAD: usize = 124;
const ADDRESS: usize = 125;
const FIND: usize = 126;
const FIND_CLOSE: usize = 127;
const OPEN: usize = 128;
const LINK: usize = 129;
const READER: usize = 130;
const MENU: usize = 131;
const CONTINUE: usize = 132;
const CANCEL: usize = 133;
const EXACT_URL: usize = 134;
const RECOVER: usize = 135;
const PROTECTION: usize = 136;

#[derive(Clone, Copy)]
enum Action {
    New,
    Select(usize),
    Close(usize),
    Step(isize),
    Cycle(isize),
    Submit,
    Reload,
    Address,
    Escape,
    Open,
    Follow,
    Find,
    FindNext(bool),
    FindClose,
    AllTabs,
    Menu,
    Approve,
    Cancel,
    Recover,
    Protection,
}

pub fn run() -> crate::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hwnd = window::create_host(
            "Luna - Test mode",
            w!("LunaFixtureBrowser"),
            Some(procedure),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            (1080, 690),
        )?;
        let mut ui = Ui::new(hwnd)?;
        ui.render();
        let _ = ShowWindow(hwnd, SW_SHOW);
        ui.focus_address();
        SetTimer(Some(hwnd), 1, 100, None);
        let result = window::message_loop_filtered(|message| ui.handle(message));
        DestroyWindow(hwnd)?;
        result?;
    }
    Ok(())
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND if lparam.0 != 0 && wparam.0 >> 16 == 0 => {
                let _ = PostMessageW(Some(hwnd), window::COMMAND_MESSAGE, wparam, LPARAM(0));
                LRESULT(0)
            }
            WM_SIZE => {
                let _ = PostMessageW(Some(hwnd), RELAYOUT, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let suggested = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = PostMessageW(Some(hwnd), RELAYOUT, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let limits = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                limits.ptMinTrackSize = POINT {
                    x: 320 * dpi / 96,
                    y: 360 * dpi / 96,
                };
                LRESULT(0)
            }
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

struct Controls {
    tabs: [HWND; VISIBLE_TABS],
    close_tabs: [HWND; VISIBLE_TABS],
    all_tabs: HWND,
    new: HWND,
    back: HWND,
    forward: HWND,
    reload: HWND,
    address: HWND,
    identity: HWND,
    status: HWND,
    heading: HWND,
    reader: HWND,
    open: HWND,
    link: HWND,
    destination: HWND,
    find: HWND,
    find_count: HWND,
    find_close: HWND,
    menu: HWND,
    consent_label: HWND,
    exact_url: HWND,
    approve: HWND,
    cancel: HWND,
    recover: HWND,
    protection: HWND,
    details: HWND,
}

fn control(
    parent: HWND,
    class: PCWSTR,
    label: &str,
    style: WINDOW_STYLE,
    id: usize,
) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            if matches!(id, ADDRESS | FIND | READER | EXACT_URL) {
                WS_EX_CLIENTEDGE
            } else {
                WINDOW_EX_STYLE::default()
            },
            class,
            PCWSTR(wide(label).as_ptr()),
            style | WS_CHILD,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as _)),
            None,
            None,
        )
    }
}

impl Controls {
    fn new(hwnd: HWND) -> Result<Self> {
        let button = |id, label| control(hwnd, w!("BUTTON"), label, WS_TABSTOP, id);
        let label = |text| control(hwnd, w!("STATIC"), text, WINDOW_STYLE(SS_NOPREFIX.0), 0);
        let edit = |id, style| {
            control(
                hwnd,
                w!("EDIT"),
                "",
                WS_TABSTOP | WINDOW_STYLE(style as u32),
                id,
            )
        };
        let mut tabs = [HWND::default(); VISIBLE_TABS];
        let mut close_tabs = tabs;
        for index in 0..VISIBLE_TABS {
            tabs[index] = control(
                hwnd,
                w!("BUTTON"),
                "New tab",
                WS_TABSTOP | WINDOW_STYLE((BS_RADIOBUTTON | BS_PUSHLIKE) as u32),
                TAB + index,
            )?;
            close_tabs[index] = button(CLOSE_TAB + index, "×")?;
        }
        Ok(Self {
            tabs,
            close_tabs,
            all_tabs: button(ALL_TABS, "Tabs")?,
            new: button(NEW, "+ New tab")?,
            back: button(BACK, "Back")?,
            forward: button(FORWARD, "Forward")?,
            reload: button(RELOAD, "Reload")?,
            address: edit(ADDRESS, ES_AUTOHSCROLL)?,
            identity: label("Protected reading  ·  Test mode")?,
            status: label("")?,
            heading: label("")?,
            reader: control(
                hwnd,
                w!("EDIT"),
                "",
                WS_VSCROLL
                    | WS_TABSTOP
                    | WINDOW_STYLE(
                        (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32,
                    ),
                READER,
            )?,
            open: button(OPEN, "Open test pages")?,
            link: button(LINK, "Open link")?,
            destination: label("")?,
            find: edit(FIND, ES_AUTOHSCROLL)?,
            find_count: label("")?,
            find_close: button(FIND_CLOSE, "Close Find")?,
            menu: button(MENU, "Menu")?,
            consent_label: label("")?,
            exact_url: control(
                hwnd,
                w!("EDIT"),
                "",
                WS_TABSTOP
                    | WS_VSCROLL
                    | WINDOW_STYLE((ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32),
                EXACT_URL,
            )?,
            approve: button(CONTINUE, "Continue")?,
            cancel: button(CANCEL, "Cancel")?,
            recover: button(RECOVER, "Retry")?,
            protection: button(PROTECTION, "Protection")?,
            details: label("")?,
        })
    }
}

struct Ui {
    hwnd: HWND,
    browser: Browser,
    controls: Controls,
    tabs: Vec<usize>,
    groups: [Vec<HWND>; 3],
    dpi: i32,
    font: windows::Win32::Graphics::Gdi::HFONT,
    heading_font: windows::Win32::Graphics::Gdi::HFONT,
    find: bool,
    last_query: String,
    match_index: usize,
    find_return: HWND,
    consent_return: HWND,
    protection: bool,
}

impl Ui {
    fn new(hwnd: HWND) -> Result<Self> {
        let controls = Controls::new(hwnd)?;
        unsafe {
            SendMessageW(
                controls.address,
                EM_LIMITTEXT,
                Some(WPARAM(MAX_ADDRESS)),
                None,
            );
            SendMessageW(controls.find, EM_LIMITTEXT, Some(WPARAM(256)), None);
            SendMessageW(
                controls.address,
                EM_SETCUEBANNER,
                None,
                Some(LPARAM(w!("Enter an HTTPS address").as_ptr() as isize)),
            );
            SendMessageW(
                controls.find,
                EM_SETCUEBANNER,
                None,
                Some(LPARAM(w!("Find in page").as_ptr() as isize)),
            );
        }
        Ok(Self {
            hwnd,
            browser: Browser::default(),
            controls,
            tabs: Vec::new(),
            groups: Default::default(),
            dpi: 0,
            font: Default::default(),
            heading_font: Default::default(),
            find: false,
            last_query: String::new(),
            match_index: 0,
            find_return: HWND::default(),
            consent_return: HWND::default(),
            protection: false,
        })
    }

    fn handle(&mut self, message: &MSG) -> Option<bool> {
        let action = match message.message {
            RELAYOUT => {
                self.layout();
                None
            }
            WM_TIMER if message.hwnd == self.hwnd => {
                self.preview_link();
                if self.find && get_text(self.controls.find).to_ascii_lowercase() != self.last_query
                {
                    self.update_find(None);
                }
                None
            }
            window::COMMAND_MESSAGE if message.hwnd == self.hwnd => self.command(message.wParam.0),
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if let Some(action) = self.key(message) {
                    return Some(self.act(action));
                }
                if self.focus_key(message) {
                    return Some(false);
                }
                None
            }
            _ => None,
        };
        action.map(|action| self.act(action))
    }

    fn command(&self, id: usize) -> Option<Action> {
        Some(match id {
            NEW => Action::New,
            BACK => Action::Step(-1),
            FORWARD => Action::Step(1),
            RELOAD => Action::Reload,
            OPEN => Action::Open,
            LINK => Action::Follow,
            FIND_CLOSE => Action::FindClose,
            ALL_TABS => Action::AllTabs,
            MENU => Action::Menu,
            CONTINUE => Action::Approve,
            CANCEL => Action::Cancel,
            RECOVER => Action::Recover,
            PROTECTION => Action::Protection,
            TAB..=106 => Action::Select(*self.tabs.get(id - TAB)?),
            CLOSE_TAB..=116 => Action::Close(*self.tabs.get(id - CLOSE_TAB)?),
            _ => return None,
        })
    }

    fn key(&mut self, message: &MSG) -> Option<Action> {
        let ctrl = held(VK_CONTROL);
        let shift = held(VK_SHIFT);
        let alt = held(VK_MENU);
        let key = VIRTUAL_KEY(message.wParam.0 as u16);
        let focus = unsafe { GetFocus() };
        match (key, ctrl, alt) {
            (VK_L, true, false) | (VK_D, false, true) => Some(Action::Address),
            (VK_T, true, false) => Some(Action::New),
            (VK_W, true, false) => Some(Action::Close(self.browser.selected)),
            (VK_TAB, true, false) => Some(Action::Cycle(if shift { -1 } else { 1 })),
            (VK_LEFT, false, true) => Some(Action::Step(-1)),
            (VK_RIGHT, false, true) => Some(Action::Step(1)),
            (VK_R, true, false) | (VK_F5, false, false) => Some(Action::Reload),
            (VK_F, true, false) => Some(Action::Find),
            (VK_ESCAPE, false, false) => Some(Action::Escape),
            (VK_RETURN, false, false) if focus == self.controls.address => Some(Action::Submit),
            (VK_RETURN, false, false) if focus == self.controls.find => {
                Some(Action::FindNext(shift))
            }
            _ => None,
        }
    }

    fn focus_key(&self, message: &MSG) -> bool {
        if message.message != WM_KEYDOWN || held(VK_CONTROL) || held(VK_MENU) {
            return false;
        }
        let key = VIRTUAL_KEY(message.wParam.0 as u16);
        let focus = unsafe { GetFocus() };
        let direction = if held(VK_SHIFT) { -1 } else { 1 };
        match key {
            VK_TAB => {
                let visible = self
                    .groups
                    .iter()
                    .flatten()
                    .copied()
                    .filter(|&control| available(control))
                    .collect::<Vec<_>>();
                cycle_focus(&visible, focus, direction);
            }
            VK_F6 => {
                let current = self
                    .groups
                    .iter()
                    .position(|controls| controls.contains(&focus));
                let targets = [
                    Some(self.selected_button()),
                    Some(self.controls.address),
                    Some(self.controls.reader),
                ];
                let next = (current.unwrap_or(1) as isize + direction).rem_euclid(3) as usize;
                if let Some(target) = targets[next] {
                    focus_control(target);
                }
            }
            VK_LEFT | VK_RIGHT
                if self.groups[0].contains(&focus)
                    || (self.groups[1].contains(&focus)
                        && ![self.controls.address, self.controls.exact_url].contains(&focus)) =>
            {
                let group = usize::from(!self.groups[0].contains(&focus));
                let targets = self.groups[group]
                    .iter()
                    .copied()
                    .filter(|&control| available(control))
                    .collect::<Vec<_>>();
                cycle_focus(&targets, focus, if key == VK_LEFT { -1 } else { 1 });
            }
            VK_RETURN
                if self
                    .groups
                    .iter()
                    .flatten()
                    .any(|&control| control == focus)
                    && ![
                        self.controls.address,
                        self.controls.find,
                        self.controls.reader,
                        self.controls.exact_url,
                    ]
                    .contains(&focus) =>
            unsafe {
                SendMessageW(focus, BM_CLICK, None, None);
            },
            _ => return false,
        }
        true
    }

    fn act(&mut self, action: Action) -> bool {
        let mut focus = None;
        let before = unsafe { GetFocus() };
        let had_consent = self.browser.active().consent().is_some();
        let mut submitted = None;
        match action {
            Action::Address => {
                self.focus_address();
                return false;
            }
            Action::New => {
                if self.browser.new_tab() {
                    focus = Some(self.controls.address);
                }
            }
            Action::Select(index) => self.browser.select(index),
            Action::Close(index) => {
                if self.browser.close(index) {
                    return true;
                }
                focus = Some(self.controls.address);
            }
            Action::Cycle(direction) => {
                let next = (self.browser.selected as isize + direction)
                    .rem_euclid(self.browser.tabs.len() as isize);
                self.browser.select(next as usize);
                focus = Some(self.controls.address);
            }
            Action::Step(direction) => self.browser.step(direction),
            Action::Submit => {
                let address = get_text(self.controls.address);
                self.browser.submit(&address);
                submitted = Some(address);
            }
            Action::Reload => {
                if self.browser.active().status == Status::Loading {
                    self.browser.cancel();
                } else {
                    self.browser.reload();
                }
            }
            Action::Escape => {
                if had_consent {
                    return self.act(Action::Cancel);
                }
                let address = self.browser.active().page().map_or("", |p| p.url.as_str());
                if get_text(self.controls.address) != address {
                    self.reset_address();
                } else if self.browser.active().status == Status::Loading {
                    self.browser.cancel();
                    self.render();
                } else if self.protection {
                    return self.act(Action::Protection);
                } else if self.find {
                    self.close_find();
                }
                return false;
            }
            Action::Open => {
                self.browser.submit(HOME);
                focus = Some(self.controls.reader);
            }
            Action::Follow => {
                self.browser.follow(0);
                focus = Some(self.controls.reader);
            }
            Action::Find => {
                if !self.find {
                    self.find_return = unsafe { GetFocus() };
                }
                self.find = true;
                self.layout();
                focus_control(self.controls.find);
                select_all(self.controls.find);
                self.update_find(None);
                return false;
            }
            Action::FindNext(reverse) => {
                self.update_find(Some(reverse));
                return false;
            }
            Action::FindClose => {
                self.close_find();
                return false;
            }
            Action::AllTabs => {
                let entries = self.browser.tabs.iter().enumerate().map(|(index, tab)| {
                    (
                        index + 1,
                        tab.page().map_or("New tab", |p| p.title.as_str()),
                    )
                });
                if let Some(id) = popup(
                    self.controls.all_tabs,
                    entries,
                    Some(self.browser.selected + 1),
                    true,
                ) {
                    self.browser.select(id - 1);
                } else {
                    return false;
                }
            }
            Action::Menu => {
                let mut entries = vec![(1, "&New tab"), (2, "Open &50 test tabs")];
                if self.browser.active().page().is_some() {
                    entries.push((3, "&Unload current page"));
                }
                if self.browser.has_delayed() {
                    entries.push((4, "&Release delayed result"));
                }
                entries.extend(
                    SCENARIOS
                        .iter()
                        .enumerate()
                        .map(|(idx, (name, _))| (idx + 10, *name)),
                );
                match popup(self.controls.menu, entries, None, false) {
                    Some(1) => return self.act(Action::New),
                    Some(2) => while self.browser.tabs.len() < 50 && self.browser.new_tab() {},
                    Some(3) => self.browser.unload(),
                    Some(4) => self.browser.release(),
                    Some(id) if id >= 10 => self.browser.submit(SCENARIOS[id - 10].1),
                    _ => return false,
                }
            }
            Action::Approve => self.browser.approve(),
            Action::Cancel => self.browser.cancel(),
            Action::Recover => match self.browser.active().status {
                Status::Unloaded => self.browser.reload(),
                Status::Failed | Status::Canceled => self.browser.retry(),
                _ => self.browser.submit(HOME),
            },
            Action::Protection => {
                self.protection = !self.protection;
                focus = Some(self.controls.protection);
            }
        }
        let consent = self.browser.active().consent().is_some();
        if consent && (!had_consent || matches!(action, Action::Approve)) {
            if !had_consent {
                self.consent_return = before;
            }
            focus = Some(self.controls.cancel);
        } else if had_consent && !consent && matches!(action, Action::Approve | Action::Cancel) {
            focus = Some(self.consent_return);
        }
        self.render();
        if self.browser.active().status == Status::InvalidAddress
            && let Some(text) = submitted
        {
            set_text(self.controls.address, &text);
        }
        if let Some(control) = focus {
            focus_control(if available(control) {
                control
            } else {
                self.controls.address
            });
        } else if !available(unsafe { GetFocus() }) {
            focus_control(self.controls.address);
        }
        false
    }

    fn close_find(&mut self) {
        self.find = false;
        self.layout();
        focus_control(if available(self.find_return) {
            self.find_return
        } else {
            self.controls.reader
        });
    }

    fn reset_address(&self) {
        set_text(
            self.controls.address,
            self.browser.active().page().map_or("", |p| p.url.as_str()),
        );
    }

    fn focus_address(&self) {
        focus_control(self.controls.address);
        select_all(self.controls.address);
    }

    fn selected_button(&self) -> HWND {
        self.tabs
            .iter()
            .position(|&i| i == self.browser.selected)
            .map_or(self.controls.new, |slot| self.controls.tabs[slot])
    }

    fn render(&mut self) {
        let tab = self.browser.active();
        self.reset_address();
        let (heading, content) = tab.page().map_or_else(
            || {
                let list = SCENARIOS
                    .map(|(label, url)| format!("{label}\r\n{url}"))
                    .join("\r\n\r\n");
                (
                    "New tab",
                    format!(
                        "Open the bundled article or choose a test page from Menu.\r\n\r\n{list}"
                    ),
                )
            },
            |p| {
                (
                    p.title.as_str(),
                    p.document
                        .as_ref()
                        .map_or_else(String::new, |doc| doc.lines.join("\r\n\r\n")),
                )
            },
        );
        set_text(self.controls.heading, heading);
        set_text(self.controls.reader, &content);
        set_text(self.controls.status, tab.status.message());
        if let Some(link) = tab.page().and_then(|p| p.document.as_ref()?.links.first()) {
            set_text(self.controls.link, &link.label);
        }
        if let Some((url, redirected)) = tab.consent() {
            set_text(
                self.controls.consent_label,
                if redirected {
                    "Confirm the changed destination"
                } else {
                    "Confirm this address and query"
                },
            );
            set_text(self.controls.exact_url, url.as_str());
        } else {
            set_text(self.controls.exact_url, "");
        }
        set_text(
            self.controls.reload,
            if tab.status == Status::Loading {
                "Stop"
            } else {
                "Reload"
            },
        );
        let counts = &self.browser.counts;
        set_text(
            self.controls.details,
            &format!(
                "Host  {}\r\n{}\r\nSimulated dispatches  {}  ·  Queries  {}  ·  Redirect targets  {}  ·  Ignored results  {}",
                if tab.host().is_empty() {
                    "—"
                } else {
                    tab.host()
                },
                tab.status.reason(),
                counts.dispatched,
                counts.queries,
                counts.redirects,
                counts.ignored
            ),
        );
        unsafe {
            let _ = EnableWindow(self.controls.back, tab.can_step(-1));
            let _ = EnableWindow(self.controls.forward, tab.can_step(1));
            let _ = EnableWindow(
                self.controls.reload,
                tab.page().is_some() || tab.status == Status::Loading,
            );
        }
        self.layout();
        if self.find {
            self.update_find(None);
        }
    }

    fn preview_link(&self) {
        let mut point = POINT::default();
        let hovered = unsafe {
            GetCursorPos(&mut point).is_ok() && WindowFromPoint(point) == self.controls.link
        };
        let focus = unsafe { GetFocus() };
        let link = self
            .browser
            .active()
            .page()
            .and_then(|p| p.document.as_ref()?.links.first());
        let preview = link
            .filter(|_| hovered || focus == self.controls.link)
            .map_or_else(String::new, |link| display_destination(&link.destination));
        set_text(self.controls.destination, &preview);
    }

    fn update_find(&mut self, advance: Option<bool>) {
        let query = get_text(self.controls.find).to_ascii_lowercase();
        let content = get_text(self.controls.reader);
        let search = content.to_ascii_lowercase();
        let matches = if query.is_empty() {
            Vec::new()
        } else {
            search
                .match_indices(&query)
                .map(|(start, _)| start)
                .collect()
        };
        if query != self.last_query || advance.is_none() {
            self.match_index = 0;
        } else if !matches.is_empty() {
            let direction = if advance == Some(true) { -1 } else { 1 };
            self.match_index =
                (self.match_index as isize + direction).rem_euclid(matches.len() as isize) as usize;
        }
        self.last_query = query;
        let mut range = (0, 0);
        let label = if self.last_query.is_empty() {
            String::new()
        } else if let Some(&start) = matches.get(self.match_index) {
            range = (
                content[..start].encode_utf16().count(),
                content[..start + self.last_query.len()]
                    .encode_utf16()
                    .count(),
            );
            format!("{} of {}", self.match_index + 1, matches.len())
        } else {
            "No matches".into()
        };
        set_text(self.controls.find_count, &label);
        unsafe {
            SendMessageW(
                self.controls.reader,
                EM_SETSEL,
                Some(WPARAM(range.0)),
                Some(LPARAM(range.1 as isize)),
            );
            SendMessageW(self.controls.reader, EM_SCROLLCARET, None, None);
        }
    }

    fn layout(&mut self) {
        let mut client = RECT::default();
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32;
        if unsafe { GetClientRect(self.hwnd, &mut client) }.is_err()
            || client.right == 0
            || client.bottom == 0
        {
            return;
        }
        let c = &self.controls;
        let place = |control, x, y, width: i32, height: i32| unsafe {
            let px = |value| value * dpi / 96;
            let _ = SetWindowPos(
                control,
                None,
                px(x),
                px(y),
                px(width.max(1)),
                px(height.max(1)),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        };
        let width = client.right * 96 / dpi;
        let height = client.bottom * 96 / dpi;
        let slots = (((width - 160) / 128).clamp(1, VISIBLE_TABS as i32) as usize)
            .min(self.browser.tabs.len());
        let start = self
            .browser
            .selected
            .saturating_sub(slots / 2)
            .min(self.browser.tabs.len() - slots);
        self.tabs = (start..start + slots).collect();
        self.groups[0].clear();
        let overflow = slots < self.browser.tabs.len();
        let tab_width =
            ((width - 108 - if overflow { 58 } else { 0 }) / slots as i32).clamp(80, 176);
        for slot in 0..VISIBLE_TABS {
            let (button, close) = (c.tabs[slot], c.close_tabs[slot]);
            if let Some(&index) = self.tabs.get(slot) {
                let x = 12 + slot as i32 * tab_width;
                let tab = &self.browser.tabs[index];
                let title = tab.page().map_or("New tab", |p| p.title.as_str());
                let state = if tab.status == Status::Loading {
                    "Loading · "
                } else if tab.needs_restore() {
                    "Unloaded · "
                } else {
                    ""
                };
                set_text(button, &format!("{state}{title}"));
                unsafe {
                    SendMessageW(
                        button,
                        BM_SETCHECK,
                        Some(WPARAM(usize::from(index == self.browser.selected))),
                        None,
                    );
                }
                place(
                    button,
                    x,
                    if index == self.browser.selected {
                        7
                    } else {
                        10
                    },
                    tab_width - 31,
                    if index == self.browser.selected {
                        31
                    } else {
                        27
                    },
                );
                place(close, x + tab_width - 31, 10, 24, 27);
                self.groups[0].extend([button, close]);
            } else {
                hide(button);
                hide(close);
            }
        }
        let tab_end = 12 + slots as i32 * tab_width;
        place(c.new, tab_end, 8, 86, 30);
        self.groups[0].push(c.new);
        if overflow {
            place(c.all_tabs, tab_end + 90, 8, 52, 30);
            self.groups[0].push(c.all_tabs);
        } else {
            hide(c.all_tabs);
        }
        place(c.back, 12, 46, 49, 29);
        place(c.forward, 65, 46, 63, 29);
        place(c.reload, 132, 46, 58, 29);
        place(c.address, 196, 46, width - 208, 29);
        self.groups[1] = vec![c.back, c.forward, c.reload, c.address];
        place(c.identity, 14, 89, width - 170, 22);
        place(c.protection, width - 145, 83, 85, 28);
        place(c.menu, width - 56, 83, 44, 28);
        self.groups[1].extend([c.protection, c.menu]);
        let mut y = 110;
        let mut reading = Vec::new();
        let tab = self.browser.active();
        let consent = tab.consent().is_some();
        if consent {
            place(c.consent_label, 14, y + 6, width - 28, 22);
            place(c.exact_url, 14, y + 29, width - 177, 48);
            place(c.approve, width - 156, y + 29, 73, 28);
            place(c.cancel, width - 78, y + 29, 64, 28);
            y += 83;
            self.groups[1].extend([c.exact_url, c.approve, c.cancel]);
        } else {
            for control in [c.consent_label, c.exact_url, c.approve, c.cancel] {
                hide(control);
            }
        }
        if self.protection {
            place(c.details, 14, y + 4, width - 28, 78);
            y += 68;
        } else {
            hide(c.details);
        }
        if self.find && !consent {
            place(c.find, 14, y, width - 190, 26);
            place(c.find_count, width - 170, y + 4, 80, 22);
            place(c.find_close, width - 84, y, 72, 26);
            y += 35;
            reading.extend([c.find, c.find_close]);
        } else {
            for control in [c.find, c.find_count, c.find_close] {
                hide(control);
            }
        }
        if !tab.status.message().is_empty() {
            place(c.status, 14, y, width - 28, 40);
            y += 42;
        } else {
            hide(c.status);
        }
        place(c.heading, 14, y, width - 28, 34);
        place(c.reader, 14, y + 36, width - 28, height - y - 98);
        reading.push(c.reader);
        let link = tab.page().and_then(|p| p.document.as_ref()?.links.first());
        let footer = height - 36;
        let recovery = match tab.status {
            Status::Unloaded => Some("Reload to restore"),
            Status::Failed | Status::Canceled => Some("Retry"),
            Status::Blocked | Status::Unsupported => Some("Open test article"),
            _ => None,
        };
        if let Some(label) = recovery {
            set_text(c.recover, label);
            place(c.recover, width - 149, footer, 135, 28);
            reading.push(c.recover);
        } else {
            hide(c.recover);
        }
        if link.is_some() {
            place(c.link, 14, footer, 148, 28);
            place(c.destination, 14, footer - 23, width - 28, 22);
            reading.push(c.link);
        } else {
            hide(c.link);
            hide(c.destination);
        }
        if tab.page().is_none() && recovery.is_none() && !consent {
            place(c.open, 14, footer, 160, 28);
            reading.push(c.open);
        } else {
            hide(c.open);
        }
        self.groups[2] = reading;
        if dpi != self.dpi {
            self.dpi = dpi;
            self.apply_fonts();
        }
    }

    fn apply_fonts(&mut self) {
        let font = |points: i32, weight| unsafe {
            CreateFontW(
                -points * self.dpi / 72,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                DEFAULT_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        let normal = font(10, 400);
        let heading = font(17, 600);
        let c = &self.controls;
        let controls = c.tabs.into_iter().chain(c.close_tabs).chain([
            c.all_tabs,
            c.new,
            c.back,
            c.forward,
            c.reload,
            c.address,
            c.identity,
            c.status,
            c.reader,
            c.open,
            c.link,
            c.destination,
            c.find,
            c.find_count,
            c.find_close,
            c.menu,
            c.consent_label,
            c.exact_url,
            c.approve,
            c.cancel,
            c.recover,
            c.protection,
            c.details,
        ]);
        unsafe {
            for control in controls {
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(normal.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            SendMessageW(
                c.heading,
                WM_SETFONT,
                Some(WPARAM(heading.0 as usize)),
                Some(LPARAM(1)),
            );
            let _ = DeleteObject(self.font.into());
            let _ = DeleteObject(self.heading_font.into());
        }
        self.font = normal;
        self.heading_font = heading;
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.font.into());
            let _ = DeleteObject(self.heading_font.into());
        }
    }
}

fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn get_text(control: HWND) -> String {
    unsafe {
        let mut buffer = vec![0; GetWindowTextLengthW(control) as usize + 1];
        let n = GetWindowTextW(control, &mut buffer) as usize;
        String::from_utf16_lossy(&buffer[..n])
    }
}

fn set_text(control: HWND, text: &str) {
    if get_text(control) != text {
        unsafe {
            let _ = SetWindowTextW(control, PCWSTR(wide(text).as_ptr()));
        }
    }
}

fn available(control: HWND) -> bool {
    !control.is_invalid()
        && unsafe { IsWindowVisible(control).as_bool() && IsWindowEnabled(control).as_bool() }
}

fn focus_control(control: HWND) {
    if available(control) {
        let _ = unsafe { SetFocus(Some(control)) };
    }
}

fn select_all(control: HWND) {
    unsafe {
        SendMessageW(control, EM_SETSEL, None, Some(LPARAM(-1)));
    }
}

fn hide(control: HWND) {
    let _ = unsafe { ShowWindow(control, SW_HIDE) };
}

fn cycle_focus(controls: &[HWND], focus: HWND, direction: isize) {
    if controls.is_empty() {
        return;
    }
    let index = controls
        .iter()
        .position(|&control| control == focus)
        .map_or_else(
            || if direction < 0 { controls.len() - 1 } else { 0 },
            |index| (index as isize + direction).rem_euclid(controls.len() as isize) as usize,
        );
    focus_control(controls[index]);
}

fn popup<'a>(
    anchor: HWND,
    entries: impl IntoIterator<Item = (usize, &'a str)>,
    selected: Option<usize>,
    literal: bool,
) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (id, label) in entries {
            let flags = MF_STRING
                | if selected == Some(id) {
                    MF_CHECKED
                } else {
                    MENU_ITEM_FLAGS::default()
                };
            let label = if literal {
                label.replace('&', "&&")
            } else {
                label.to_owned()
            };
            let _ = AppendMenuW(menu, flags, id, PCWSTR(wide(&label).as_ptr()));
        }
        let mut point = POINT::default();
        let mut bounds = RECT::default();
        let _ = GetClientRect(anchor, &mut bounds);
        point.y = bounds.bottom;
        let _ = ClientToScreen(anchor, &mut point);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            point.x,
            point.y,
            None,
            GetParent(anchor).ok().unwrap_or(anchor),
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        (selected > 0).then_some(selected as usize)
    }
}
