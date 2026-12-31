//! One block's text: styled, broken into rows, painted, and asked where a
//! character is or which one is under the pointer.

mod element;
mod layout;
mod objects;
mod runs;
mod wrap;

pub(crate) use element::{Caret, RichTextElement};
pub(crate) use layout::{CaretStop, LayoutCache, TextLayout};
pub(crate) use runs::{StyledText, TextStyle};
