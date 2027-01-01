//! The text for VoiceOver and its like: one text field with the caret and the selection in it.
//!
//! They find text only in runs of characters. All of it is there, also what isn't drawn.

use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    rc::Rc,
};

use accesskit::{ActionData, Node, NodeId, Role, TextDirection, TextPosition, TextSelection};
use gpui::{A11ySubtreeBuilder, Context, Window};
use unicode_segmentation::UnicodeSegmentation as _;

use super::core::{Core, Pos, Selection, TITLE, Unit};
use super::view::Editor;
use crate::model::{BlockId, BlockKind};

/// The most characters in a run: its words are found by an index of one byte.
const RUN_LENGTH: usize = 255;

/// The text at one point in the document's history.
pub(super) struct SpokenText {
    generation: u64,
    runs: Vec<Run>,
}

/// A line, or a part of a long one. What the caret steps over at once is one character.
struct Run {
    at: Pos,
    text: String,
    /// How many bytes each character has.
    characters: Vec<u8>,
    word_starts: Vec<u8>,
    /// The line goes on in the next run.
    continues: bool,
}

impl Editor {
    /// The text as it is now, if anything wants to read it.
    pub(super) fn spoken_text(&mut self, window: &Window) -> Option<Rc<SpokenText>> {
        if !window.is_a11y_active() {
            return None;
        }
        let generation = self.core.generation;
        if self.spoken.as_ref().is_none_or(|spoken| spoken.generation != generation) {
            // Without its text the editor is still a place to go to.
            let runs = runs(&self.core, &self.body()).unwrap_or_default();
            self.spoken = Some(Rc::new(SpokenText { generation, runs }));
        }
        self.spoken.clone()
    }

    /// Everything the caret can stop at. The title is the app's to speak.
    fn body(&self) -> Vec<Unit> {
        self.core.units().into_iter().filter(|unit| unit.id != TITLE).collect()
    }

    /// Selects what VoiceOver asks for, in the text it was given last.
    pub(super) fn select_spoken(&mut self, data: Option<&ActionData>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ActionData::SetTextSelection(selection)), Some(spoken)) = (data, &self.spoken) else { return };
        if spoken.generation != self.core.generation || self.marked.is_some() {
            return;
        }
        let place = |position| {
            let pos = spoken.place_of(position)?;
            // What stands for a picture is longer than the picture.
            Some(Pos::new(pos.block, pos.offset.min(self.core.len_of(pos.block))))
        };
        let (Some(anchor), Some(head)) = (place(selection.anchor), place(selection.focus)) else { return };
        let units = self.body();
        let table = |pos: Pos| units.iter().find(|unit| unit.id == pos.block).map(|unit| unit.scope);
        // A selection never leaves the table it starts in, nor gets into one.
        if table(anchor) == table(head) {
            self.core.clear_block_sel();
            self.core.sel = Selection { anchor, head };
            self.changed(window, cx);
        }
    }
}

impl SpokenText {
    /// Adds the text to the editor's node.
    pub fn push(&self, selection: Selection, builder: &mut A11ySubtreeBuilder) {
        for (index, run) in self.runs.iter().enumerate() {
            let mut node = Node::new(Role::TextRun);
            node.set_text_direction(TextDirection::LeftToRight);
            node.set_value(run.text.as_str());
            node.set_character_lengths(run.characters.as_slice());
            node.set_word_starts(run.word_starts.as_slice());
            if run.continues {
                node.set_next_on_line(self.runs[index + 1].node());
            }
            if let Some(previous) = index.checked_sub(1).map(|index| &self.runs[index])
                && previous.continues
            {
                node.set_previous_on_line(previous.node());
            }
            builder.push_child(run.node(), node);
        }
        if let (Some(anchor), Some(focus)) = (self.position_of(selection.anchor), self.position_of(selection.head)) {
            builder.parent_node().set_text_selection(TextSelection { anchor, focus });
        }
    }

    fn position_of(&self, pos: Pos) -> Option<TextPosition> {
        let run = self.runs.iter().rfind(|run| run.at.block == pos.block && run.at.offset <= pos.offset)?;
        let mut end = run.at.offset;
        let before = run.characters.iter().take_while(|&&length| {
            end += usize::from(length);
            end <= pos.offset
        });
        Some(TextPosition { node: run.node(), character_index: before.count() })
    }

    fn place_of(&self, position: TextPosition) -> Option<Pos> {
        let run = self.runs.iter().find(|run| run.node() == position.node)?;
        let before = run.characters.get(..position.character_index)?;
        Some(Pos::new(run.at.block, run.at.offset + before.iter().copied().map(usize::from).sum::<usize>()))
    }
}

impl Run {
    /// `None` if a character is too long to describe.
    fn new(at: Pos, characters: &[&str], continues: bool) -> Option<Self> {
        let is_space = |index: usize| characters[index].chars().all(char::is_whitespace);
        let starts_word = |&index: &usize| !is_space(index) && (index == 0 || is_space(index - 1));
        Some(Self {
            at,
            text: characters.concat(),
            characters: characters.iter().map(|character| u8::try_from(character.len()).ok()).collect::<Option<_>>()?,
            word_starts: (0..characters.len()).filter(starts_word).filter_map(|index| index.try_into().ok()).collect(),
            continues,
        })
    }

    /// Its name among everything in the window. A block's id is never used again.
    fn node(&self) -> NodeId {
        let mut hasher = DefaultHasher::new();
        ("spoken text", self.at.block, self.at.offset).hash(&mut hasher);
        NodeId(hasher.finish())
    }
}

/// `None` if the text can't be described.
fn runs(core: &Core, units: &[Unit]) -> Option<Vec<Run>> {
    let mut runs = Vec::with_capacity(units.len());
    for (index, unit) in units.iter().enumerate() {
        let text = match core.text_of(unit.id) {
            Some(text) if unit.text => &text.text,
            _ => describe(core.kind_of(unit.id)),
        };
        add_runs(&mut runs, unit.id, text, index + 1 == units.len())?;
    }
    Some(runs)
}

/// What to say of something without text.
fn describe(kind: Option<&BlockKind>) -> &str {
    match kind {
        Some(BlockKind::Image { caption: Some(caption), .. }) if !caption.is_empty() => caption,
        Some(BlockKind::Image { .. }) => "Image",
        Some(BlockKind::Divider) => "Divider",
        _ => "Unknown content",
    }
}

fn add_runs(runs: &mut Vec<Run>, block: BlockId, text: &str, is_last: bool) -> Option<()> {
    let mut offset = 0;
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let line_break = (lines.peek().is_some() || !is_last).then_some("\n");
        let characters: Vec<&str> = line.graphemes(true).chain(line_break).collect();
        let count = characters.len().div_ceil(RUN_LENGTH);
        for (index, part) in characters.chunks(RUN_LENGTH).enumerate() {
            let run = Run::new(Pos::new(block, offset), part, index + 1 < count)?;
            offset += run.text.len();
            runs.push(run);
        }
        if characters.is_empty() {
            // The caret needs a run to be in.
            runs.push(Run::new(Pos::new(block, offset), &[], false)?);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spoken(blocks: &[&str]) -> SpokenText {
        let mut runs = Vec::new();
        for (index, text) in blocks.iter().enumerate() {
            add_runs(&mut runs, BlockId(index as u64), text, index + 1 == blocks.len()).expect("it can be described");
        }
        SpokenText { generation: 0, runs }
    }

    fn texts(spoken: &SpokenText) -> Vec<&str> {
        spoken.runs.iter().map(|run| run.text.as_str()).collect()
    }

    #[test]
    fn every_line_but_the_last_ends_with_a_line_break() {
        assert_eq!(texts(&spoken(&["one", "two\nthree", ""])), ["one\n", "two\n", "three\n", ""]);
        assert_eq!(texts(&spoken(&[""])), [""]);
    }

    #[test]
    fn a_long_line_is_one_line_in_several_runs() {
        let spoken = spoken(&[&"word ".repeat(100), "end"]);
        let lengths: Vec<_> = spoken.runs.iter().map(|run| (run.characters.len(), run.continues)).collect();
        assert_eq!(lengths, [(255, true), (246, false), (3, false)]);
        assert_eq!(spoken.runs[0].word_starts[..3], [0, 5, 10]);
    }

    #[test]
    fn every_place_of_the_caret_has_a_position() {
        let blocks = ["héllo 👩‍👩‍👧 there", "", &"ab".repeat(200), "two\nlines"];
        let spoken = spoken(&blocks);
        for (block, text) in blocks.iter().enumerate() {
            let ends = text.grapheme_indices(true).map(|(offset, _)| offset).chain([text.len()]);
            for offset in ends {
                let pos = Pos::new(BlockId(block as u64), offset);
                let position = spoken.position_of(pos).expect("the caret can be there");
                assert_eq!(spoken.place_of(position), Some(pos));
            }
        }
    }

    #[test]
    fn a_position_that_was_never_given_is_nowhere() {
        let spoken = spoken(&["one"]);
        let node = spoken.runs[0].node();
        assert_eq!(spoken.place_of(TextPosition { node, character_index: 4 }), None);
        assert_eq!(spoken.place_of(TextPosition { node: NodeId(1), character_index: 0 }), None);
    }

    #[test]
    fn a_character_of_hundreds_of_bytes_is_not_described() {
        let text = format!("a{}", "\u{301}".repeat(200));
        assert!(add_runs(&mut Vec::new(), BlockId(0), &text, true).is_none());
    }
}
