//! What floats over the text, and where.

use gpui_kit::{component::ActiveTheme as _, prelude::*, *};

use super::Editor;

/// There is one popup at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Popup {
    InsertMenu,
    LinkForm,
    FormatBar,
}

const DISTANCE: Pixels = px(6.);
const WINDOW_MARGIN: Pixels = px(8.);

impl Editor {
    fn popup(&self, window: &Window) -> Option<Popup> {
        if self.read_only {
            None
        } else if self.link_form.is_some() {
            Some(Popup::LinkForm)
        } else if self.insert_menu.is_some() {
            Some(Popup::InsertMenu)
        } else {
            self.shows_format_bar(window).then_some(Popup::FormatBar)
        }
    }

    pub(super) fn render_popup(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let popup = self.popup(window)?;
        let content = match popup {
            Popup::InsertMenu => self.render_insert_menu(cx),
            Popup::LinkForm => self.render_link_form(cx),
            Popup::FormatBar => Some(self.render_format_bar(cx)),
        }?;
        let theme = cx.theme();
        let mut panel = div()
            .occlude()
            .cursor_default()
            .p_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_lg()
            .child(content)
            .into_any_element();
        let editor = cx.entity();
        // Deferred, so that the text it belongs to has been laid out by then.
        Some(deferred(canvas(
            move |_, window, cx| {
                let anchor = editor.read(cx).anchor_of(popup)?;
                let size = panel.layout_as_root(AvailableSpace::min_size(), window, cx);
                panel.prepaint_at(place(size, anchor, popup, window.viewport_size()), window, cx);
                Some(panel)
            },
            |_, panel, window, cx| {
                if let Some(mut panel) = panel {
                    panel.paint(window, cx);
                }
            },
        )))
    }

    fn anchor_of(&self, popup: Popup) -> Option<Bounds<Pixels>> {
        match popup {
            Popup::InsertMenu => self.caret_bounds(),
            Popup::LinkForm | Popup::FormatBar => self.selection_bounds(),
        }
    }

    /// The first visible row of the selection.
    fn selection_bounds(&self) -> Option<Bounds<Pixels>> {
        let units = self.units();
        let layouts = self.layouts.borrow();
        units.iter().find_map(|unit| {
            let range = self.core.range_in(unit.id, &units).filter(|range| !range.is_empty())?;
            layouts.get(&unit.id)?.boxes(&range).first().copied()
        })
    }
}

/// Next to its text: the format bar above it and the others below, or on the
/// other side where the window has no room.
fn place(size: Size<Pixels>, anchor: Bounds<Pixels>, popup: Popup, window: Size<Pixels>) -> Point<Pixels> {
    let above = anchor.top() - DISTANCE - size.height;
    let below = anchor.bottom() + DISTANCE;
    let lowest = window.height - WINDOW_MARGIN - size.height;
    let y = match popup {
        Popup::FormatBar if above >= WINDOW_MARGIN => above,
        Popup::FormatBar => below,
        _ if below > lowest && above >= WINDOW_MARGIN => above,
        _ => below,
    };
    let rightmost = window.width - WINDOW_MARGIN - size.width;
    point(anchor.left().min(rightmost).max(WINDOW_MARGIN), y.min(lowest).max(WINDOW_MARGIN))
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Bounds, point, px, size};

    use super::{Popup, place};

    #[test]
    fn a_popup_stays_in_the_window_and_off_its_text() {
        let window = size(px(400.), px(300.));
        let menu = size(px(200.), px(100.));
        let text = |x: f32, y: f32| Bounds::new(point(px(x), px(y)), size(px(40.), px(20.)));
        let at = |anchor, popup| place(menu, anchor, popup, window);

        assert_eq!(at(text(50., 100.), Popup::InsertMenu), point(px(50.), px(126.)), "below");
        assert_eq!(at(text(50., 250.), Popup::InsertMenu), point(px(50.), px(144.)), "no room below");
        assert_eq!(at(text(50., 150.), Popup::FormatBar), point(px(50.), px(44.)), "above");
        assert_eq!(at(text(50., 20.), Popup::FormatBar), point(px(50.), px(46.)), "no room above");
        assert_eq!(at(text(350., 100.), Popup::LinkForm), point(px(192.), px(126.)), "at the right edge");
    }
}
