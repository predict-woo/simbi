//! Sizes and spacing on the page, in points.

use gpui::FontWeight;

/// A block's text size, its line height and the space above and below it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockMetrics {
    pub(crate) size: f32,
    pub(crate) line_height: f32,
    pub(crate) mt: f32,
    pub(crate) mb: f32,
}

/// The widest the text gets.
pub(crate) const PAGE_WIDTH: f32 = 820.;

pub(crate) const BODY_SIZE: f32 = 16.;
pub(crate) const BODY_LINE: f32 = 26.;
/// Between two blocks of text.
pub(crate) const BLOCK_GAP: f32 = 8.;
pub(crate) const BOLD: FontWeight = FontWeight::BOLD;

/// The title's and the headings'.
pub(crate) const HEADING_WEIGHT: FontWeight = FontWeight::MEDIUM;

pub(crate) fn heading_metrics(level: u8) -> BlockMetrics {
    let (size, line_height, mt, mb) = match level {
        ..=1 => (26., 36.4, 26., 10.),
        2 => (22., 30.8, 22., 8.),
        3 => (20., 28., 20., 8.),
        4 => (18., 25.2, 18., 8.),
        5 => (16., 26., 18., 8.),
        _ => (16., 26., 16., 8.),
    };
    BlockMetrics { size, line_height, mt, mb }
}

pub(crate) const CODE_SIZE: f32 = 14.;
pub(crate) const CODE_LINE: f32 = 22.;
pub(crate) const CODE_RADIUS: f32 = 8.;
/// Inline code's corners and the room on its sides.
pub(crate) const CHIP_RADIUS: f32 = 4.;
pub(crate) const CHIP_PAD: f32 = 2.;

pub(crate) const TABLE_SIZE: f32 = 14.;
pub(crate) const TABLE_LINE: f32 = 22.;

pub(crate) const LIST_INDENT: f32 = 25.;
pub(crate) const TASK_SIZE: f32 = 16.;
pub(crate) const TASK_RADIUS: f32 = 4.;

pub(crate) const QUOTE_INDENT: f32 = 14.;
pub(crate) const QUOTE_BAR: f32 = 2.;

pub(crate) const CALLOUT_PAD: f32 = 16.;
pub(crate) const CALLOUT_RADIUS: f32 = 8.;
