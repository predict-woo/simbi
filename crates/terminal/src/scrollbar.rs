//! A thin scrollbar over the right edge of the terminal, shown while the scrollback is being looked at.

use gpui_kit::{Bounds, Pixels, point, px, size};
use libghostty_vt::terminal::Scrollbar as ScrollPosition;

const WIDTH: Pixels = px(5.);
const MARGIN: Pixels = px(2.);
/// Short enough to say that there is a lot of scrollback, long enough to grab.
const SHORTEST_THUMB: Pixels = px(24.);
/// How close to the right edge the pointer has to be to grab the scrollbar.
const REACH: Pixels = px(12.);

/// The scrollbar of a terminal that has something to scroll.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Scrollbar {
    position: ScrollPosition,
    area: Bounds<Pixels>,
}

impl Scrollbar {
    pub fn new(position: ScrollPosition, area: Bounds<Pixels>) -> Self {
        Self { position, area }
    }

    /// Whether the visible rows are not the last ones.
    pub fn is_scrolled_up(&self) -> bool {
        self.position.offset < self.last_offset()
    }

    pub fn thumb(&self) -> Bounds<Pixels> {
        let travelled =
            if self.last_offset() == 0 { 1. } else { self.position.offset as f32 / self.last_offset() as f32 };
        let origin = point(self.area.right() - WIDTH - MARGIN, self.area.top() + self.travel() * travelled);
        Bounds::new(origin, size(WIDTH, self.thumb_height()))
    }

    /// Whether a point is where the scrollbar can be grabbed.
    pub fn reaches(&self, position: gpui_kit::Point<Pixels>) -> bool {
        self.area.contains(&position) && position.x >= self.area.right() - REACH
    }

    /// The first visible row that puts the top of the thumb at `top`.
    pub fn row_at(&self, top: Pixels) -> u64 {
        if self.travel() <= px(0.) {
            return self.last_offset();
        }
        let travelled = ((top - self.area.top()) / self.travel()).clamp(0., 1.);
        (travelled * self.last_offset() as f32).round() as u64
    }

    fn last_offset(&self) -> u64 {
        self.position.total.saturating_sub(self.position.len)
    }

    fn thumb_height(&self) -> Pixels {
        let visible = self.position.len as f32 / self.position.total.max(1) as f32;
        (self.area.size.height * visible).max(SHORTEST_THUMB).min(self.area.size.height)
    }

    /// How far the thumb can move.
    fn travel(&self) -> Pixels {
        self.area.size.height - self.thumb_height()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrollbar(offset: u64) -> Scrollbar {
        let position = ScrollPosition { total: 1000, offset, len: 20 };
        Scrollbar::new(position, Bounds::new(point(px(10.), px(50.)), size(px(300.), px(400.))))
    }

    #[test]
    fn the_thumb_reaches_both_ends() {
        assert_eq!(scrollbar(0).thumb().top(), px(50.));
        assert_eq!(scrollbar(980).thumb().bottom(), px(450.));
        assert!(scrollbar(979).is_scrolled_up() && !scrollbar(980).is_scrolled_up());
    }

    #[test]
    fn dragging_the_thumb_to_where_it_is_does_not_scroll() {
        for offset in [0, 1, 490, 979, 980] {
            let scrollbar = scrollbar(offset);
            assert_eq!(scrollbar.row_at(scrollbar.thumb().top()), offset);
        }
        assert_eq!(scrollbar(5).row_at(px(-1000.)), 0);
        assert_eq!(scrollbar(5).row_at(px(5000.)), 980);
    }
}
