//! The "@" panel: a link to another page, picked by its title.

use super::core::{EditKind, Pos, Selection, TITLE};
use super::overlays::at;
use super::view::Editor;
use crate::design::ui_text;
use crate::design::{MenuItem, Popover, color};
use crate::links::relative_link;
use crate::model::BlockId;
use crate::theme::Theme;
use gpui::*;
use std::path::PathBuf;

/// A page the "@" panel offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkTarget {
    pub title: String,
    /// Where the page is, such as its folder. Shown faintly beside the title.
    pub place: String,
    /// Its file, which the link leads to.
    pub file: PathBuf,
}

/// The open panel: `trigger` is the byte offset of the "@", the query is `text[start..caret]`.
#[derive(Clone, Debug)]
pub(crate) struct Mention {
    block: BlockId,
    trigger: usize,
    start: usize,
    selected: usize,
}

const MOST_RESULTS: usize = 20;

impl Editor {
    /// Opens the panel after a typed "@", if there is anything to link to.
    pub(super) fn maybe_open_mention(&mut self, trigger_len: usize, cx: &App) {
        let h = self.core.sel.head;
        if h.block == TITLE || self.core.is_code(h.block) || h.offset < trigger_len {
            return;
        }
        if !self.core.kind_of(h.block).is_some_and(|k| k.has_text()) {
            return;
        }
        self.link_targets = self.options.link_targets.as_ref().map(|targets| targets(cx)).unwrap_or_default();
        if self.link_targets.is_empty() {
            return;
        }
        self.mention = Some(Mention { block: h.block, trigger: h.offset - trigger_len, start: h.offset, selected: 0 });
        self.mention_scroll.set_offset(Point::default());
    }

    pub(super) fn sync_mention(&mut self) {
        let Some(m) = self.mention.clone() else { return };
        let sel = self.core.sel;
        let text = self.core.text_of(m.block).map(|t| t.text.clone()).unwrap_or_default();
        let query = text.get(m.start..sel.head.offset.max(m.start)).unwrap_or("");
        let close = !sel.is_collapsed()
            || self.core.in_block_mode()
            || sel.head.block != m.block
            || sel.head.offset < m.start
            || sel.head.offset > text.len()
            || !matches!(text.get(m.trigger..m.start), Some("@") | Some("＠"))
            || query.contains('\n')
            || query.chars().count() > 40
            || (query.ends_with(' ') && self.mention_results().is_empty());
        if close {
            self.mention = None;
            return;
        }
        let n = self.mention_results().len();
        if let Some(m) = &mut self.mention {
            m.selected = m.selected.min(n.saturating_sub(1));
        }
    }

    fn mention_query(&self) -> String {
        let Some(m) = &self.mention else { return String::new() };
        let text = self.core.text_of(m.block).map(|t| t.text.as_str()).unwrap_or("");
        text.get(m.start..self.core.sel.head.offset).unwrap_or("").trim().to_string()
    }

    /// The pages whose title has the query in it, in the order the app gave them.
    fn mention_results(&self) -> Vec<LinkTarget> {
        let q = self.mention_query().to_lowercase();
        let found = self.link_targets.iter().filter(|t| t.title.to_lowercase().contains(&q));
        found.take(MOST_RESULTS).cloned().collect()
    }

    /// Keys while the @ panel is open. Returns true when consumed.
    pub(super) fn mention_key(
        &mut self,
        up: Option<bool>,
        enter: bool,
        close: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(m) = self.mention.clone() else { return false };
        if close {
            self.mention = None;
            cx.notify();
            return true;
        }
        let results = self.mention_results();
        if let Some(up) = up {
            let n = results.len().max(1);
            let v = if up { (m.selected + n - 1) % n } else { (m.selected + 1) % n };
            if let Some(m) = &mut self.mention {
                m.selected = v;
            }
            self.mention_scroll.scroll_to_item(v);
            cx.notify();
            return true;
        }
        if enter {
            match results.get(m.selected) {
                Some(target) => self.pick_mention(target, window, cx),
                None => self.mention = None,
            }
            cx.notify();
            return true;
        }
        false
    }

    /// Writes a link over the "@" and the query.
    fn pick_mention(&mut self, target: &LinkTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mention.take() else { return };
        let typed = m.trigger..self.core.sel.head.offset;
        self.core.checkpoint(EditKind::Other);
        self.core.break_coalescing();
        self.core.replace_in_block(m.block, typed, &target.title);
        let end = m.trigger + target.title.len();
        let url = relative_link(&self.folder, &target.file);
        if let Some(text) = self.core.text_mut(m.block) {
            text.update_marks(m.trigger..end, |marks| marks.link = Some(url.clone()));
        }
        self.core.break_coalescing();
        self.core.sel = Selection::caret(Pos::new(m.block, end));
        self.changed(window, cx);
    }

    /// One compact row per page: a glyph, the title and, faint at the right, where it is.
    pub(super) fn mention_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.mention.as_ref()?;
        let (p, lh) = self.point_of(Pos::new(m.block, m.trigger))?;
        let q = self.mention_query();
        let results = self.mention_results();
        let pad = crate::design::menu::PAD;
        let mut list = crate::design::scroll::make_room(
            div()
                .id("mention-list")
                .max_h(px(366.))
                .overflow_y_scroll()
                .track_scroll(&self.mention_scroll)
                .py(px(pad))
                .flex()
                .flex_col(),
            "mention-list",
            pad,
        )
        .child(crate::design::scroll::bar("mention-list", &self.mention_scroll, crate::design::geo().menu_r));
        if results.is_empty() {
            list = list.child(
                div()
                    .p(px(16.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(Theme::text_caption())
                    .child(ui_text("No results. Try another search term.")),
            );
        }
        for (k, d) in results.into_iter().enumerate() {
            let title = d.title.clone();
            let mut runs = vec![];
            let lower = title.to_lowercase();
            if let Some(at) = (!q.is_empty())
                .then(|| lower.find(&q.to_lowercase()))
                .flatten()
                .filter(|&a| title.is_char_boundary(a) && title.is_char_boundary(a + q.len()))
            {
                runs.push((0..at, Theme::text()));
                runs.push((at..at + q.len(), Theme::primary_500()));
                runs.push((at + q.len()..title.len(), Theme::text()));
            } else {
                runs.push((0..title.len(), Theme::text()));
            }
            let font = window.text_style().font();
            let hl: Vec<TextRun> = runs
                .into_iter()
                .filter(|(r, _)| !r.is_empty())
                .map(|(r, c)| TextRun {
                    len: r.len(),
                    font: font.clone(),
                    color: c,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                })
                .collect();
            let avatar = crate::design::icon("doc", 16., color::muted_foreground());
            let place = d.place.clone();
            let pick = d.clone();
            list = list.child(
                MenuItem::new(("mention", k))
                    .selected(k == m.selected)
                    .leading(avatar)
                    .on_mouse_move(cx.listener(move |e, _: &MouseMoveEvent, _, cx| {
                        if let Some(m) = &mut e.mention
                            && m.selected != k
                        {
                            m.selected = k;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |e, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            e.pick_mention(&pick, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_shrink_0()
                                    .max_w(px(200.))
                                    .text_size(px(13.))
                                    .line_height(px(20.))
                                    .text_color(Theme::text())
                                    .truncate()
                                    .child(StyledText::new(title).with_runs(hl)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .justify_end()
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .text_color(color::muted_foreground())
                                    .child(div().min_w_0().truncate().child(ui_text(place))),
                            ),
                    ),
            );
        }
        let el = Popover::new("mention-box")
            .w(px(320.) + crate::design::scroll::room("mention-list", pad))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(list);
        let vh = f32::from(window.viewport_size().height);
        let below = point(p.x, p.y + lh);
        Some(if vh - f32::from(below.y) < 380. {
            at(self.rel(p), Anchor::BottomLeft, el)
        } else {
            at(self.rel(below), Anchor::TopLeft, el)
        })
    }
}
