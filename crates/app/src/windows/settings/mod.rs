//! The settings. They are the controls for `settings.json`, which can also be edited by hand.

mod codex;
mod general;
mod page;
mod recording;
#[cfg(test)]
mod tests;
mod writing;

use std::iter;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, point, px, rems, size, text,
};

use super::{Shape, Subject, frame, show, title_bar};
use crate::app::Simbi;
use crate::codex::Codex;
use crate::ui::Banner;
use page::{Group, Page};

pub fn show_settings(cx: &mut App) {
    let shape = Shape::new("Settings", size(px(760.), px(600.)), size(px(620.), px(420.)));
    show(Subject::Settings, shape, cx, |_, cx| cx.new(SettingsWindow::new));
}

struct SettingsWindow {
    /// Where in [`pages`] the user is.
    place: Place,
    scroll: ScrollHandle,
    /// How far the page was scrolled when `place` was last right.
    seen_offset: Pixels,
    _subscriptions: [Subscription; 4],
}

/// A page, or one of its groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Place {
    page: usize,
    group: Option<usize>,
}

fn pages(cx: &App) -> Vec<Page> {
    vec![general::page(cx), writing::page(), recording::page(cx), codex::page(cx)]
}

impl SettingsWindow {
    fn new(cx: &mut Context<Self>) -> Self {
        let Simbi { settings, codex, sound, updates, .. } = Simbi::global(cx).clone();
        codex.update(cx, Codex::load_models);
        let subscriptions = [
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe(&updates, |_, _, cx| cx.notify()),
            cx.observe(&sound.microphones, |_, _, cx| cx.notify()),
            cx.observe(&codex, |_, codex, cx| {
                // The user may have signed in just now.
                codex.update(cx, Codex::load_models);
                cx.notify();
            }),
        ];
        Self {
            place: Place::default(),
            scroll: ScrollHandle::new(),
            seen_offset: Pixels::ZERO,
            _subscriptions: subscriptions,
        }
    }

    fn go_to(&mut self, place: Place, cx: &mut Context<Self>) {
        if place.group.is_none() || place.page != self.place.page {
            self.scroll.set_offset(point(px(0.), px(0.)));
            self.seen_offset = Pixels::ZERO;
        }
        if let Some(group) = place.group {
            self.scroll.scroll_to_top_of_item(group);
        }
        self.place = place;
        cx.notify();
    }

    /// Marks the group the user has scrolled to, like a table of contents.
    fn follow_scrolling(&mut self, groups: usize) {
        let (offset, end) = (self.scroll.offset().y, -self.scroll.max_offset().y);
        if offset != self.seen_offset {
            self.seen_offset = offset;
            self.place.group = Some(group_at(self.scroll.top_item(), offset <= end, groups, self.place.group));
        }
    }

    /// The pages with their groups. They are all one list, so that one number spaces them.
    fn render_contents(&self, pages: &[Page], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = |title: &'static str, place: Place, is_marked: bool| {
            let go = cx.listener(move |this, _, _, cx| this.go_to(place, cx));
            SidebarMenuItem::new(title).active(is_marked).on_click(go)
        };
        let rows = pages.iter().enumerate().flat_map(|(index, page)| {
            // A page that is a single group needs no entry for it.
            let groups = if page.groups.len() > 1 { page.groups.as_slice() } else { &[] };
            let is_marked = self.place.page == index && (groups.is_empty() || self.place.group.is_none());
            let title = row(page.title, Place { page: index, group: None }, is_marked).icon(page.icon);
            let groups = groups.iter().enumerate().map(move |(group, Group { title, .. })| {
                let place = Place { page: index, group: Some(group) };
                // In line with the title of the page, which has an icon before it.
                row(title, place, self.place == place).pl(rems(1.875))
            });
            iter::once(title).chain(groups)
        });
        Sidebar::new("settings-contents")
            .w(rems(12.))
            .collapsible(false)
            .child(SidebarMenu::new().gap_1().children(rows.collect::<Vec<_>>()))
    }

    fn render_page(&self, page: Page, cx: &App) -> impl IntoElement + use<> {
        let title = div().p_4().border_b_1().border_color(cx.theme().border).child(text!(page.title));
        let groups = v_flex()
            .id(page.title)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p_4()
            .gap_8()
            .children(page.groups);
        let groups = div().relative().flex_1().min_h_0().child(groups).vertical_scrollbar(&self.scroll);
        v_flex().flex_1().min_w_0().h_full().child(title).child(groups)
    }
}

/// The group to mark when `top` is the first one that shows. The last ones can't get to the top,
/// so at the end the one that was `chosen` counts, or else the very last.
fn group_at(top: usize, is_at_end: bool, groups: usize, chosen: Option<usize>) -> usize {
    if is_at_end { chosen.filter(|group| *group > top).unwrap_or(groups.saturating_sub(1)) } else { top }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_unreadable = Simbi::global(cx).settings.read(cx).is_unreadable();
        let trouble = is_unreadable.then(|| {
            div().px_4().pb_2().child(Banner::new(
                "The file settings.json has a mistake in it, so changes here aren't saved. Correct it, or delete it to \
                 start over.",
            ))
        });
        let mut pages = pages(cx);
        self.follow_scrolling(pages[self.place.page].groups.len());
        let contents = self.render_contents(&pages, cx);
        let page = self.render_page(pages.swap_remove(self.place.page), cx);
        frame("settings", window, cx)
            .child(title_bar("Settings", cx))
            .children(trouble)
            .child(h_flex().flex_1().min_h_0().items_start().child(contents).child(page))
    }
}
