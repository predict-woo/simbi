//! What the sidebar looks like.

use std::ops::Range;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Rems,
    Render, Role, StatefulInteractiveElement, Styled as _, Window, div, rems, uniform_list,
};
use simbi_editor::edge_fades;

use super::{Direction, ExtendNext, ExtendPrevious, KEY_CONTEXT, SelectNext, SelectPrevious, Sidebar};
use crate::library::dragging::{DraggedItems, Mark};
use crate::library::rows::{Row, RowKind};

/// The space at the right of the rows, which the scroll bar has to itself.
const GUTTER: Rems = rems(0.875);

impl Sidebar {
    fn render_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The target stays behind when a drag ends elsewhere.
        let mark = self.drop.as_ref().filter(|_| cx.has_active_drag()).map(|target| target.mark);
        range.map(|index| self.render_row(index, mark, window, cx)).collect()
    }

    fn render_row(&self, index: usize, mark: Option<Mark>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let row = &self.rows[index];
        let has_cursor = self.selection.cursor(&self.rows) == Some(index) && self.focus.is_focused(window);
        let is_unfolded = match row.kind {
            RowKind::Folder { is_unfolded } => Some(is_unfolded),
            RowKind::Note | RowKind::File => None,
        };
        let line_color = cx.theme().drag_border;
        let line = |is_above: bool| {
            div()
                .absolute()
                .left(rems(0.5 + row.depth as f32))
                .right(GUTTER)
                .map(|line| if is_above { line.top_0() } else { line.bottom_0() })
                .h_0p5()
                .rounded_full()
                .bg(line_color)
        };
        let item = row.id;
        h_flex()
            .id(("row", index))
            .role(Role::TreeItem)
            .aria_label(row.name.clone())
            .aria_level(row.depth + 1)
            .aria_selected(self.selection.contains(item))
            .when(has_cursor, StatefulInteractiveElement::aria_active_descendant)
            .when_some(is_unfolded, StatefulInteractiveElement::aria_expanded)
            .relative()
            .w_full()
            .h_7()
            .pl_2()
            .pr(GUTTER)
            .child(self.render_item(index, mark == Some(Mark::Into(index)), cx))
            .when(mark == Some(Mark::Above(index)), |row| row.child(line(true)))
            .when(mark == Some(Mark::Below(index)), |row| row.child(line(false)))
            .on_click(cx.listener(move |this, event, window, cx| this.click(index, event, window, cx)))
            .on_drag(DraggedItems, {
                let sidebar = cx.entity();
                move |_, position, _, cx| Self::start_dragging(&sidebar, item, position, cx)
            })
            .context_menu({
                let sidebar = cx.entity();
                move |menu, window, cx| Self::menu_for_items(&sidebar, item, menu, window, cx)
            })
            .into_any_element()
    }

    /// What is visible of a row: its icon and name, on a fill if it is selected.
    fn render_item(&self, index: usize, is_drop_target: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let row = &self.rows[index];
        let is_selected = |index: usize| self.rows.get(index).is_some_and(|row| self.selection.contains(row.id));
        let is_open = self.library.read(cx).open_path() == Some(row.path.as_path());
        let (icon, is_folder) = match row.kind {
            RowKind::Folder { is_unfolded: true } => (Some(IconName::ChevronDown), true),
            RowKind::Folder { is_unfolded: false } => (Some(IconName::ChevronRight), true),
            RowKind::Note => (None, false),
            RowKind::File => (Some(IconName::Paperclip), false),
        };
        let ink = if row.kind == RowKind::File { theme.muted_foreground } else { theme.sidebar_foreground };
        let (hovered, selected, selected_ink) = (theme.accent, theme.sidebar_accent, theme.sidebar_accent_foreground);
        let fill = match () {
            () if is_drop_target => Some(theme.drop_target),
            () if is_selected(index) => Some(selected),
            // It is still on the paper while something else is selected.
            () if is_open => Some(hovered),
            () => None,
        };
        h_flex()
            .id("item")
            .size_full()
            .gap_1()
            .pl(rems(0.25 + row.depth as f32))
            .pr_2()
            .rounded(theme.radius)
            .text_sm()
            .text_color(ink)
            .when(is_folder, |item| item.font_weight(FontWeight::MEDIUM))
            .when(is_selected(index), |item| {
                // Selected rows next to each other are one shape.
                item.text_color(selected_ink)
                    .when(index > 0 && is_selected(index - 1), |item| item.rounded_t_none())
                    .when(is_selected(index + 1), |item| item.rounded_b_none())
            })
            .map(|item| match fill {
                Some(fill) => item.bg(fill),
                None => item.hover(|item| item.bg(hovered)),
            })
            .child(
                div()
                    .flex_shrink_0()
                    .size_4()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(icon.map(|icon| Icon::new(icon).xsmall().text_color(theme.muted_foreground))),
            )
            .child(div().flex_1().min_w_0().child(self.render_name(row, cx)))
    }

    fn render_name(&self, row: &Row, cx: &Context<Self>) -> AnyElement {
        match &self.renaming {
            Some(renaming) if renaming.path == row.path => div()
                .on_action(cx.listener(|this, _: &Escape, window, cx| this.cancel_renaming(window, cx)))
                .child(Input::new(&renaming.name).xsmall())
                .into_any_element(),
            _ => div().truncate().child(row.name.clone()).into_any_element(),
        }
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_root_target = cx.has_active_drag() && self.drop.as_ref().is_some_and(|drop| drop.mark == Mark::Root);
        let list = uniform_list("notes", self.rows.len(), cx.processor(Self::render_rows))
            .track_scroll(&self.scroll)
            .size_full()
            .pb_4();
        v_flex()
            .id("sidebar-list")
            .role(Role::Tree)
            .aria_label("Notes")
            .size_full()
            .track_focus(&self.focus)
            // While a name is edited, the keys are for it.
            .when(self.renaming.is_none(), |list| list.key_context(KEY_CONTEXT))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(Direction::Up, cx)))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(Direction::Down, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrevious, _, cx| this.extend(Direction::Up, cx)))
            .on_action(cx.listener(|this, _: &ExtendNext, _, cx| this.extend(Direction::Down, cx)))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::trash))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_drag_move(cx.listener(|this, event, _, cx| this.drag_moved(event, cx)))
            .on_drop(cx.listener(Self::drop_items))
            .when(is_root_target, |list| list.bg(cx.theme().drop_target))
            .child(list)
            .child(edge_fades(&self.scroll, cx.theme().sidebar))
            .vertical_scrollbar(&self.scroll)
            .context_menu({
                let sidebar = cx.entity();
                move |menu, window, _| Self::menu_for_folder(&sidebar, menu, window)
            })
    }
}
