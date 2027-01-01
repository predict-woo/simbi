//! How a page looks beyond what its Markdown can say.

use fdl_core::markdown::{
    apply_code_captions, apply_folds, apply_table_nowrap, apply_table_widths, apply_wraps, code_captions, folds,
    table_nowrap, table_widths, wraps,
};
use fdl_core::model::Document;
use serde::{Deserialize, Serialize};

/// The widths someone gave to columns, what they folded and the like. An app keeps it beside the
/// file. Blocks are known by what they say, so an edit elsewhere leaves it in place.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Layout {
    /// For each table, or none for one that is as wide as its text asks.
    table_widths: Vec<Vec<f32>>,
    /// For each table, which of its columns stay on one line.
    unwrapped_columns: Vec<Vec<bool>>,
    folded_blocks: Vec<String>,
    wrapped_code: Vec<String>,
    code_names: Vec<(String, String)>,
}

impl Layout {
    pub(crate) fn of(document: &Document) -> Self {
        let blocks = &document.blocks;
        Self {
            table_widths: table_widths(blocks),
            unwrapped_columns: table_nowrap(blocks),
            folded_blocks: folds(blocks),
            wrapped_code: wraps(blocks),
            code_names: code_captions(blocks),
        }
    }

    pub(crate) fn apply(&self, document: &mut Document) {
        let blocks = &mut document.blocks;
        apply_table_widths(blocks, &self.table_widths);
        apply_table_nowrap(blocks, &self.unwrapped_columns);
        apply_folds(blocks, &self.folded_blocks);
        apply_wraps(blocks, &self.wrapped_code);
        apply_code_captions(blocks, &self.code_names);
    }
}
