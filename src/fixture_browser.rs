//! Trusted controller for bundled, offline browser UI scenarios.

use std::rc::Rc;

use url::Url;

use crate::{Document, request_policy::Destination};

pub const HOME: &str = "https://luna.test/";
const MAX_TABS: usize = 100;
const MAX_HISTORY: usize = 32;
pub const MAX_ADDRESS: usize = 4096;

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
    pub document: Rc<Document>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ready,
    InvalidAddress,
    Blocked,
}

impl Status {
    pub fn message(self) -> &'static str {
        match self {
            Self::Ready => "",
            Self::InvalidAddress => "Enter an HTTPS address.",
            Self::Blocked => {
                "This address is outside the bundled test pages. Open a test page below."
            }
        }
    }
}

pub struct Tab {
    history: Vec<Page>,
    index: usize,
    pub status: Status,
}

impl Tab {
    fn new() -> Self {
        Self {
            history: Vec::new(),
            index: 0,
            status: Status::Ready,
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
}

impl Default for Browser {
    fn default() -> Self {
        let base = Url::parse(HOME).unwrap();
        Self {
            tabs: vec![Tab::new()],
            selected: 0,
            article: Rc::new(
                Document::parse_bounded(include_str!("../fixtures/ui-article.html"), &base)
                    .unwrap(),
            ),
            notes: Rc::new(
                Document::parse_bounded(include_str!("../fixtures/ui-notes.html"), &base).unwrap(),
            ),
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
        self.selected = self.tabs.len();
        self.tabs.push(Tab::new());
        true
    }

    pub fn close(&mut self, index: usize) -> bool {
        self.tabs.remove(index);
        self.selected = (self.selected - usize::from(index < self.selected))
            .min(self.tabs.len().saturating_sub(1));
        self.tabs.is_empty()
    }

    pub fn select(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.selected = index;
        }
    }

    pub fn step(&mut self, direction: isize) {
        let tab = &mut self.tabs[self.selected];
        if tab.can_step(direction) {
            tab.index = tab.index.checked_add_signed(direction).unwrap();
            tab.status = Status::Ready;
        }
    }

    pub fn submit(&mut self, text: &str) {
        if let Some(url) = address(text) {
            self.navigate(url, false);
        } else {
            self.tabs[self.selected].status = Status::InvalidAddress;
        }
    }

    pub fn follow(&mut self, index: usize) {
        if let Some(link) = self
            .active()
            .page()
            .and_then(|p| p.document.links.get(index))
        {
            self.navigate(link.destination.clone(), false);
        }
    }

    pub fn reload(&mut self) {
        if let Some(page) = self.active().page() {
            self.navigate(page.url.clone(), true);
        }
    }

    fn navigate(&mut self, url: Url, reload: bool) {
        let tab = &mut self.tabs[self.selected];
        let document = match (url.host_str(), url.port(), url.path(), url.query()) {
            (Some("luna.test"), None, "/", None) => &self.article,
            (Some("luna.test"), None, "/notes", None) => &self.notes,
            _ => {
                tab.status = Status::Blocked;
                return;
            }
        };
        let page = Page {
            url,
            title: document.title.clone(),
            document: document.clone(),
        };
        if reload {
            tab.history[tab.index] = page;
        } else {
            tab.commit(page);
        }
        tab.status = Status::Ready;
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
        browser.follow(0);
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
}
