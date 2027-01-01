//! Spelling and grammar in the page: which paragraphs are checked when, the wavy
//! lines' ranges, and the right-click menu's word.
//!
//! Only what is drawn is checked: a paragraph asks when a frame lays it out
//! (`spell_marks`), so a long document costs what is on screen plus what was
//! scrolled past once. Checks run in batches on a background thread, one batch
//! at a time, and a paragraph being typed in waits until typing pauses
//! (`PAUSE`). Meanwhile what was found follows the text (`proofing::carry`),
//! so lines never jump or blink while typing. The word under the caret is not
//! marked while it is being typed (as TextEdit doesn't), nor anything inside
//! an input method's composition, which is never sent to be checked.
//!
//! Results depend on the text alone, so they are kept by paragraph and text:
//! the user's dictionary and Ignore are applied when drawing, and taking a word
//! back out needs no check.

use super::core::{EditKind, Pos, TITLE};
use super::view::{CtxKind, Editor, Menu};
use crate::model::{BlockId, BlockKind, RichText};
use crate::spelling::{Checker, Issue, Kind, Rules};
use fdl_core::proofing;
use gpui::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;
use std::time::Instant;

/// How long typing must pause before the paragraph typed in is checked.
const PAUSE: Duration = Duration::from_millis(350);
/// Paragraphs and bytes one batch carries, so the first results of a long
/// page come back soon.
const BATCH_JOBS: usize = 48;
const BATCH_BYTES: usize = 48 * 1024;

#[derive(Default)]
pub(crate) struct SpellState {
    /// None when there is none to be had.
    checker: OnceCell<Option<Checker>>,
    found: RefCell<HashMap<BlockId, Found>>,
    /// Paragraphs to check, in the order drawn.
    want: RefCell<Vec<Job>>,
    /// A batch (or the pause before one) is under way.
    busy: Cell<bool>,
    /// The paragraph typed in last, the caret then and when.
    typing: Cell<Option<(BlockId, usize, Instant)>>,
    /// Ignore spelling / Ignore grammar in this document: words (grammar: `g:` and the text).
    ignored: RefCell<HashSet<String>>,
    /// The word the right-click menu is open on.
    pub(super) menu: Option<SpellMenu>,
}

/// What was found in a paragraph, for the text it now has.
struct Found {
    text: String,
    rules: Rules,
    issues: Vec<Issue>,
    /// What of the marks decides what is prose (`marks_sig`).
    sig: u64,
    /// `issues` came from checking `text` itself (else carried from older text).
    fresh: bool,
    /// This text was sent to be checked.
    asked: bool,
}

/// A paragraph to check: masked on the checking thread, so typing in a long
/// one costs the main thread a copy and no more.
struct Job {
    id: BlockId,
    text: RichText,
}

/// The runs' lengths and the marks that make text no prose (code, links,
/// objects): turning a word into code asks for a new check.
fn marks_sig(t: &RichText) -> u64 {
    t.runs.iter().fold(0xcbf29ce484222325u64, |h, r| {
        let m = &r.marks;
        let v = (r.len as u64) << 3 | (m.code as u64) << 2 | (m.link.is_some() as u64) << 1 | m.inline.is_some() as u64;
        (h ^ v).wrapping_mul(0x100000001b3)
    })
}

/// The right-click menu's word: what it replaces and offers.
#[derive(Clone, Debug)]
pub(crate) struct SpellMenu {
    pub(crate) block: BlockId,
    pub(crate) range: Range<usize>,
    pub(crate) word: String,
    pub(crate) kind: Kind,
    pub(crate) detail: String,
    pub(crate) guesses: Vec<String>,
}

fn ignore_key(kind: Kind, word: &str) -> String {
    if kind == Kind::Grammar { format!("g:{word}") } else { word.to_string() }
}

impl SpellState {
    /// The system's checker, asked for when it is first needed.
    fn checker(&self) -> Option<&Checker> {
        self.checker.get_or_init(Checker::new).as_ref().filter(|_| crate::prefs::spell_check())
    }
}

impl Editor {
    /// Whether block `id` holds prose (the title, table cells and captions do;
    /// code blocks don't).
    fn proofed(&self, id: BlockId) -> bool {
        id == TITLE
            || self.core.block(id).is_none_or(|b| b.kind.has_text() && !matches!(b.kind, BlockKind::Code { .. }))
    }

    /// The wavy lines of paragraph `id` showing `text`: (range, grammar). Asks
    /// for a check when what was found is not for this text.
    pub(super) fn spell_marks(&self, id: BlockId, text: &RichText) -> Vec<(Range<usize>, bool)> {
        if self.read_only || text.text.is_empty() || !self.proofed(id) || self.spell.checker().is_none() {
            return vec![];
        }
        let rules = Rules::now();
        let caret =
            (self.core.sel.head.block == id && self.core.sel.is_collapsed()).then_some(self.core.sel.head.offset);
        let composing = self.marked.as_ref().filter(|(b, _)| *b == id).map(|(_, r)| r.clone());
        let sig = marks_sig(text);
        let mut found = self.spell.found.borrow_mut();
        let f = found.entry(id).or_insert_with(|| Found {
            text: text.text.clone(),
            rules,
            issues: vec![],
            sig,
            fresh: false,
            asked: false,
        });
        if f.text != text.text {
            f.issues = proofing::carry(&f.text, &text.text, &f.issues);
            f.text = text.text.clone();
            (f.fresh, f.asked) = (false, false);
            if let Some(c) = caret {
                self.spell.typing.set(Some((id, c, Instant::now())))
            }
        }
        if f.rules != rules || f.sig != sig {
            (f.rules, f.sig, f.fresh, f.asked) = (rules, sig, false, false);
        }
        if !f.fresh && !f.asked && composing.is_none() {
            let mut want = self.spell.want.borrow_mut();
            want.retain(|j| j.id != id);
            want.push(Job { id, text: text.clone() });
        }
        self.shown_issues(id, f, caret, composing).map(|i| (i.range.clone(), i.kind == Kind::Grammar)).collect()
    }

    /// The issues of `f` worth drawing: grammar while it is on, words neither
    /// taught nor ignored, not the word being typed nor the composition.
    fn shown_issues<'a>(
        &'a self,
        id: BlockId,
        f: &'a Found,
        caret: Option<usize>,
        composing: Option<Range<usize>>,
    ) -> impl Iterator<Item = &'a Issue> + 'a {
        let grammar = crate::prefs::grammar_check();
        let typing = self.spell.typing.get().filter(|(b, at, _)| *b == id && Some(*at) == caret).map(|(_, at, _)| at);
        let ignored = self.spell.ignored.borrow();
        let ok: Vec<bool> = f
            .issues
            .iter()
            .map(|i| {
                let Some(w) = f.text.get(i.range.clone()) else { return false };
                (i.kind == Kind::Spelling || grammar)
                    && !ignored.contains(&ignore_key(i.kind, w))
                    && !typing.is_some_and(|c| i.range.start <= c && c <= i.range.end)
                    && !composing.as_ref().is_some_and(|m| m.start < i.range.end && i.range.start < m.end)
            })
            .collect();
        f.issues.iter().zip(ok).filter(|(_, ok)| *ok).map(|(i, _)| i)
    }

    /// Sends what waits to be checked, unless a batch is under way (its end
    /// sends the next) or typing has not paused yet. Called after a frame lays
    /// out its rows.
    pub(super) fn spell_kick(&mut self, cx: &mut Context<Self>) {
        if self.spell.busy.get() || self.spell.want.borrow().is_empty() {
            return;
        }
        // typing: wait for a pause, then look again (the paragraph's text by then)
        if let Some((id, _, at)) = self.spell.typing.get()
            && self.spell.want.borrow().iter().any(|j| j.id == id)
            && at.elapsed() < PAUSE
        {
            self.spell.busy.set(true);
            let wait = PAUSE - at.elapsed();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |e, cx| {
                    e.spell.busy.set(false);
                    e.spell_kick(cx)
                });
            })
            .detach();
            return;
        }
        let Some(checker) = self.spell.checker().cloned() else { return };
        let rules = Rules::now();
        let jobs: Vec<Job> = {
            let mut want = self.spell.want.borrow_mut();
            let (mut n, mut bytes) = (0, 0);
            while n < want.len() && n < BATCH_JOBS && (n == 0 || bytes + want[n].text.text.len() <= BATCH_BYTES) {
                bytes += want[n].text.text.len();
                n += 1
            }
            want.drain(..n).collect()
        };
        {
            let mut found = self.spell.found.borrow_mut();
            for j in &jobs {
                if let Some(f) = found.get_mut(&j.id).filter(|f| f.text == j.text.text) {
                    f.asked = true
                }
            }
        }
        self.spell.busy.set(true);
        cx.spawn(async move |this, cx| {
            let mask = async move { jobs.into_iter().map(|j| (proofing::masked(&j.text), j)).collect::<Vec<_>>() };
            let mut out = vec![];
            for (prose, job) in cx.background_spawn(mask).await {
                out.push((job, checker.check(&prose, rules.grammar).await));
            }
            let _ = this.update(cx, |e, cx| {
                e.spell.busy.set(false);
                e.spell_store(out, rules);
                cx.notify();
            });
        })
        .detach();
    }

    fn spell_store(&mut self, out: Vec<(Job, Vec<Issue>)>, rules: Rules) {
        let now = Rules::now();
        let found = self.spell.found.get_mut();
        for (j, issues) in out {
            let Some(f) = found.get_mut(&j.id) else { continue };
            if rules != now || f.rules != rules {
                continue;
            }
            if f.text == j.text.text {
                (f.issues, f.fresh) = (issues, f.sig == marks_sig(&j.text));
            } else {
                // typed on meanwhile: what was found, where it now is, until checked again
                f.issues = proofing::carry(&j.text.text, &f.text, &issues);
            }
        }
    }

    /// The flagged word at `pos` as shown, with what the menu offers for it.
    pub(super) fn spell_hit(&self, pos: Pos) -> Option<SpellMenu> {
        if self.read_only || !self.proofed(pos.block) {
            return None;
        }
        let checker = self.spell.checker()?;
        let text = self.core.text_of(pos.block)?;
        let found = self.spell.found.borrow();
        let f = found.get(&pos.block).filter(|f| f.text == text.text)?;
        let i = self
            .shown_issues(pos.block, f, None, None)
            .find(|i| i.range.start <= pos.offset && pos.offset <= i.range.end)?
            .clone();
        let word = text.text.get(i.range.clone())?.to_string();
        let guesses = match i.kind {
            Kind::Grammar => i.guesses.clone(),
            Kind::Spelling if !i.guesses.is_empty() => i.guesses.clone(),
            Kind::Spelling => checker.guesses(&text.text, i.range.clone()),
        };
        Some(SpellMenu { block: pos.block, range: i.range, word, kind: i.kind, detail: i.detail, guesses })
    }

    /// Right-click on a flagged word: select it and open the menu with its
    /// corrections on top (TextEdit's way). False when `pos` is on none.
    pub(super) fn spell_right_click(
        &mut self,
        pos: Pos,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(m) = self.spell_hit(pos) else { return false };
        self.core.clear_block_sel();
        self.set_caret(Pos::new(m.block, m.range.start), false);
        self.core.sel.head = Pos::new(m.block, m.range.end);
        self.restart_blink(window, cx);
        self.spell.menu = Some(m);
        self.menu = Some(Menu::Ctx { pos: at, kind: CtxKind::Selection, sub: None });
        cx.notify();
        true
    }

    /// The right-click menu's word, while its menu is open on it as selected.
    pub(super) fn spell_menu(&self) -> Option<&SpellMenu> {
        let m = self.spell.menu.as_ref()?;
        let (a, b) = self.core.ordered();
        (a.block == m.block && b.block == m.block && a.offset == m.range.start && b.offset == m.range.end).then_some(m)
    }

    /// A correction picked: it replaces the word, the caret after it.
    pub(super) fn spell_replace(&mut self, with: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.spell.menu.take() else { return };
        if self.core.text_of(m.block).and_then(|t| t.text.get(m.range.clone())) != Some(m.word.as_str()) {
            return;
        }
        self.core.checkpoint(EditKind::Other);
        let Some(t) = self.core.text_mut(m.block) else { return };
        super::find::replace_in(t, m.range.clone(), with, m.block == TITLE);
        self.set_caret(Pos::new(m.block, m.range.start + with.len()), false);
        self.changed(window, cx);
    }

    /// The word joins the user's dictionary, for every window and every app.
    pub(super) fn spell_learn(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.spell.menu.take() else { return };
        if let Some(checker) = self.spell.checker() {
            checker.learn(&m.word);
        }
        cx.refresh_windows();
    }

    /// Ignore spelling / Ignore grammar: not marked again in this document while it is open.
    pub(super) fn spell_ignore(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.spell.menu.take() else { return };
        self.spell.ignored.get_mut().insert(ignore_key(m.kind, &m.word));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::ignore_key;
    use crate::spelling::Kind;

    #[test]
    fn grammar_and_spelling_are_ignored_apart() {
        assert_ne!(ignore_key(Kind::Grammar, "a apple"), ignore_key(Kind::Spelling, "a apple"));
        assert_eq!(ignore_key(Kind::Spelling, "teh"), "teh");
    }
}
