//! Marks under misspelled words, and the menu that corrects them.

use std::{collections::HashMap, ops::Range, time::Duration};

use fdl_core::{
    editor::core::{Pos, Selection},
    model::BlockId,
};
use gpui_kit::{
    component::{
        input::{Copy, Cut, Paste},
        menu::{PopupMenu, PopupMenuItem},
    },
    prelude::*,
    *,
};

use super::Editor;
use crate::{
    source::variable_ranges,
    spelling::{Checker, Findings, carried_over, is_part_of_name},
};

/// How long to wait with a check while someone types.
const PAUSE: Duration = Duration::from_millis(300);

/// What is known about the words of each block, until its text changes.
#[derive(Default)]
pub(super) struct Spelling {
    is_on: bool,
    /// None where the Mac's checker can't be used, and while this is off.
    checker: Option<Checker>,
    blocks: HashMap<BlockId, CheckedBlock>,
}

struct CheckedBlock {
    text: String,
    /// From an older version of the text until the check is done.
    findings: Findings,
    _check: Task<()>,
}

/// What the person says about a word that is marked.
#[derive(Clone, Copy)]
enum Verdict {
    Learn,
    Ignore,
}

impl Spelling {
    fn on() -> Self {
        Self { is_on: true, checker: Checker::new(), blocks: HashMap::new() }
    }

    fn mistake_at(&self, pos: Pos) -> Option<Range<usize>> {
        let block = self.blocks.get(&pos.block)?;
        block.findings.mistakes.iter().find(|mistake| (mistake.start..=mistake.end).contains(&pos.offset)).cloned()
    }
}

impl Editor {
    /// Whether to mark words that may be misspelled. An editor doesn't until it is told to.
    pub fn set_spell_check(&mut self, is_on: bool, cx: &mut Context<Self>) {
        if self.spelling.is_on != is_on {
            self.spelling = if is_on { Spelling::on() } else { Spelling::default() };
            cx.notify();
        }
    }

    pub fn has_spell_check(&self) -> bool {
        self.spelling.is_on
    }

    /// The words to mark in a block. Has them looked for if its text is new.
    pub(super) fn mistakes_in(&mut self, id: BlockId, window: &Window, cx: &mut Context<Self>) -> Vec<Range<usize>> {
        if self.read_only || self.spelling.checker.is_none() {
            return Vec::new();
        }
        let text = self.core.text_of(id).map_or("", |rich| &rich.text);
        let checked = self.spelling.blocks.get(&id);
        if checked.is_none_or(|checked| checked.text != text) {
            let findings = checked.map(|CheckedBlock { text: old, findings, .. }| Findings {
                mistakes: carried_over(&findings.mistakes, old, text),
                language: findings.language.clone(),
            });
            let block = CheckedBlock {
                text: text.to_owned(),
                findings: findings.unwrap_or_default(),
                _check: Self::check_soon(id, cx),
            };
            self.spelling.blocks.insert(id, block);
        }
        let mistakes = &self.spelling.blocks[&id].findings.mistakes;
        let head = self.core.sel.head;
        // The word being typed isn't wrong yet.
        let typing_at = (head.block == id && self.focus.is_focused(window)).then_some(head.offset);
        let is_prose = |range: &Range<usize>| self.is_prose(id, range);
        mistakes.iter().filter(|word| Some(word.end) != typing_at && is_prose(word)).cloned().collect()
    }

    fn check_soon(id: BlockId, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(Some(check)) = this.update(cx, |this, _| this.check(id)) else { return };
            let findings = check.await;
            // The editor may have been closed in the meantime.
            _ = this.update(cx, |this, cx| {
                if let Some(block) = this.spelling.blocks.get_mut(&id) {
                    block.findings = findings;
                    cx.notify();
                }
            });
        })
    }

    fn check(&self, id: BlockId) -> Option<impl Future<Output = Findings> + use<>> {
        let Spelling { checker, blocks, .. } = &self.spelling;
        Some(checker.as_ref()?.check(&blocks.get(&id)?.text))
    }

    /// Code, names, addresses and variables aren't written in any language.
    fn is_prose(&self, id: BlockId, range: &Range<usize>) -> bool {
        let Some(rich) = self.core.text_of(id) else { return false };
        let overlaps = |other: &Range<usize>| other.start < range.end && range.start < other.end;
        let special = rich
            .spans()
            .any(|(span, marks)| (marks.code || marks.inline.is_some() || marks.link.is_some()) && overlaps(&span));
        let in_variable = self.options.has_variables && variable_ranges(&rich.text).iter().any(overlaps);
        !special && !in_variable && !is_part_of_name(&rich.text, range)
    }

    /// Puts the caret where the menu is asked for, unless that is in the selection.
    pub(super) fn on_right_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some((pos, at_row_end)) = self.position_at(event.position) else { return };
        if let Some(mistake) = self.spelling.mistake_at(pos).filter(|word| self.is_prose(pos.block, word)) {
            self.place_caret(pos, at_row_end, false, cx);
            self.select_within(pos.block, mistake);
        } else if self.core.sel.is_collapsed() {
            self.place_caret(pos, at_row_end, false, cx);
        }
        self.reveal_caret = false;
    }

    /// The menu of the text: corrections if a misspelled word is selected, and the clipboard.
    pub(super) fn text_menu(&self, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        let has_selection = !self.core.sel.is_collapsed();
        self.spelling_menu(menu, cx)
            .when(!self.read_only, |menu| {
                menu.item(PopupMenuItem::new("Cut").action(Box::new(Cut)).disabled(!has_selection))
            })
            .item(PopupMenuItem::new("Copy").action(Box::new(Copy)).disabled(!has_selection))
            .when(!self.read_only, |menu| menu.item(PopupMenuItem::new("Paste").action(Box::new(Paste))))
    }

    fn spelling_menu(&self, menu: PopupMenu, cx: &mut Context<Self>) -> PopupMenu {
        let Selection { anchor, head } = self.core.sel;
        let selected = anchor.offset.min(head.offset)..anchor.offset.max(head.offset);
        let is_marked =
            anchor.block == head.block && self.spelling.mistake_at(head).is_some_and(|word| word == selected);
        let Some(checker) = self.spelling.checker.as_ref().filter(|_| is_marked && !self.read_only) else {
            return menu;
        };
        let text = self.text_of(head.block);
        let language = self.spelling.blocks.get(&head.block).and_then(|block| block.findings.language.as_deref());
        let guesses = checker.guesses(text, selected.clone(), language);
        let word = text[selected].to_owned();
        let editor = cx.weak_entity();
        let correct = |guess: String| {
            let editor = editor.clone();
            PopupMenuItem::new(guess.clone()).on_click(move |_, _, cx| {
                // The menu closes with the editor.
                _ = editor.update(cx, |this, cx| this.edit(cx, |core| core.insert_text(&guess)));
            })
        };
        let judge = |label: &'static str, verdict: Verdict| {
            let (editor, word) = (editor.clone(), word.clone());
            PopupMenuItem::new(label).on_click(move |_, _, cx| {
                _ = editor.update(cx, |this, cx| this.accept_spelling(&word, verdict, cx));
            })
        };
        let menu = if guesses.is_empty() {
            menu.item(PopupMenuItem::new("No Guesses Found").disabled(true))
        } else {
            guesses.into_iter().map(correct).fold(menu, PopupMenu::item)
        };
        menu.separator()
            .item(judge("Learn Spelling", Verdict::Learn))
            .item(judge("Ignore Spelling", Verdict::Ignore))
            .separator()
    }

    fn accept_spelling(&mut self, word: &str, verdict: Verdict, cx: &mut Context<Self>) {
        let Some(checker) = &self.spelling.checker else { return };
        match verdict {
            Verdict::Learn => checker.learn(word),
            Verdict::Ignore => checker.ignore(word),
        }
        // The word may be anywhere.
        self.spelling.blocks.clear();
        cx.notify();
    }
}
