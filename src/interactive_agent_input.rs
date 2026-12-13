use super::{BrowserAction, decode_execute_script_value, window};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, ExecuteScriptCompletedHandler,
    Microsoft::Web::WebView2::Win32::ICoreWebView2,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer},
    },
    core::PCWSTR,
};

pub(super) const TIMER: usize = 0x4c41;
const CURSOR: &str = include_str!("interactive_agent_cursor.js");

#[derive(Clone, Copy, Deserialize)]
struct Point {
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
pub(super) struct Plan {
    point: Option<Point>,
    focus_point: Option<Point>,
    pub before: Option<String>,
    pub control: Option<u64>,
    pub boundary: Option<String>,
    pub reveal: Option<f64>,
    #[serde(rename = "box")]
    bounds: Option<Value>,
    select: Option<usize>,
    delta: Option<f64>,
    pub combo: Option<bool>,
    pub key_driven: Option<bool>,
}

impl Plan {
    pub fn point_data(&self) -> Value {
        self.point
            .map_or(Value::Null, |p| json!({"x":p.x, "y":p.y}))
    }
}

type Output = Result<String, String>;
type Completion = Rc<RefCell<Option<Result<(), String>>>>;

enum Step {
    Protocol(&'static str, Value),
    Script(Rc<str>),
    VerifyInsert(Rc<str>),
    Wait(u64),
}

struct Job {
    page: ICoreWebView2,
    steps: VecDeque<Step>,
    pending: Option<Completion>,
    due: Instant,
    deadline: Instant,
    done: Box<dyn FnOnce(Output)>,
    release: Option<(&'static str, Value)>,
    activated: bool,
    fallback: Option<VecDeque<Step>>,
}

#[derive(Default)]
pub(super) struct Driver {
    job: Option<Job>,
    pointer: Option<(ICoreWebView2, Point)>,
}

impl Driver {
    pub fn hide(&mut self) {
        if let Some((page, _)) = self.pointer.take() {
            let _ = script(&page, &format!("{CURSOR}(\"hide\")"), |_| {});
        }
    }

    pub fn interrupt(&mut self, owner: HWND) {
        self.finish(
            owner,
            Err("Input interrupted. Re-observe before continuing.".into()),
        );
        self.hide();
    }

    pub fn start(
        &mut self,
        owner: HWND,
        page: &ICoreWebView2,
        input: Input<'_>,
        done: impl FnOnce(Output) + 'static,
    ) {
        let previous = self
            .pointer
            .as_ref()
            .filter(|(view, _)| view == page)
            .map(|(_, p)| *p);
        let mut fallback = None;
        let (steps, point) = match input.steps(previous, &mut fallback) {
            Ok(plan) => plan,
            Err(error) => return done(Err(error)),
        };
        if unsafe { SetTimer(Some(owner), TIMER, 10, None) } == 0 {
            return done(Err("Could not schedule WebView2 input.".into()));
        }
        if let Some(point) = point {
            self.pointer = Some((page.clone(), point));
        }
        self.job = Some(Job {
            page: page.clone(),
            steps,
            pending: None,
            due: Instant::now(),
            deadline: Instant::now() + Duration::from_secs(40),
            done: Box::new(done),
            release: None,
            activated: false,
            fallback,
        });
        self.tick(owner, true);
    }

    pub fn tick(&mut self, owner: HWND, current: bool) {
        let Some(job) = &mut self.job else { return };
        if !current {
            let result = if job.activated {
                Ok("The page changed after native input.".into())
            } else {
                Err("The page changed before input. Re-observe before continuing.".into())
            };
            self.finish(owner, result);
            self.hide();
            return;
        }
        if Instant::now() >= job.deadline {
            self.finish(owner, Err("Timed out dispatching WebView2 input.".into()));
            return;
        }
        if let Some(pending) = &job.pending {
            let Some(result) = pending.borrow_mut().take() else {
                return;
            };
            job.pending = None;
            if let Err(error) = result {
                if error == "luna:retry-typing"
                    && let Some(mut fallback) = job.fallback.take()
                {
                    fallback.append(&mut job.steps);
                    job.steps = fallback;
                } else {
                    self.finish(owner, Err(error));
                    return;
                }
            }
        }
        if Instant::now() < job.due {
            return;
        }
        let Some(step) = job.steps.pop_front() else {
            self.finish(owner, Ok("Native input dispatched.".into()));
            return;
        };
        let pending: Completion = Rc::new(RefCell::new(None));
        let out = pending.clone();
        let wake = move || {
            let _ = unsafe {
                PostMessageW(Some(owner), super::NATIVE_INPUT_WAKE, WPARAM(0), LPARAM(0))
            };
        };
        let invoked = match step {
            Step::Wait(ms) => {
                job.due = Instant::now() + Duration::from_millis(ms);
                return;
            }
            Step::Script(source) => script(&job.page, &source, move |result| {
                *out.borrow_mut() = Some(result.and_then(|value| {
                    if value == "true" {
                        Ok(())
                    } else {
                        decode_execute_script_value(&value).map(|_| ())
                    }
                }));
                wake();
            }),
            Step::VerifyInsert(source) => script(&job.page, &source, move |result| {
                *out.borrow_mut() =
                    Some(result.and_then(|value| decode_execute_script_value(&value).map(|_| ())));
                wake();
            }),
            Step::Protocol(method, params) => {
                match params["type"].as_str() {
                    Some("mousePressed") => {
                        job.release = Some((
                            method,
                            json!({
                                "type":"mouseReleased", "x":-1, "y":-1, "buttons":0, "button":params["button"], "clickCount":1
                            }),
                        ))
                    }
                    Some("rawKeyDown" | "keyDown") => {
                        let mut up = params.clone();
                        up["type"] = json!("keyUp");
                        up["text"] = json!("");
                        job.release = Some((method, up));
                    }
                    Some("mouseReleased" | "keyUp") => {
                        job.release = None;
                        job.activated = true;
                    }
                    _ => {}
                }
                let insert = method == "Input.insertText" && job.fallback.is_some();
                protocol(&job.page, method, &params, move |result| {
                    // Check the actual field before retrying even if CDP reported an error.
                    *out.borrow_mut() = Some(if insert { Ok(()) } else { result });
                    wake();
                })
            }
        };
        if let Err(error) = invoked {
            self.finish(owner, Err(error));
        } else {
            job.pending = Some(pending);
        }
    }

    fn finish(&mut self, owner: HWND, result: Output) {
        let Some(job) = self.job.take() else { return };
        let _ = unsafe { KillTimer(Some(owner), TIMER) };
        if let Some((method, release)) = job.release {
            if method == "Input.dispatchMouseEvent" {
                let _ = protocol(
                    &job.page,
                    method,
                    &json!({
                        "type":"mouseMoved","x":-1,"y":-1,"buttons":0
                    }),
                    |_| {},
                );
            }
            let _ = protocol(&job.page, method, &release, |_| {});
        }
        (job.done)(result);
    }
}

pub(super) struct Input<'a> {
    pub action: &'a BrowserAction,
    pub plan: &'a Plan,
    pub guard: String,
    pub focus_guard: String,
    pub prepare_insert: String,
    pub verify_insert: String,
    pub deep: bool,
}

impl Input<'_> {
    fn steps(
        &self,
        previous: Option<Point>,
        fallback: &mut Option<VecDeque<Step>>,
    ) -> Result<(VecDeque<Step>, Option<Point>), String> {
        let mut steps = VecDeque::new();
        let point = self.plan.point;
        let guard: Rc<str> = self.guard.as_str().into();
        let focus_guard: Rc<str> = self.focus_guard.as_str().into();
        let mut end = point.or(self.plan.focus_point);
        steps.push_back(Step::Script(guard.clone()));
        if let Some(point) = point {
            let from = previous.unwrap_or(Point {
                x: (point.x - 26.0).max(0.0),
                y: (point.y - 20.0).max(0.0),
            });
            steps.push_back(cursor("move", from, point, None));
            if self.deep {
                glide(&mut steps, from, point, false);
            } else {
                steps.push_back(mouse("mouseMoved", point, "none", 0, 0));
            }
            steps.push_back(Step::Script(guard));
        }
        if let Some(delta) = self.plan.reveal.or(self.plan.delta) {
            let p = point.ok_or("No wheel target.")?;
            steps.push_back(Step::Protocol(
                "Input.dispatchMouseEvent",
                json!({"type":"mouseWheel","x":p.x,"y":p.y,"deltaX":0,"deltaY":delta}),
            ));
            steps.push_back(settle(true));
            return Ok((steps, end));
        }
        match self.action {
            BrowserAction::Click { .. } | BrowserAction::PointClick { .. } => {
                let p = point.ok_or("No click target.")?;
                let (button, count) = match self.action {
                    BrowserAction::PointClick {
                        button,
                        click_count,
                        ..
                    } => (button.as_str(), *click_count),
                    _ => ("left", 1),
                };
                click(&mut steps, p, button, count, None);
            }
            BrowserAction::Type { text, clear, .. } => {
                if text.chars().count() > 512 || text.chars().any(char::is_control) {
                    return Err("Type up to 512 printable characters. Use a separate key action for Enter or Tab.".into());
                }
                if let Some(index) = self.plan.select {
                    if let Some(p) = point {
                        click(&mut steps, p, "left", 1, None);
                    }
                    steps.push_back(Step::Script(focus_guard.clone()));
                    keys(&mut steps, "Home", 0)?;
                    for _ in 0..index {
                        keys(&mut steps, "ArrowDown", 0)?;
                    }
                    keys(&mut steps, "Space", 0)?;
                } else {
                    if let Some(p) = point {
                        click(&mut steps, p, "left", 1, self.plan.bounds.as_ref());
                    }
                    steps.push_back(Step::Script(focus_guard.clone()));
                    if let Some(point) = self.plan.focus_point {
                        let start = previous.unwrap_or(point);
                        steps.push_back(cursor("focus", start, point, self.plan.bounds.as_ref()));
                    }
                    let clear = clear.unwrap_or(true);
                    if self.plan.key_driven == Some(true) {
                        fast_keys(&mut steps, text, clear, &focus_guard)?;
                    } else {
                        let mut retry = VecDeque::new();
                        fast_keys(&mut retry, text, clear, &focus_guard)?;
                        *fallback = Some(retry);
                        if clear {
                            clear_text(&mut steps)?;
                        }
                        if !text.is_empty() {
                            steps.push_back(Step::Script(self.prepare_insert.as_str().into()));
                            steps.push_back(Step::Protocol(
                                "Input.insertText",
                                json!({"text":text}),
                            ));
                        }
                        steps.push_back(settle(false));
                        steps.push_back(Step::VerifyInsert(self.verify_insert.as_str().into()));
                    }
                }
            }
            BrowserAction::Press { key, modifiers } => {
                let flags = match modifiers.as_slice() {
                    [] => 0,
                    [m] if m.eq_ignore_ascii_case("shift") && key == "Tab" => 8,
                    [m] if matches!(m.to_ascii_lowercase().as_str(), "control" | "ctrl")
                        && key.eq_ignore_ascii_case("a") =>
                    {
                        2
                    }
                    _ => return Err("Supported modifiers are Shift+Tab and Control+A.".into()),
                };
                keys(&mut steps, key, flags)?;
            }
            BrowserAction::Drag { to_x, to_y, .. } => {
                let p = point.ok_or("No drag origin.")?;
                let destination = Point {
                    x: f64::from(*to_x),
                    y: f64::from(*to_y),
                };
                steps.push_back(mouse("mousePressed", p, "left", 1, 1));
                steps.push_back(cursor("move", p, destination, None));
                glide(&mut steps, p, destination, true);
                steps.push_back(mouse("mouseReleased", destination, "left", 0, 1));
                end = Some(destination);
            }
            _ => return Err("Unsupported WebView2 input action.".into()),
        }
        if !matches!(self.action, BrowserAction::Type { .. }) {
            steps.push_back(settle(false));
        }
        Ok((steps, end))
    }
}

fn clear_text(steps: &mut VecDeque<Step>) -> Result<(), String> {
    keys(steps, "a", 2)?;
    keys(steps, "Backspace", 0)
}

fn fast_keys(
    steps: &mut VecDeque<Step>,
    text: &str,
    clear: bool,
    focus_guard: &Rc<str>,
) -> Result<(), String> {
    steps.push_back(Step::Script(focus_guard.clone()));
    if clear {
        clear_text(steps)?;
    }
    for ch in text.chars() {
        steps.push_back(Step::Script(focus_guard.clone()));
        if ch.is_ascii() {
            character(steps, ch);
        } else {
            steps.push_back(Step::Protocol(
                "Input.insertText",
                json!({"text":ch.to_string()}),
            ));
        }
        steps.push_back(Step::Wait(8));
    }
    steps.push_back(settle(false));
    Ok(())
}

fn settle(scroll: bool) -> Step {
    Step::Protocol(
        "Runtime.evaluate",
        json!({
            "awaitPromise":true,
            "expression":format!(r#"new Promise(resolve => {{
            let quiet, cap;
            const finish = () => {{
                clearTimeout(quiet); clearTimeout(cap); observer.disconnect();
                removeEventListener("scroll", changed, true);
                resolve(true);
            }};
            const changed = () => {{
                clearTimeout(quiet);
                quiet = setTimeout(finish, 24);
            }};
            const observer = new MutationObserver(changed);
            observer.observe(document.documentElement, {{childList:true, subtree:true, attributes:true}});
            addEventListener("scroll", changed, true);
            cap = setTimeout(finish, 150);
            if ({scroll}) requestAnimationFrame(() => requestAnimationFrame(changed));
            else changed();
        }})"#)
        }),
    )
}

fn cursor(command: &str, start: Point, end: Point, bounds: Option<&Value>) -> Step {
    let pos = json!({"x":end.x,"y":end.y,"startX":start.x,"startY":start.y});
    Step::Script(format!("{CURSOR}({}, {pos}, {})", json!(command), json!(bounds)).into())
}

fn glide(steps: &mut VecDeque<Step>, from: Point, to: Point, dragging: bool) {
    for index in 1..=5 {
        let t = f64::from(index) / 5.0;
        let t = t * t * (3.0 - 2.0 * t);
        let point = Point {
            x: from.x + (to.x - from.x) * t,
            y: from.y + (to.y - from.y) * t,
        };
        steps.push_back(mouse("mouseMoved", point, "none", u8::from(dragging), 0));
        steps.push_back(Step::Wait(12));
    }
}

fn mouse(kind: &str, p: Point, button: &str, buttons: u8, count: u8) -> Step {
    Step::Protocol(
        "Input.dispatchMouseEvent",
        json!({
            "type":kind,"x":p.x,"y":p.y,"button":button,"buttons":buttons,"clickCount":count
        }),
    )
}

fn click(steps: &mut VecDeque<Step>, p: Point, button: &str, count: u8, bounds: Option<&Value>) {
    let buttons = match button {
        "right" => 2,
        "middle" => 4,
        _ => 1,
    };
    for n in 1..=count {
        steps.push_back(mouse("mousePressed", p, button, buttons, n));
        steps.push_back(mouse("mouseReleased", p, button, 0, n));
        steps.push_back(cursor("click", p, p, bounds));
    }
}

fn key_event(kind: &str, key: &str, code: &str, vk: u8, modifiers: u8, text: &str) -> Step {
    Step::Protocol(
        "Input.dispatchKeyEvent",
        json!({
            "type":kind,"key":key,"code":code,"windowsVirtualKeyCode":vk,"modifiers":modifiers,"text":text
        }),
    )
}

fn character(steps: &mut VecDeque<Step>, ch: char) {
    let key = ch.to_string();
    let (code, vk, flags) = if ch.is_ascii_alphabetic() {
        let upper = ch.to_ascii_uppercase();
        (
            format!("Key{upper}"),
            upper as u8,
            if ch.is_ascii_uppercase() { 8 } else { 0 },
        )
    } else if ch.is_ascii_digit() {
        (format!("Digit{ch}"), ch as u8, 0)
    } else if let Some(digit) = ")!@#$%^&*(".find(ch) {
        (format!("Digit{digit}"), b'0' + digit as u8, 8)
    } else {
        let codes = [
            (" ", "Space", 32),
            ("-_", "Minus", 189),
            ("=+", "Equal", 187),
            ("[{", "BracketLeft", 219),
            ("]}", "BracketRight", 221),
            ("\\|", "Backslash", 220),
            (";:", "Semicolon", 186),
            ("'\"", "Quote", 222),
            (",<", "Comma", 188),
            (".>", "Period", 190),
            ("/?", "Slash", 191),
            ("\x60~", "Backquote", 192),
        ];
        let (index, code, vk) = codes
            .iter()
            .find_map(|(chars, code, vk)| chars.find(ch).map(|index| (index, *code, *vk)))
            .expect("printable ASCII");
        (code.to_owned(), vk, if index == 1 { 8 } else { 0 })
    };
    steps.push_back(key_event("keyDown", &key, &code, vk, flags, &key));
    steps.push_back(key_event("keyUp", &key, &code, vk, flags, ""));
}

fn keys(steps: &mut VecDeque<Step>, key: &str, flags: u8) -> Result<(), String> {
    let (key, code, vk, text) = match key {
        "Enter" => ("Enter", "Enter", 13, "\r"),
        "Tab" => ("Tab", "Tab", 9, ""),
        "Escape" => ("Escape", "Escape", 27, ""),
        "Backspace" => ("Backspace", "Backspace", 8, ""),
        "Delete" => ("Delete", "Delete", 46, ""),
        "ArrowDown" => ("ArrowDown", "ArrowDown", 40, ""),
        "ArrowUp" => ("ArrowUp", "ArrowUp", 38, ""),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37, ""),
        "ArrowRight" => ("ArrowRight", "ArrowRight", 39, ""),
        "Home" => ("Home", "Home", 36, ""),
        "End" => ("End", "End", 35, ""),
        "Space" | " " => (" ", "Space", 32, " "),
        "A" | "a" if flags == 2 => ("a", "KeyA", 65, ""),
        _ => return Err("Unsupported browser key.".into()),
    };
    steps.push_back(key_event(
        if text.is_empty() {
            "rawKeyDown"
        } else {
            "keyDown"
        },
        key,
        code,
        vk,
        flags,
        text,
    ));
    steps.push_back(key_event("keyUp", key, code, vk, flags, ""));
    Ok(())
}

pub(super) fn script(
    page: &ICoreWebView2,
    source: &str,
    callback: impl FnOnce(Output) + 'static,
) -> Result<(), String> {
    let mut callback = Some(callback);
    unsafe {
        page.ExecuteScript(
            PCWSTR(window::wide(source).as_ptr()),
            &ExecuteScriptCompletedHandler::create(Box::new(move |status, value| {
                if let Some(callback) = callback.take() {
                    callback(
                        status
                            .map(|()| value)
                            .map_err(|_| "WebView2 script failed.".into()),
                    );
                }
                Ok(())
            })),
        )
    }
    .map_err(|error| error.to_string())
}

fn protocol(
    page: &ICoreWebView2,
    method: &str,
    params: &Value,
    callback: impl FnOnce(Result<(), String>) + 'static,
) -> Result<(), String> {
    let mut callback = Some(callback);
    unsafe {
        page.CallDevToolsProtocolMethod(
            PCWSTR(window::wide(method).as_ptr()),
            PCWSTR(window::wide(&params.to_string()).as_ptr()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, _| {
                if let Some(callback) = callback.take() {
                    callback(status.map_err(|error| format!("WebView2 input failed: {error}")));
                }
                Ok(())
            })),
        )
    }
    .map_err(|error| error.to_string())
}

pub(super) fn capture_jpeg(
    page: &ICoreWebView2,
    callback: impl FnOnce(Output) + 'static,
) -> Result<(), String> {
    let mut callback = Some(callback);
    unsafe {
        page.CallDevToolsProtocolMethod(
            windows::core::w!("Page.captureScreenshot"),
            windows::core::w!(r#"{"format":"jpeg","quality":64,"captureBeyondViewport":false,"optimizeForSpeed":true}"#),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, value| {
                if let Some(callback) = callback.take() {
                    let image = status.map_err(|error| error.to_string()).and_then(|()| {
                        let mut data: Value = serde_json::from_str(&value).map_err(|error| error.to_string())?;
                        match data["data"].take() {
                            Value::String(image) if image.starts_with("/9j/") && image.len() <= 768 * 1024 => Ok(image),
                            _ => Err("WebView2 returned an invalid or oversized JPEG.".into()),
                        }
                    });
                    callback(image);
                }
                Ok(())
            })),
        )
    }.map_err(|error| error.to_string())
}
