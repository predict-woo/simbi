//! How a page that scrolls ends at its edges.

use gpui_kit::component::scroll::ScrollbarHandle;
use gpui_kit::*;

/// How far from an edge the page starts to fade.
pub const FADE_REACH: Rems = rems(2.);

/// What to draw over a page that scrolls, and under its scroll bar: wherever there is more of it
/// beyond an edge, it fades into `background` instead of being cut off.
pub fn edge_fades(scroll: &(impl ScrollbarHandle + Clone), background: Hsla) -> AnyElement {
    let scroll = scroll.clone();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let reach = FADE_REACH.to_pixels(window.rem_size());
            let area = size(bounds.size.width, reach.min(bounds.size.height));
            let top = Bounds::new(bounds.origin, area);
            let bottom = Bounds::new(point(bounds.left(), bounds.bottom() - area.height), area);
            let (above, below) = hidden(&scroll);
            for (edge, hidden, angle) in [(top, above, 180.), (bottom, below, 0.)] {
                let strength = strength(hidden, reach);
                if strength > 0. {
                    let (edge_color, page_color) = (background.opacity(strength), background.opacity(0.));
                    let fade =
                        linear_gradient(angle, linear_color_stop(edge_color, 0.), linear_color_stop(page_color, 1.));
                    window.paint_quad(fill(edge, fade));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// How much of the page is above what shows of it, and how much is below.
fn hidden(scroll: &impl ScrollbarHandle) -> (Pixels, Pixels) {
    let above = -scroll.offset().y;
    (above, scroll.content_size().height - scroll.viewport_bounds().size.height - above)
}

/// Comes with the first bit that is hidden, rather than all at once.
fn strength(hidden: Pixels, reach: Pixels) -> f32 {
    (hidden / reach).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, Pixels, Point, Size, point, px, size};

    use super::{ScrollbarHandle, hidden, strength};

    /// A page of 1000 in a window of 400.
    struct Page {
        scrolled: Pixels,
    }

    impl ScrollbarHandle for Page {
        fn viewport_bounds(&self) -> Bounds<Pixels> {
            Bounds::new(Point::default(), size(px(300.), px(400.)))
        }

        fn offset(&self) -> Point<Pixels> {
            point(px(0.), -self.scrolled)
        }

        fn set_offset(&self, _: Point<Pixels>) {}

        fn content_size(&self) -> Size<Pixels> {
            size(px(300.), px(1000.))
        }
    }

    #[test]
    fn an_edge_fades_only_if_something_is_beyond_it() {
        let fades = |scrolled| {
            let (above, below) = hidden(&Page { scrolled: px(scrolled) });
            (strength(above, px(28.)), strength(below, px(28.)))
        };
        assert_eq!(fades(0.), (0., 1.));
        assert_eq!(fades(300.), (1., 1.));
        assert_eq!(fades(600.), (1., 0.));
        // Pulled beyond its start.
        assert_eq!(fades(-50.), (0., 1.));
        assert_eq!(fades(14.).0, 0.5);
    }
}
