//! Trusted controller for bundled, offline browser UI scenarios.

use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

use url::Url;

use crate::{
    Document,
    document_links::{DocumentLinks, LinkId},
    request_policy::{Approval, Destination, Scope},
};

pub const HOME: &str = "https://luna.test/";
const MAX_TABS: usize = 100;
const MAX_HISTORY: usize = 32;
pub const MAX_ADDRESS: usize = 4096;
pub const SCENARIOS: [(&str, &str); 8] = [
    ("Reading in Luna", HOME),
    ("Confirm query", "https://luna.test/notes?topic=offline"),
    ("Same-origin redirect", "https://luna.test/redirect"),
    ("Cross-origin redirect", "https://luna.test/cross-origin"),
    ("Blocked address", "https://luna.test/blocked"),
    ("Simulated failure", "https://luna.test/failure"),
    ("Unsupported content", "https://luna.test/unsupported"),
    ("Delayed result", "https://luna.test/delay"),
];

pub fn address(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty()
        || text.len() > MAX_ADDRESS
        || text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return None;
    }
    let normalized;
    let value = if text
        .get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        text
    } else {
        let host = text.split(['/', '?', '#']).next()?;
        if !host.contains('.') || host.contains(['@', ':']) {
            return None;
        }
        normalized = format!("https://{text}");
        &normalized
    };
    if value.get(8..)?.starts_with('/') {
        return None;
    }
    let destination = Destination::parse(value).ok()?;
    if destination.as_str().len() > MAX_ADDRESS {
        return None;
    }
    Url::parse(destination.as_str()).ok()
}

pub fn display_destination(url: &Url) -> String {
    let mut display = url.clone();
    display.set_query(None);
    display.set_fragment(None);
    display.into()
}

pub struct Page {
    pub url: Url,
    pub title: String,
    pub document: Option<Rc<Document>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ready,
    InvalidAddress,
    Blocked,
    Consent,
    Loading,
    Canceled,
    Failed,
    Unsupported,
    Unloaded,
}

impl Status {
    pub fn message(self) -> &'static str {
        match self {
            Self::Ready | Self::Consent => "",
            Self::InvalidAddress => "Enter an HTTPS address.",
            Self::Blocked => {
                "This address is outside the bundled test pages. Open a test page below."
            }
            Self::Loading => {
                "Loading a delayed fixture. Choose Stop or release the result from the menu."
            }
            Self::Canceled => "The test navigation was canceled. Use Retry to start it again.",
            Self::Failed => "The test page could not load. Retry or open another test page.",
            Self::Unsupported => {
                "This fixture represents unsupported content. Open another test page."
            }
            Self::Unloaded => "This page was unloaded for testing. Choose Reload to restore.",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::InvalidAddress => "Invalid HTTPS address",
            Self::Blocked => "Blocked by the fixture policy",
            Self::Consent => "Waiting for confirmation",
            Self::Loading => "Waiting for a scripted result",
            Self::Canceled => "Canceled",
            Self::Failed => "Scripted fixture failure",
            Self::Unsupported => "Unsupported content",
            Self::Unloaded => "Document released from history",
        }
    }
}

#[derive(Clone)]
struct Request {
    id: u64,
    url: Url,
    reload: bool,
}

enum Work {
    Consent(Request, bool),
    Delayed(Request),
}

#[derive(Default)]
pub struct Counts {
    pub dispatched: u64,
    pub queries: u64,
    pub redirects: u64,
    pub ignored: u64,
}

pub struct Tab {
    pub(crate) id: u64,
    history: Vec<Page>,
    index: usize,
    pub status: Status,
    work: Option<Work>,
    retry: Option<Request>,
    host: String,
    links: Option<DocumentLinks>,
}

impl Tab {
    fn new(id: u64) -> Self {
        Self {
            id,
            history: Vec::new(),
            index: 0,
            status: Status::Ready,
            work: None,
            retry: None,
            host: String::new(),
            links: None,
        }
    }

    pub fn page(&self) -> Option<&Page> {
        self.history.get(self.index)
    }

    pub fn can_step(&self, direction: isize) -> bool {
        self.index
            .checked_add_signed(direction)
            .is_some_and(|i| i < self.history.len())
    }

    pub fn consent(&self) -> Option<(&Url, bool)> {
        match self.work.as_ref() {
            Some(Work::Consent(request, redirect)) => Some((&request.url, *redirect)),
            _ => None,
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn needs_restore(&self) -> bool {
        self.page().is_some_and(|page| page.document.is_none())
    }

    fn scope(&self) -> Scope {
        Scope {
            tab: self.id,
            run: None,
        }
    }

    pub fn link_id(&self, index: usize) -> Option<LinkId> {
        self.links.as_ref()?.id(index)
    }

    fn reset(&mut self) {
        self.links = self
            .page()
            .and_then(|page| Some(DocumentLinks::new(page.document.as_ref()?, self.scope())));
        self.work = None;
        self.retry = None;
        self.host = self
            .page()
            .and_then(|page| page.url.host_str())
            .unwrap_or("")
            .to_owned();
        self.status = if self.needs_restore() {
            Status::Unloaded
        } else {
            Status::Ready
        };
    }

    fn cancel(&mut self) {
        if let Some(work) = self.work.take() {
            self.retry = Some(match work {
                Work::Consent(request, _) | Work::Delayed(request) => request,
            });
            self.status = Status::Canceled;
        }
    }

    fn commit(&mut self, page: Page) {
        self.history.truncate(self.index + 1);
        if self.history.len() == MAX_HISTORY {
            self.history.remove(0);
        }
        self.index = self.history.len();
        self.history.push(page);
    }
}

pub struct Browser {
    pub tabs: Vec<Tab>,
    pub selected: usize,
    article: Rc<Document>,
    notes: Rc<Document>,
    next_tab: u64,
    next_request: u64,
    delayed: VecDeque<u64>,
    pub counts: Counts,
}

impl Default for Browser {
    fn default() -> Self {
        let base = Url::parse(HOME).unwrap();
        Self {
            tabs: vec![Tab::new(0)],
            selected: 0,
            article: Rc::new(
                Document::parse_bounded(include_str!("../fixtures/ui-article.html"), &base)
                    .unwrap(),
            ),
            notes: Rc::new(
                Document::parse_bounded(include_str!("../fixtures/ui-notes.html"), &base).unwrap(),
            ),
            next_tab: 1,
            next_request: 0,
            delayed: VecDeque::new(),
            counts: Counts::default(),
        }
    }
}

impl Browser {
    pub fn active(&self) -> &Tab {
        &self.tabs[self.selected]
    }

    pub fn new_tab(&mut self) -> bool {
        if self.tabs.len() == MAX_TABS {
            return false;
        }
        if self.active().status == Status::Loading {
            self.cancel();
        }
        self.selected = self.tabs.len();
        self.tabs.push(Tab::new(self.next_tab));
        self.next_tab += 1;
        true
    }

    pub fn close(&mut self, index: usize) -> bool {
        self.tabs.remove(index);
        self.selected = (self.selected - usize::from(index < self.selected))
            .min(self.tabs.len().saturating_sub(1));
        self.tabs.is_empty()
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() && index != self.selected {
            if self.active().status == Status::Loading {
                self.cancel();
            }
            self.selected = index;
        }
    }

    pub fn step(&mut self, direction: isize) {
        let tab = &mut self.tabs[self.selected];
        if tab.can_step(direction) {
            tab.index = tab.index.checked_add_signed(direction).unwrap();
            tab.reset();
        }
    }

    pub fn submit(&mut self, text: &str) {
        if let Some(url) = address(text) {
            self.start(url, false);
        } else {
            let tab = &mut self.tabs[self.selected];
            tab.reset();
            tab.status = Status::InvalidAddress;
        }
    }

    pub fn follow(&mut self, id: &LinkId) {
        let tab = self.active();
        if let Some(destination) = tab
            .links
            .as_ref()
            .and_then(|links| links.resolve(id, tab.scope()))
        {
            self.start(destination.url().clone(), false);
        }
    }
    pub fn reload(&mut self) {
        if let Some(page) = self.active().page() {
            self.start(page.url.clone(), true);
        }
    }

    pub fn unload(&mut self) {
        let tab = &mut self.tabs[self.selected];
        if let Some(page) = tab.history.get_mut(tab.index) {
            page.document = None;
        }
        tab.reset();
    }

    pub fn cancel(&mut self) {
        self.tabs[self.selected].cancel();
    }

    pub fn retry(&mut self) {
        if let Some(request) = self.tabs[self.selected].retry.take() {
            self.start(request.url, request.reload);
        }
    }

    pub fn approve(&mut self) {
        let Some(Work::Consent(request, redirect)) = self.tabs[self.selected]
            .work
            .take_if(|work| matches!(work, Work::Consent(..)))
        else {
            return;
        };
        self.dispatch(request, redirect);
    }

    pub fn release(&mut self) {
        let Some(id) = self.delayed.pop_front() else {
            return;
        };
        let tab = self.active();
        if let Some(Work::Delayed(request)) = &tab.work
            && request.id == id
        {
            self.commit(request.clone(), self.notes.clone());
        } else {
            self.counts.ignored += 1;
        }
    }

    pub fn has_delayed(&self) -> bool {
        !self.delayed.is_empty()
    }

    fn start(&mut self, url: Url, reload: bool) {
        self.next_request += 1;
        let tab = &mut self.tabs[self.selected];
        tab.reset();
        tab.host = url.host_str().unwrap_or_default().into();
        let allowed = url.port().is_none()
            && matches!(
                (url.host_str(), url.path()),
                (
                    Some("luna.test"),
                    "/" | "/notes"
                        | "/redirect"
                        | "/cross-origin"
                        | "/failure"
                        | "/unsupported"
                        | "/delay",
                ) | (Some("other.luna.test"), "/notes")
            );
        if !allowed {
            tab.status = Status::Blocked;
            return;
        }
        let request = Request {
            id: self.next_request,
            url,
            reload,
        };
        if request.url.query().is_some() {
            self.prompt(request, false);
        } else {
            self.dispatch(request, false);
        }
    }

    fn prompt(&mut self, request: Request, redirect: bool) {
        let tab = &mut self.tabs[self.selected];
        tab.host = request.url.host_str().unwrap_or_default().into();
        tab.status = Status::Consent;
        tab.work = Some(Work::Consent(request, redirect));
    }

    fn dispatch(&mut self, request: Request, redirect: bool) {
        // Clicking the typed address, link, or confirmation grants exactly one
        // simulated read here. No transport is reachable from this controller.
        let destination =
            Destination::parse(request.url.as_str()).expect("fixture HTTPS destination");
        let scope = Scope {
            tab: self.active().id,
            run: Some(request.id),
        };
        let now = Instant::now();
        let mut approval =
            Approval::new(destination.clone(), scope, Duration::from_secs(1), now).unwrap();
        approval
            .consume(&destination, scope, now)
            .expect("immediate fixture approval");
        self.counts.dispatched += 1;
        self.counts.queries += u64::from(request.url.query().is_some());
        self.counts.redirects += u64::from(redirect);
        let tab = &mut self.tabs[self.selected];
        tab.host = request.url.host_str().unwrap_or_default().into();
        match request.url.path() {
            "/" => self.commit(request, self.article.clone()),
            "/notes" => self.commit(request, self.notes.clone()),
            "/failure" => {
                tab.status = Status::Failed;
                tab.retry = Some(request);
            }
            "/unsupported" => tab.status = Status::Unsupported,
            "/delay" => {
                if self.delayed.len() == MAX_TABS {
                    self.delayed.pop_front();
                    self.counts.ignored += 1;
                }
                self.delayed.push_back(request.id);
                tab.status = Status::Loading;
                tab.work = Some(Work::Delayed(request));
            }
            "/redirect" | "/cross-origin" => {
                let target = if request.url.path() == "/redirect" {
                    "https://luna.test/notes"
                } else {
                    "https://other.luna.test/notes"
                };
                self.prompt(
                    Request {
                        url: Url::parse(target).unwrap(),
                        ..request
                    },
                    true,
                );
            }
            _ => unreachable!("unregistered fixture route"),
        }
    }

    fn commit(&mut self, request: Request, document: Rc<Document>) {
        let tab = &mut self.tabs[self.selected];
        let page = Page {
            url: request.url,
            title: document.title.clone(),
            document: Some(document),
        };
        if request.reload {
            tab.history[tab.index] = page;
        } else {
            tab.commit(page);
        }
        tab.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_tabs_and_history_are_independent() {
        let mut browser = Browser::default();
        assert!(browser.active().page().is_none());
        browser.submit("luna.test");
        browser.follow(&browser.active().link_id(0).unwrap());
        assert_eq!(browser.active().page().unwrap().title, "Field notes");
        assert!(browser.new_tab());
        assert!(browser.active().page().is_none());
        browser.submit("example.com");
        assert_eq!(browser.active().status, Status::Blocked);
        assert!(!browser.close(1));
        browser.step(-1);
        assert_eq!(browser.active().page().unwrap().title, "Reading in Luna");
        browser.reload();
        browser.step(1);
        assert_eq!(browser.active().page().unwrap().title, "Field notes");
    }

    #[test]
    fn stale_links_fail_after_navigation_and_in_another_tab() {
        let mut browser = Browser::default();
        browser.submit("luna.test");
        let old = browser.active().link_id(0).unwrap();
        assert!(browser.new_tab());
        browser.submit("luna.test");
        let before = browser.counts.dispatched;
        browser.follow(&old);
        assert_eq!(browser.counts.dispatched, before);
        browser.select(0);
        browser.follow(&old);
        browser.step(-1);
        let before = browser.counts.dispatched;
        browser.follow(&old);
        assert_eq!(browser.counts.dispatched, before);
        browser.follow(&browser.active().link_id(0).unwrap());
        assert_eq!(browser.counts.dispatched, before + 1);
    }

    #[test]
    fn address_requires_unambiguous_https() {
        for invalid in [
            "a word",
            "localhost",
            "http://luna.test",
            "https:///luna.test",
            "https://u@luna.test",
            "luna.test\\next",
        ] {
            assert!(address(invalid).is_none(), "{invalid}");
        }
        assert_eq!(
            address(" Luna.Test/notes#heading ").unwrap().as_str(),
            "https://luna.test/notes"
        );
    }

    #[test]
    fn query_and_redirect_wait_for_the_active_tabs_exact_confirmation() {
        let mut browser = Browser::default();
        browser.submit("luna.test/notes?topic=offline");
        assert_eq!(
            browser.active().consent().unwrap().0.query(),
            Some("topic=offline")
        );
        assert_eq!(browser.counts.queries, 0);
        browser.new_tab();
        browser.approve();
        assert_eq!(browser.counts.queries, 0);
        browser.select(0);
        browser.cancel();
        assert_eq!(browser.counts.dispatched, 0);
        browser.retry();
        browser.approve();
        browser.approve();
        assert_eq!(browser.counts.queries, 1);
        browser.submit("luna.test/redirect");
        assert_eq!(
            browser
                .active()
                .consent()
                .map(|(url, redirect)| (url.as_str(), redirect)),
            Some(("https://luna.test/notes", true))
        );
        browser.cancel();
        assert_eq!(browser.counts.redirects, 0);
        browser.submit("luna.test/cross-origin");
        assert_eq!(
            browser.active().consent().unwrap().0.host_str(),
            Some("other.luna.test")
        );
        browser.approve();
        assert_eq!(browser.counts.redirects, 1);
        assert_eq!(
            browser.active().page().unwrap().url.as_str(),
            "https://other.luna.test/notes"
        );
    }

    #[test]
    fn late_results_and_eviction_never_trigger_navigation() {
        let mut browser = Browser::default();
        browser.submit(HOME);
        browser.submit("luna.test/delay");
        browser.cancel();
        browser.new_tab();
        browser.submit("luna.test/delay");
        browser.release();
        assert_eq!(browser.active().status, Status::Loading);
        browser.close(1);
        browser.release();
        assert_eq!(browser.counts.ignored, 2);
        assert_eq!(browser.active().page().unwrap().url.as_str(), HOME);
        browser.follow(&browser.active().link_id(0).unwrap());
        browser.unload();
        let count = browser.counts.dispatched;
        browser.step(-1);
        assert!(!browser.active().needs_restore());
        browser.step(1);
        assert!(browser.active().needs_restore());
        assert_eq!(browser.counts.dispatched, count);
        browser.reload();
        assert!(!browser.active().needs_restore());
        assert_eq!(browser.counts.dispatched, count + 1);
    }
}
