//! The page's words as they are drawn, made again only where they changed.

use crate::editor::core::TITLE;
use crate::editor::view::Editor;
use crate::model::{Block, BlockId, RichText};

/// The blocks whose words hold more than text for something worked out from the whole document:
/// an inline object (a formula…), a link, a `[TOC]` line. With
/// the generation they were found at, and the last generation such a block was typed in.
#[derive(Default)]
pub(super) struct Rich {
    at: Option<u64>,
    ids: rustc_hash::FxHashSet<BlockId>,
    typed: u64,
}

fn rich_words(t: &RichText) -> bool {
    t.runs.iter().any(|r| r.marks.inline.is_some() || r.marks.link.is_some())
}

fn rich_block(b: &Block) -> bool {
    rich_words(&b.text) || b.is_toc()
}

impl Editor {
    /// Brings `rich` up to this generation: after typing or Enter, only the blocks changed are looked at.
    fn sync_rich(&mut self) {
        let now = self.core.generation;
        if self.rich.at == Some(now) {
            return;
        }
        match self.rich.at.and_then(|g| self.core.changes_since(g)) {
            Some(c) => {
                for id in c.ids {
                    let is = if id == TITLE {
                        rich_words(&self.core.doc.title)
                    } else {
                        self.core.block(id).is_some_and(rich_block)
                    };
                    if is || self.rich.ids.contains(&id) {
                        self.rich.typed = now
                    }
                    if is {
                        self.rich.ids.insert(id);
                    } else {
                        self.rich.ids.remove(&id);
                    }
                }
                for id in c.gone {
                    if self.rich.ids.remove(&id) {
                        self.rich.typed = now
                    }
                }
                // what is worked out from them follows the page's order
                if c.moved.iter().any(|id| self.rich.ids.contains(id)) {
                    self.rich.typed = now
                }
            }
            None => {
                let mut ids = std::mem::take(&mut self.rich.ids);
                ids.clear();
                self.core.doc.for_each_block(|b| {
                    if rich_block(b) {
                        ids.insert(b.id);
                    }
                });
                if rich_words(&self.core.doc.title) {
                    ids.insert(TITLE);
                }
                self.rich = Rich { at: None, ids, typed: now };
            }
        }
        self.rich.at = Some(now);
    }

    /// Since generation `since`, only blocks holding nothing read from them (`Rich`) changed, were
    /// added or went (plain words typed, Enter in a paragraph), so what was worked out then from the
    /// document's links, formulas and `[TOC]` lines still holds. False for `None`.
    pub(super) fn plain_since(&mut self, since: Option<u64>) -> bool {
        self.sync_rich();
        since.is_some_and(|g| self.rich.typed <= g && self.core.changes_since(g).is_some())
    }

    /// Since generation `since`, only text changed: the blocks, their order and kinds are as they were.
    pub(super) fn same_blocks_since(&self, since: Option<u64>) -> bool {
        since.is_some_and(|g| self.core.text_edits_since(g).is_some())
    }
}
