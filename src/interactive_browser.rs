#[path = "agent_bridge.rs"]
mod agent_bridge;
#[path = "interactive_agent_input.rs"]
mod agent_input;
#[path = "interactive_chrome.rs"]
mod chrome;
#[path = "interactive_settings.rs"]
mod preferences;
use preferences::Store;
#[path = "interactive_profiles.rs"]
mod profiles;
use profiles::{Appearance, Profile, Registry};
#[path = "shields.rs"]
mod shields;
#[path = "interactive_update.rs"]
mod update;

use agent_bridge::{
    AgentBridge, AgentProvider, BridgeEvent, BrowserAction, BrowserContext, StreamKind,
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc},
};

use base64::Engine;
use luna_phase_zero::{Result, window};
use serde_json::json;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_POINTER, HANDLE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM,
        },
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        },
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        },
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
                SetProcessDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{
                GetKeyState, VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RIGHT, VK_SHIFT, VK_TAB,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Interface, PCWSTR, PWSTR, w},
};

const TITLE: PCWSTR = w!("Luna Interactive Browser");
const CHROME: u32 = WM_APP + 40;
const REFRESH: u32 = WM_APP + 41;
const LAYOUT: u32 = WM_APP + 42;
const CLOSE: u32 = WM_APP + 43;
const SHELL_MESSAGE: u32 = WM_APP + 44;
const ACTIVATED: u32 = WM_APP + 45;
const AGENT_PANEL_MSG: u32 = WM_APP + 46;
const AGENT_BRIDGE_MSG: u32 = WM_APP + 47;
const SHIELDS_POPOVER_MSG: u32 = WM_APP + 49;
const SHIELDS_CLOSE_MSG: u32 = WM_APP + 50;
const SHIELDS_UPDATE_MSG: u32 = WM_APP + 51;
const BROWSER_UPDATE_MSG: u32 = WM_APP + 52;
const OPEN_EXTERNAL_URL: u32 = WM_APP + 53;
const NATIVE_INPUT_WAKE: u32 = WM_APP + 54;
thread_local! { static EXTERNAL_URLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; }
const BACK: usize = 101;
const FORWARD: usize = 102;
const RELOAD: usize = 103;
const NEW_TAB: usize = 106;
const CLOSE_TAB: usize = 107;
const FOCUS_ADDRESS: usize = 108;
const STOP: usize = 109;
const NEXT_TAB: usize = 113;
const PREVIOUS_TAB: usize = 114;
const TAB_FIRST: usize = 201;
const TAB_CLOSE_FIRST: usize = 221;
const MAX_TABS: usize = 6;
const MAX_ADDRESS: usize = 8192;

struct Com;

impl Com {
    fn initialize() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Host(HWND);

impl Drop for Host {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Load {
    Ready,
    Loading,
    Failed,
    Denied,
    Crashed,
}

struct ShieldsRuntime {
    engine: Arc<shields::ShieldsEngine>,
    config: shields::ShieldsConfigStore,
    http_fallback_hosts: HashSet<String>,
}

struct Tab {
    chat_id: u64,
    internal: bool,
    visit: Rc<RefCell<Option<String>>>,
    controller: ICoreWebView2Controller,
    page: ICoreWebView2,
    load: Rc<Cell<Load>>,
    navigation_epoch: Rc<Cell<u64>>,
    page_fullscreen: Rc<Cell<bool>>,
    favicon: Rc<RefCell<String>>,
    shields_state: Rc<RefCell<shields::TabShieldState>>,
    upgrade_nav_id: Rc<Cell<Option<u64>>>,
    strict_cookies: Rc<Cell<bool>>,
    shields: Rc<RefCell<ShieldsRuntime>>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

fn create_controller(
    owner: HWND,
    environment: &ICoreWebView2Environment,
    shell: bool,
    private: bool,
) -> Result<ICoreWebView2Controller> {
    let environment = environment.cast::<ICoreWebView2Environment10>()?;
    let options = unsafe { environment.CreateCoreWebView2ControllerOptions()? };
    unsafe { options.SetIsInPrivateModeEnabled(private)? };
    if shell {
        unsafe { options.SetProfileName(w!("LunaShell"))? };
    }
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            environment
                .CreateCoreWebView2ControllerWithOptions(owner, &options, &handler)
                .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |status, controller| {
            let _ = tx.send(status.and(controller.ok_or_else(|| E_POINTER.into())));
            Ok(())
        }),
    )?;
    let controller = rx.recv()??;
    unsafe {
        let profile = controller
            .CoreWebView2()?
            .cast::<ICoreWebView2_13>()?
            .Profile()?;
        let mut reported_private = BOOL::default();
        profile.IsInPrivateModeEnabled(&mut reported_private)?;
        if reported_private.as_bool() != private {
            return Err("WebView2 could not start the requested interactive profile".into());
        }
    }
    Ok(controller)
}

impl Tab {
    fn open(
        owner: HWND,
        environment: &ICoreWebView2Environment,
        private: bool,
        shields: Rc<RefCell<ShieldsRuntime>>,
    ) -> Result<Self> {
        let controller = create_controller(owner, environment, false, private)?;
        let page = unsafe { controller.CoreWebView2()? };
        let tab = Self {
            chat_id: 0,
            visit: Default::default(),
            internal: false,
            controller,
            page,
            favicon: Default::default(),
            load: Rc::new(Cell::new(Load::Ready)),
            navigation_epoch: Rc::default(),
            page_fullscreen: Rc::default(),
            shields_state: Rc::new(RefCell::new(shields::TabShieldState::default())),
            upgrade_nav_id: Rc::new(Cell::new(None)),
            strict_cookies: Rc::new(Cell::new(false)),
            shields: shields.clone(),
        };
        tab.configure(owner, environment, shields)?;
        Ok(tab)
    }

    fn configure(
        &self,
        owner: HWND,
        environment: &ICoreWebView2Environment,
        shields: Rc<RefCell<ShieldsRuntime>>,
    ) -> Result<()> {
        let load = self.load.clone();
        let visit = self.visit.clone();
        let last_navigation = Rc::new(Cell::new(0));
        let navigation = last_navigation.clone();
        let shields_state = self.shields_state.clone();
        let upgrade_nav_id = self.upgrade_nav_id.clone();
        unsafe {
            let page = &self.page;
            let page2 = page.cast::<ICoreWebView2_2>()?;
            let cookie_manager = page2.CookieManager()?;
            let settings = page.Settings()?;
            settings.SetIsScriptEnabled(true)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetIsStatusBarEnabled(true)?;
            let settings4 = settings.cast::<ICoreWebView2Settings4>()?;
            settings4.SetIsGeneralAutofillEnabled(false)?;

            if let Ok(page22) = page.cast::<ICoreWebView2_22>() {
                page22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
                )?;
            } else {
                page.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            }

            let nav_cookie_controls = Rc::new(Cell::new(None));
            let response_cookie_controls = nav_cookie_controls.clone();
            let _ = page.CallDevToolsProtocolMethod(
                w!("Network.enable"),
                w!("{}"),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            );
            update_cross_site_cookie_controls(page, &nav_cookie_controls, true);
            let strict_cookies = self.strict_cookies.clone();
            let nav_shields = shields.clone();
            let nav_state = shields_state.clone();
            let nav_upgrade_id = upgrade_nav_id.clone();
            let epoch = self.navigation_epoch.clone();
            page.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                    epoch.set(epoch.get().wrapping_add(1));
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    let mut id = 0;
                    args.NavigationId(&mut id)?;
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_string(uri);
                    let denied = uri != "about:blank" && !is_web_url(&uri);

                    let mut redirected = BOOL::default();
                    let _ = args.IsRedirected(&mut redirected);
                    let is_redirected = redirected.as_bool();

                    if !denied && uri != "about:blank" {
                        let eff = nav_shields.borrow().config.resolve_url(&uri);
                        if is_redirected
                            && uri.starts_with("http://")
                            && nav_state
                                .borrow()
                                .pending_https_upgrade
                                .as_ref()
                                .is_some_and(|p| p.original_http.starts_with("http://"))
                        {
                            if let Some(host) = shields::host_from_url(&uri) {
                                nav_shields.borrow_mut().http_fallback_hosts.insert(host);
                            }
                            nav_state.borrow_mut().pending_https_upgrade = None;
                            nav_upgrade_id.set(None);
                        } else if !is_redirected
                            && let Some(upgraded) = shields::maybe_upgrade_https(
                                &uri,
                                &eff,
                                &nav_shields.borrow().http_fallback_hosts,
                            )
                            && let Some(host) = shields::host_from_url(&uri)
                            && let Some(sender) = sender.as_ref()
                        {
                            nav_state.borrow_mut().pending_https_upgrade =
                                Some(shields::PendingHttpsUpgrade {
                                    original_http: uri.clone(),
                                    upgraded_https: upgraded.clone(),
                                    host,
                                });
                            nav_upgrade_id.set(None);
                            args.SetCancel(true)?;
                            let _ = sender.Navigate(PCWSTR(window::wide(&upgraded).as_ptr()));
                            return Ok(());
                        }

                        if nav_state
                            .borrow()
                            .pending_https_upgrade
                            .as_ref()
                            .is_some_and(|p| p.upgraded_https == uri)
                        {
                            nav_upgrade_id.set(Some(id));
                        } else if !is_redirected {
                            nav_state.borrow_mut().pending_https_upgrade = None;
                            nav_upgrade_id.set(None);
                        }

                        if is_redirected {
                            nav_state.borrow_mut().current_page_url = uri.clone();
                        } else {
                            nav_state.borrow_mut().reset_for_navigation(&uri);
                        }

                        if let Some(sender) = sender.as_ref() {
                            update_cross_site_cookie_controls(
                                sender,
                                &nav_cookie_controls,
                                eff.cookie_policy != shields::CookiePolicy::AllowAll,
                            );
                            let strict = eff.cookie_policy == shields::CookiePolicy::BlockAll;
                            if strict_cookies.replace(strict) != strict {
                                update_strict_cookie_controls(sender, strict);
                            }
                        }
                    } else {
                        nav_state.borrow_mut().reset_for_navigation("");
                    }

                    navigation.set(id);
                    load.set(if denied { Load::Denied } else { Load::Loading });
                    notify(owner);
                    args.SetCancel(denied)
                })),
                &mut 0,
            )?;

            let req_shields = shields.clone();
            let req_state = shields_state.clone();
            let req_env = environment.clone();
            page.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    let request = args.Request()?;
                    let req_url = web_string(|out| request.Uri(out));
                    if !is_web_url(&req_url) {
                        return Ok(());
                    }
                    let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    args.ResourceContext(&mut ctx)?;
                    let headers = request.Headers()?;
                    let fetch_dest = header_value(&headers, "Sec-Fetch-Dest");

                    let source_url = {
                        let current = req_state.borrow().current_page_url.clone();
                        if !current.is_empty() {
                            current
                        } else if let Some(page) = sender.as_ref() {
                            web_string(|out| page.Source(out))
                        } else {
                            String::new()
                        }
                    };
                    let rtype = map_resource_context(ctx, &fetch_dest, &req_url, &source_url);
                    let method = web_string(|out| request.Method(out));
                    let decision = {
                        let rt = req_shields.borrow();
                        let eff = rt.config.resolve_url(&source_url);
                        rt.engine
                            .evaluate_request(&eff, &req_url, &source_url, rtype, &method)
                    };

                    if let Some(category) = decision.block {
                        let resp = req_env.CreateWebResourceResponse(
                            None,
                            403,
                            w!("Blocked by Luna Shields"),
                            w!("Content-Type: text/plain\r\nAccess-Control-Allow-Origin: *"),
                        )?;
                        args.SetResponse(&resp)?;
                        req_state
                            .borrow_mut()
                            .record_block(req_url, rtype, category);
                        notify(owner);
                        return Ok(());
                    }

                    if decision.strip_cookie_header && rtype != "document" {
                        let _ = headers.RemoveHeader(w!("Cookie"));
                    }
                    Ok(())
                })),
                &mut 0,
            )?;

            let resp_shields = shields.clone();
            let resp_state = shields_state.clone();
            let resp_cookie_mgr = cookie_manager.clone();
            page2.add_WebResourceResponseReceived(
                &WebResourceResponseReceivedEventHandler::create(Box::new(move |sender, args| {
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    let request = args.Request()?;
                    let req_url = web_string(|out| request.Uri(out));
                    if !is_web_url(&req_url) {
                        return Ok(());
                    }
                    let headers = request.Headers()?;
                    let fetch_dest = header_value(&headers, "Sec-Fetch-Dest");
                    let source_url = {
                        let current = resp_state.borrow().current_page_url.clone();
                        if !current.is_empty() {
                            current
                        } else if let Some(page) = sender.as_ref() {
                            web_string(|out| page.Source(out))
                        } else {
                            String::new()
                        }
                    };
                    let rtype = if fetch_dest == "document" || req_url == source_url {
                        "document"
                    } else {
                        "other"
                    };
                    let strip = {
                        let rt = resp_shields.borrow();
                        let eff = rt.config.resolve_url(&source_url);
                        match eff.cookie_policy {
                            shields::CookiePolicy::AllowAll => false,
                            shields::CookiePolicy::BlockAll => true,
                            shields::CookiePolicy::BlockCrossSite => {
                                // A rejected Set-Cookie can share a name with an
                                // existing login cookie. Leave native denials alone.
                                response_cookie_controls.get() != Some(true)
                                    && rt
                                        .engine
                                        .evaluate_request(&eff, &req_url, &source_url, rtype, "")
                                        .strip_set_cookie
                            }
                        }
                    };
                    if strip
                        && let Ok(response) = args.Response()
                        && let Ok(resp_headers) = response.Headers()
                    {
                        strip_response_set_cookies(&resp_headers, &resp_cookie_mgr, &req_url);
                    }
                    Ok(())
                })),
                &mut 0,
            )?;

            let dom_shields = shields.clone();
            page2.add_DOMContentLoaded(
                &DOMContentLoadedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(page) = sender.as_ref() {
                        let page_url = web_string(|out| page.Source(out));
                        if is_web_url(&page_url) {
                            inject_cosmetic_filtering(page, &page_url, &dom_shields);
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;

            let load = self.load.clone();
            let done_shields = shields;
            let done_state = shields_state;
            let done_upgrade_id = upgrade_nav_id;
            page.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |page, args| {
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    let mut id = 0;
                    args.NavigationId(&mut id)?;
                    let mut success = BOOL::default();
                    args.IsSuccess(&mut success)?;

                    if done_upgrade_id.get() == Some(id) {
                        done_upgrade_id.set(None);
                        if success.as_bool() {
                            done_state.borrow_mut().pending_https_upgrade = None;
                        } else {
                            let mut err = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                            let _ = args.WebErrorStatus(&mut err);
                            if matches!(
                                err,
                                COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
                                    | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
                                    | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET
                            ) && let Some(up) =
                                done_state.borrow_mut().pending_https_upgrade.take()
                                && let Some(page) = page.as_ref()
                            {
                                done_shields
                                    .borrow_mut()
                                    .http_fallback_hosts
                                    .insert(up.host);
                                load.set(Load::Loading);
                                let _ =
                                    page.Navigate(PCWSTR(window::wide(&up.original_http).as_ptr()));
                                notify(owner);
                                return Ok(());
                            }
                            done_state.borrow_mut().pending_https_upgrade = None;
                        }
                    }

                    if id == last_navigation.get() && load.get() != Load::Denied {
                        load.set(if success.as_bool() {
                            if let Some(page) = page {
                                let source = web_string(|out| page.Source(out));
                                if is_web_url(&source) {
                                    *visit.borrow_mut() = Some(source);
                                }
                            }
                            Load::Ready
                        } else {
                            Load::Failed
                        });
                        notify(owner);
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            page.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |_, _| {
                    notify(owner);
                    Ok(())
                })),
                &mut 0,
            )?;
            page.add_DocumentTitleChanged(
                &DocumentTitleChangedEventHandler::create(Box::new(move |_, _| {
                    notify(owner);
                    Ok(())
                })),
                &mut 0,
            )?;
            page.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |_, _| {
                    notify(owner);
                    Ok(())
                })),
                &mut 0,
            )?;
            let fullscreen = self.page_fullscreen.clone();
            page.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(
                    move |sender, _| {
                        if let Some(page) = sender {
                            let mut contains = BOOL::default();
                            page.ContainsFullScreenElement(&mut contains)?;
                            fullscreen.set(contains.as_bool());
                            notify(owner);
                        }
                        Ok(())
                    },
                )),
                &mut 0,
            )?;
            let load = self.load.clone();
            page.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    load.set(Load::Crashed);
                    notify(owner);
                    Ok(())
                })),
                &mut 0,
            )?;

            page.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                        .SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
                })),
                &mut 0,
            )?;
            page.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                        .SetCancel(true)
                })),
                &mut 0,
            )?;
            page.cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        args.ok_or_else(|| windows::core::Error::from(E_POINTER))?
                            .SetCancel(true)
                    })),
                    &mut 0,
                )?;
            page.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|sender, args| {
                    let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                    args.SetHandled(true)?;
                    let mut user = BOOL::default();
                    args.IsUserInitiated(&mut user)?;
                    if let Some(sender) = sender.filter(|_| user.as_bool()) {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let uri = take_string(uri);
                        if is_web_url(&uri) {
                            sender.Navigate(PCWSTR(window::wide(&uri).as_ptr()))?;
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let current = self.favicon.clone();
            let generation = Rc::new(Cell::new(0u64));
            page.cast::<ICoreWebView2_15>()?.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                    current.borrow_mut().clear();
                    notify(owner);
                    let id = generation.get().wrapping_add(1);
                    generation.set(id);
                    let (generation, current) = (generation.clone(), current.clone());
                    if let Some(page) = sender {
                        page.cast::<ICoreWebView2_15>()?.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                                if generation.get() == id
                                    && result.is_ok()
                                    && let Some(stream) = stream
                                {
                                    let mut png = vec![0u8; 65537];
                                    let mut read = 0;
                                    if stream
                                        .Read(
                                            png.as_mut_ptr().cast(),
                                            png.len() as u32,
                                            Some(&mut read),
                                        )
                                        .is_ok()
                                        && (1..=65536).contains(&read)
                                    {
                                        let data = base64::engine::general_purpose::STANDARD
                                            .encode(&png[..read as usize]);
                                        *current.borrow_mut() =
                                            format!("data:image/png;base64,{data}");
                                        notify(owner);
                                    }
                                }
                                Ok(())
                            })),
                        )?;
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
        }
        Ok(())
    }

    fn source(&self) -> String {
        web_string(|value| unsafe { self.page.Source(value) })
    }

    fn title(&self) -> String {
        web_string(|value| unsafe { self.page.DocumentTitle(value) })
    }

    fn leave_fullscreen(&self) {
        if self.page_fullscreen.replace(false) {
            let _ = unsafe {
                self.page.ExecuteScript(
                    w!(
                        "if (document.fullscreenElement) document.exitFullscreen().catch(() => {});"
                    ),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )
            };
        }
    }

    fn navigate(&self, url: &str) -> windows::core::Result<()> {
        self.prepare_cookie_policy(url);
        unsafe { self.page.Navigate(PCWSTR(window::wide(url).as_ptr())) }
    }

    fn prepare_cookie_policy(&self, url: &str) {
        let strict = self.shields.borrow().config.resolve_url(url).cookie_policy
            == shields::CookiePolicy::BlockAll;
        if self.strict_cookies.replace(strict) != strict {
            let page = self.page.clone();
            let _ = CallDevToolsProtocolMethodCompletedHandler::wait_for_async_operation(
                Box::new(move |handler| unsafe {
                    page.CallDevToolsProtocolMethod(
                        w!("Emulation.setDocumentCookieDisabled"),
                        document_cookie_parameters(strict),
                        &handler,
                    )
                    .map_err(webview2_com::Error::WindowsError)
                }),
                Box::new(|_, _| Ok(())),
            );
        }
    }
}

fn header_value(headers: &ICoreWebView2HttpRequestHeaders, name: &str) -> String {
    let wide_name = window::wide(name);
    let mut val = PWSTR::null();
    if unsafe { headers.GetHeader(PCWSTR(wide_name.as_ptr()), &mut val) }.is_ok() {
        take_string(val).to_ascii_lowercase()
    } else {
        String::new()
    }
}

fn map_resource_context(
    ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT,
    fetch_dest: &str,
    req_url: &str,
    source_url: &str,
) -> &'static str {
    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
        if matches!(fetch_dest, "iframe" | "fencedframe" | "frame") {
            return "subdocument";
        }
        if fetch_dest.is_empty() && !source_url.is_empty() && req_url != source_url {
            return "subdocument";
        }
        return "document";
    }
    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET {
        "stylesheet"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
        "image"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
        "media"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT {
        "font"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT {
        "script"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        || ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
    {
        "xmlhttprequest"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING {
        "ping"
    } else if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT {
        "csp_report"
    } else {
        "other"
    }
}

fn strip_response_set_cookies(
    headers: &ICoreWebView2HttpResponseHeaders,
    cookie_manager: &ICoreWebView2CookieManager,
    req_url: &str,
) {
    unsafe {
        let Ok(iter) = headers.GetHeaders(w!("Set-Cookie")) else {
            return;
        };
        let wide_url = window::wide(req_url);
        let mut has = BOOL::default();
        while iter.HasCurrentHeader(&mut has).is_ok() && has.as_bool() {
            let mut name_ptr = PWSTR::null();
            let mut val_ptr = PWSTR::null();
            if iter.GetCurrentHeader(&mut name_ptr, &mut val_ptr).is_ok() {
                let _ = take_string(name_ptr);
                let val = take_string(val_ptr);
                if let Some((cookie_name, _)) = val.split_once('=') {
                    let cookie_name = cookie_name.trim();
                    if !cookie_name.is_empty() {
                        let _ = cookie_manager.DeleteCookies(
                            PCWSTR(window::wide(cookie_name).as_ptr()),
                            PCWSTR(wide_url.as_ptr()),
                        );
                    }
                }
            }
            let mut next = BOOL::default();
            if iter.MoveNext(&mut next).is_err() || !next.as_bool() {
                break;
            }
        }
    }
}

fn update_cross_site_cookie_controls(
    page: &ICoreWebView2,
    controls: &Rc<Cell<Option<bool>>>,
    restricted: bool,
) {
    if controls.get() == Some(restricted) {
        return;
    }
    let result = controls.clone();
    let parameters = json!({
        "enableThirdPartyCookieRestriction": restricted,
        "disableThirdPartyCookieMetadata": restricted,
        "disableThirdPartyCookieHeuristics": restricted,
    });
    unsafe {
        let _ = page.CallDevToolsProtocolMethod(
            w!("Network.setCookieControls"),
            PCWSTR(window::wide(&parameters.to_string()).as_ptr()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, _| {
                result.set(status.is_ok().then_some(restricted));
                Ok(())
            })),
        );
    }
}

fn document_cookie_parameters(disabled: bool) -> PCWSTR {
    if disabled {
        w!(r#"{"disabled":true}"#)
    } else {
        w!(r#"{"disabled":false}"#)
    }
}

fn update_strict_cookie_controls(page: &ICoreWebView2, enabled: bool) {
    unsafe {
        let _ = page.CallDevToolsProtocolMethod(
            w!("Emulation.setDocumentCookieDisabled"),
            document_cookie_parameters(enabled),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

fn inject_cosmetic_filtering(
    page: &ICoreWebView2,
    page_url: &str,
    shields_rt: &Rc<RefCell<ShieldsRuntime>>,
) {
    let eff = shields_rt.borrow().config.resolve_url(page_url);
    if eff.cookie_policy == shields::CookiePolicy::BlockAll {
        let js = shields::build_cookie_block_doc_script(true);
        let _ = unsafe {
            page.ExecuteScript(
                PCWSTR(window::wide(js).as_ptr()),
                &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )
        };
    }
    if !eff.enabled
        || (eff.ad_block == shields::AdBlockLevel::Disabled && !eff.block_cookie_notices)
    {
        return;
    }
    let engine = Arc::clone(&shields_rt.borrow().engine);
    let payload = engine.cosmetic_resources_for_url(page_url, &eff);
    let (ads, consent) = engine.cosmetic_selectors(&payload, &[], &[]);
    if !ads.is_empty() || !consent.is_empty() {
        let js = shields::build_cosmetic_inject_js(page_url, &ads, &consent);
        let _ = unsafe {
            page.ExecuteScript(
                PCWSTR(window::wide(&js).as_ptr()),
                &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
            )
        };
    }
    if payload.needs_document_tokens() {
        let page_ref = page.clone();
        let expected_url = page_url.to_owned();
        let _ = unsafe {
            page.ExecuteScript(
                PCWSTR(window::wide(shields::GATHER_CLASSES_IDS_JS).as_ptr()),
                &ExecuteScriptCompletedHandler::create(Box::new(move |hr, json_str| {
                    if hr.is_ok()
                        && let Ok(inner) = serde_json::from_str::<String>(&json_str)
                        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&inner)
                    {
                        let classes: Vec<String> = val["classes"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let ids: Vec<String> = val["ids"]
                            .as_array()
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let (ads, consent) = engine.cosmetic_selectors(&payload, &classes, &ids);
                        if !ads.is_empty() || !consent.is_empty() {
                            let inject_js =
                                shields::build_cosmetic_inject_js(&expected_url, &ads, &consent);
                            let _ = page_ref.ExecuteScript(
                                PCWSTR(window::wide(&inject_js).as_ptr()),
                                &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                            );
                        }
                    }
                    Ok(())
                })),
            )
        };
    }
}

type Bindings = Rc<RefCell<Vec<(String, usize)>>>;

fn install_shortcuts(
    controller: &ICoreWebView2Controller,
    owner: HWND,
    bindings: Bindings,
    page_fullscreen: Option<Rc<Cell<bool>>>,
) -> Result<()> {
    unsafe {
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let args = args.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if matches!(
                    kind,
                    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                        | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                ) {
                    let mut key = 0;
                    args.VirtualKey(&mut key)?;
                    if key == u32::from(VK_ESCAPE.0)
                        && page_fullscreen.as_ref().is_some_and(|active| active.get())
                    {
                        // Let Chromium exit fullscreen, including for cross-origin frames.
                        return Ok(());
                    }
                    let mut physical = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    args.PhysicalKeyStatus(&mut physical)?;
                    if let Some(command) = shortcut(key as usize, &bindings.borrow()) {
                        args.SetHandled(true)?;
                        if !physical.WasKeyDown.as_bool() {
                            post_command(owner, command);
                        }
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

fn web_string(read: impl FnOnce(&mut PWSTR) -> windows::core::Result<()>) -> String {
    let mut value = PWSTR::null();
    let _ = read(&mut value);
    take_string(value)
}

fn take_string(value: PWSTR) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe {
        let result = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0.cast()));
        result
    }
}

fn environment(path: &Path) -> Result<ICoreWebView2Environment> {
    profiles::ensure_directory(path)?;
    let requested: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (tx, rx) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(requested.as_ptr()),
                None,
                &handler,
            )
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |status, environment| {
            let _ = tx.send(status.and(environment.ok_or_else(|| E_POINTER.into())));
            Ok(())
        }),
    )?;
    let environment = rx.recv()??;
    let environment7 = environment.cast::<ICoreWebView2Environment7>()?;
    let mut actual = PWSTR::null();
    unsafe { environment7.UserDataFolder(&mut actual)? };
    let actual = take_string(actual);
    if actual.is_empty() || Path::new(&actual).canonicalize()? != path.canonicalize()? {
        return Err("WebView2 redirected the Interactive Browser profile".into());
    }
    Ok(environment)
}

fn is_web_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn address(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty()
        || input.len() > MAX_ADDRESS
        || input.contains('\\')
        || input
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return None;
    }
    let address = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    is_web_url(&address).then_some(address)
}

fn submitted_destination(input: &str, engine: &str, custom: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() || input.len() > MAX_ADDRESS || input.chars().any(char::is_control) {
        return None;
    }
    let head = input.split('/').next().unwrap_or_default();
    let looks_like_url = input.contains(['/', ':', '\\', '@'])
        || (!head.chars().any(char::is_whitespace)
            && (head.contains('.') || head.eq_ignore_ascii_case("localhost")));
    if looks_like_url {
        return address(input);
    }
    let template = match engine {
        "DuckDuckGo" => "https://duckduckgo.com/?q={query}",
        "Bing" => "https://www.bing.com/search?q={query}",
        "Brave" => "https://search.brave.com/search?q={query}",
        "Custom" => custom,
        _ => "https://www.google.com/search?q={query}",
    };
    let encoded: String = url::form_urlencoded::byte_serialize(input.as_bytes()).collect();
    let result = template.replace("{query}", &encoded);
    is_web_url(&result).then_some(result)
}

fn notify(owner: HWND) {
    let _ = unsafe { PostMessageW(Some(owner), REFRESH, WPARAM(0), LPARAM(0)) };
}

fn post_command(owner: HWND, command: usize) {
    let _ = unsafe { PostMessageW(Some(owner), CHROME, WPARAM(command), LPARAM(0)) };
}

fn shortcut(key: usize, bindings: &[(String, usize)]) -> Option<usize> {
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0.into()) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU.0.into()) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
    if ctrl && !alt {
        if shift && key == 0x4e {
            return Some(PRIVATE_WINDOW);
        }
        if shift && key == 0x42 {
            return Some(TOGGLE_BAR);
        }
        let letter = if key == 0xbc {
            ','
        } else {
            char::from_u32(key as u32)?
        };
        let chord = format!("Ctrl+{}{letter}", if shift { "Shift+" } else { "" });
        if let Some((_, cmd)) = bindings.iter().find(|(binding, _)| binding == &chord) {
            return Some(*cmd);
        }
    }
    match (ctrl, alt, key) {
        (true, false, 0x52) | (false, false, 0x74) => Some(RELOAD),
        (true, false, key) if key == usize::from(VK_TAB.0) => {
            let shifted = unsafe { GetKeyState(VK_SHIFT.0.into()) } < 0;
            Some(if shifted { PREVIOUS_TAB } else { NEXT_TAB })
        }
        (true, false, 0x31..=0x36) => Some(TAB_FIRST + key - 0x31),
        (false, true, key) if key == usize::from(VK_LEFT.0) => Some(BACK),
        (false, true, key) if key == usize::from(VK_RIGHT.0) => Some(FORWARD),
        (false, false, key) if key == usize::from(VK_ESCAPE.0) => Some(STOP),
        _ => None,
    }
}

const SETTINGS: usize = 115;
const SIDEBAR: usize = 116;
const TOGGLE_BAR: usize = 117;
const PRIVATE_WINDOW: usize = 118;

enum Session {
    Persistent(Profile),
    Private(PathBuf),
}

impl Session {
    fn id(&self) -> Option<&str> {
        match self {
            Self::Persistent(profile) => Some(&profile.id),
            Self::Private(_) => None,
        }
    }
}

enum ProfileAction {
    Open(String),
    Private,
    Create(Appearance),
    Edit(Appearance),
    Delete,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Visit {
    url: String,
    visited_at: String,
}

const HISTORY: &str = "history.json";
const MAX_VISITS: usize = 256;

fn load_history(store: &Store) -> Result<Vec<Visit>> {
    use std::io::Read;
    let file = match std::fs::File::open(store.directory.join(HISTORY)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let visits: Vec<Visit> = serde_json::from_reader(file.take(4 * 1024 * 1024))?;
    Ok(visits.into_iter().take(MAX_VISITS).collect())
}

struct PendingAgentNav {
    tab_id: u64,
    finished: FinishedAction,
}

struct PendingContextTask {
    ticket: u64,
    request: agent_bridge::AgentRequest,
    context: BrowserContext,
}

type AgentReply = mpsc::Sender<std::result::Result<String, String>>;

struct CheckedAction {
    run_id: u64,
    action: BrowserAction,
    reply: AgentReply,
    context: BrowserContext,
    resumed: bool,
    completed: Option<std::result::Result<String, String>>,
}

struct FinishedAction {
    run_id: u64,
    action: BrowserAction,
    reply: AgentReply,
    result: std::result::Result<String, String>,
}

struct PreparedInput {
    scope: InputScope,
    action: BrowserAction,
    reply: AgentReply,
    scrolled: bool,
    plan: std::result::Result<agent_input::Plan, String>,
}

struct InputScope {
    run: u64,
    epoch: u64,
    url: String,
}

struct Browser {
    store: Store,
    site_profile: Option<ICoreWebView2Profile>,
    tabs: Vec<Tab>,
    shell: chrome::Shell,
    agent_panel: Option<chrome::AgentPanel>,
    shields_popover: Option<chrome::ShieldsPopover>,
    shields: Rc<RefCell<ShieldsRuntime>>,
    agent_bridge: AgentBridge,
    private_gemini_key: Option<String>,
    pending_agent_nav: Option<PendingAgentNav>,
    context_task_tx: mpsc::Sender<PendingContextTask>,
    context_task_rx: mpsc::Receiver<PendingContextTask>,
    models_loading: HashMap<AgentProvider, bool>,
    models_errors: HashMap<AgentProvider, String>,
    last_run_id: u64,
    next_chat_id: u64,
    agent_ticket: u64,
    agent_tab: Option<u64>,
    action_tx: mpsc::Sender<CheckedAction>,
    action_rx: mpsc::Receiver<CheckedAction>,
    agent_paused: bool,
    input: agent_input::Driver,
    prepared_input: Rc<RefCell<VecDeque<PreparedInput>>>,
    input_scope: Option<InputScope>,
    batch_boundary: Option<Arc<std::sync::OnceLock<String>>>,
    agent_stall: Option<(BrowserAction, String, u8)>,
    fallback_target: Option<(BrowserAction, bool)>,
    agent_deep: bool,
    agent_observation: agent_bridge::ActionObservation,
    agent_action_observe_ms: u64,
    agent_action_failed: bool,
    agent_batch_has_more: bool,
    held_action: Option<CheckedAction>,
    held_task: Option<agent_bridge::AgentRequest>,
    finished_action_tx: mpsc::Sender<FinishedAction>,
    finished_action_rx: mpsc::Receiver<FinishedAction>,
    environment: ICoreWebView2Environment,
    host: Host,
    session: Session,
    history: Vec<Visit>,
    bindings: Bindings,
    profile_action: Option<ProfileAction>,
    update_action: Option<bool>,
    profile_overlay: bool,
    bookmarks: Vec<String>,
    active: usize,
    max_tabs: usize,
    busy: bool,
    fullscreen: Option<(WINDOW_STYLE, WINDOWPLACEMENT)>,
}

impl Browser {
    fn open(
        session: Session,
        base: &Path,
        initial: Option<&str>,
        shields_engine: Arc<shields::ShieldsEngine>,
        inherited_defaults: Option<shields::GlobalDefaults>,
    ) -> Result<Self> {
        let environment = environment(&base.join("storage"))
            .map_err(|error| format!("Could not start WebView2. Check that the Microsoft Edge WebView2 Runtime is installed. {error}"))?;
        let settings = base.join("preferences");
        profiles::ensure_directory(&settings)?;
        let store = Store::load(settings)?;
        let shields_config = match &session {
            Session::Persistent(_) => {
                shields::ShieldsConfigStore::load_persistent(base.to_path_buf())?
            }
            Session::Private(_) => {
                shields::ShieldsConfigStore::load_private(inherited_defaults.unwrap_or_default())
            }
        };
        let shields = Rc::new(RefCell::new(ShieldsRuntime {
            engine: shields_engine,
            config: shields_config,
            http_fallback_hosts: HashSet::new(),
        }));
        let history = if session.id().is_some() {
            load_history(&store)?
        } else {
            Vec::new()
        };
        let host = Host(window::create_host(
            "Luna Interactive Browser",
            w!("LunaInteractiveBrowser"),
            Some(procedure),
            WS_POPUP
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_CLIPCHILDREN,
            (1100, 780),
        )?);
        let parent = host.0;
        let shell = chrome::Shell::open(parent, &environment)?;
        let bindings = Bindings::default();
        install_shortcuts(&shell.controller, parent, bindings.clone(), None)?;
        let agent_bridge = AgentBridge::new(parent, AGENT_BRIDGE_MSG);
        let (action_tx, action_rx) = mpsc::channel();
        let (finished_action_tx, finished_action_rx) = mpsc::channel();
        let (context_task_tx, context_task_rx) = mpsc::channel();
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let max_tabs = if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok()
            && memory.ullTotalPhys > 4 * 1024 * 1024 * 1024
        {
            MAX_TABS
        } else {
            1
        };
        let mut browser = Self {
            tabs: Vec::new(),
            site_profile: None,
            session,
            history,
            bindings,
            profile_action: None,
            update_action: None,
            profile_overlay: false,
            store,
            environment,
            host,
            shell,
            agent_panel: None,
            shields_popover: None,
            shields,
            agent_bridge,
            private_gemini_key: None,
            pending_agent_nav: None,
            context_task_tx,
            context_task_rx,
            models_loading: HashMap::new(),
            models_errors: HashMap::new(),
            last_run_id: 0,
            next_chat_id: 0,
            agent_ticket: 0,
            agent_tab: None,
            action_tx,
            action_rx,
            agent_paused: false,
            input: Default::default(),
            prepared_input: Rc::default(),
            input_scope: None,
            batch_boundary: None,
            agent_stall: None,
            fallback_target: None,
            agent_deep: false,
            agent_observation: Default::default(),
            agent_action_observe_ms: 0,
            agent_action_failed: false,
            agent_batch_has_more: false,
            held_action: None,
            held_task: None,
            finished_action_tx,
            finished_action_rx,
            bookmarks: Vec::new(),
            active: 0,
            max_tabs,
            busy: false,
            fullscreen: None,
        };
        browser.update_bindings();
        browser.add_tab()?;
        if let Some(destination) = initial {
            browser.navigate(destination)?;
        } else if browser.session.id().is_some() {
            let v = &browser.store.values;
            let pages: Vec<String> = match v["startup"].as_str() {
                Some("Open specific pages") => v["pages"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .map(str::to_owned)
                    .collect(),
                Some("Continue where you left off") => browser
                    .store
                    .read("session.json")?
                    .and_then(|v| v.as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|v| v.as_str())
                    .filter(|s| is_web_url(s))
                    .map(str::to_owned)
                    .collect(),
                _ => Vec::new(),
            };
            for (i, url) in pages.into_iter().take(browser.max_tabs).enumerate() {
                if i > 0 {
                    browser.add_tab()?;
                }
                browser.navigate(&url)?;
            }
        }
        unsafe {
            let _ = ShowWindow(parent, SW_SHOW);
        }
        browser.focus_address();
        Ok(browser)
    }

    fn add_tab(&mut self) -> Result<()> {
        if self.tabs.len() == self.max_tabs {
            self.status_text("Tab limit reached");
            return Ok(());
        }
        self.busy = true;
        let new_tab = Tab::open(
            self.host.0,
            &self.environment,
            self.session.id().is_none(),
            self.shields.clone(),
        );
        self.busy = false;
        let mut tab = new_tab?;
        self.next_chat_id += 1;
        tab.chat_id = self.next_chat_id;
        install_shortcuts(
            &tab.controller,
            self.host.0,
            self.bindings.clone(),
            Some(tab.page_fullscreen.clone()),
        )?;
        if self.site_profile.is_none() {
            let profile = unsafe { tab.page.cast::<ICoreWebView2_13>()?.Profile()? };
            if let Ok(tracking) = profile.cast::<ICoreWebView2Profile3>() {
                // Shields owns the site policy. WebView2 tracking prevention is
                // profile-wide and would otherwise change every tab together.
                unsafe {
                    tracking.SetPreferredTrackingPreventionLevel(
                        COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                    )?;
                }
            }
            self.site_profile = Some(profile);
        }
        self.tabs.push(tab);
        self.apply_password_saving()?;
        self.apply_display()?;
        self.activate(self.tabs.len() - 1);
        self.focus_address();
        Ok(())
    }

    fn activate(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if index != self.active
            && let Some(previous) = self.tabs.get(self.active)
        {
            previous.leave_fullscreen();
            self.stop_agent("Stopped after switching tabs.");
        }
        self.active = index;
        self.sync_agent_tab();
        self.refresh(true);
    }

    fn close_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        let closed_id = self.tabs[index].chat_id;
        if self.agent_tab == Some(closed_id) {
            self.stop_agent("Stopped because the tab closed.");
        }
        if let Some(panel) = &self.agent_panel {
            panel.send(json!({"closedTab": closed_id}));
        }
        if self.tabs.len() == 1 {
            return true;
        }
        let previous = self.active;
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            return true;
        }
        let next = (previous - usize::from(index < previous)).min(self.tabs.len() - 1);
        self.active = next;
        self.sync_agent_tab();
        self.refresh(true);
        if previous == index {
            self.focus_address();
        }
        false
    }

    fn focus_address(&mut self) {
        if self.fullscreen.is_some() {
            self.tabs[self.active].leave_fullscreen();
            self.refresh(false);
        }
        let _ = unsafe {
            self.shell
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
        self.shell.send(json!({"focus":true}));
    }

    fn navigate(&mut self, input: &str) -> Result<()> {
        if matches!(
            input.trim().trim_end_matches('/'),
            "luna://settings" | "chrome://settings"
        ) {
            return self.show_settings(false);
        }
        let Some(destination) = submitted_destination(
            input,
            self.store.values["engine"].as_str().unwrap(),
            self.store.values["custom"].as_str().unwrap(),
        ) else {
            self.status_text("Enter a website address or search terms");
            return Ok(());
        };
        if !self.agent_paused {
            self.stop_agent("Stopped after opening a new address.");
        }
        self.tabs[self.active].leave_fullscreen();
        self.tabs[self.active].internal = false;
        self.tabs[self.active].load.set(Load::Loading);
        self.layout();
        self.tabs[self.active].navigate(&destination)?;
        let _ = unsafe {
            self.tabs[self.active]
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
        };
        Ok(())
    }

    fn handle(&mut self, message: &MSG, registry: &Registry) -> Option<bool> {
        if message.hwnd == self.host.0 {
            match message.message {
                CLOSE if !self.busy => return Some(true),
                LAYOUT => self.layout(),
                WM_KEYDOWN | WM_SYSKEYDOWN if !self.busy && message.lParam.0 & (1 << 30) == 0 => {
                    if let Some(command) = shortcut(message.wParam.0, &self.bindings.borrow()) {
                        post_command(self.host.0, command);
                        return Some(false);
                    }
                }
                REFRESH => {
                    if self.record_visits().is_err() {
                        self.status_text("Could not save browsing history");
                    }
                    self.complete_pending_agent_nav();
                    self.refresh(false);
                }
                SHIELDS_CLOSE_MSG => {
                    self.set_shields_popover_open(false, None);
                }
                SHIELDS_POPOVER_MSG => {
                    let pending = self
                        .shields_popover
                        .as_ref()
                        .map(|p| p.pending.take())
                        .unwrap_or_default();
                    for value in pending {
                        if let Err(err) = self.shields_command(&value) {
                            self.status_text(&err.to_string());
                        }
                    }
                }
                WM_TIMER | NATIVE_INPUT_WAKE
                    if message.message == NATIVE_INPUT_WAKE
                        || message.wParam.0 == agent_input::TIMER =>
                {
                    let current = self
                        .input_scope
                        .as_ref()
                        .is_some_and(|scope| self.input_is_current(scope) && !self.agent_paused);
                    self.input.tick(self.host.0, current);
                }
                AGENT_BRIDGE_MSG => {
                    self.drain_agent_bridge();
                }
                AGENT_PANEL_MSG => {
                    let pending = self
                        .agent_panel
                        .as_ref()
                        .map(|p| p.pending.take())
                        .unwrap_or_default();
                    for value in pending {
                        if let Err(err) = self.agent_command(&value)
                            && let Some(popover) = &self.agent_panel
                        {
                            popover.send(json!({
                                "stream": {"tab": self.tabs[self.active].chat_id, "kind": "error", "text": err.to_string()}
                            }));
                        }
                    }
                }
                SHELL_MESSAGE => {
                    let pending = self.shell.pending.take();
                    for value in pending {
                        if value == "ready" {
                            self.send_profiles(registry);
                        }
                        match self.shell_command(&value) {
                            Ok(true) => return Some(true),
                            Err(error) if value.starts_with("profile-") => {
                                self.profile_error(&error.to_string())
                            }
                            Err(_) => self.status_text("Could not complete this action"),
                            _ => (),
                        }
                    }
                }
                CHROME if !self.busy => match self.command(message.wParam.0) {
                    Ok(true) => return Some(true),
                    Ok(false) => (),
                    Err(_) => self.status_text(
                        "The action could not be completed. Try reloading or opening a new tab.",
                    ),
                },
                _ => (),
            }
        }
        None
    }

    fn command(&mut self, command: usize) -> Result<bool> {
        let page = &self.tabs[self.active].page;
        match command {
            PRIVATE_WINDOW => self.profile_action = Some(ProfileAction::Private),
            STOP if self.shields_popover.as_ref().is_some_and(|p| p.visible) => {
                self.set_shields_popover_open(false, None)
            }
            STOP if self.agent_panel.as_ref().is_some_and(|p| p.visible) => {
                self.set_agent_panel_open(false)
            }
            STOP if self.profile_overlay => self.shell.send(json!({"closeProfile":true})),
            SETTINGS => {
                self.set_agent_panel_open(false);
                self.set_shields_popover_open(false, None);
                self.show_settings(true)?;
            }
            SIDEBAR => {
                if self.fullscreen.is_some() {
                    self.tabs[self.active].leave_fullscreen();
                    self.refresh(false);
                }
                let open = !self.agent_panel.as_ref().is_some_and(|p| p.visible);
                if open {
                    self.set_shields_popover_open(false, None);
                }
                self.set_agent_panel_open(open);
                if !open {
                    self.focus_address();
                }
            }
            TOGGLE_BAR => {
                self.store
                    .change("bar", json!(self.store.values["bar"] != true))?;
                self.refresh(false);
            }
            BACK if self.tabs[self.active].internal => {
                self.tabs[self.active].internal = false;
                self.refresh(true);
            }
            RELOAD | FORWARD | STOP if self.tabs[self.active].internal => {
                self.refresh(true);
            }
            BACK => {
                let mut available = BOOL::default();
                unsafe {
                    page.CanGoBack(&mut available)?;
                    if available.as_bool() {
                        page.GoBack()?;
                    }
                }
            }
            FORWARD => {
                let mut available = BOOL::default();
                unsafe {
                    page.CanGoForward(&mut available)?;
                    if available.as_bool() {
                        page.GoForward()?;
                    }
                }
            }
            RELOAD if self.tabs[self.active].load.get() == Load::Loading => {
                return self.command(STOP);
            }
            RELOAD => unsafe { page.Reload()? },
            STOP => {
                unsafe { page.Stop()? };
                self.tabs[self.active].load.set(Load::Ready);
                self.refresh(false);
                self.status_text("Navigation stopped");
            }
            NEW_TAB => self.add_tab()?,
            CLOSE_TAB => return Ok(self.close_tab(self.active)),
            FOCUS_ADDRESS => self.focus_address(),
            NEXT_TAB | PREVIOUS_TAB => {
                let offset = if command == NEXT_TAB {
                    1
                } else {
                    self.tabs.len() - 1
                };
                self.activate((self.active + offset) % self.tabs.len());
                self.focus_address();
            }
            command if (TAB_CLOSE_FIRST..TAB_CLOSE_FIRST + self.max_tabs).contains(&command) => {
                return Ok(self.close_tab(command - TAB_CLOSE_FIRST));
            }
            command if (TAB_FIRST..TAB_FIRST + self.max_tabs).contains(&command) => {
                self.activate(command - TAB_FIRST);
                self.focus_address();
            }
            _ => (),
        }
        Ok(false)
    }

    fn shell_command(&mut self, value: &str) -> Result<bool> {
        if let Some(request) = value.strip_prefix("profile-") {
            match request {
                "show" | "hide" => {
                    self.profile_overlay = request == "show";
                    if self.profile_overlay {
                        self.set_agent_panel_open(false);
                        self.set_shields_popover_open(false, None);
                    }
                    self.layout();
                }
                "private" => self.profile_action = Some(ProfileAction::Private),
                "delete" => self.profile_action = Some(ProfileAction::Delete),
                _ => {
                    if let Some(id) = request.strip_prefix("open ") {
                        self.profile_action = Some(ProfileAction::Open(id.to_owned()));
                    } else if let Some(raw) = request.strip_prefix("create ") {
                        self.profile_action =
                            Some(ProfileAction::Create(serde_json::from_str(raw)?));
                    } else if let Some(raw) = request.strip_prefix("edit ") {
                        self.profile_action = Some(ProfileAction::Edit(serde_json::from_str(raw)?));
                    }
                }
            }
            return Ok(false);
        }
        if let Some(right_str) = value.strip_prefix("shields-toggle ") {
            let anchor = right_str.trim().parse::<i32>().ok();
            let open = !self.shields_popover.as_ref().is_some_and(|p| p.visible);
            self.set_shields_popover_open(open, anchor);
            return Ok(false);
        }
        if let Some(input) = value.strip_prefix("go ") {
            self.navigate(input)?;
            return Ok(false);
        }
        for (prefix, first) in [("tab ", TAB_FIRST), ("close ", TAB_CLOSE_FIRST)] {
            if let Some(index) = value
                .strip_prefix(prefix)
                .and_then(|s| s.parse::<usize>().ok())
                && index < self.tabs.len()
            {
                return self.command(first + index);
            }
        }
        if self.tabs[self.active].internal
            && let Some(raw) = value.strip_prefix("pref ")
        {
            let data: serde_json::Value = serde_json::from_str(raw)?;
            let key = data[0].as_str().ok_or("Missing key")?;
            if key == "savePasswords" && self.session.id().is_none() {
                return Ok(false);
            }
            if self.store.change(key, data[1].clone()).is_err() {
                self.status_text("Invalid value or shortcut already in use");
            }
            if key == "savePasswords" {
                self.apply_password_saving()?;
            }
            if key == "tracking" {
                let mut rt = self.shields.borrow_mut();
                let mut defaults = rt.config.config.global_defaults.clone();
                if data[1] == true {
                    if defaults.ad_block == shields::AdBlockLevel::Disabled {
                        defaults.ad_block = shields::AdBlockLevel::Standard;
                    }
                } else {
                    defaults.ad_block = shields::AdBlockLevel::Disabled;
                }
                let _ = rt.config.update_global_defaults(defaults);
            }
            self.update_bindings();
            self.apply_display()?;
            if matches!(key, "provider" | "model" | "theme" | "accent") {
                self.sync_agent_panel();
                self.sync_shields_popover();
            }
            self.refresh(true);
            return Ok(false);
        }
        if self.tabs[self.active].internal
            && let Some(raw) = value.strip_prefix("agent-fetch ")
        {
            let data: serde_json::Value = serde_json::from_str(raw)?;
            if let Some(provider) = data
                .get("provider")
                .and_then(|v| v.as_str())
                .and_then(AgentProvider::from_id)
            {
                let force = data.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                self.request_agent_models(provider, force);
            }
            return Ok(false);
        }
        if self.tabs[self.active].internal
            && let Some(raw) = value.strip_prefix("credential ")
        {
            let data: serde_json::Value = serde_json::from_str(raw)?;
            let Some(profile) = self.session.id() else {
                self.status_text("Gemini API keys are saved per persistent profile");
                return Ok(false);
            };
            let action = data[0].as_str().unwrap_or("");
            let exists =
                preferences::credential(profile, "gemini", action, data[1].as_str().unwrap_or(""))?;
            if matches!(action, "save" | "remove") {
                self.agent_bridge.clear_cache_and_logs();
                if exists {
                    self.request_agent_models(AgentProvider::Gemini, true);
                }
                self.sync_agent_panel();
            }
            self.shell
                .send(json!({"credential":exists,"provider":"gemini"}));
            return Ok(false);
        }
        if self.tabs[self.active].internal
            && let Some(raw) = value.strip_prefix("clear ")
        {
            let groups: Vec<String> = serde_json::from_str(raw)?;
            let mut kinds = 0;
            for group in groups {
                kinds |= match group.as_str() {
                    "History" => {
                        self.store.save("session.json", &json!([]))?;
                        self.store.save(HISTORY, &json!([]))?;
                        self.history.clear();
                        for tab in &self.tabs {
                            tab.visit.take();
                        }
                        COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY.0
                    }
                    "Cache" => COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0,
                    "Cookies" => COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0,
                    "Saved passwords" => COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE.0,
                    "Agent Logs" => {
                        self.agent_bridge.clear_cache_and_logs();
                        self.sync_agent_panel();
                        0
                    }
                    _ => return Err("Unknown data category".into()),
                };
            }
            self.clear(kinds)?;
            self.status_text("Selected browsing data cleared");
            return Ok(false);
        }
        let hwnd = self.host.0;
        let source = self.tabs[self.active].source();
        match value {
            "ready" => {
                self.refresh(true);
                self.focus_address();
            }
            "home" => {
                self.tabs[self.active].internal = false;
                self.tabs[self.active].navigate("about:blank")?;
            }
            "sidebar" => return self.command(SIDEBAR),
            "settings" => return self.command(SETTINGS),
            "focus" => self.focus_address(),
            "new" => return self.command(NEW_TAB),
            "back" => return self.command(BACK),
            "forward" => return self.command(FORWARD),
            "reload" => return self.command(RELOAD),
            "closeActive" => return self.command(CLOSE_TAB),
            "next" => return self.command(NEXT_TAB),
            "prev" => return self.command(PREVIOUS_TAB),
            "quit" => return Ok(true),
            "min" => unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            },
            "max" => unsafe {
                let _ = ShowWindow(
                    hwnd,
                    if IsZoomed(hwnd).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            "agent" => return self.command(SIDEBAR),
            "updateCheck" => self.update_action = Some(true),
            "updateAction" => self.update_action = Some(false),
            "info" => {
                let message = if let Ok(url) = url::Url::parse(&source) {
                    match url.scheme() {
                        "https" => {
                            format!("HTTPS connection to {}", url.host_str().unwrap_or_default())
                        }
                        "http" => format!(
                            "Unencrypted HTTP connection to {}",
                            url.host_str().unwrap_or_default()
                        ),
                        _ => "Luna new tab".into(),
                    }
                } else {
                    "Luna new tab".into()
                };
                self.status_text(&message);
            }
            "star" if !self.tabs[self.active].internal && is_web_url(&source) => {
                if let Some(index) = self.bookmarks.iter().position(|url| url == &source) {
                    self.bookmarks.remove(index);
                } else if self.bookmarks.len() < 64 {
                    self.bookmarks.push(source);
                } else {
                    self.status_text("Session bookmark limit reached");
                }
                self.refresh(false);
            }
            "menu" => {
                self.set_shields_popover_open(false, None);
                let mut items = vec!["New tab", "Close tab", "Settings", "Check for Updates"];
                items.extend(self.bookmarks.iter().map(String::as_str));
                match self.popup(&items, None, 8)? {
                    Some(0) => return self.command(NEW_TAB),
                    Some(1) => return self.command(CLOSE_TAB),
                    Some(2) => return self.command(SETTINGS),
                    Some(3) => self.update_action = Some(true),
                    Some(i) => self.navigate(&self.bookmarks[i - 4].clone())?,
                    None => (),
                }
            }
            _ => (),
        }
        Ok(false)
    }

    fn popup(&self, items: &[&str], disabled: Option<&str>, inset: i32) -> Result<Option<usize>> {
        unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| -> Result<_> {
                if let Some(label) = disabled {
                    AppendMenuW(menu, MF_GRAYED, 0, PCWSTR(window::wide(label).as_ptr()))?;
                    AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
                }
                for (index, label) in items.iter().enumerate() {
                    if disabled.is_none() && index == 2 {
                        AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
                    }
                    AppendMenuW(
                        menu,
                        MF_STRING,
                        index + 1,
                        PCWSTR(window::wide(&label.replace('&', "&&")).as_ptr()),
                    )?;
                }
                let hwnd = self.host.0;
                let mut client = RECT::default();
                GetClientRect(hwnd, &mut client)?;
                let dpi = GetDpiForWindow(hwnd) as i32;
                let mut point = windows::Win32::Foundation::POINT {
                    x: client.right - inset * dpi / 96,
                    y: 84 * dpi / 96,
                };
                windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut point).ok()?;
                let choice = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTALIGN,
                    point.x,
                    point.y,
                    None,
                    hwnd,
                    None,
                )
                .0 as usize;
                Ok(choice.checked_sub(1).filter(|i| *i < items.len()))
            })();
            let _ = DestroyMenu(menu);
            result
        }
    }

    fn status_text(&self, status: &str) {
        self.shell.send(json!({"notice":status}));
    }

    fn refresh(&mut self, force: bool) {
        self.sync_fullscreen();
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let source = tab.source();
        let home =
            (source.is_empty() || source == "about:blank") && tab.load.get() != Load::Loading;
        self.place_views(home || tab.internal);
        let mut back = BOOL::default();
        let mut forward = BOOL::default();
        unsafe {
            let _ = tab.page.CanGoBack(&mut back);
            let _ = tab.page.CanGoForward(&mut forward);
        }
        let tabs: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| {
                if tab.internal {
                    return ("Settings".into(), "gear".into());
                }
                let title: String = tab
                    .title()
                    .chars()
                    .filter(|c| {
                        !c.is_control()
                            && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
                    .take(256)
                    .collect();
                let title = if title.is_empty() || tab.source() == "about:blank" {
                    "New tab".to_owned()
                } else {
                    title
                };
                (title, tab.favicon.borrow().clone())
            })
            .collect();
        let context = match &self.session {
            Session::Persistent(profile) => profile.appearance.name.as_str(),
            Session::Private(_) => "InPrivate",
        };
        let title = format!(
            "{} - {context} - Luna Interactive Browser",
            tabs[self.active].0
        );
        let _ = unsafe { SetWindowTextW(self.host.0, PCWSTR(window::wide(&title).as_ptr())) };
        let tab_load = tab.load.get();
        self.shell.send(json!({
            "tabs":tabs, "active":self.active, "prefs": self.store.values,"settingsPage":tab.internal,"private":self.session.id().is_none(),"bookmarks":self.bookmarks,"url":if tab.internal {"luna://settings"} else if home {""} else {&source}, "force":force,
            "back":tab.internal || back.as_bool(), "forward":!tab.internal && forward.as_bool(), "home":home && !tab.internal,
            "loading":tab_load==Load::Loading, "limit":self.tabs.len()>=self.max_tabs,
            "max":unsafe { IsZoomed(self.host.0).as_bool() }, "star":!tab.internal && self.bookmarks.contains(&source)
        }));
        self.sync_agent_button();
        self.sync_shields_button();
        if self.shields_popover.as_ref().is_some_and(|p| p.visible) {
            self.sync_shields_popover();
        }
        match tab_load {
            Load::Denied => self.status_text("Only HTTP and HTTPS pages can open here"),
            Load::Failed => self.status_text("Page could not be loaded"),
            Load::Crashed => self.status_text("WebView stopped. Try Reload or restart Luna"),
            _ => (),
        }
    }

    fn show_settings(&mut self, new_tab: bool) -> Result<()> {
        self.stop_agent("Stopped after opening Settings.");
        if new_tab && let Some(i) = self.tabs.iter().position(|t| t.internal) {
            self.activate(i);
        } else {
            if new_tab
                && !self.tabs[self.active].source().is_empty()
                && self.tabs[self.active].source() != "about:blank"
                && self.tabs.len() < self.max_tabs
            {
                self.add_tab()?;
            }
            self.tabs[self.active].leave_fullscreen();
            self.tabs[self.active].internal = true;
        }
        self.refresh(true);
        unsafe {
            self.shell
                .controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
        }
        Ok(())
    }

    fn update_bindings(&self) {
        *self.bindings.borrow_mut() = preferences::SHORTCUTS
            .iter()
            .zip([FOCUS_ADDRESS, NEW_TAB, CLOSE_TAB, SIDEBAR, SETTINGS])
            .map(|(key, cmd)| (self.store.values[*key].as_str().unwrap().to_owned(), cmd))
            .collect();
    }

    fn profile_error(&self, message: &str) {
        self.shell.send(json!({"profileError":message}));
        self.status_text(message);
    }

    fn send_profiles(&self, registry: &Registry) {
        self.shell
            .send(json!({"profileState":registry.view(),"profileId":self.session.id()}));
    }

    fn record_visits(&mut self) -> Result<()> {
        if self.session.id().is_none() {
            return Ok(());
        }
        let mut changed = false;
        for tab in &self.tabs {
            if let Some(source) = tab.visit.take() {
                let mut url = url::Url::parse(&source)?;
                let _ = url.set_username("");
                let _ = url.set_password(None);
                self.history.insert(
                    0,
                    Visit {
                        url: url.to_string(),
                        visited_at: profiles::timestamp()?,
                    },
                );
                changed = true;
            }
        }
        if changed {
            self.history.truncate(MAX_VISITS);
            preferences::save_json(&self.store.directory, HISTORY, &self.history)?;
        }
        Ok(())
    }

    fn apply_password_saving(&self) -> Result<()> {
        // This WebView2 property applies to every tab sharing the website profile.
        let enabled = self.session.id().is_some() && self.store.values["savePasswords"] == true;
        if let Some(tab) = self.tabs.first() {
            unsafe {
                let settings = tab.page.Settings()?.cast::<ICoreWebView2Settings4>()?;
                settings.SetIsPasswordAutosaveEnabled(enabled)?;
            }
        }
        Ok(())
    }

    fn apply_display(&self) -> Result<()> {
        let v = &self.store.values;
        unsafe {
            if let Some(profile) = &self.site_profile {
                profile.SetPreferredColorScheme(match v["theme"].as_str() {
                    Some("Light") => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
                    Some("Dark") => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
                    _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
                })?;
            }
            for tab in &self.tabs {
                tab.controller.SetZoomFactor(match v["font"].as_str() {
                    Some("Small") => 0.875,
                    Some("Large") => 1.2,
                    _ => 1.0,
                })?;
            }
        }
        Ok(())
    }

    fn clear(&self, kinds: i32) -> Result<()> {
        if kinds != 0
            && let Some(profile) = &self.site_profile
        {
            Self::clear_profile(profile, kinds)?;
        }
        Ok(())
    }

    fn clear_profile(profile: &ICoreWebView2Profile, kinds: i32) -> Result<()> {
        let profile = profile.cast::<ICoreWebView2Profile2>()?;
        ClearBrowsingDataCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                profile
                    .ClearBrowsingData(COREWEBVIEW2_BROWSING_DATA_KINDS(kinds), &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(|result| result),
        )?;
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if self.session.id().is_none() {
            return Ok(());
        }
        self.record_visits()?;
        let pages: Vec<_> = self
            .tabs
            .iter()
            .filter(|t| {
                !t.internal && self.store.values["startup"] == "Continue where you left off"
            })
            .map(Tab::source)
            .filter(|s| is_web_url(s))
            .collect();
        let saved = self.store.save("session.json", &json!(pages));
        if self.store.values["clearExit"] == true {
            self.clear(COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0)?;
        }
        saved
    }

    fn layout(&mut self) {
        self.refresh(false);
    }

    fn sync_fullscreen(&mut self) {
        let hwnd = self.host.0;
        let requested = !self.profile_overlay
            && self.tabs.get(self.active).is_some_and(|tab| {
                !tab.internal && tab.load.get() != Load::Crashed && tab.page_fullscreen.get()
            });
        if requested == self.fullscreen.is_some() {
            return;
        }
        let result = if let Some((style, placement)) = self.fullscreen.take() {
            restore_window(hwnd, style, &placement)
        } else {
            self.enter_fullscreen()
        };
        if result.is_err() {
            self.tabs[self.active].leave_fullscreen();
        }
    }

    fn enter_fullscreen(&mut self) -> windows::core::Result<()> {
        let hwnd = self.host.0;
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            GetWindowPlacement(hwnd, &mut placement)?;
            GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .ok()?;
            self.set_agent_panel_open(false);
            self.set_shields_popover_open(false, None);
            let style = WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32);
            SetWindowLongW(
                hwnd,
                GWL_STYLE,
                (style & !(WS_THICKFRAME | WS_MAXIMIZE)).0 as i32,
            );
            let bounds = monitor.rcMonitor;
            if let Err(error) = SetWindowPos(
                hwnd,
                None,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            ) {
                let _ = restore_window(hwnd, style, &placement);
                return Err(error);
            }
            self.fullscreen = Some((style, placement));
        }
        Ok(())
    }

    fn place_views(&self, home: bool) {
        unsafe {
            let hwnd = self.host.0;
            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_err() || client.bottom == 0 {
                return;
            }
            let fullscreen = self.fullscreen.is_some();
            let _ = self.shell.controller.SetIsVisible(!fullscreen);
            let top_dip = 84
                + if self.store.values["bar"] == true {
                    32
                } else {
                    0
                };
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let top = (top_dip * dpi + 48) / 96;
            let panel_width = self
                .agent_panel
                .as_ref()
                .filter(|panel| panel.visible && !fullscreen && !self.profile_overlay)
                .map_or(0, |panel| {
                    (panel.width_dip * dpi / 96).min((client.right - 220 * dpi / 96).max(0))
                });
            self.shell
                .send(json!({"agentWidth": panel_width * 96 / dpi}));
            let _ = self.shell.controller.SetBounds(RECT {
                bottom: if home || self.profile_overlay {
                    client.bottom
                } else {
                    top
                },
                ..client
            });
            let _ = self.shell.controller.NotifyParentWindowPositionChanged();
            for (index, tab) in self.tabs.iter().enumerate() {
                let _ = tab.controller.SetBounds(RECT {
                    top: if fullscreen { 0 } else { top },
                    right: client.right - panel_width,
                    ..client
                });
                let _ = tab.controller.SetIsVisible(
                    (fullscreen || (!home && !self.profile_overlay)) && index == self.active,
                );
                let _ = tab.controller.NotifyParentWindowPositionChanged();
            }
            if let Some(popover) = &self.agent_panel {
                popover.place(RECT {
                    left: client.right - panel_width,
                    top,
                    ..client
                });
            }
            if let Some(popover) = &self.shields_popover {
                popover.place(hwnd, top_dip);
            }
        }
    }

    fn effective_gemini_key(&self) -> Option<String> {
        if let Some(profile) = self.session.id() {
            if let Ok(Some(key)) = preferences::read_credential(profile, "gemini") {
                return Some(key);
            }
        } else if let Some(key) = &self.private_gemini_key {
            return Some(key.clone());
        }
        std::env::var("GEMINI_API_KEY")
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn active_provider(&self) -> AgentProvider {
        self.store.values["provider"]
            .as_str()
            .and_then(AgentProvider::from_id)
            .unwrap_or(AgentProvider::Codex)
    }

    fn set_agent_panel_open(&mut self, open: bool) {
        if open && self.agent_panel.is_none() {
            match chrome::AgentPanel::open(self.host.0, &self.environment) {
                Ok(popover) => {
                    if let Err(err) = install_shortcuts(
                        &popover.controller,
                        self.host.0,
                        self.bindings.clone(),
                        None,
                    ) {
                        self.status_text(&format!("Could not bind Agent shortcuts: {err}"));
                    }
                    self.agent_panel = Some(popover);
                }
                Err(err) => {
                    self.status_text(&format!("Could not open Agent popover: {err}"));
                    return;
                }
            }
        }
        if let Some(panel) = &mut self.agent_panel {
            panel.visible = open;
        }
        self.place_current_views();
        if open {
            self.sync_agent_tab();
            self.request_agent_models(self.active_provider(), false);
            self.sync_agent_panel();
            if let Some(panel) = &self.agent_panel {
                panel.focus_prompt();
            }
        } else {
            self.agent_bridge.cool_provider();
        }
        self.sync_agent_button();
    }

    fn place_current_views(&self) {
        if let Some(tab) = self.tabs.get(self.active) {
            let source = tab.source();
            let home =
                (source.is_empty() || source == "about:blank") && tab.load.get() != Load::Loading;
            self.place_views(home || tab.internal);
        }
    }

    fn set_shields_popover_open(&mut self, open: bool, anchor_right_dip: Option<i32>) {
        let top_dip = 84
            + if self.store.values["bar"] == true {
                32
            } else {
                0
            };
        if open && self.shields_popover.is_none() {
            match chrome::ShieldsPopover::open(self.host.0, &self.environment) {
                Ok(popover) => {
                    if let Err(err) = install_shortcuts(
                        &popover.controller,
                        self.host.0,
                        self.bindings.clone(),
                        None,
                    ) {
                        self.status_text(&format!("Could not bind Shields shortcuts: {err}"));
                    }
                    self.shields_popover = Some(popover);
                }
                Err(err) => {
                    self.status_text(&format!("Could not open Shields popover: {err}"));
                    return;
                }
            }
        }
        if let Some(popover) = &mut self.shields_popover {
            if anchor_right_dip.is_some() {
                popover.anchor_right_dip = anchor_right_dip;
            }
            popover.set_visible(open, self.host.0, top_dip);
        }
        if open {
            self.sync_shields_popover();
        }
        self.sync_shields_button();
    }

    fn active_shields_context(
        &self,
    ) -> (
        bool,
        shields::EffectiveShields,
        usize,
        Vec<shields::BlockedItem>,
    ) {
        let Some(tab) = self.tabs.get(self.active) else {
            return (
                false,
                self.shields.borrow().config.config.resolve(""),
                0,
                Vec::new(),
            );
        };
        let source = tab.source();
        let has_site = !tab.internal && is_web_url(&source);
        let eff = self.shields.borrow().config.resolve_url(&source);
        let st = tab.shields_state.borrow();
        (has_site, eff, st.total_blocked, st.blocked_items.clone())
    }

    fn sync_shields_button(&self) {
        let (has_site, eff, blocked_count, _) = self.active_shields_context();
        let open = self.shields_popover.as_ref().is_some_and(|p| p.visible);
        self.shell.send(json!({
            "shieldsButton": {
                "enabled": !has_site || eff.enabled,
                "blockedCount": if has_site && eff.enabled { blocked_count } else { 0 },
                "open": open
            }
        }));
    }

    fn sync_shields_popover(&self) {
        let Some(popover) = &self.shields_popover else {
            return;
        };
        let (has_site, eff, blocked_count, blocked_items) = self.active_shields_context();
        let global_defaults = self.shields.borrow().config.config.global_defaults.clone();
        popover.send(json!({
            "state": {
                "theme": self.store.values["theme"],
                "accent": self.store.values["accent"],
                "isPrivate": self.session.id().is_none(),
                "hasSite": has_site,
                "host": eff.host,
                "enabled": eff.enabled,
                "adBlock": eff.ad_block.as_str(),
                "cookiePolicy": eff.cookie_policy.as_str(),
                "blockCookieNotices": eff.block_cookie_notices,
                "httpsUpgrade": eff.https_upgrade,
                "blockedCount": blocked_count,
                "blockedItems": blocked_items,
                "globalDefaults": global_defaults
            }
        }));
    }

    fn reload_active_web_tab(&self) {
        if let Some(tab) = self.tabs.get(self.active)
            && !tab.internal
            && is_web_url(&tab.source())
        {
            tab.prepare_cookie_policy(&tab.source());
            let _ = unsafe { tab.page.Reload() };
        }
    }

    fn shields_command(&mut self, value: &str) -> Result<()> {
        if let Some(height_str) = value.strip_prefix("shields-height ") {
            if let Ok(h) = height_str.trim().parse::<i32>()
                && let Some(popover) = &mut self.shields_popover
            {
                popover.desired_height = h.clamp(200, 560);
                let top_dip = 84
                    + if self.store.values["bar"] == true {
                        32
                    } else {
                        0
                    };
                popover.place(self.host.0, top_dip);
            }
            return Ok(());
        }
        if value == "shields-ready" {
            self.sync_shields_popover();
            return Ok(());
        }
        if value == "shields-close" {
            self.set_shields_popover_open(false, None);
            return Ok(());
        }
        if let Some(raw) = value.strip_prefix("shields-global ") {
            let defaults: shields::GlobalDefaults = serde_json::from_str(raw)?;
            let ad_enabled = defaults.ad_block != shields::AdBlockLevel::Disabled;
            self.shields
                .borrow_mut()
                .config
                .update_global_defaults(defaults)?;
            if self.store.values["tracking"] != ad_enabled {
                let _ = self.store.change("tracking", json!(ad_enabled));
            }
            self.sync_shields_popover();
            self.sync_shields_button();
            self.reload_active_web_tab();
            return Ok(());
        }
        let host = {
            let tab = &self.tabs[self.active];
            if tab.internal {
                return Ok(());
            }
            shields::host_from_url(&tab.source()).ok_or("No active site host")?
        };
        let mut reload_needed = false;
        if let Some(arg) = value.strip_prefix("shields-site-enabled ") {
            let enabled = arg.trim() == "1";
            self.shields
                .borrow_mut()
                .config
                .set_site_enabled(&host, enabled)?;
            reload_needed = true;
        } else if let Some(arg) = value.strip_prefix("shields-site-adblock ") {
            let level = shields::AdBlockLevel::parse(arg).ok_or("Invalid ad-block level")?;
            self.shields
                .borrow_mut()
                .config
                .set_site_ad_block(&host, level)?;
            reload_needed = true;
        } else if let Some(arg) = value.strip_prefix("shields-site-cookie ") {
            let policy = shields::CookiePolicy::parse(arg).ok_or("Invalid cookie policy")?;
            self.shields
                .borrow_mut()
                .config
                .set_site_cookie_policy(&host, policy)?;
            reload_needed = true;
        } else if let Some(arg) = value.strip_prefix("shields-site-consent ") {
            let block = arg.trim() == "1";
            self.shields
                .borrow_mut()
                .config
                .set_site_cookie_notices(&host, block)?;
            reload_needed = true;
        } else if let Some(arg) = value.strip_prefix("shields-site-https ") {
            let upgrade = arg.trim() == "1";
            self.shields
                .borrow_mut()
                .config
                .set_site_https_upgrade(&host, upgrade)?;
            reload_needed = true;
        }
        if reload_needed {
            self.sync_shields_popover();
            self.sync_shields_button();
            self.reload_active_web_tab();
        }
        Ok(())
    }

    fn sync_agent_tab(&self) {
        if let (Some(panel), Some(tab)) = (&self.agent_panel, self.tabs.get(self.active)) {
            panel.send(json!({"activeTab": tab.chat_id}));
        }
    }

    fn agent_stream(&self, kind: StreamKind, text: &str) {
        if let (Some(panel), Some(tab)) = (&self.agent_panel, self.agent_tab) {
            panel.send(json!({"stream": {"tab": tab, "kind": kind, "text": text}}));
        }
    }

    fn stop_agent(&mut self, reason: &str) {
        if self.agent_tab.is_none() {
            return;
        }
        self.agent_stream(StreamKind::Error, reason);
        self.input.interrupt(self.host.0);
        self.agent_stall = None;
        self.fallback_target = None;
        self.agent_tab = None;
        self.last_run_id = 0;
        self.agent_paused = false;
        self.agent_bridge.cancel_task();
        self.pending_agent_nav = None;
        self.held_action = None;
        self.held_task = None;
        self.sync_agent_button();
    }

    fn sync_agent_button(&mut self) {
        let active = self.active_provider();
        let has_key = self.effective_gemini_key().is_some();
        let statuses = self.agent_bridge.provider_statuses(has_key);
        let connected = statuses
            .iter()
            .find(|s| s.id == active.id())
            .is_some_and(|s| s.connected);
        let open = self.agent_panel.as_ref().is_some_and(|p| p.visible);
        self.shell.send(json!({
            "agentButton": {
                "open": open,
                "connected": connected,
                "running": self.agent_tab.is_some()
            }
        }));
    }

    fn sync_agent_panel(&mut self) {
        if self.agent_tab.is_none() && self.agent_panel.as_ref().is_some_and(|p| p.visible) {
            let provider = self.active_provider();
            let model = self.store.values["model"].as_str().unwrap_or("");
            if provider != AgentProvider::Antigravity
                || self
                    .agent_bridge
                    .cached_models(provider)
                    .is_some_and(|(entries, _)| entries.iter().any(|entry| entry.id == model))
            {
                self.agent_bridge
                    .warm_provider(provider, model, self.agent_deep);
            } else {
                self.agent_bridge.cool_provider();
            }
        }
        let has_key = self.effective_gemini_key().is_some();
        let statuses = self.agent_bridge.provider_statuses(has_key);
        let profile_name = match &self.session {
            Session::Persistent(profile) => profile.appearance.name.clone(),
            Session::Private(_) => "InPrivate".to_owned(),
        };
        let mut models_map = serde_json::Map::new();
        for provider in AgentProvider::ALL {
            let (list, fetched_at_ms) = match self.agent_bridge.cached_models(provider) {
                Some((items, ts)) => (items.to_vec(), ts),
                None => (Vec::new(), 0),
            };
            models_map.insert(
                provider.id().to_owned(),
                json!({
                    "list": list,
                    "fetchedAtMs": fetched_at_ms,
                    "loading": self.models_loading.get(&provider).copied().unwrap_or(false),
                    "error": self.models_errors.get(&provider).cloned().unwrap_or_default()
                }),
            );
        }
        if let Some(popover) = &self.agent_panel {
            popover.send(json!({
                "state": {
                    "theme": self.store.values["theme"],
                    "accent": self.store.values["accent"],
                    "providers": AgentBridge::get_available_providers(),
                    "provider": self.active_provider().id(),
                    "model": self.store.values["model"],
                    "statuses": statuses,
                    "models": models_map,
                    "profileName": profile_name,
                    "isPrivate": self.session.id().is_none(),
                    "hasGeminiKey": has_key,
                    "deep": self.agent_deep,
                    "running": self.agent_tab.is_some()
                }
            }));
        }
        self.sync_agent_button();
    }

    fn request_agent_models(&mut self, provider: AgentProvider, force: bool) {
        let gemini_key = if provider == AgentProvider::Gemini {
            self.effective_gemini_key()
        } else {
            None
        };
        if (force || self.agent_bridge.cached_models(provider).is_none())
            && !(provider == AgentProvider::Gemini && gemini_key.is_none())
        {
            self.models_loading.insert(provider, true);
            self.models_errors.remove(&provider);
        }
        self.agent_bridge.fetch_models(provider, force, gemini_key);
    }

    fn agent_command(&mut self, value: &str) -> Result<()> {
        if let Some(width) = value.strip_prefix("agent-width ") {
            if let Ok(width) = width.parse::<i32>()
                && let Some(panel) = &mut self.agent_panel
            {
                panel.width_dip = width.clamp(320, 600);
                self.place_current_views();
            }
            return Ok(());
        }
        if value == "agent-ready" {
            self.sync_agent_tab();
            let provider = self.active_provider();
            self.request_agent_models(provider, false);
            self.sync_agent_panel();
            return Ok(());
        }
        if value == "agent-close" {
            self.set_agent_panel_open(false);
            self.focus_address();
            return Ok(());
        }
        if value == "agent-stop" {
            self.stop_agent("Stopped by user.");
            return Ok(());
        }
        if value == "agent-pause" && self.agent_tab.is_some() {
            self.agent_paused = true;
            self.input.interrupt(self.host.0);
            self.agent_stream(StreamKind::Paused, "Paused. Click Resume to continue.");
            return Ok(());
        }
        if value == "agent-resume" && self.agent_paused {
            self.agent_paused = false;
            self.agent_stream(StreamKind::Status, "Checking the current page...");
            if let Some(held) = self.held_action.take() {
                self.observe_agent_action(
                    held.run_id,
                    held.action,
                    held.reply,
                    true,
                    held.completed,
                );
            }
            if let Some(task) = self.held_task.take() {
                self.start_agent_task(task)?;
            }
            return Ok(());
        }
        if let Some(provider_id) = value.strip_prefix("agent-provider ") {
            if let Some(provider) = AgentProvider::from_id(provider_id) {
                let _ = self.store.change("provider", json!(provider.id()));
                self.request_agent_models(provider, false);
                self.sync_agent_panel();
                self.refresh(false);
            }
            return Ok(());
        }
        if let Some(model_id) = value.strip_prefix("agent-model ") {
            let model_id = model_id.trim();
            if self.store.change("model", json!(model_id)).is_ok() {
                self.sync_agent_panel();
                self.refresh(false);
            }
            return Ok(());
        }
        if let Some(raw) = value.strip_prefix("agent-fetch ") {
            let data: serde_json::Value = serde_json::from_str(raw)?;
            if let Some(provider) = data
                .get("provider")
                .and_then(|v| v.as_str())
                .and_then(AgentProvider::from_id)
            {
                let force = data.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                self.request_agent_models(provider, force);
                self.sync_agent_panel();
            }
            return Ok(());
        }
        if let Some(key) = value.strip_prefix("agent-key-save ") {
            let key = key.trim();
            if key.is_empty() || key.len() > 2560 {
                return Err("Enter a valid GEMINI_API_KEY".into());
            }
            if let Some(profile) = self.session.id() {
                preferences::credential(profile, "gemini", "save", key)?;
                self.shell
                    .send(json!({"credential":true,"provider":"gemini"}));
            } else {
                self.private_gemini_key = Some(key.to_owned());
            }
            self.agent_bridge.clear_cache_and_logs();
            self.request_agent_models(AgentProvider::Gemini, true);
            self.sync_agent_panel();
            return Ok(());
        }
        if value == "agent-key-remove" {
            if let Some(profile) = self.session.id() {
                if preferences::credential(profile, "gemini", "status", "")? {
                    preferences::credential(profile, "gemini", "remove", "")?;
                }
                self.shell
                    .send(json!({"credential":false,"provider":"gemini"}));
            } else {
                self.private_gemini_key = None;
            }
            self.agent_bridge.clear_cache_and_logs();
            self.request_agent_models(AgentProvider::Gemini, true);
            self.sync_agent_panel();
            return Ok(());
        }
        if let Some(mode) = value.strip_prefix("agent-effort ") {
            if self.agent_tab.is_none() {
                self.agent_deep = mode == "deep";
                self.sync_agent_panel();
            }
            return Ok(());
        }
        if let Some(raw) = value.strip_prefix("agent-run ") {
            let data: serde_json::Value = serde_json::from_str(raw)?;
            let provider = data
                .get("provider")
                .and_then(|v| v.as_str())
                .and_then(AgentProvider::from_id)
                .ok_or("Unknown provider")?;
            let model = data
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            let prompt = data
                .get("prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_owned();
            if prompt.is_empty() {
                return Err("Enter a task instruction".into());
            }
            if self.agent_tab.is_some() {
                return Ok(());
            }
            if data["tab"].as_u64() != Some(self.tabs[self.active].chat_id) {
                return Err("The active tab changed. Send the message again.".into());
            }
            let history = data["history"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(6_000)
                .collect();
            let allow_actions = data["allowActions"].as_bool().unwrap_or(false);
            let request = agent_bridge::AgentRequest {
                provider,
                model,
                prompt,
                history,
                allow_actions,
                allow_vision: self.store.values["vision"] == true,
                deep: self.agent_deep,
            };
            self.start_agent_task(request)?;
            return Ok(());
        }
        Ok(())
    }

    fn start_agent_task(&mut self, request: agent_bridge::AgentRequest) -> Result<()> {
        self.agent_ticket += 1;
        self.agent_action_failed = false;
        let ticket = self.agent_ticket;
        self.agent_tab = Some(self.tabs[self.active].chat_id);
        self.sync_agent_button();
        let profile_name = match &self.session {
            Session::Persistent(profile) => profile.appearance.name.clone(),
            Session::Private(_) => "InPrivate".to_owned(),
        };
        let is_private = self.session.id().is_none();
        let tab = &self.tabs[self.active];
        let source = tab.source();
        if tab.internal || source.is_empty() || source == "about:blank" {
            let context = BrowserContext {
                url: if tab.internal {
                    "luna://settings".into()
                } else {
                    "about:blank".into()
                },
                title: if tab.internal {
                    "Settings".into()
                } else {
                    "New tab".into()
                },
                profile_name,
                is_private,
                challenge: false,
                observe_ms: 0,
                light: false,
                boundary: String::new(),
                snapshot: if tab.internal {
                    "Luna internal Settings tab. Navigate to an HTTP/HTTPS URL before automating web elements.".into()
                } else {
                    "Blank New Tab page. You can call browser_navigate to open an HTTP/HTTPS URL."
                        .into()
                },
            };
            self.launch_agent_task(request, context);
            return Ok(());
        }
        let tx = self.context_task_tx.clone();
        let owner_raw = self.host.0.0 as isize;
        let result = self.capture_context_then(tab, false, move |context| {
            let _ = tx.send(PendingContextTask {
                ticket,
                request,
                context,
            });
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(owner_raw as *mut _)),
                    AGENT_BRIDGE_MSG,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        });
        if result.is_err() {
            self.stop_agent("Could not read the current page.");
        }
        result
    }

    fn capture_context_then(
        &self,
        tab: &Tab,
        light: bool,
        on_ready: impl FnOnce(BrowserContext) + 'static,
    ) -> Result<()> {
        let fallback_url = tab.source();
        let fallback_title = tab.title();
        let profile_name = match &self.session {
            Session::Persistent(p) => p.appearance.name.clone(),
            Session::Private(_) => "InPrivate".into(),
        };
        let is_private = self.session.id().is_none();
        let started = std::time::Instant::now();
        let mut callback = Some(on_ready);
        let script = format!("({AGENT_PAGE_JS})(null, null, {{light:{light}}})");
        unsafe {
            tab.page.ExecuteScript(
                PCWSTR(window::wide(&script).as_ptr()),
                &ExecuteScriptCompletedHandler::create(Box::new(move |hr, json_str| {
                    let raw = hr.is_ok().then_some(json_str);
                    let mut context = parse_captured_context(
                        raw.as_deref(),
                        &fallback_url,
                        &fallback_title,
                        &profile_name,
                        is_private,
                    );
                    context.observe_ms = started.elapsed().as_millis() as u64;
                    if let Some(cb) = callback.take() {
                        cb(context);
                    }
                    Ok(())
                })),
            )?;
        }
        Ok(())
    }

    fn launch_agent_task(&mut self, request: agent_bridge::AgentRequest, context: BrowserContext) {
        let gemini_key = (request.provider == AgentProvider::Gemini)
            .then(|| self.effective_gemini_key())
            .flatten();
        let max_steps = self.store.values["steps"].as_u64().unwrap_or(12) as usize;
        let delay = self.store.values["delay"].as_u64().unwrap_or(0);
        self.last_run_id = self
            .agent_bridge
            .send_task(request, context, gemini_key, max_steps, delay);
        self.sync_agent_button();
    }

    fn drain_agent_bridge(&mut self) {
        let prepared = self.prepared_input.take();
        for input in prepared {
            self.start_native_input(input);
        }
        while let Ok(task) = self.context_task_rx.try_recv() {
            if self.agent_tab.is_some() && self.agent_ticket == task.ticket {
                if task.request.allow_actions && (task.context.challenge || self.agent_paused) {
                    self.agent_paused = true;
                    self.held_task = Some(task.request);
                    if task.context.challenge {
                        self.show_agent_challenge();
                    }
                } else {
                    self.launch_agent_task(task.request, task.context);
                }
            }
        }
        while let Ok(finished) = self.finished_action_rx.try_recv() {
            if self.action_is_current(finished.run_id)
                && self.tabs[self.active].load.get() == Load::Loading
            {
                self.pending_agent_nav = Some(PendingAgentNav {
                    tab_id: self.tabs[self.active].chat_id,
                    finished,
                });
                continue;
            }
            self.observe_agent_action(
                finished.run_id,
                finished.action,
                finished.reply,
                false,
                Some(finished.result),
            );
        }
        while let Ok(checked) = self.action_rx.try_recv() {
            self.finish_agent_observation(checked);
        }
        while let Ok(event) = self.agent_bridge.event_rx.try_recv() {
            match event {
                BridgeEvent::ProviderStatusUpdated {
                    provider,
                    connected,
                    badge,
                    detail,
                } => {
                    self.agent_bridge
                        .record_auth_status(provider, connected, badge, detail);
                    self.sync_agent_panel();
                }
                BridgeEvent::ModelsUpdated {
                    provider,
                    models,
                    fetched_at_unix_ms,
                    cached,
                    error,
                } => {
                    self.models_loading.insert(provider, false);
                    if let Some(err) = &error {
                        self.models_errors.insert(provider, err.clone());
                    } else {
                        self.models_errors.remove(&provider);
                    }
                    self.agent_bridge.record_fetch_result(
                        provider,
                        &models,
                        fetched_at_unix_ms,
                        error.as_deref(),
                    );
                    let current = self.store.values["model"].as_str().unwrap_or("");
                    if provider == self.active_provider()
                        && !models.is_empty()
                        && !models.iter().any(|m| m.id == current)
                    {
                        let chosen = models
                            .iter()
                            .find(|m| m.is_default)
                            .unwrap_or(&models[0])
                            .id
                            .clone();
                        let _ = self.store.change("model", json!(chosen));
                    }
                    let payload = json!({
                        "provider": provider.id(),
                        "list": models,
                        "loading": false,
                        "cached": cached,
                        "fetchedAtMs": fetched_at_ms_or_now(fetched_at_unix_ms),
                        "error": error.unwrap_or_default()
                    });
                    if let Some(popover) = &self.agent_panel {
                        popover.send(json!({ "models": payload }));
                    }
                    self.shell.send(json!({
                        "agentModels": { "provider": provider.id(), "models": models }
                    }));
                    self.sync_agent_panel();
                }
                BridgeEvent::StreamChunk { run_id, kind, text } => {
                    if run_id != self.last_run_id || self.agent_tab.is_none() {
                        continue;
                    }
                    if kind != StreamKind::Status || !self.agent_paused {
                        self.agent_stream(kind, &text);
                    }
                    if matches!(kind, StreamKind::Done | StreamKind::Error) {
                        self.input.interrupt(self.host.0);
                        self.agent_stall = None;
                        self.fallback_target = None;
                        self.agent_bridge.mark_run_finished(run_id);
                        self.agent_tab = None;
                        self.agent_paused = false;
                        self.held_action = None;
                        self.pending_agent_nav = None;
                        self.sync_agent_panel();
                    }
                }
                BridgeEvent::ExecuteBrowserAction {
                    run_id,
                    action,
                    batch_boundary,
                    batch_has_more,
                    observation,
                    reply,
                } => {
                    if !self.action_is_current(run_id) {
                        let _ = reply.send(Err("Stale agent run".into()));
                        continue;
                    }
                    self.batch_boundary = batch_boundary;
                    self.agent_batch_has_more = batch_has_more;
                    self.agent_observation = observation;
                    self.agent_action_observe_ms = 0;
                    if self
                        .batch_boundary
                        .as_ref()
                        .and_then(|boundary| boundary.get())
                        .is_some()
                        && !self.agent_paused
                    {
                        let url = self.tabs[self.active].source();
                        self.execute_browser_action(action, reply, url, false);
                    } else {
                        self.observe_agent_action(run_id, action, reply, false, None);
                    }
                }
            }
        }
    }

    fn action_is_current(&self, run_id: u64) -> bool {
        run_id == self.last_run_id && self.agent_tab == Some(self.tabs[self.active].chat_id)
    }

    fn observe_agent_action(
        &self,
        run_id: u64,
        action: BrowserAction,
        reply: AgentReply,
        resumed: bool,
        completed: Option<std::result::Result<String, String>>,
    ) {
        let light = self.agent_batch_has_more
            && !resumed
            && completed.as_ref().is_some_and(|result| {
                result
                    .as_ref()
                    .is_ok_and(|msg| !msg.starts_with("luna:unchanged:"))
            });
        self.check_agent_action(run_id, action, reply, resumed, completed, light);
    }

    fn check_agent_action(
        &self,
        run_id: u64,
        action: BrowserAction,
        reply: AgentReply,
        resumed: bool,
        completed: Option<std::result::Result<String, String>>,
        light: bool,
    ) {
        if !self.action_is_current(run_id) {
            let _ = reply.send(Err("Stale agent run".into()));
            return;
        }
        let tx = self.action_tx.clone();
        let owner = self.host.0.0 as isize;
        let failure = reply.clone();
        if self
            .capture_context_then(&self.tabs[self.active], light, move |context| {
                let _ = tx.send(CheckedAction {
                    run_id,
                    action,
                    reply,
                    context,
                    resumed,
                    completed,
                });
                let _ = unsafe {
                    PostMessageW(
                        Some(HWND(owner as *mut _)),
                        AGENT_BRIDGE_MSG,
                        WPARAM(0),
                        LPARAM(0),
                    )
                };
            })
            .is_err()
        {
            let _ = failure.send(Err("Could not observe the page".into()));
        }
    }

    fn show_agent_challenge(&self) {
        self.agent_stream(StreamKind::Paused, "Bot verification detected on this page. Please complete the check in the browser, then click Resume.");
    }

    fn finish_agent_observation(&mut self, mut checked: CheckedAction) {
        if !self.action_is_current(checked.run_id) {
            return;
        }
        self.agent_action_observe_ms += checked.context.observe_ms;
        let verification_required = checked.completed.as_ref().is_some_and(|result| {
            result
                .as_ref()
                .is_err_and(|text| text == "luna:verification-required")
        });
        if self.agent_paused || checked.context.challenge || verification_required {
            let challenge = checked.context.challenge || verification_required;
            if verification_required
                || matches!(checked.action, BrowserAction::Vision)
                || checked.completed.as_ref().is_some_and(|result| {
                    result
                        .as_ref()
                        .is_ok_and(|text| text == "luna:target-scrolling")
                })
            {
                checked.completed = None;
            }
            self.agent_paused = true;
            self.input.interrupt(self.host.0);
            let _ = checked.reply.send(Err(agent_bridge::ACTION_PAUSED.into()));
            self.held_action = Some(checked);
            if challenge {
                self.show_agent_challenge();
            }
            return;
        }
        if checked.context.light
            && self
                .batch_boundary
                .as_ref()
                .and_then(|boundary| boundary.get())
                != Some(&checked.context.boundary)
        {
            self.check_agent_action(
                checked.run_id,
                checked.action,
                checked.reply,
                checked.resumed,
                checked.completed,
                false,
            );
            return;
        }
        if !checked.context.light
            && (checked.completed.is_some()
                || checked.resumed
                || matches!(checked.action, BrowserAction::Snapshot))
        {
            checked.context.observe_ms = self.agent_action_observe_ms;
            if let Ok(mut slot) = self.agent_observation.lock() {
                *slot = Some(checked.context.clone());
            }
        } else if checked.context.light
            && let Ok(mut slot) = self.agent_observation.lock()
        {
            checked.context.observe_ms = self.agent_action_observe_ms;
            *slot = Some(checked.context.clone());
        }
        if !checked.resumed
            && let Some(boundary) = &self.batch_boundary
            && boundary.get_or_init(|| checked.context.boundary.clone())
                != &checked.context.boundary
        {
            self.agent_action_failed = true;
            let _ = checked.reply.send(Err(
                "Page or modal changed. Review the completed steps before replanning.".into(),
            ));
            return;
        }
        if checked.completed.as_ref().is_some_and(|result| {
            result
                .as_ref()
                .is_ok_and(|text| text == "luna:target-scrolling")
        }) && !checked.resumed
        {
            self.execute_browser_action(checked.action, checked.reply, checked.context.url, true);
        } else if matches!(checked.action, BrowserAction::Vision)
            && let Some(result) = checked.completed.take()
        {
            let _ = checked.reply.send(result);
        } else if let Some(result) = checked.completed.take() {
            self.report_native_result(checked, result);
        } else if checked.resumed || matches!(checked.action, BrowserAction::Snapshot) {
            let _ = checked.reply.send(if checked.resumed {
                Err(
                    "Page re-observed after pause. Plan the next action using this observation."
                        .into(),
                )
            } else {
                Ok("Page observed.".into())
            });
        } else {
            self.execute_browser_action(checked.action, checked.reply, checked.context.url, false);
        }
    }

    fn report_native_result(
        &mut self,
        mut checked: CheckedAction,
        result: std::result::Result<String, String>,
    ) {
        let unchanged = result
            .as_ref()
            .ok()
            .and_then(|text| text.strip_prefix("luna:unchanged:"))
            .map(str::to_owned);
        self.agent_action_failed = unchanged.is_some() || result.is_err();
        if let Some((original, combo)) = self.fallback_target.take() {
            if combo && unchanged.is_none() && result.is_ok() {
                self.agent_stall = None;
                let _ = checked.reply.send(Err(
                    "The alternative key changed the control. Review the page before continuing."
                        .into(),
                ));
            } else {
                checked.action = original;
                self.pause_for_control(checked);
            }
            return;
        }
        if let Some(status) = unchanged
            .as_deref()
            .or_else(|| result.as_ref().err().map(String::as_str))
        {
            let key = format!("{}|{status}", checked.context.boundary);
            let attempts = self
                .agent_stall
                .as_ref()
                .filter(|(action, previous, _)| action == &checked.action && previous == &key)
                .map_or(1, |(_, _, count)| count.saturating_add(1));
            self.agent_stall = Some((checked.action.clone(), key, attempts));
            if attempts >= 2 {
                if let Some(state) = &unchanged {
                    let combo = state.starts_with("combo:");
                    self.fallback_target = Some((checked.action, combo));
                    self.execute_browser_action(
                        BrowserAction::Press {
                            key: if combo { "ArrowDown" } else { "Tab" }.into(),
                            modifiers: Vec::new(),
                        },
                        checked.reply,
                        checked.context.url,
                        false,
                    );
                } else {
                    self.pause_for_control(checked);
                }
                return;
            }
        } else {
            self.agent_stall = None;
        }
        let _ = checked.reply.send(match (unchanged, result) {
            (Some(_), _) => {
                Err("Input was sent but no page or control change was observed.".into())
            }
            (_, Ok(message)) => Ok(message),
            (_, Err(error)) => Err(error),
        });
    }

    fn pause_for_control(&mut self, mut checked: CheckedAction) {
        self.agent_paused = true;
        self.input.interrupt(self.host.0);
        self.agent_stall = None;
        self.agent_stream(
            StreamKind::Paused,
            &format!(
                "Please handle this control in the browser, then click Resume. Step: {}",
                checked.action.summary(),
            ),
        );
        checked.completed = None;
        let _ = checked.reply.send(Err(agent_bridge::ACTION_PAUSED.into()));
        self.held_action = Some(checked);
    }

    fn execute_browser_action(
        &mut self,
        action: BrowserAction,
        reply: AgentReply,
        expected_url: String,
        scrolled_to_target: bool,
    ) {
        let tab = &mut self.tabs[self.active];
        if let BrowserAction::Navigate { url } = &action {
            let Some(valid_url) = address(url) else {
                let _ = reply.send(Err("Only valid http:// or https:// URLs are allowed".into()));
                return;
            };
            tab.internal = false;
            tab.load.set(Load::Loading);
            self.layout();
            if let Err(err) = self.tabs[self.active].navigate(&valid_url) {
                let _ = reply.send(Err(format!("Navigation failed: {err}")));
                return;
            }
            if let Some(prev) = self.pending_agent_nav.take() {
                let _ = prev
                    .finished
                    .reply
                    .send(Err("Superseded by newer navigation".into()));
            }
            self.pending_agent_nav = Some(PendingAgentNav {
                tab_id: self.tabs[self.active].chat_id,
                finished: FinishedAction {
                    run_id: self.last_run_id,
                    action,
                    reply,
                    result: Ok("Navigation completed.".into()),
                },
            });
            return;
        }
        if tab.internal {
            let _ = reply.send(Err(
                "Current tab is Luna Settings. Use browser_navigate to open a web page first."
                    .into(),
            ));
            return;
        }
        if matches!(action, BrowserAction::Vision) {
            self.capture_agent_vision(reply, &expected_url);
            return;
        }
        let page = self.tabs[self.active].page.clone();
        let scope = InputScope {
            run: self.last_run_id,
            epoch: self.tabs[self.active].navigation_epoch.get(),
            url: expected_url,
        };
        let source = self.agent_page_script(
            &action,
            &scope.url,
            json!({"scrolledToTarget":scrolled_to_target}),
        );
        let pending = self.prepared_input.clone();
        let owner = self.host.0;
        let failure = reply.clone();
        let extract = matches!(action, BrowserAction::Extract { .. });
        let result = agent_input::script(&page, &source, move |raw| {
            if extract {
                let _ =
                    reply.send(raw.and_then(|value| decode_execute_script_result(Some(&value))));
                return;
            }
            let plan = raw
                .and_then(|value| decode_execute_script_value(&value))
                .and_then(|value| {
                    serde_json::from_value(value).map_err(|_| "Invalid input target.".into())
                });
            pending.borrow_mut().push_back(PreparedInput {
                scope,
                action,
                reply,
                scrolled: scrolled_to_target,
                plan,
            });
            let _ = unsafe { PostMessageW(Some(owner), AGENT_BRIDGE_MSG, WPARAM(0), LPARAM(0)) };
        });
        if let Err(error) = result {
            let _ = failure.send(Err(error));
        }
    }

    fn capture_agent_vision(&self, reply: AgentReply, url: &str) {
        let tab = &self.tabs[self.active];
        let page = tab.page.clone();
        let epoch = tab.navigation_epoch.clone();
        let expected_epoch = epoch.get();
        let source = self.agent_page_script(
            &BrowserAction::Vision,
            url,
            json!({"previousFailed":self.agent_action_failed}),
        );
        let cleanup = format!("({AGENT_PAGE_JS})({{}}, null, {{clearVision:true}})");
        let owner = self.host.0.0 as isize;
        let tx = self.finished_action_tx.clone();
        let run_id = self.last_run_id;
        let send = Rc::new(RefCell::new(Some(move |result| {
            post_finished_action(
                tx,
                owner,
                FinishedAction {
                    run_id,
                    action: BrowserAction::Vision,
                    reply,
                    result,
                },
            );
        })));
        let complete = send.clone();
        let window = page.clone();
        let started = agent_input::script(&page, &source, move |raw| {
            let result = raw.and_then(|value| decode_execute_script_value(&value));
            if let Err(error) = result {
                if let Some(done) = complete.take() {
                    done(Err(error));
                }
                return;
            }
            let finish = complete.clone();
            let view = window.clone();
            let source = cleanup.clone();
            let result = agent_input::capture_jpeg(&window, move |result| {
                let _ = agent_input::script(&view, &source, |_| {});
                let result = if epoch.get() == expected_epoch {
                    result
                } else {
                    Err("The active document changed during capture.".into())
                };
                if let Some(done) = finish.take() {
                    done(result);
                }
            });
            if let Err(error) = result {
                let _ = agent_input::script(&window, &cleanup, |_| {});
                if let Some(done) = complete.take() {
                    done(Err(error));
                }
            }
        });
        if let Err(error) = started
            && let Some(done) = send.take()
        {
            done(Err(error));
        }
    }

    fn agent_page_script(
        &self,
        action: &BrowserAction,
        url: &str,
        mut options: serde_json::Value,
    ) -> String {
        options["confirmForms"] = json!(self.store.values["forms"] == true);
        format!(
            "({AGENT_PAGE_JS})({}, {}, {options})",
            json!(action),
            json!(url)
        )
    }

    fn input_is_current(&self, scope: &InputScope) -> bool {
        let tab = &self.tabs[self.active];
        self.action_is_current(scope.run)
            && tab.navigation_epoch.get() == scope.epoch
            && tab.source() == scope.url
            && !tab.internal
    }

    fn start_native_input(&mut self, prepared: PreparedInput) {
        let PreparedInput {
            scope,
            action,
            reply,
            scrolled,
            plan,
        } = prepared;
        let tx = self.finished_action_tx.clone();
        let owner = self.host.0.0 as isize;
        let run_id = scope.run;
        let complete = {
            let action = action.clone();
            move |result| {
                post_finished_action(
                    tx,
                    owner,
                    FinishedAction {
                        run_id,
                        action,
                        reply,
                        result,
                    },
                )
            }
        };
        if !self.action_is_current(run_id) {
            complete(Err("Stale agent run.".into()));
            return;
        }
        if !self.input_is_current(&scope) || self.agent_paused {
            complete(Err(
                "Input interrupted. Re-observe before continuing.".into()
            ));
            return;
        }
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => return complete(Err(error)),
        };
        if let Some(boundary) = &self.batch_boundary
            && plan
                .boundary
                .as_ref()
                .is_some_and(|actual| boundary.get() != Some(actual))
        {
            return complete(Err("Page or modal changed before input.".into()));
        }
        let page = self.tabs[self.active].page.clone();
        let guard = self.agent_page_script(
            &action,
            &scope.url,
            json!({
                "guard":true,"matchPoint":plan.point_data(),"boundary":plan.boundary,
                "scrolledToTarget":scrolled,"control":plan.control,
            }),
        );
        let focus_guard = self.agent_page_script(
            &action,
            &scope.url,
            json!({
                "focusGuard":true,"boundary":plan.boundary,"control":plan.control,
            }),
        );
        let prepare_insert = self.agent_page_script(
            &action, &scope.url,
            json!({"focusGuard":true,"prepareInsert":true,"boundary":plan.boundary,"control":plan.control}),
        );
        let verify_insert = self.agent_page_script(
            &action, &scope.url,
            json!({"inspect":true,"verifyInsert":true,"boundary":plan.boundary,"control":plan.control}),
        );
        let inspect = self.agent_page_script(
            &action,
            &scope.url,
            json!({"inspect":true,"control":plan.control}),
        );
        let selection_expected = matches!(action, BrowserAction::Type { .. });
        let reveal = plan.reveal.is_some();
        let combo = plan.combo.unwrap_or(false);
        let before = plan.before.clone();
        let page_for_inspect = page.clone();
        self.input_scope = Some(scope);
        self.input.start(
            HWND(owner as *mut _),
            &page,
            agent_input::Input {
                action: &action,
                plan: &plan,
                guard,
                focus_guard,
                prepare_insert,
                verify_insert,
                deep: self.agent_deep,
            },
            move |result| {
                if result.is_err() {
                    return complete(result);
                }
                if reveal {
                    return complete(Ok("luna:target-scrolling".into()));
                }
                let finish = Rc::new(RefCell::new(Some(complete)));
                let out = finish.clone();
                let invoked = agent_input::script(&page_for_inspect, &inspect, move |raw| {
                    let state = raw.and_then(|value| decode_execute_script_result(Some(&value)));
                    let result = match state {
                        Ok(after) if before.as_ref() == Some(&after) => Ok(format!(
                            "luna:unchanged:{}:{after}",
                            if combo { "combo" } else { "control" }
                        )),
                        Ok(_) if selection_expected => Ok("Field state changed.".into()),
                        Ok(_) => Ok("Page or control state changed.".into()),
                        Err(message) if message == "luna:verification-required" => Err(message),
                        Err(message) if message.starts_with("The address changed") => {
                            Ok("The action changed the page address.".into())
                        }
                        Err(message) => Err(message),
                    };
                    if let Some(done) = out.take() {
                        done(result);
                    }
                });
                if let Err(error) = invoked
                    && let Some(done) = finish.take()
                {
                    done(Err(error));
                }
            },
        );
    }

    fn complete_pending_agent_nav(&mut self) {
        let Some(pending) = self.pending_agent_nav.take() else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.chat_id == pending.tab_id) else {
            let _ = pending.finished.reply.send(Err("Tab closed".into()));
            return;
        };
        match tab.load.get() {
            Load::Loading => self.pending_agent_nav = Some(pending),
            Load::Failed | Load::Denied | Load::Crashed => {
                let _ = pending
                    .finished
                    .reply
                    .send(Err("Page navigation failed or was denied".into()));
            }
            Load::Ready => {
                let finished = pending.finished;
                self.observe_agent_action(
                    finished.run_id,
                    finished.action,
                    finished.reply,
                    false,
                    Some(finished.result),
                );
            }
        }
    }
}

fn post_finished_action(tx: mpsc::Sender<FinishedAction>, owner: isize, message: FinishedAction) {
    if tx.send(message).is_ok() {
        let _ = unsafe {
            PostMessageW(
                Some(HWND(owner as *mut _)),
                AGENT_BRIDGE_MSG,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

fn fetched_at_ms_or_now(ts: u64) -> u64 {
    ts
}

fn parse_captured_context(
    raw_json: Option<&str>,
    fallback_url: &str,
    fallback_title: &str,
    profile_name: &str,
    is_private: bool,
) -> BrowserContext {
    if let Some(raw) = raw_json
        && let Ok(inner) = serde_json::from_str::<String>(raw)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&inner)
    {
        return BrowserContext {
            url: val["url"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_url)
                .to_owned(),
            title: val["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_title)
                .to_owned(),
            profile_name: profile_name.to_owned(),
            is_private,
            observe_ms: 0,
            light: val["light"].as_bool().unwrap_or(false),
            snapshot: val["snapshot"].as_str().unwrap_or("").to_owned(),
            challenge: val["challenge"].as_bool().unwrap_or(false),
            boundary: val["boundary"].as_str().unwrap_or("").to_owned(),
        };
    }
    BrowserContext {
        url: fallback_url.to_owned(),
        title: fallback_title.to_owned(),
        profile_name: profile_name.to_owned(),
        is_private,
        snapshot: String::new(),
        observe_ms: 0,
        challenge: false,
        light: false,
        boundary: String::new(),
    }
}

fn decode_execute_script_result(raw_json: Option<&str>) -> std::result::Result<String, String> {
    let raw = raw_json.ok_or("Empty script result")?;
    decode_execute_script_value(raw).map(|value| value.as_str().unwrap_or("OK").to_owned())
}

fn decode_execute_script_value(raw: &str) -> std::result::Result<serde_json::Value, String> {
    let inner = serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_owned());
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&inner) {
        if val["ok"].as_bool() == Some(true) {
            return Ok(val["output"].clone());
        }
        if let Some(error) = val["error"].as_str() {
            return Err(error.to_owned());
        }
    }
    Err("The page did not confirm the action result".into())
}

const AGENT_PAGE_JS: &str = include_str!("interactive_agent_page.js");

fn restore_window(
    hwnd: HWND,
    style: WINDOW_STYLE,
    placement: &WINDOWPLACEMENT,
) -> windows::core::Result<()> {
    unsafe {
        // SetWindowPlacement restores the maximized state through Win32.
        SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_MAXIMIZE).0 as i32);
        let restored = SetWindowPlacement(hwnd, placement);
        let frame = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        restored.and(frame)
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COPYDATA => {
            if let Some(url) = unsafe { update::read_forwarded_link(lparam) }
                && url.len() <= MAX_ADDRESS
                && is_web_url(&url)
            {
                let queued = EXTERNAL_URLS.with(|pending| {
                    let mut pending = pending.borrow_mut();
                    if pending.len() >= 16 {
                        return false;
                    }
                    if unsafe { PostMessageW(Some(hwnd), OPEN_EXTERNAL_URL, WPARAM(0), LPARAM(0)) }
                        .is_err()
                    {
                        return false;
                    }
                    pending.push(url);
                    true
                });
                return LRESULT(queued.into());
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO if lparam.0 != 0 => {
            let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
            let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = 560 * dpi / 96;
            info.ptMinTrackSize.y = 320 * dpi / 96;
            LRESULT(0)
        }
        WM_DPICHANGED if lparam.0 != 0 => {
            let bounds = unsafe { *(lparam.0 as *const RECT) };
            let _ = unsafe {
                MoveWindow(
                    hwnd,
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    true,
                )
            };
            LRESULT(0)
        }
        WM_ACTIVATE if wparam.0 & 0xffff != 0 => {
            let _ = unsafe { PostMessageW(Some(hwnd), ACTIVATED, WPARAM(0), LPARAM(0)) };
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_SIZE | WM_MOVE | WM_CLOSE => {
            // Keep WebView2 calls out of the native window procedure.
            let event = if message == WM_CLOSE { CLOSE } else { LAYOUT };
            let _ = unsafe { PostMessageW(Some(hwnd), event, WPARAM(0), LPARAM(0)) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

struct BrowserManager {
    windows: Vec<Browser>,
    registry: Registry,
    private_serial: u64,
    app_root: PathBuf,
    shields_engine: Arc<shields::ShieldsEngine>,
    shields_update_tx: Option<mpsc::Sender<Arc<shields::ShieldsEngine>>>,
    shields_update_rx: mpsc::Receiver<Arc<shields::ShieldsEngine>>,
    updater: update::Updater,
}

impl BrowserManager {
    fn open_profile(&mut self, id: &str, initial: Option<&str>) -> Result<HWND> {
        let profile = self.registry.get(id).ok_or("Unknown profile")?.clone();
        let hwnd = if let Some(existing) = self.windows.iter().find(|b| b.session.id() == Some(id))
        {
            existing.host.0
        } else {
            let directory = self.registry.directory(id)?;
            let browser = Browser::open(
                Session::Persistent(profile),
                &directory,
                initial,
                Arc::clone(&self.shields_engine),
                None,
            )?;
            let hwnd = browser.host.0;
            browser.send_profiles(&self.registry);
            self.windows.push(browser);
            if let Some(tx) = self.shields_update_tx.take() {
                shields::ShieldsEngine::spawn_background_update(
                    self.app_root.clone(),
                    SHIELDS_UPDATE_MSG,
                    tx,
                );
            }
            hwnd
        };
        self.registry.activate(id, true)?;
        focus_window(hwnd);
        if let Some(browser) = self
            .windows
            .iter_mut()
            .find(|browser| browser.host.0 == hwnd)
        {
            browser.focus_address();
        }
        Ok(hwnd)
    }

    fn handle(&mut self, message: &MSG) -> Option<bool> {
        if message.message == OPEN_EXTERNAL_URL {
            let urls = EXTERNAL_URLS.with(|pending| std::mem::take(&mut *pending.borrow_mut()));
            let id = self.registry.last_used().id.clone();
            if let Ok(hwnd) = self.open_profile(&id, None)
                && let Some(browser) = self
                    .windows
                    .iter_mut()
                    .find(|browser| browser.host.0 == hwnd)
            {
                for url in urls {
                    let _ = browser.add_tab();
                    let _ = browser.navigate(&url);
                }
            }
            return Some(false);
        }
        if message.message == BROWSER_UPDATE_MSG {
            self.updater.receive();
            self.send_update(true);
            return Some(false);
        }
        if message.message == SHIELDS_UPDATE_MSG {
            while let Ok(updated) = self.shields_update_rx.try_recv() {
                self.shields_engine = Arc::clone(&updated);
                for browser in &self.windows {
                    browser.shields.borrow_mut().engine = Arc::clone(&updated);
                }
            }
            return Some(false);
        }
        let index = self
            .windows
            .iter()
            .position(|browser| browser.host.0 == message.hwnd)?;
        if message.message == ACTIVATED {
            if unsafe { GetForegroundWindow() } == message.hwnd
                && let Some(id) = self.windows[index].session.id()
                && self.registry.activate(id, false).is_err()
            {
                self.windows[index].status_text("Could not save the last active profile");
            }
            return Some(false);
        }
        if self.windows[index].handle(message, &self.registry) == Some(true) {
            let mut browser = self.windows.remove(index);
            if let Err(error) = browser.finish() {
                startup_error(&format!(
                    "Could not finish saving the browser session. {error}"
                ));
            }
            if release_browser(browser).is_err() {
                if let Some(browser) = self.windows.last() {
                    browser.status_text(
                        "InPrivate files are still in use. Luna will retry on startup.",
                    );
                } else {
                    startup_error("InPrivate files are still in use. Luna will retry on startup.");
                }
            }
            return Some(self.windows.is_empty());
        }
        if let Some(check) = self.windows[index].update_action.take() {
            if check {
                self.updater.check(true);
            } else if self.updater.action() {
                while let Some(mut browser) = self.windows.pop() {
                    if let Err(error) = browser.finish() {
                        startup_error(&format!("Could not save the browser session. {error}"));
                    }
                    let _ = release_browser(browser);
                }
                return Some(true);
            }
            self.send_update(true);
            return Some(false);
        }
        if let Some(action) = self.windows[index].profile_action.take() {
            let origin = message.hwnd;
            let result = self.profile_action(origin, action);
            if let Some(browser) = self
                .windows
                .iter_mut()
                .find(|browser| browser.host.0 == origin)
            {
                match result {
                    Ok(()) => {
                        browser.profile_overlay = false;
                        browser.shell.send(json!({"profileDone":true}));
                    }
                    Err(error) => browser.profile_error(&error.to_string()),
                }
            }
            for browser in &mut self.windows {
                if let Some(profile) = browser.session.id().and_then(|id| self.registry.get(id)) {
                    browser.session = Session::Persistent(profile.clone());
                }
                browser.send_profiles(&self.registry);
                browser.refresh(false);
            }
            return Some(false);
        }
        if message.message == REFRESH {
            self.send_update(false);
        }
        None
    }

    fn send_update(&self, announce: bool) {
        let state = self.updater.view();
        for browser in &self.windows {
            browser.shell.send(json!({"browserUpdate":state}));
            if announce
                && (state["stage"] == "" || state["failed"] == true)
                && let Some(status) = state["status"].as_str().filter(|s| !s.is_empty())
            {
                browser.status_text(status);
            }
        }
    }

    fn profile_action(&mut self, origin: HWND, action: ProfileAction) -> Result<()> {
        let current = self
            .windows
            .iter()
            .find(|browser| browser.host.0 == origin)
            .and_then(|browser| browser.session.id())
            .map(str::to_owned);
        match action {
            ProfileAction::Open(id) => {
                self.open_profile(&id, None)?;
            }
            ProfileAction::Private => {
                self.private_serial += 1;
                let path = self.registry.private_directory(self.private_serial)?;
                let inherited_defaults = self
                    .windows
                    .iter()
                    .find(|browser| browser.host.0 == origin)
                    .map(|browser| {
                        browser
                            .shields
                            .borrow()
                            .config
                            .config
                            .global_defaults
                            .clone()
                    })
                    .or_else(|| {
                        let last_id = &self.registry.last_used().id;
                        self.registry
                            .directory(last_id)
                            .ok()
                            .map(|dir| shields::load_global_defaults_from_dir(&dir))
                    });
                match Browser::open(
                    Session::Private(path.clone()),
                    &path,
                    None,
                    Arc::clone(&self.shields_engine),
                    inherited_defaults,
                ) {
                    Ok(browser) => {
                        focus_window(browser.host.0);
                        self.windows.push(browser);
                    }
                    Err(error) => {
                        let _ = profiles::remove_directory(&path);
                        return Err(error);
                    }
                }
            }
            ProfileAction::Create(appearance) => {
                let previous = self.registry.last_used().id.clone();
                let profile = self.registry.create(appearance)?;
                if let Err(error) = self.open_profile(&profile.id, None) {
                    if self
                        .windows
                        .iter()
                        .all(|browser| browser.session.id() != Some(&profile.id))
                    {
                        self.registry.remove(&profile.id, &previous)?;
                        self.registry.retry_deletions()?;
                    }
                    return Err(error);
                }
            }
            ProfileAction::Edit(appearance) => {
                self.registry.edit(
                    current
                        .as_deref()
                        .ok_or("Open a persistent profile to edit it")?,
                    appearance,
                )?;
            }
            ProfileAction::Delete => {
                let id = current.ok_or("Open a persistent profile to delete it")?;
                let fallback = self
                    .registry
                    .fallback(&id)
                    .ok_or("The last profile cannot be deleted")?
                    .id
                    .clone();
                let target = self.open_profile(&fallback, None)?;
                self.registry.remove(&id, &fallback)?;
                while let Some(index) = self
                    .windows
                    .iter()
                    .position(|browser| browser.session.id() == Some(&id))
                {
                    release_browser(self.windows.remove(index))?;
                }
                focus_window(target);
                if !self.registry.retry_deletions()? {
                    self.windows
                        .iter()
                        .find(|browser| browser.host.0 == target)
                        .unwrap()
                        .status_text(
                            "Profile removed. Luna will retry pending data cleanup on startup.",
                        );
                }
            }
        }
        Ok(())
    }
}

fn focus_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        let _ = SetForegroundWindow(hwnd);
    }
}

fn release_browser(browser: Browser) -> Result<()> {
    let private_path = match &browser.session {
        Session::Private(path) => Some(path.clone()),
        Session::Persistent(_) => None,
    };
    let mut pid = 0;
    let process: Option<HANDLE> = unsafe {
        browser
            .shell
            .page
            .BrowserProcessId(&mut pid)
            .ok()
            .and_then(|_| OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok())
    };
    drop(browser);
    if let Some(process) = process {
        let exited = unsafe { WaitForSingleObject(process, 5000) };
        let _ = unsafe { CloseHandle(process) };
        if exited != WAIT_OBJECT_0 && private_path.is_some() {
            return Err("WebView2 is still using the InPrivate window".into());
        }
    }
    if let Some(path) = private_path {
        let mut last_err = None;
        for _ in 0..10 {
            match profiles::remove_directory(&path) {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(err) => {
                    last_err = Some(err);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
        }
        if let Some(err) = last_err {
            return Err(err);
        }
    }
    Ok(())
}

pub fn run_setup_command(argument: &str) -> Option<Result<()>> {
    match argument {
        "--setup-close" => Some(update::setup_close()),
        "--setup-delete-data" => Some(update::setup_delete_data()),
        _ => None,
    }
}

pub fn run() -> Result<()> {
    let initial_argument = std::env::args().nth(1);
    let _com = Com::initialize()?;
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let path = std::env::var_os("LOCALAPPDATA")
        .ok_or("Windows Local App Data directory is unavailable")?;
    let app_root = Path::new(&path).join("Luna");
    let registry = match Registry::open(&app_root) {
        Ok(registry) => registry,
        Err(error) => {
            if let Some(url) = initial_argument
                .as_deref()
                .filter(|url| url.len() <= MAX_ADDRESS && is_web_url(url))
                && update::forward_link(Path::new(&path), url).unwrap_or(false)
            {
                return Ok(());
            }
            return Err(error);
        }
    };
    let initial = registry.last_used().id.clone();
    let shields_engine = shields::ShieldsEngine::load_or_initialize(&app_root);
    let (shields_update_tx, shields_update_rx) = mpsc::channel();
    let mut manager = BrowserManager {
        windows: Vec::new(),
        registry,
        private_serial: 0,
        app_root,
        shields_engine,
        shields_update_tx: Some(shields_update_tx),
        shields_update_rx,
        updater: update::Updater::new(BROWSER_UPDATE_MSG),
    };
    manager.open_profile(&initial, initial_argument.as_deref())?;
    manager.updater.check(false);
    window::message_loop_filtered(|message| manager.handle(message))?;
    Ok(())
}

pub fn startup_error(error: &str) {
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(window::wide(error).as_ptr()),
            TITLE,
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{address, json};
    fn submitted_destination(input: &str) -> Option<String> {
        super::submitted_destination(input, "Google", "")
    }

    #[test]
    fn omnibox_sends_searches_only_for_plain_terms() {
        assert_eq!(
            submitted_destination("www.google.com").as_deref(),
            Some("https://www.google.com")
        );
        assert_eq!(
            submitted_destination("Rust & Windows").as_deref(),
            Some("https://www.google.com/search?q=Rust+%26+Windows")
        );
        for text in [
            "www\\.google.com",
            "https://bad address.test",
            "file:///private",
            "user:password@test.com",
        ] {
            assert!(submitted_destination(text).is_none());
        }
    }

    #[test]
    fn address_defaults_to_https_and_rejects_non_web_input() {
        assert_eq!(
            address("www.google.com").as_deref(),
            Some("https://www.google.com")
        );
        assert_eq!(
            address("http://127.0.0.1:1234").as_deref(),
            Some("http://127.0.0.1:1234")
        );
        for invalid in [
            "",
            "javascript:alert(1)",
            "file:///C:/Windows",
            "https://user@google.com",
            "www\\.google.com",
            "space here",
        ] {
            assert!(address(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn decodes_captured_context_and_script_results() {
        let raw_ctx = serde_json::to_string(
            &json!({"url":"https://example.com","title":"Example","snapshot":"Headings: Hi"})
                .to_string(),
        )
        .unwrap();
        let ctx = super::parse_captured_context(
            Some(&raw_ctx),
            "https://fallback",
            "Fallback",
            "Person 1",
            false,
        );
        assert_eq!(ctx.url, "https://example.com");
        assert_eq!(ctx.title, "Example");
        assert_eq!(ctx.snapshot, "Headings: Hi");
        assert_eq!(ctx.profile_name, "Person 1");
        assert!(!ctx.is_private);

        let ok_res =
            serde_json::to_string(&json!({"ok":true,"output":"Clicked #btn"}).to_string()).unwrap();
        assert_eq!(
            super::decode_execute_script_result(Some(&ok_res)).unwrap(),
            "Clicked #btn"
        );
        let err_res =
            serde_json::to_string(&json!({"ok":false,"error":"Missing #btn"}).to_string()).unwrap();
        assert_eq!(
            super::decode_execute_script_result(Some(&err_res)).unwrap_err(),
            "Missing #btn"
        );
    }
}
