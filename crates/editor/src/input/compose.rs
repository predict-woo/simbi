//! Text as the system gives it to a field: typed, or composed by an input method.

use crate::input::{TextField, TextFieldEvent};
use gpui::*;
use std::ops::Range;

/// A byte offset of `s` in UTF-16 (the platform's offsets).
pub(crate) fn to16(s: &str, o: usize) -> usize {
    s[..s.floor_char_boundary(o)].encode_utf16().count()
}

/// A UTF-16 offset of `s` in bytes.
pub(crate) fn from16(s: &str, o16: usize) -> usize {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n >= o16 {
            return i;
        }
        n += ch.len_utf16();
    }
    s.len()
}

/// `r` inside `s` on character boundaries: an input method's offsets can be stale, and a
/// slice past the end panics in the window procedure, which can't unwind.
pub(crate) fn clamp_range(s: &str, r: Range<usize>) -> Range<usize> {
    let e = s.floor_char_boundary(r.end);
    s.floor_char_boundary(r.start).min(e)..e
}

pub(super) fn range8(s: &str, r: &Range<usize>) -> Range<usize> {
    let e = from16(s, r.end);
    from16(s, r.start).min(e)..e
}

/// `s` without the composition `marked` (live, from `live_marked`).
pub(super) fn without_marked(s: &str, marked: Option<Range<usize>>) -> std::borrow::Cow<'_, str> {
    match marked {
        Some(r) if !r.is_empty() => format!("{}{}", &s[..r.start], &s[r.end..]).into(),
        _ => s.into(),
    }
}

/// The composition still in the text: a stale one (the text changed under it) reads as none.
pub(crate) fn live_marked(s: &str, marked: Option<Range<usize>>) -> Option<Range<usize>> {
    marked.filter(|r| clamp_range(s, r.clone()) == *r)
}

/// What a composition replaces: `range16` (UTF-16, the platform's), or the composition so far, or the selection.
pub(super) fn compose_range(
    s: &str,
    sel: &Range<usize>,
    marked: Option<Range<usize>>,
    range16: Option<Range<usize>>,
) -> Range<usize> {
    clamp_range(s, range16.map(|r| range8(s, &r)).or(live_marked(s, marked)).unwrap_or(sel.clone()))
}

/// `replace_and_mark_text_in_range`: `s` in place of `compose_range`, the composition from now on;
/// the new selection (`new_sel16` within `s`, else after it) and composition.
pub(super) fn compose(
    text: &mut String,
    sel: &Range<usize>,
    marked: Option<Range<usize>>,
    range16: Option<Range<usize>>,
    s: &str,
    new_sel16: Option<Range<usize>>,
) -> (Range<usize>, Option<Range<usize>>) {
    let r = compose_range(text, sel, marked, range16);
    text.replace_range(r.clone(), s);
    let marked = (!s.is_empty()).then(|| r.start..r.start + s.len());
    let end = r.start + s.len();
    let sel = new_sel16
        .map(|ns| {
            let base = to16(text, r.start);
            range8(text, &(base + ns.start..base + ns.end))
        })
        .unwrap_or(end..end);
    (sel, marked)
}

impl TextField {
    // utf16 helpers
    fn to16(&self, o: usize) -> usize {
        to16(&self.text, o)
    }

    fn range16(&self, r: &Range<usize>) -> Range<usize> {
        self.to16(r.start)..self.to16(r.end)
    }

    fn range8(&self, r: &Range<usize>) -> Range<usize> {
        range8(&self.text, r)
    }

    pub(super) fn marked8(&self) -> Option<Range<usize>> {
        live_marked(&self.text, self.marked.clone())
    }
}

impl EntityInputHandler for TextField {
    fn keyboard_kind(&mut self, _: &mut Window, _: &mut Context<Self>) -> gpui::KeyboardKind {
        gpui::KeyboardKind::Text
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range8(&range);
        actual.replace(self.range16(&r));
        Some(self.text[r].to_string())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range16(&self.sel), reversed: self.reversed })
    }

    // UIKit may select the previous syllable before replacing it via insertText:.

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked8().map(|r| self.range16(&r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, s: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.pointer_hidden = true;
        let r = compose_range(&self.text, &self.sel, self.marked.clone(), range);
        // a composition ends: its step began with it
        let composed = self.marked.take().is_some();
        self.replace_as(r, s, !composed, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        new_sel: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_hidden = true;
        // a composition begins: one step for all of it
        if self.marked8().is_none() {
            let r = compose_range(&self.text, &self.sel, self.marked.clone(), range.clone());
            self.remember(r.start, r.is_empty());
        }
        let (sel, marked) = compose(&mut self.text, &self.sel, self.marked.clone(), range, s, new_sel);
        self.reset_row();
        (self.sel, self.marked) = (sel, marked);
        self.reversed = false;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.range8(&range);
        let cache = self.cache.borrow();
        let l = cache.get(&self.id)?;
        let a = l.position_for(r.start);
        let b = l.position_for(r.end);
        Some(Bounds::from_corners(a, point(b.x, b.y + l.line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.to16(self.index_for(p)))
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_range, compose, compose_range, from16, live_marked, range8, to16, without_marked};
    use std::ops::Range;

    /// a list filters by what is typed, not the Pinyin still being composed after it.
    #[test]
    fn the_query_leaves_out_the_composition() {
        let (mut text, mut sel, mut marked) = ("笔记".to_string(), 6..6, None);
        for n in 1..=3 {
            (sel, marked) = compose(&mut text, &sel, marked, None, &"xia"[..n], Some(n..n));
        }
        assert_eq!(text, "笔记xia");
        assert_eq!((without_marked(&text, live_marked(&text, marked)).as_ref(), sel), ("笔记", 9..9));
        assert_eq!(without_marked(&text, None), "笔记xia");
    }

    /// 「xia」 composing, the field emptied under it (⌘X, Backspace…), then the input method
    /// composes again with the old range still marked: no slice past the end.
    #[test]
    fn composing_after_the_text_is_emptied() {
        let (mut text, mut sel, mut marked) = (String::new(), 0..0, None);
        for n in 1..=3 {
            (sel, marked) = compose(&mut text, &sel, marked, None, &"xia"[..n], Some(n..n));
        }
        assert_eq!((text.as_str(), &sel, &marked), ("xia", &(3..3), &Some(0..3)));
        // emptied, the composition left behind (what a key's edit did before the fix)
        text.clear();
        sel = 0..0;
        assert_eq!(live_marked(&text, marked.clone()), None);
        (sel, marked) = compose(&mut text, &sel, marked, None, "x", Some(1..1));
        assert_eq!((text.as_str(), &sel, &marked), ("x", &(1..1), &Some(0..1)));
        // offsets past the end, backwards, or inside a character, from the platform
        let back = |a, b| Range { start: a, end: b };
        let mut t = "中文".to_string();
        (sel, marked) = compose(&mut t, &(0..0), Some(2..9), Some(back(5, 1)), "x", Some(back(7, 3)));
        assert_eq!((t.as_str(), sel.start <= sel.end, sel.end <= t.len()), ("中x文", true, true));
        assert!(marked.is_some_and(|m| t.is_char_boundary(m.start) && t.is_char_boundary(m.end)));
        assert_eq!(compose_range("中文", &(9..9), Some(1..4), None), 6..6);
        assert_eq!((to16("中文", 4), from16("中文", 9), range8("中文", &back(9, 1))), (1, 6, 3..3));
        assert_eq!(clamp_range("", 1..2), 0..0);
    }
}
