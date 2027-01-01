//! Rich text as the editor and every text field draw it, below them both: `RichTextElement`
//! (shaping, wrapping, bidi, the caret), the equations in it (KaTeX), and the looks of the
//! inline objects it paints (button, File, reminder). What edits it lives above: `editor`, `input`.

pub(crate) mod caret_glide;
mod equation;
pub(super) mod layout;
pub(crate) mod math;
pub(super) mod runs;
pub(crate) mod text;
mod wrap;
