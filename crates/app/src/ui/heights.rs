//! The heights of lines that were never drawn.

use std::{cell::Cell, rc::Rc};

use gpui_kit::*;

/// Gives the lines of a list a height until they are drawn.
///
/// gpui takes them for empty, and the scroll bar is as if the list ended before them. It can be
/// told a height for all of them, but forgets it whenever the list gets another width.
#[derive(Default)]
pub struct AssumedHeights {
    /// The width of the list that was told last.
    told_for: Rc<Cell<Option<Pixels>>>,
}

impl AssumedHeights {
    /// All the lines are other ones now.
    pub fn forget(&self) {
        self.told_for.set(None);
    }

    /// What to draw after the list and before its scroll bar. It is invisible. `typical` is how
    /// tall a line may be.
    pub fn element(&self, list: &ListState, typical: impl FnOnce() -> Pixels + 'static) -> AnyElement {
        let (told_for, list) = (self.told_for.clone(), list.clone());
        let tell = move |_, window: &mut Window, _: &mut App| {
            let width = Some(list.viewport_bounds().size.width);
            if told_for.replace(width) != width {
                _ = list.with_uniform_item_height(typical());
                // The list has to measure again what it shows.
                window.on_next_frame(|window, _| window.refresh());
            }
        };
        canvas(tell, |_, (), _, _| {}).absolute().into_any_element()
    }
}
