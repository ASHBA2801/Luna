//! In-memory tab lifecycle preparation; this module performs no IO or fetching.
use std::collections::BTreeMap;
use url::Url;

const MAX_TABS: usize = 100;
const MAX_HISTORY: usize = 32;
const MAX_URL_BYTES: usize = 4096;
const MAX_TITLE_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TabId(u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoreTicket {
    tab: TabId,
    generation: u64,
    selection: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loaded,
    Unloaded,
    Restoring,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit,
    InvalidRecord,
    Missing,
    Protected,
    Stale,
    InvalidState,
}

/// Only compact session data belongs here; no markup, content, credentials, or files.
#[derive(Clone)]
pub struct ResumeRecord {
    pub title: String,
    pub url: Url,
    pub history: Vec<Url>,
    pub position: usize,
}
impl ResumeRecord {
    fn valid(&self) -> bool {
        self.title.len() <= MAX_TITLE_BYTES
            && self.history.len() <= MAX_HISTORY
            && std::iter::once(&self.url)
                .chain(self.history.iter())
                .all(|url| {
                    url.scheme() == "https"
                        && url.as_str().len() <= MAX_URL_BYTES
                        && url.username().is_empty()
                        && url.password().is_none()
                })
    }
}
struct Tab {
    record: ResumeRecord,
    state: State,
    generation: u64,
    last_focus: u64,
    protected: bool,
}
/// Single-window controller, without a document cache or actual view ownership.
pub struct Tabs {
    tabs: BTreeMap<TabId, Tab>,
    selected: Option<TabId>,
    next_id: u64,
    clock: u64,
    selection: u64,
}
impl Default for Tabs {
    fn default() -> Self {
        Self::new()
    }
}
impl Tabs {
    pub fn new() -> Self {
        Self {
            tabs: BTreeMap::new(),
            selected: None,
            next_id: 0,
            clock: 0,
            selection: 0,
        }
    }
    pub fn open(&mut self, record: ResumeRecord) -> Result<TabId, Error> {
        if !record.valid() {
            return Err(Error::InvalidRecord);
        }
        if self.tabs.len() >= MAX_TABS {
            return Err(Error::Limit);
        }
        let next = self.next_id.checked_add(1).ok_or(Error::Limit)?;
        let id = TabId(self.next_id);
        self.next_id = next;
        self.tabs.insert(
            id,
            Tab {
                record,
                state: State::Unloaded,
                generation: 0,
                last_focus: 0,
                protected: false,
            },
        );
        Ok(id)
    }
    pub fn select(&mut self, id: TabId) -> Result<(), Error> {
        if !self.tabs.contains_key(&id) {
            return Err(Error::Missing);
        }
        let clock = self.clock.checked_add(1).ok_or(Error::Limit)?;
        let selection = self.selection.checked_add(1).ok_or(Error::Limit)?;
        // A deselected in-flight restore must be started again on demand.
        if let Some(old) = self.selected.and_then(|old| self.tabs.get_mut(&old))
            && old.state == State::Restoring
        {
            old.state = State::Unloaded;
        }
        self.clock = clock;
        self.selection = selection;
        self.selected = Some(id);
        self.tabs.get_mut(&id).unwrap().last_focus = clock;
        Ok(())
    }
    pub fn set_protected(&mut self, id: TabId, protected: bool) -> Result<(), Error> {
        self.tabs.get_mut(&id).ok_or(Error::Missing)?.protected = protected;
        Ok(())
    }
    pub fn state(&self, id: TabId) -> Option<State> {
        self.tabs.get(&id).map(|tab| tab.state)
    }
    pub fn record(&self, id: TabId) -> Option<&ResumeRecord> {
        self.tabs.get(&id).map(|tab| &tab.record)
    }
    /// Returns the least recently focused loaded tab eligible for reclamation.
    pub fn eviction_candidate(&self) -> Option<TabId> {
        self.tabs
            .iter()
            .filter(|(id, tab)| {
                Some(**id) != self.selected && !tab.protected && tab.state == State::Loaded
            })
            .min_by_key(|(_, tab)| tab.last_focus)
            .map(|(id, _)| *id)
    }
    /// The caller must save the latest bounded record before dropping the actual view.
    /// Every unload invalidates the old generation and thus its link IDs.
    pub fn unload(&mut self, id: TabId, record: ResumeRecord) -> Result<(), Error> {
        if !record.valid() {
            return Err(Error::InvalidRecord);
        }
        if self.selected == Some(id) {
            return Err(Error::Protected);
        }
        let tab = self.tabs.get_mut(&id).ok_or(Error::Missing)?;
        if tab.protected {
            return Err(Error::Protected);
        }
        if tab.state != State::Loaded {
            return Err(Error::InvalidState);
        }
        let generation = tab.generation.checked_add(1).ok_or(Error::Limit)?;
        tab.record = record;
        tab.generation = generation;
        tab.state = State::Unloaded;
        Ok(())
    }
    /// Caller shows Reload to restore when no retained document exists and uses normal consent.
    pub fn begin_restore(&mut self, id: TabId) -> Result<RestoreTicket, Error> {
        if self.selected != Some(id) {
            return Err(Error::InvalidState);
        }
        let tab = self.tabs.get_mut(&id).ok_or(Error::Missing)?;
        if tab.state != State::Unloaded {
            return Err(Error::InvalidState);
        }
        tab.state = State::Restoring;
        Ok(RestoreTicket {
            tab: id,
            generation: tab.generation,
            selection: self.selection,
        })
    }
    /// On failure retain the original record. A completion never performs a fetch.
    pub fn finish_restore(&mut self, ticket: RestoreTicket, success: bool) -> Result<(), Error> {
        let tab = self.tabs.get_mut(&ticket.tab).ok_or(Error::Stale)?;
        if self.selected != Some(ticket.tab)
            || self.selection != ticket.selection
            || tab.generation != ticket.generation
            || tab.state != State::Restoring
        {
            return Err(Error::Stale);
        }
        tab.state = if success {
            State::Loaded
        } else {
            State::Unloaded
        };
        Ok(())
    }
    /// Navigation invalidates all pending results; replacing the record requires valid bounded data.
    pub fn navigate(&mut self, id: TabId, record: ResumeRecord) -> Result<(), Error> {
        if !record.valid() {
            return Err(Error::InvalidRecord);
        }
        let tab = self.tabs.get_mut(&id).ok_or(Error::Missing)?;
        let generation = tab.generation.checked_add(1).ok_or(Error::Limit)?;
        tab.record = record;
        tab.generation = generation;
        tab.state = State::Unloaded;
        Ok(())
    }
    pub fn close(&mut self, id: TabId) -> Result<(), Error> {
        if !self.tabs.contains_key(&id) {
            return Err(Error::Missing);
        }
        if self.selected == Some(id) {
            self.selection = self.selection.checked_add(1).ok_or(Error::Limit)?;
            self.selected = None;
        }
        self.tabs.remove(&id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn record(n: usize) -> ResumeRecord {
        ResumeRecord {
            title: format!("Tab {n}"),
            url: Url::parse(&format!("https://example.com/{n}?q=1")).unwrap(),
            history: vec![Url::parse("https://example.com/previous").unwrap()],
            position: 42,
        }
    }
    fn load(tabs: &mut Tabs, id: TabId) {
        tabs.select(id).unwrap();
        let t = tabs.begin_restore(id).unwrap();
        tabs.finish_restore(t, true).unwrap();
    }
    #[test]
    fn fifty_tabs_unload_lru_and_preserve_compact_records() {
        let mut tabs = Tabs::new();
        let ids: Vec<_> = (0..50).map(|n| tabs.open(record(n)).unwrap()).collect();
        for &id in &ids {
            load(&mut tabs, id);
        }
        tabs.set_protected(ids[0], true).unwrap();
        assert_eq!(tabs.eviction_candidate(), Some(ids[1]));
        tabs.unload(ids[1], record(1)).unwrap();
        assert_eq!(tabs.record(ids[1]).unwrap().position, 42);
        assert_eq!(tabs.record(ids[1]).unwrap().history.len(), 1);
        assert_eq!(tabs.unload(ids[49], record(49)), Err(Error::Protected));
        assert_eq!(tabs.unload(ids[0], record(0)), Err(Error::Protected));
    }
    #[test]
    fn stale_restore_and_failed_reload_preserve_record() {
        let mut tabs = Tabs::new();
        let a = tabs.open(record(1)).unwrap();
        let b = tabs.open(record(2)).unwrap();
        tabs.select(a).unwrap();
        let old = tabs.begin_restore(a).unwrap();
        tabs.select(b).unwrap();
        tabs.select(a).unwrap();
        assert_eq!(tabs.finish_restore(old, true), Err(Error::Stale));
        let ticket = tabs.begin_restore(a).unwrap();
        tabs.finish_restore(ticket, false).unwrap();
        assert_eq!(tabs.record(a).unwrap().position, 42);
        let ticket = tabs.begin_restore(a).unwrap();
        tabs.navigate(a, record(3)).unwrap();
        assert_eq!(tabs.finish_restore(ticket, true), Err(Error::Stale));
        let ticket = tabs.begin_restore(a).unwrap();
        tabs.close(a).unwrap();
        assert_eq!(tabs.finish_restore(ticket, true), Err(Error::Stale));
    }
    #[test]
    fn rejects_unbounded_or_credentialed_records() {
        let mut tabs = Tabs::new();
        let mut r = record(0);
        r.history = vec![r.url.clone(); MAX_HISTORY + 1];
        assert_eq!(tabs.open(r), Err(Error::InvalidRecord));
        let mut r = record(0);
        r.url = Url::parse("https://user:secret@example.com/").unwrap();
        assert_eq!(tabs.open(r), Err(Error::InvalidRecord));
        for n in 0..MAX_TABS {
            tabs.open(record(n)).unwrap();
        }
        assert_eq!(tabs.open(record(0)), Err(Error::Limit));
    }
}
