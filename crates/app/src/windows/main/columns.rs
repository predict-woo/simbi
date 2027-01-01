//! How wide the columns of the main window can be.

use std::ops::Range;

use gpui_kit::{Pixels, px};

/// What is on the paper fits from here on. Together with the narrowest side columns this fills
/// the narrowest window.
pub const PAPER_MIN: Pixels = px(260.);

pub const SIDEBAR_WIDTH: Pixels = px(232.);
pub const TRANSCRIPT_WIDTH: Pixels = px(360.);
pub const WINDOW_MIN: Pixels = px(720.);

const SIDEBAR: Range<Pixels> = px(180.)..px(400.);
const TRANSCRIPT: Range<Pixels> = px(280.)..px(640.);

/// The widths that leave enough for the paper.
#[derive(Debug, PartialEq)]
pub struct SideColumns {
    pub sidebar: Range<Pixels>,
    pub transcript: Range<Pixels>,
}

impl SideColumns {
    /// Where there isn't enough room in the window, the transcript gets narrower first, and then
    /// the sidebar. `sidebar` is how wide the user wants that, if it is shown.
    pub fn in_window(width: Pixels, sidebar: Option<Pixels>, is_transcript_shown: bool) -> Self {
        let room = width - PAPER_MIN;
        let least_transcript = if is_transcript_shown { TRANSCRIPT.start } else { px(0.) };
        let widest_sidebar = (room - least_transcript).clamp(SIDEBAR.start, SIDEBAR.end);
        let sidebar = sidebar.map_or(px(0.), |wanted| wanted.clamp(SIDEBAR.start, widest_sidebar));
        let widest_transcript = (room - sidebar).clamp(TRANSCRIPT.start, TRANSCRIPT.end);
        Self { sidebar: SIDEBAR.start..widest_sidebar, transcript: TRANSCRIPT.start..widest_transcript }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widest(window: f32, sidebar: Option<f32>, is_transcript_shown: bool) -> (f32, f32) {
        let columns = SideColumns::in_window(px(window), sidebar.map(px), is_transcript_shown);
        (columns.sidebar.end.into(), columns.transcript.end.into())
    }

    #[test]
    fn everything_fits_into_the_narrowest_window() {
        assert_eq!(SIDEBAR.start + PAPER_MIN + TRANSCRIPT.start, WINDOW_MIN);
        assert_eq!(widest(720., Some(232.), true), (180., 280.));
    }

    #[test]
    fn the_transcript_makes_room_before_the_sidebar() {
        assert_eq!(widest(800., Some(232.), true), (260., 308.));
        assert_eq!(widest(1180., Some(232.), true), (400., 640.));
    }

    #[test]
    fn a_hidden_column_leaves_its_room_to_the_other() {
        assert_eq!(widest(720., None, true).1, 460.);
        assert_eq!(widest(720., Some(232.), false).0, 400.);
    }
}
