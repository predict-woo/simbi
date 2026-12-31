//! What the keyboard, the menus and the toolbar ask of an editor.

use fdl_core::model::{BlockKind, Marks};
use gpui_kit::{
    component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo},
    *,
};

use crate::editor::{Direction::*, Motion};

/// The key context of an editor, for apps that bind more keys to it.
pub const KEY_CONTEXT: &str = "MarkdownEditor";

/// Moves the caret, or the end of the selection.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = markdown_editor, no_json)]
pub(crate) struct MoveCaret {
    pub motion: Motion,
    pub extend: bool,
}

/// Deletes what lies between the caret and where a motion would take it.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = markdown_editor, no_json)]
pub(crate) struct DeleteTo(pub Motion);

/// Turns a format on or off for the selected text, or for what is typed next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = markdown_editor, no_json)]
pub enum ToggleFormat {
    Bold,
    Italic,
    Strikethrough,
    Code,
}

/// How to read and change one format in the engine's marks.
pub(crate) struct Mark {
    pub is_on: fn(&Marks) -> bool,
    pub set: fn(&mut Marks, bool),
}

impl ToggleFormat {
    pub(crate) fn mark(self) -> Mark {
        match self {
            Self::Bold => Mark { is_on: |marks| marks.bold, set: |marks, on| marks.bold = on },
            Self::Italic => Mark { is_on: |marks| marks.italic, set: |marks, on| marks.italic = on },
            Self::Strikethrough => Mark { is_on: |marks| marks.strike, set: |marks, on| marks.strike = on },
            Self::Code => Mark { is_on: |marks| marks.code, set: |marks, on| marks.code = on },
        }
    }
}

/// Turns the selected blocks into another kind, and back into paragraphs if
/// they already are of that kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = markdown_editor, no_json)]
pub enum TurnInto {
    Paragraph,
    Heading(u8),
    BulletList,
    NumberedList,
    TaskList,
    Quote,
    Code,
}

impl TurnInto {
    pub(crate) fn kind(self) -> BlockKind {
        match self {
            Self::Paragraph => BlockKind::Text,
            Self::Heading(level) => BlockKind::Heading { level, seq_auto: false },
            Self::BulletList => BlockKind::Bullet,
            Self::NumberedList => BlockKind::Ordered { seq: None },
            Self::TaskList => BlockKind::Todo { done: false },
            Self::Quote => BlockKind::Quote,
            Self::Code => BlockKind::code(""),
        }
    }
}

actions!(
    markdown_editor,
    [
        Newline,
        SoftNewline,
        Indent,
        Outdent,
        Cancel,
        PasteWithoutFormatting,
        /// Adds a link to the selected text, or changes the one at the caret.
        EditLink,
        ToggleTask,
        MoveBlockUp,
        MoveBlockDown,
    ]
);

/// Binds the editor's keys. Call it once, before the first editor opens.
pub fn init(cx: &mut App) {
    fn bind(keys: &'static str, action: impl Action) -> KeyBinding {
        KeyBinding::new(keys, action, Some(KEY_CONTEXT))
    }

    let motions = [
        ("left", "shift-left", Motion::Character(Back)),
        ("right", "shift-right", Motion::Character(Forward)),
        ("ctrl-b", "ctrl-shift-b", Motion::Character(Back)),
        ("ctrl-f", "ctrl-shift-f", Motion::Character(Forward)),
        ("alt-left", "alt-shift-left", Motion::Word(Back)),
        ("alt-right", "alt-shift-right", Motion::Word(Forward)),
        ("up", "shift-up", Motion::Row(Back)),
        ("down", "shift-down", Motion::Row(Forward)),
        ("ctrl-p", "ctrl-shift-p", Motion::Row(Back)),
        ("ctrl-n", "ctrl-shift-n", Motion::Row(Forward)),
        ("cmd-left", "cmd-shift-left", Motion::RowEdge(Back)),
        ("cmd-right", "cmd-shift-right", Motion::RowEdge(Forward)),
        ("home", "shift-home", Motion::RowEdge(Back)),
        ("end", "shift-end", Motion::RowEdge(Forward)),
        ("ctrl-a", "ctrl-shift-a", Motion::RowEdge(Back)),
        ("ctrl-e", "ctrl-shift-e", Motion::RowEdge(Forward)),
        ("pageup", "shift-pageup", Motion::Page(Back)),
        ("pagedown", "shift-pagedown", Motion::Page(Forward)),
        ("cmd-up", "cmd-shift-up", Motion::Document(Back)),
        ("cmd-down", "cmd-shift-down", Motion::Document(Forward)),
    ];
    cx.bind_keys(motions.into_iter().flat_map(|(moving, selecting, motion)| {
        [bind(moving, MoveCaret { motion, extend: false }), bind(selecting, MoveCaret { motion, extend: true })]
    }));
    cx.bind_keys([
        bind("backspace", DeleteTo(Motion::Character(Back))),
        bind("shift-backspace", DeleteTo(Motion::Character(Back))),
        bind("ctrl-h", DeleteTo(Motion::Character(Back))),
        bind("delete", DeleteTo(Motion::Character(Forward))),
        bind("ctrl-d", DeleteTo(Motion::Character(Forward))),
        bind("alt-backspace", DeleteTo(Motion::Word(Back))),
        bind("alt-delete", DeleteTo(Motion::Word(Forward))),
        bind("cmd-backspace", DeleteTo(Motion::RowEdge(Back))),
        bind("ctrl-k", DeleteTo(Motion::RowEdge(Forward))),
        bind("enter", Newline),
        bind("shift-enter", SoftNewline),
        bind("cmd-enter", ToggleTask),
        bind("tab", Indent),
        bind("shift-tab", Outdent),
        bind("cmd-]", Indent),
        bind("cmd-[", Outdent),
        bind("escape", Cancel),
        bind("alt-up", MoveBlockUp),
        bind("alt-down", MoveBlockDown),
        bind("cmd-a", SelectAll),
        bind("cmd-c", Copy),
        bind("cmd-x", Cut),
        bind("cmd-v", Paste),
        bind("cmd-shift-v", PasteWithoutFormatting),
        bind("cmd-z", Undo),
        bind("cmd-shift-z", Redo),
        bind("cmd-b", ToggleFormat::Bold),
        bind("cmd-i", ToggleFormat::Italic),
        bind("cmd-shift-x", ToggleFormat::Strikethrough),
        bind("cmd-e", ToggleFormat::Code),
        bind("cmd-k", EditLink),
        bind("cmd-alt-0", TurnInto::Paragraph),
        bind("cmd-alt-1", TurnInto::Heading(1)),
        bind("cmd-alt-2", TurnInto::Heading(2)),
        bind("cmd-alt-3", TurnInto::Heading(3)),
        bind("cmd-shift-7", TurnInto::NumberedList),
        bind("cmd-shift-8", TurnInto::BulletList),
        bind("cmd-shift-9", TurnInto::TaskList),
        bind("cmd-shift-.", TurnInto::Quote),
        bind("cmd-alt-c", TurnInto::Code),
    ]);
}
