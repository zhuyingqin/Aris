//! Request-only additions to user messages. Only a position and digest may
//! cross turns. The caller must supply the currently authorized catalog again.
use crate::session::{ContentBlock, ConversationMessage, MessageRole, Session};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CatalogAnchor {
    generation: usize,
    index: usize,
    digest: [u8; 32],
}

impl CatalogAnchor {
    fn at(session: &Session, index: usize, catalog: &str) -> Option<Self> {
        let message = session.messages.get(index)?;
        if message.role != MessageRole::User {
            return None;
        }
        let mut hash = Sha256::new();
        for block in &message.blocks {
            // Image projection can change between requests. Don't anchor to a
            // multimodal message or copy its potentially large payload.
            let ContentBlock::Text { text } = block else {
                return None;
            };
            hash.update(text.len().to_le_bytes());
            hash.update(text.as_bytes());
        }
        hash.update(catalog.len().to_le_bytes());
        hash.update(catalog.as_bytes());
        Some(Self {
            generation: session.compactions.len(),
            index,
            digest: hash.finalize().into(),
        })
    }
}

#[derive(Default)]
pub(crate) struct RequestContext {
    pub turn: Option<String>,
    pub catalog: Option<String>,
    pub anchor: Option<CatalogAnchor>,
    current: Option<usize>,
    catalog_index: Option<usize>,
    pub tokens: usize,
}

impl RequestContext {
    /// Called after sealing interrupted calls and before appending the user.
    pub fn begin(&mut self, session: &Session) {
        self.current = Some(session.messages.len());
        self.tokens = self
            .turn
            .iter()
            .chain(&self.catalog)
            .map(|s| crate::estimate_text_tokens(s))
            .sum();
        self.catalog_index = self
            .anchor
            .take()
            .and_then(|prior| {
                let live = CatalogAnchor::at(session, prior.index, self.catalog.as_deref()?)?;
                (prior == live).then_some(prior.index)
            })
            .or(self.current);
    }

    /// Compaction replaces the removed prefix with one continuation. Never
    /// attach instructions to that summary or to a same-text older question.
    pub fn compacted(&mut self, removed: usize) {
        let remap = |index: usize| index.checked_sub(removed).map(|i| i + 1);
        self.current = self.current.and_then(remap);
        self.catalog_index = self.catalog_index.and_then(remap).or(self.current);
    }

    pub fn attach(&self, messages: &mut [ConversationMessage]) {
        for (index, text) in [
            (self.catalog_index, &self.catalog),
            (self.current, &self.turn),
        ] {
            if let (Some(message), Some(text)) = (index.and_then(|i| messages.get_mut(i)), text) {
                if message.role == MessageRole::User {
                    message
                        .blocks
                        .push(ContentBlock::Text { text: text.clone() });
                }
            }
        }
    }

    pub fn finish(&mut self, session: &Session, success: bool) {
        let previous = std::mem::take(self);
        if success {
            if let (Some(index), Some(catalog)) = (previous.catalog_index, previous.catalog) {
                self.anchor = CatalogAnchor::at(session, index, &catalog);
            }
        }
    }
}
