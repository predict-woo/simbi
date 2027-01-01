//! The link panel: a link's words and where it goes.

use crate::design::{Button, ButtonSize, Field, FieldSize, MenuItem, MenuLabel, MenuSeparator, Popover, TipExt};
use crate::editor::core::{EditKind, Pos, Selection, TITLE};
use crate::editor::link::{LinkRef, link_at, link_at_caret};
use crate::editor::overlays::at;
use crate::editor::view::{Editor, Menu};
use crate::input::{TextField, TextFieldEvent};
use crate::links::{contains_url, is_anchor_input, is_link_input, normalize};
use crate::model::{BlockId, BlockKind};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::ops::Range;

impl Editor {
    pub(crate) fn on_link_field(
        &mut self,
        ev: &TextFieldEvent,
        text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            TextFieldEvent::Submit => self.submit_link(window, cx),
            TextFieldEvent::Cancel => self.close_link_panel(window, cx),
            // Basic mode: Tab / Shift+Tab move between Text and Link.
            TextFieldEvent::Tab | TextFieldEvent::ShiftTab => {
                if let Some(Menu::Link { only_link: false, .. }) = self.menu {
                    let f = if text { &self.link_field } else { &self.link_text_field };
                    let fh = f.read(cx).focus_handle(cx);
                    f.update(cx, |f, cx| f.select_all_text(cx));
                    window.focus(&fh, cx);
                }
                cx.notify();
            }
            _ => cx.notify(),
        }
    }

    pub(crate) fn on_link(&mut self, _: &crate::editor::keymap::Link, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard(window, cx) {
            self.link_from_selection(window, cx);
        }
    }
}

#[derive(Default)]
pub(crate) struct LinkUi {
    /// The link under the pointer.
    pub(crate) target: Option<LinkRef>,
    /// Whether a click on the hovered link would open it with the current keys.
    pub(super) pointing: bool,
    /// The link the hover card is showing.
    pub(crate) card: Option<LinkRef>,
    /// Pointer over the card / its More button / the More menu.
    pub(super) over: [bool; 3],
    /// The card's More menu.
    pub(crate) more: bool,
    /// A pending card change.
    pub(super) pending: Option<(Option<LinkRef>, Task<()>)>,
    pub(super) more_task: Option<Task<()>>,
    /// Counts card appearances (restarts the fade-in).
    pub(super) shown: u64,
    /// The panel's text and link when it opened.
    orig: (String, String),
    /// A plain press on a link: opened on release unless it became a drag.
    pub(crate) click: Option<String>,
    /// Parts of the open toolbar dropdown under the pointer: 0 its button,
    /// 1 the dropdown itself.
    pub(super) tb_over: Vec<usize>,
    pub(super) tb_task: Option<Task<()>>,
}

impl Editor {
    /// Open the link panel on `range` of `block` (`only_link`: the
    /// selection keeps its text, only the URL is asked for).
    pub(crate) fn open_link_panel(
        &mut self,
        block: BlockId,
        range: Range<usize>,
        only_link: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.core.text_of(block) else { return };
        let range = range.start.min(t.len())..range.end.min(t.len());
        let text = t.text[range.clone()].to_string();
        let link = link_at(t, range.start).filter(|(r, _)| r.end >= range.end).map(|(_, l)| l).unwrap_or_default();
        self.hide_link_card(cx);
        self.link_ui.orig = (text.clone(), link.clone());
        // 13pt inputs (the fields are made with the 14pt default).
        for f in [&self.link_text_field, &self.link_field] {
            f.update(cx, |f, _| {
                f.size = 13.;
                f.line_height = 20.;
            });
        }
        self.link_text_field.update(cx, |f, cx| f.set_text(&text, cx));
        self.link_field.update(cx, |f, cx| f.set_text(&link, cx));
        self.menu = Some(Menu::Link { block, range, only_link });
        let field = if !only_link && text.is_empty() {
            &self.link_text_field
        } else if !only_link && text == link {
            self.link_text_field.update(cx, |f, cx| f.select_all_text(cx));
            &self.link_text_field
        } else {
            &self.link_field
        };
        let fh = field.read(cx).focus_handle(cx);
        window.focus(&fh, cx);
        cx.notify();
    }

    /// ⌘K / the toolbar / slash Link: a selection asks for a URL only; a
    /// caret inside or at the end of a link edits it; elsewhere a new link is inserted.
    pub(crate) fn link_from_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (s, e) = self.core.ordered();
        if s.block == TITLE || self.core.is_code(s.block) {
            return;
        }
        self.core.clear_block_sel();
        if s == e {
            let r = self.core.text_of(s.block).and_then(|t| link_at_caret(t, s.offset)).map(|(r, _)| r);
            return match r {
                Some(r) => self.open_link_panel(s.block, r, false, window, cx),
                None => self.open_link_panel(s.block, s.offset..s.offset, false, window, cx),
            };
        }
        let end = if s.block == e.block { e.offset } else { self.core.len_of(s.block) };
        self.open_link_panel(s.block, s.offset..end, true, window, cx);
    }

    pub(crate) fn link_input_ok(&self, cx: &App) -> bool {
        let link = self.link_field.read(cx).text.trim();
        is_link_input(link)
            || is_anchor_input(link)
            || self.keeps_file_link(link)
            || crate::links::link_input(link).is_some()
    }

    /// The heading a `#…` link names: its id, text and anchor.
    fn anchor_heading(&self, link: &str) -> Option<(BlockId, String, String)> {
        let id = crate::markdown::find_heading(&self.core.doc, link)?;
        crate::markdown::heading_anchors(&self.core.doc).into_iter().find(|h| h.0 == id)
    }

    /// Headings of this page matching the `#…` being typed (This page's headings).
    fn anchor_candidates(&self, cx: &App) -> Vec<(BlockId, u8, String, String)> {
        let t = self.link_field.read(cx).text.trim().to_string();
        let Some(q) = t.strip_prefix('#') else { return vec![] };
        let q = q.to_lowercase();
        let level = |id: BlockId| match self.core.block(id).map(|b| &b.kind) {
            Some(BlockKind::Heading { level, .. }) => *level,
            _ => 1,
        };
        crate::markdown::heading_anchors(&self.core.doc)
            .into_iter()
            .filter(|(_, text, slug)| {
                !text.is_empty()
                    && (text.to_lowercase().contains(&q) || slug.contains(&q) || fdl_core::spell::matches(text, &q))
            })
            .take(8)
            .map(|(id, text, slug)| (id, level(id), text, slug))
            .collect()
    }

    fn pick_anchor(&mut self, text: &str, slug: &str, window: &mut Window, cx: &mut Context<Self>) {
        let only_link = matches!(self.menu, Some(Menu::Link { only_link: true, .. }));
        if !only_link && self.link_text_field.read(cx).text.is_empty() {
            self.link_text_field.update(cx, |f, cx| f.set_text(text, cx));
        }
        self.link_field.update(cx, |f, cx| f.set_text(&format!("#{slug}"), cx));
        self.submit_link(window, cx);
    }

    /// A link to a file beside the document stays as written: `./` or `../`
    /// typed, or the one the link already had (a Markdown file's `Report.pdf`),
    /// not made into `http://`.
    fn keeps_file_link(&self, link: &str) -> bool {
        (link.starts_with("./") || link.starts_with("../") || link == self.link_ui.orig.1)
            && fdl_core::store::file_link(link)
    }

    pub(crate) fn submit_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Menu::Link { block, range, only_link }) = self.menu.clone() else { return };
        let link = self.link_field.read(cx).text.trim().to_string();
        let file = self.keeps_file_link(&link);
        let anchor = is_anchor_input(&link);
        // A file or folder on this computer, or another app's link (`external_link`): kept as such, not made into `http://`.
        let outside = (!is_link_input(&link) || crate::links::local_path(&link).is_some())
            .then(|| crate::links::link_input(&link))
            .flatten();
        if !is_link_input(&link) && !file && !anchor && outside.is_none() {
            return;
        }
        // `#…`: a heading of this page, kept by its anchor — the first one
        // offered when what was typed names none; with none offered it stays
        // as typed.
        let heading = if anchor {
            self.anchor_heading(&link)
                .or_else(|| self.anchor_candidates(cx).into_iter().next().map(|(id, _, t, s)| (id, t, s)))
        } else {
            None
        };
        let (orig_text, orig_link) = self.link_ui.orig.clone();
        let mut text = if only_link { orig_text.clone() } else { self.link_text_field.read(cx).text.clone() };
        if text.is_empty() {
            text = heading.as_ref().map_or_else(|| link.clone(), |h| h.1.clone());
        }
        self.close_link_panel(window, cx);
        let url = match (&heading, anchor) {
            (Some(h), _) => format!("#{}", h.2),
            (None, true) => link.clone(),
            _ if file => link.clone(),
            _ if outside.is_some() => outside.clone().unwrap_or_default(),
            _ => normalize(&link),
        };
        if self.core.extra.is_empty() && text == orig_text && (link == orig_link || url == orig_link) {
            return;
        }
        if !file && !anchor && outside.is_none() && !contains_url(&url) {
            return self.toast("Enter a valid link", cx);
        }
        if only_link && !self.core.extra.is_empty() {
            self.core.apply_marks(|m| m.link = Some(url.clone()));
            return self.changed(window, cx);
        }
        self.core.extra.clear();
        self.core.sel = Selection { anchor: Pos::new(block, range.start), head: Pos::new(block, range.end) };
        self.core.checkpoint(EditKind::Other);
        self.core.break_coalescing();
        let end = if text == orig_text {
            range.end
        } else {
            self.core.replace_in_block(block, range.clone(), &text);
            range.start + text.len()
        };
        if let Some(t) = self.core.text_mut(block) {
            t.update_marks(range.start..end, |m| m.link = Some(url.clone()));
        }
        self.core.break_coalescing();
        self.core.sel = Selection::caret(Pos::new(block, end));
        self.changed(window, cx);
    }

    /// Local file… in the link panel: the system's open panel (files and folders); the one picked
    /// becomes the link, named after it when the link has no text yet.
    fn pick_local_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu @ Menu::Link { only_link, .. }) = self.menu.clone() else { return };
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Link".into()),
            extensions: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = prompt.await.ok().and_then(Result::ok).flatten();
            let Some(path) = paths.and_then(|p| p.into_iter().next()) else { return };
            let _ = this.update_in(cx, |e, window, cx| {
                // the open panel took the focus: the link panel comes back as it was
                e.menu = Some(menu);
                if !only_link && e.link_text_field.read(cx).text.is_empty() {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    e.link_text_field.update(cx, |f, cx| f.set_text(&name, cx));
                }
                e.link_field.update(cx, |f, cx| f.set_text(&crate::links::file_url(&path), cx));
                e.submit_link(window, cx);
            });
        })
        .detach();
    }

    pub(crate) fn close_link_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.menu, Some(Menu::Link { .. })) {
            self.menu = None;
        }
        window.focus(&self.focus, cx);
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// The link panel: Text / Link rows, or just the URL, and Confirm.
    pub(crate) fn link_panel(
        &self,
        block: BlockId,
        range: Range<usize>,
        only_link: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (x, bottom) = {
            let cache = self.cache.borrow();
            let l = cache.get(&block)?;
            let p = l.position_for(range.start);
            let rects = l.rects_for(range.clone());
            let bottom = rects.last().map_or(p.y + l.line_height, |r| r.bottom());
            (p.x, bottom)
        };
        self.probed(crate::editor::overlays::Probe::Point(Pos::new(block, range.start)));
        // The input: a small field, ringed while focused.
        let input = |id: &'static str, field: &Entity<TextField>| {
            let focused = field.read(cx).is_focused(window);
            Field::new(id).sized(FieldSize::Sm).focused(focused).w(px(280.)).child(field.clone())
        };
        let label = |t: &'static str| div().h(px(32.)).mr(px(8.)).flex().items_center().child(t);
        let ok = self.link_input_ok(cx);
        let candidates = self.anchor_candidates(cx);
        let button = Button::primary("link-ok")
            .sized(ButtonSize::Sm)
            .label("Confirm")
            .ml(px(16.))
            .min_w(px(72.))
            .disabled(!ok)
            .when(ok, |d| d.on_click(cx.listener(|e, _, window, cx| e.submit_link(window, cx))));
        let rows = if only_link {
            div().child(input("link-url-input", &self.link_field))
        } else {
            div().flex().child(div().flex().flex_col().gap(px(10.)).child(label("Text")).child(label("Link"))).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(input("link-text-input", &self.link_text_field))
                    .child(input("link-url-input", &self.link_field)),
            )
        };
        // Typing `#` offers this page's headings (This page's headings) under the fields.
        let anchors = (!candidates.is_empty()).then(|| {
            let items = candidates.into_iter().enumerate().map(|(i, (_, level, text, slug))| {
                let glyph = if level <= 6 { format!("heading-{level}") } else { "heading".into() };
                let label = text.clone();
                MenuItem::new(SharedString::from(format!("link-anchor-{i}")))
                    .icon(glyph)
                    .label(label)
                    .on_click(cx.listener(move |e, _, window, cx| e.pick_anchor(&text, &slug, window, cx)))
            });
            div()
                .px(px(4.))
                .pb(px(4.))
                .flex()
                .flex_col()
                .child(MenuSeparator::new())
                .child(MenuLabel::new("Headings in this document"))
                .children(items)
        });
        // Local file…: a file or folder on this computer, picked.
        let pick = Some(
            div().px(px(16.)).pb(px(12.)).mt(px(-6.)).flex().child(
                Button::ghost("link-pick")
                    .sized(ButtonSize::Sm)
                    .icon("folder")
                    .label("Local File…")
                    .tip_above("Choose a file or folder", None)
                    .on_click(cx.listener(|e, _, window, cx| e.pick_local_link(window, cx))),
            ),
        );
        let el = Popover::new("link-panel")
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().p(px(16.)).flex().items_end().child(rows).child(button))
            .children(pick)
            .children(anchors);
        Some(at(self.rel(point(x, bottom)), Anchor::TopLeft, el))
    }
}
