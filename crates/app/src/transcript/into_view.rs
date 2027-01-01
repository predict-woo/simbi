//! Brings a line of the transcript into view.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{AnyElement, App, IntoElement as _, ListOffset, ListState, Pixels, Styled as _, Window, canvas, px};
use simbi_editor::FADE_REACH;

/// Scrolls a list to one of its lines, clear of the faded edges.
///
/// How tall the lines around it are is only assumed until they are drawn, so a line that is far
/// away is looked for again right after that.
#[derive(Default)]
pub struct IntoView {
    sought: Rc<Cell<Option<usize>>>,
}

impl IntoView {
    pub fn scroll_to(&self, list: &ListState, line: usize, rem: Pixels) {
        let is_settled = scroll(list, line, FADE_REACH.to_pixels(rem));
        self.sought.set((!is_settled).then_some(line));
    }

    /// What to draw after the list. It is invisible.
    pub fn element(&self, list: &ListState) -> AnyElement {
        let (sought, list) = (self.sought.clone(), list.clone());
        let look_again = move |_, window: &mut Window, _: &mut App| {
            if let Some(line) = sought.take() {
                scroll(&list, line, FADE_REACH.to_pixels(window.rem_size()));
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        canvas(look_again, |_, (), _, _| {}).absolute().into_any_element()
    }
}

/// Returns whether it was known where the line is.
fn scroll(list: &ListState, line: usize, reach: Pixels) -> bool {
    let page = list.viewport_bounds();
    let Some(shown) = list.bounds_for_item(line) else {
        // Someone who goes up from the end doesn't want to follow new lines any more.
        list.scroll_to(ListOffset { item_ix: line, offset_in_item: px(0.) });
        list.scroll_by(-reach);
        return false;
    };
    let above = shown.top() - (page.top() + reach);
    let below = shown.bottom() - (page.bottom() - reach);
    // The start of a line that is taller than the page matters more than its end.
    list.scroll_by(if above < px(0.) { above } else { below.min(above).max(px(0.)) });
    true
}
