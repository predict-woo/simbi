//! Floating UI over the page: block handle, slash / "+" menu, block menu,
//! text toolbar with its dropdowns, color panels, link editor, code
//! language picker and the callout emoji picker.

use crate::design::menu::{PAD, ROW_H};
use crate::design::{Field, FieldSize, MenuItem, Popover, color, icon};
use crate::editor::core::Pos;
use crate::editor::menus;
use crate::editor::view::{CtxKind, Editor, Menu};
use crate::model::{BlockId, BlockKind};
use crate::theme;
use gpui::*;

pub(super) const MENU_W: f32 = crate::design::menu_w::MD;

/// Place `el` at `rel` (content-column coordinates), above everything else.
pub(super) fn at(rel: Point<Pixels>, corner: Anchor, el: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(rel)
                    .anchor(corner)
                    .snap_to_window_with_margin(crate::design::menu::place::margin())
                    .child(el),
            )
            .with_priority(crate::design::layer::DOC),
        )
        .into_any_element()
}

pub(super) fn at_beside(menu: Bounds<Pixels>, gap: f32, el: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .child(
            deferred(crate::design::beside(menu, gap, false).position_mode(AnchoredPositionMode::Local).child(el))
                .with_priority(crate::design::layer::DOC),
        )
        .into_any_element()
}

pub(crate) fn kind_icon(k: &BlockKind) -> &'static str {
    match k {
        BlockKind::Text => "type",
        BlockKind::Heading { level, .. } => match level {
            1 => "heading-1",
            2 => "heading-2",
            3 => "heading-3",
            4 => "heading-4",
            5 => "heading-5",
            6 => "heading-6",
            _ => "heading-6",
        },
        BlockKind::Bullet => "list",
        BlockKind::Ordered { .. } => "list-ordered",
        BlockKind::Todo { .. } => "todo",
        BlockKind::Code { .. } => "braces",
        BlockKind::Quote => "quote",
        BlockKind::Callout { .. } => "callout",
        BlockKind::Divider => "divider",
        BlockKind::Image { .. } => "image",
        BlockKind::Table(_) => "table",
        _ => "file-text",
    }
}

/// Handle icon tint, same per-family colours as the slash menu.
pub(crate) fn kind_color(k: &BlockKind) -> Hsla {
    theme::c(match k {
        BlockKind::Bullet | BlockKind::Ordered { .. } | BlockKind::Todo { .. } => menus::INDIGO,
        BlockKind::Code { .. } => menus::GREEN,
        BlockKind::Divider | BlockKind::Callout { .. } => menus::ORANGE,
        BlockKind::Image { .. } => menus::YELLOW,
        BlockKind::Table(_) => menus::TEAL,
        BlockKind::Raw { .. } => menus::NEUTRAL,
        _ => menus::BLUE,
    })
}

pub(super) fn row(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<SharedString>,
    sub: bool,
    open: bool,
) -> MenuItem {
    MenuItem::new(id).icon(icon_name.to_string()).label(label.into()).submenu(sub).open(open)
}

/// A row that wouldn't apply: greyed, no hover.
pub(super) fn row_off(id: impl Into<ElementId>, icon_name: &str, label: impl Into<SharedString>) -> MenuItem {
    MenuItem::new(id).icon(icon_name.to_string()).label(label.into()).disabled(true)
}

/// An attachment's handle menu offers Download on the web, where the file is the browser's to save
/// (on the desktop it is a file already; its toolbar has Download everywhere).
/// Format JSON / Compact JSON in a code block's handle menu: one set to JSON or to plain text.
pub(super) fn menu_json(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { lang, .. } if lang.is_empty() || lang.eq_ignore_ascii_case("json") || lang == fdl_core::lang::PLAIN)
}

/// A layout lookup an overlay depends on; re-checked after paint so an
/// overlay placed from a stale frame is redrawn at the fresh position.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Probe {
    Point(Pos),
    Block(BlockId),
    /// A table bar segment: (table, column bar?, index).
    Bar(BlockId, bool, usize),
    /// An image's box.
    Image(BlockId),
}

impl Editor {
    pub(super) fn probe(&self, p: Probe) -> Option<Bounds<Pixels>> {
        match p {
            Probe::Point(pos) => {
                let cache = self.cache.borrow();
                let l = cache.get(&pos.block)?;
                Some(Bounds::new(l.position_for(pos.offset), size(px(0.), l.line_height)))
            }
            Probe::Block(id) => self.block_bounds.borrow().get(&id).copied(),
            Probe::Bar(t, cols, i) => self.tables.geo.borrow().get(&(t, cols, i)).copied(),
            Probe::Image(id) => self.img.boxes.borrow().get(&id).copied(),
        }
    }

    pub(super) fn probed(&self, p: Probe) -> Option<Bounds<Pixels>> {
        let v = self.probe(p);
        self.probes.borrow_mut().push((p, v));
        v
    }

    pub(super) fn rel(&self, p: Point<Pixels>) -> Point<Pixels> {
        let o = self.content_origin.get();
        point(p.x - o.x, p.y - o.y)
    }

    /// Caret top-left and line height for a position (last frame).
    pub(super) fn point_of(&self, p: Pos) -> Option<(Point<Pixels>, Pixels)> {
        self.probed(Probe::Point(p)).map(|b| (b.origin, b.size.height))
    }

    pub(crate) fn block_rect(&self, id: BlockId) -> Option<Bounds<Pixels>> {
        self.probed(Probe::Block(id))
    }

    pub(super) fn render_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.probes.borrow_mut().clear();
        self.callout_zone.borrow_mut().clear();
        let mut out = vec![];
        if self.read_only {
            // Only the right-click menu's Copy / Select all.
            if let Some(Menu::Ctx { pos, kind: kind @ CtxKind::ReadOnly { .. }, sub }) = self.menu.clone() {
                out.extend(self.ctx_menu(pos, kind, sub, cx))
            }
            return out;
        }
        let menu_el = match self.menu.clone() {
            Some(Menu::Ctx { pos, kind, sub }) => self.ctx_menu(pos, kind, sub, cx),
            Some(Menu::OrderedNumber { block, pos, edit, depth }) => {
                self.ordered_number_menu(block, pos, edit, depth, cx)
            }
            Some(Menu::Block { block, sub }) => self.block_menu(block, sub, cx),
            Some(Menu::Link { block, range, only_link }) => self.link_panel(block, range, only_link, window, cx),
            Some(Menu::Equation { block, offset }) => self.equation_editor(block, offset, window, cx),
            Some(Menu::Lang { block, selected }) => self.lang_menu(block, selected, cx),
            Some(Menu::Emoji { target, selected }) => self.emoji_picker(target, selected, window, cx),
            Some(Menu::Prop { key }) => self.prop_menu(&key, cx),
            Some(Menu::PropDate { key, month }) => self.prop_date_menu(&key, month, cx),
            _ => None,
        };
        out.extend(menu_el);
        // After the handle menu: Add below's panel sits on top of it.
        out.extend(self.slash_menu(window, cx));
        out.extend(self.mention_panel(window, cx));
        out.extend(self.brush_pointer(window));
        if let Some(t) = self.toolbar(window, cx) {
            out.push(t);
        }
        out.extend(self.table_toolbar(window, cx));
        out.extend(self.image_toolbar(window, cx));
        out.extend(self.link_card(window, cx));
        out
    }

    fn lang_menu(&self, block: BlockId, selected: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = self.block_rect(block)?;
        let current = match self.core.kind_of(block) {
            Some(BlockKind::Code { lang, .. }) => lang.clone(),
            _ => String::new(),
        };
        let q = self.lang_field.read(cx).query().into_owned();
        let langs = menus::filter_languages(&q);
        let lang_scroll = crate::design::scroll::handle("lang-list");
        let mut list = crate::design::scroll::make_room(
            div().id("lang-list").max_h(px(288.)).overflow_y_scroll().track_scroll(&lang_scroll).flex().flex_col(),
            "lang-list",
            PAD,
        );
        for (i, l) in langs.iter().enumerate() {
            let l: &'static str = l;
            let is_cur = current.eq_ignore_ascii_case(l);
            list =
                list.child(MenuItem::new(("lang", i)).label(l).checked(is_cur).selected(i == selected).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |e, _, window, cx| {
                        cx.stop_propagation();
                        e.set_lang(block, l, window, cx);
                    }),
                ));
        }
        if langs.is_empty() {
            list = list.child(
                div()
                    .h(px(ROW_H))
                    .px(px(PAD + 8.))
                    .flex()
                    .items_center()
                    .text_color(color::muted_foreground())
                    .child("No matches"),
            );
        }
        let el = Popover::new("lang-menu")
            .menu()
            .w(px(240.) + crate::design::scroll::room("lang-list", PAD))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Field::new("lang-search")
                    .sized(FieldSize::Sm)
                    .mx(px(PAD))
                    .mb(px(6.))
                    .child(icon("search", 14., color::muted_foreground()))
                    .child(self.lang_field.clone()),
            )
            .child(list.child(crate::design::scroll::bar("lang-list", &lang_scroll, 0.)));
        // Hung from the language button as drawn, above it when the list wouldn't fit below.
        let btn = self.lang_btns.borrow().get(&block).copied();
        let btn =
            btn.unwrap_or_else(|| Bounds::new(point(b.right() - px(267.), b.top() + px(6.)), size(px(80.), px(24.))));
        let h = 2. * PAD + 38. + (langs.len().max(1) as f32 * ROW_H).min(288.);
        let (pos, corner) = crate::design::hang(btn, Some(h));
        Some(at(self.rel(pos), corner, el))
    }
}

#[cfg(test)]
mod tests {

    use crate::design::toolbar::toolbar_layout;
    use crate::editor::toolbar::Tool::*;
    use crate::editor::toolbar::{Tool, bar_left, toolbar_items};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_narrow_pane_folds_the_toolbar_into_more() {
        let at = |room: f32| {
            let (v, folded) = toolbar_items(room);
            let w = toolbar_layout(&v.iter().map(|i| i.1).collect::<Vec<_>>()).1;
            (v.into_iter().map(|i| i.0).collect::<Vec<Tool>>(), folded, w)
        };
        let (all, none, full) = at(2000.);
        assert_eq!(all, [Turn, Rule, Bold, Strike, Italic, Underline, Link, Code, Equation, Brush, Rule, More]);
        assert!(none.is_empty());
        assert_eq!(at(full).0, all, "just enough");
        assert_eq!(at(full - 1.).1, [Brush], "one point short: one goes");
        // every width down to the least: it fits, nothing is lost, no rule at an end or beside another
        let least = at(0.).2;
        let mut gone: Vec<Tool> = vec![];
        for room in ((least.ceil() as i32)..700).rev() {
            let (v, folded, w) = at(room as f32);
            assert!(w <= room as f32, "{w} in {room}");
            let mut both: Vec<Tool> = v.iter().chain(&folded).copied().filter(|t| *t != Rule).collect();
            both.sort_by_key(|t| all.iter().position(|a| a == t));
            assert_eq!(both, all.iter().copied().filter(|t| *t != Rule).collect::<Vec<_>>());
            assert!(v[0] == Turn && v.last() == Some(&More) && v.windows(2).all(|p| p != [Rule, Rule]), "{v:?}");
            assert!(gone.iter().all(|t| folded.contains(t)), "narrower never brings one back");
            gone = folded;
        }
        for room in [-50., f32::NEG_INFINITY] {
            assert_eq!(toolbar_items(room).1, gone, "{room}");
        }
    }

    #[test]
    fn a_bar_stays_in_its_own_pane() {
        let pane = |x: f32, w: f32| Bounds::new(point(px(x), px(40.)), size(px(w), px(600.)));
        let left = |at: f32, w: f32, p| f32::from(bar_left(px(at), px(w), p, px(8.)));
        // the pane to the right of a split: over the words, not over the pane on the left
        assert_eq!(left(1100., 500., pane(700., 700.)), 850.);
        assert_eq!(left(720., 500., pane(700., 700.)), 708., "the pane's left edge");
        assert_eq!(left(1390., 500., pane(700., 700.)), 892., "and its right one");
        assert_eq!(left(1000., 900., pane(700., 700.)), 708., "wider than the pane: from its left");
        // one pane from the window's edge, as before
        assert_eq!(left(10., 500., pane(0., 700.)), 8.);
    }
}
