//! In-memory link capabilities tied to one visible document and navigation scope.
use std::sync::Arc;

use crate::{
    Document,
    request_policy::{Destination, Scope},
};

#[derive(Clone)]
pub struct LinkId {
    document: Arc<()>,
    index: usize,
}

pub struct DocumentLinks {
    document: Arc<()>,
    scope: Scope,
    destinations: Vec<Option<Destination>>,
}

impl DocumentLinks {
    pub fn new(source: &Document, scope: Scope) -> Self {
        Self {
            document: Arc::new(()),
            scope,
            destinations: source
                .links
                .iter()
                .map(|link| Destination::parse(link.destination.as_str()).ok())
                .collect(),
        }
    }

    pub fn id(&self, index: usize) -> Option<LinkId> {
        self.destinations.get(index)?.as_ref()?;
        Some(LinkId {
            document: self.document.clone(),
            index,
        })
    }

    pub fn resolve(&self, id: &LinkId, scope: Scope) -> Option<&Destination> {
        if self.scope != scope || !Arc::ptr_eq(&self.document, &id.document) {
            return None;
        }
        self.destinations.get(id.index)?.as_ref()
    }
}
