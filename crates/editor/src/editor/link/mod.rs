//! Links: the URL rules, the link panel, the hover card
//! with its More menu, and opening links on click.
mod card;
pub(super) mod panel;

use crate::design::ToastTone;
use crate::editor::core::TITLE;
use crate::editor::view::Editor;
use crate::links::{NOTE_SCHEME, is_link_input, link_input, normalize, open};
use crate::model::{BlockId, RichText};
use gpui::*;
use std::ops::Range;

/// Whether a click on `url` is for the app to answer: a file, a note, a path. A web page or a
/// heading of this page is not.
fn is_local(url: &str) -> bool {
    let relative = url.starts_with(NOTE_SCHEME)
        || crate::paste::relative_link(url) && !url.starts_with("www.") && !url.starts_with('#');
    relative || crate::links::local_path(url).is_some() || crate::links::app_scheme(url).is_some()
}

/// Ordinary paste over selected words: they become the link, with their other marks kept.
pub(crate) fn paste_url(core: &mut crate::editor::core::Core, text: &str) -> bool {
    if core.sel.is_collapsed() || core.in_block_mode() || core.cell_sel.is_some() {
        return false;
    }
    let url = text.trim();
    let url = if is_link_input(url) {
        normalize(url)
    } else if url.contains("://")
        && let Some(u) = link_input(url)
    {
        u
    } else {
        return false;
    };
    let (start, end) = core.ordered();
    if start.block == TITLE || core.is_code(start.block) || core.is_code(end.block) {
        return false;
    }
    core.apply_marks(|m| {
        if m.inline.is_none() {
            m.link = Some(url.clone())
        }
    });
    true
}

/// The link around `offset` (adjacent runs with the same URL merge).
pub(crate) fn link_at(t: &RichText, offset: usize) -> Option<(Range<usize>, String)> {
    let mut cur: Option<(Range<usize>, String)> = None;
    for (r, m) in t.spans() {
        let joins = matches!((&cur, &m.link), (Some((cr, u)), Some(l)) if cr.end == r.start && u == l);
        if joins {
            cur.as_mut().unwrap().0.end = r.end;
            continue;
        }
        if cur.as_ref().is_some_and(|(cr, _)| cr.contains(&offset)) {
            break;
        }
        cur = m.link.clone().map(|l| (r, l));
    }
    cur.filter(|(r, _)| r.contains(&offset))
}

fn link_at_caret(t: &RichText, offset: usize) -> Option<(Range<usize>, String)> {
    link_at(t, offset).or_else(|| link_at(t, offset.checked_sub(1)?))
}

type LinkRef = (BlockId, Range<usize>);

fn opens_link(m: &Modifiers) -> bool {
    !m.shift
}

impl Editor {
    /// The link at window point `p` (only over its glyphs).
    pub(crate) fn link_under(&self, p: Point<Pixels>) -> Option<LinkRef> {
        let cache = self.cache.borrow();
        for (id, l) in cache.iter() {
            if !l.bounds.contains(&p) {
                continue;
            }
            let Some(t) = self.core.text_of(*id) else { continue };
            for (r, m) in t.spans() {
                if m.link.is_some() && l.rects_for(r.clone()).iter().any(|b| b.contains(&p)) {
                    return link_at(t, r.start).map(|(r, _)| (*id, r));
                }
            }
        }
        None
    }

    /// Pointer moved over the page (no button pressed).
    pub(crate) fn link_hover(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let target = self.link_under(ev.position).filter(|(b, _)| *b != TITLE);
        if target != self.link_ui.target {
            self.link_ui.target = target;
            cx.notify();
        }
        self.link_modifiers(&ev.modifiers, cx);
        self.sync_card(cx);
    }

    pub(crate) fn link_modifiers(&mut self, modifiers: &Modifiers, cx: &mut Context<Self>) {
        let pointing = self.link_ui.target.is_some() && opens_link(modifiers);
        if self.link_ui.pointing != pointing {
            self.link_ui.pointing = pointing;
            cx.notify();
        }
    }

    pub(crate) fn link_press(&mut self, ev: &MouseDownEvent) {
        // The caret can land just past the last glyph of the link.
        if let Some(link) = self.link_under(ev.position)
            && opens_link(&ev.modifiers)
        {
            self.link_ui.click = self.link_url(&link);
        }
    }

    pub(crate) fn link_release(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.link_ui.click.take()
            && self.core.sel.is_collapsed()
        {
            if url.starts_with('#') {
                // `#heading`: a heading of this page, reached like the outline does.
                match crate::markdown::find_heading(&self.core.doc, &url) {
                    Some(id) => self.go_to_heading(id, cx),
                    None => self.toast("Heading not found", cx),
                }
            } else if is_local(&url) {
                cx.emit(crate::editor::view::EditorEvent::FollowLink(url));
            } else if !open(cx, &url) {
                self.toast_kind(ToastTone::Info, "This kind of link can't be opened directly", cx);
            }
        }
    }

    /// Window rects of the link under the pointer (pointer cursor).
    pub(crate) fn pointer_rects(&self) -> Vec<Bounds<Pixels>> {
        if self.dragging {
            return vec![];
        }
        let Some((b, r)) = self.link_ui.target.as_ref().filter(|_| self.link_ui.pointing) else { return vec![] };
        self.cache.borrow().get(b).map(|l| l.rects_for(r.clone())).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{link_at, link_at_caret};
    use crate::editor::view::Editor;
    use crate::links::{contains_url, is_link_input, normalize};
    use crate::model::{Marks, RichText};

    #[gpui::test]
    fn link_cursor_tracks_modifiers_without_mouse_motion(cx: &mut gpui::TestAppContext) {
        use gpui::{CursorStyle, Modifiers};
        let doc = crate::docxml::parse(r#"<title>T</title><p><a href="https://example.org">name</a></p>"#).unwrap();
        let id = doc.blocks[0].id;
        let (editor, cx) = cx.add_window_view(|window, cx| Editor::new(doc, std::env::temp_dir(), window, cx));
        cx.update(|window, cx| window.focus(&editor.read(cx).focus.clone(), cx));
        cx.run_until_parked();
        let p = cx.update(|_, cx| editor.read(cx).cache.borrow()[&id].rects_for(0..4)[0].center());
        let key =
            cx.update(|_, cx| if cx.platform_info().is_mac() { Modifiers::command() } else { Modifiers::control() });
        cx.simulate_mouse_move(p, None, key);
        for (mods, expected) in [
            (key, CursorStyle::PointingHand),
            (Modifiers::shift(), CursorStyle::IBeam),
            (key, CursorStyle::PointingHand),
        ] {
            cx.simulate_modifiers_change(mods);
            cx.run_until_parked();
            assert_eq!(cx.update(|window, _| window.cursor_style_at(p)), Some(expected));
        }
    }

    #[test]
    fn input_rule() {
        for ok in [
            "example.com",
            "https://example.com/a?b=c#d",
            "www.baidu.com",
            "localhost:8080",
            "http://127.0.0.1/x",
            "a@b.com",
            "mailto:a@b.cn",
            "ftp://host",
            "git://x",
        ] {
            assert!(is_link_input(ok), "{ok}");
        }
        for bad in ["", "hello", "hello world", "一个链接", "data:a@b.com", "http://"] {
            assert!(!is_link_input(bad), "{bad}");
        }
    }

    #[test]
    fn normalizes() {
        assert_eq!(normalize("example.com"), "https://example.com");
        assert_eq!(normalize("HTTPS://x.cn"), "HTTPS://x.cn");
        assert_eq!(normalize("a@b.com"), "mailto:a@b.com");
        assert_eq!(normalize("svn://repo"), "svn://repo");
        assert!(contains_url("http://example.com"));
        assert!(contains_url("http://a.io"));
        assert!(!contains_url("hello"));
    }

    #[test]
    fn paste_url_keeps_selected_words_and_styles_in_one_undo_step() {
        use super::paste_url;
        use crate::editor::core::{Core, Pos, Selection};
        let mut core = Core::new(crate::docxml::parse("<title>T</title><p>a<b>字</b>b</p><p>cd</p>").unwrap());
        let (a, b) = (core.doc.blocks[0].id, core.doc.blocks[1].id);
        core.sel = Selection { anchor: Pos::new(b, 1), head: Pos::new(a, 1) };
        let original = core.doc.clone();
        assert!(!paste_url(&mut core, "see https://example.org"));
        assert!(!paste_url(&mut core, "https://a.org\nhttps://b.org"));
        assert!(paste_url(&mut core, " example.org "));
        assert_eq!(core.selected_text(), "字b\nc");
        let first = core.text_of(a).unwrap();
        assert_eq!(link_at(first, 1), Some((1..5, "https://example.org".into())));
        assert!(first.all_marks(1..4, |m| m.bold));
        assert_eq!(link_at(core.text_of(b).unwrap(), 0), Some((0..1, "https://example.org".into())));
        core.undo();
        assert_eq!(core.doc, original);
        core.sel = Selection::caret(Pos::new(a, 1));
        assert!(!paste_url(&mut core, "https://example.org"));
    }

    #[test]
    fn link_ranges() {
        let mut t = RichText::default();
        t.push("ab", Marks::default());
        t.push("cd", Marks { link: Some("u".into()), ..Default::default() });
        t.push("ef", Marks { link: Some("u".into()), bold: true, ..Default::default() });
        t.push("g", Marks::default());
        assert_eq!(link_at(&t, 3), Some((2..6, "u".into())));
        assert_eq!(link_at(&t, 5), Some((2..6, "u".into())));
        assert_eq!(link_at(&t, 1), None);
        assert_eq!(link_at(&t, 6), None);
    }

    #[test]
    fn link_at_caret_includes_trailing_edge() {
        let mut t = RichText::default();
        t.push("链接", Marks { link: Some("u".into()), ..Default::default() });
        t.push("正文", Marks::default());
        t.push("a", Marks { link: Some("v".into()), ..Default::default() });
        t.push("b", Marks { link: Some("w".into()), ..Default::default() });
        assert_eq!(link_at_caret(&t, 0), Some((0..6, "u".into())));
        assert_eq!(link_at_caret(&t, 6), Some((0..6, "u".into())));
        assert_eq!(link_at_caret(&t, 9), None);
        assert_eq!(link_at_caret(&t, 13), Some((13..14, "w".into())));
        assert_eq!(link_at_caret(&t, t.len()), Some((13..14, "w".into())));
    }
}
