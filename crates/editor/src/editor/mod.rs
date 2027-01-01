//! The editor view: a document, a caret in it, and what is drawn of both.

mod blink;
mod blocks;
mod clipboard;
mod code;
mod commands;
mod form;
mod image;
mod insert_menu;
mod movement;
mod pointer;
mod popup;
mod render;
mod spelling;
mod spoken;
mod table;
mod targets;
mod toolbar;
mod typing;

use std::{collections::HashMap, ops::Range, path::PathBuf, rc::Rc};

use fdl_core::{
    editor::core::{Core, Pos, Selection, TITLE, Unit},
    model::{BlockId, Document},
};
use gpui_kit::*;

use crate::{
    AssumedHeights,
    equations::EquationCache,
    outline::{self, Line},
    source::Source,
    text::{CaretStop, LayoutCache},
};
pub(crate) use movement::{Direction, Motion};

use blink::Blink;
use code::HighlightCache;
use form::Form;
use insert_menu::InsertMenu;
use pointer::Drag;
use spelling::Spelling;
use spoken::SpokenText;
use table::Tables;
use targets::link_targets;

/// How far past the visible part lines are laid out, so that the caret always
/// has a neighbor to move to.
const OVERDRAW: Pixels = px(600.);

/// Says which `[[target]]` stands for this moment, such as `12:34`. `None` while nothing does.
pub type CurrentMoment = Rc<dyn Fn(&App) -> Option<SharedString>>;

/// What an editor is for.
pub struct EditorOptions {
    /// What VoiceOver calls the editor.
    pub label: SharedString,
    /// The folder of the file, which relative image paths start from.
    pub folder: PathBuf,
    /// Shown while there is no text.
    pub placeholder: SharedString,
    /// Which `[[targets]]` lead somewhere. The others are drawn as plain text.
    pub is_known_target: fn(&str) -> bool,
    /// Lets the insert menu offer a timestamp.
    pub current_moment: Option<CurrentMoment>,
    /// Draw `{{ names }}` as variables, for the files that instruct an agent.
    pub has_variables: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            label: "Text".into(),
            folder: PathBuf::new(),
            placeholder: "Write your note…".into(),
            is_known_target: |_| false,
            current_moment: None,
            has_variables: false,
        }
    }
}

/// What an editor tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The person changed the text. [`Editor::markdown`] has it.
    Changed,
    /// The person clicked a `[[target]]`.
    TargetClicked(SharedString),
}

/// A Markdown file being edited.
pub struct Editor {
    core: Core,
    source: Source,
    options: EditorOptions,
    read_only: bool,
    focus: FocusHandle,

    lines: Rc<[Line]>,
    list: ListState,
    heights: AssumedHeights,
    layouts: LayoutCache,
    /// Where blocks without text were last drawn.
    block_bounds: Rc<std::cell::RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    highlights: HighlightCache,
    equations: EquationCache,
    tables: Tables,
    spelling: Spelling,
    spoken: Option<Rc<SpokenText>>,

    /// The caret is at the end of a wrapped row, not at the start of the next.
    caret_at_row_end: bool,
    /// The x that moving up and down keeps to.
    goal_x: Option<Pixels>,
    /// Text an input method has not committed yet.
    composing: Option<(BlockId, Range<usize>)>,
    /// Bring the caret into view once it has been laid out.
    reveal_caret: bool,
    blink: Entity<Blink>,
    drag: Option<Drag>,
    insert_menu: Option<InsertMenu>,
    form: Option<Form>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(markdown: &str, options: EditorOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut source = Source::new(options.folder.clone(), options.has_variables);
        let core = body_core(source.read(markdown));
        let lines: Rc<[Line]> = outline::lines(&core.doc).into();
        let focus = cx.focus_handle();
        let blink = cx.new(|_| Blink::default());
        let subscriptions = vec![
            cx.observe(&blink, |_, _, cx| cx.notify()),
            cx.on_focus(&focus, window, |this, _, cx| this.blink.update(cx, Blink::start)),
            cx.on_blur(&focus, window, Self::on_blur),
        ];
        Self {
            core,
            source,
            options,
            read_only: false,
            focus,
            list: ListState::new(lines.len(), ListAlignment::Top, OVERDRAW),
            lines,
            heights: AssumedHeights::default(),
            layouts: LayoutCache::default(),
            block_bounds: Rc::default(),
            highlights: HighlightCache::default(),
            equations: EquationCache::default(),
            tables: Tables::default(),
            spelling: Spelling::default(),
            spoken: None,
            caret_at_row_end: false,
            goal_x: None,
            composing: None,
            reveal_caret: false,
            blink,
            drag: None,
            insert_menu: None,
            form: None,
            _subscriptions: subscriptions,
        }
    }

    /// The document as Markdown. Blocks nobody touched are written as they
    /// were read.
    pub fn markdown(&mut self) -> &str {
        self.source.write(&self.core.doc)
    }

    /// Takes in text the file got from somewhere else. The caret stays with
    /// the text it was in, and undo brings the old text back.
    pub fn set_markdown(&mut self, markdown: &str, cx: &mut Context<Self>) {
        if markdown != self.source.text() {
            self.read(markdown, cx);
        }
    }

    /// The file is in another folder now.
    pub fn set_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        // The document has the full paths of its images. The old ones are wrong even in the past
        // that undo goes back to.
        self.core.follow_assets(&[(self.source.folder().to_owned(), folder.clone())]);
        self.source.set_folder(folder);
        cx.notify();
    }

    fn read(&mut self, markdown: &str, cx: &mut Context<Self>) {
        let selected = self.core.selected_text();
        self.core.take_revision(self.source.read(markdown));
        if self.core.selected_text() != selected {
            // What the form is about is gone.
            self.form = None;
        }
        let reveal_caret = self.reveal_caret;
        self.caret_moved(cx);
        self.reveal_caret = reveal_caret;
        self.sync_lines();
        self.heights.forget();
    }

    pub fn is_empty(&self) -> bool {
        matches!(&*self.lines, [line] if line.role == outline::Role::Paragraph && self.core.len_of(line.id) == 0)
    }

    /// Whether the text can only be read and copied.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only != read_only {
            self.read_only = read_only;
            self.insert_menu = None;
            self.form = None;
            cx.notify();
        }
    }

    /// Changes the document. Everything that changes it on the person's behalf
    /// goes through here.
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Core)) {
        if self.read_only {
            return;
        }
        let before = self.core.generation;
        change(&mut self.core);
        self.caret_moved(cx);
        if self.core.generation != before {
            self.sync_lines();
            cx.emit(EditorEvent::Changed);
        }
    }

    /// Changes the text as someone writes it, after which it may say `[[target]]` or another one
    /// than before.
    fn write(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Core)) {
        let is_known_target = self.options.is_known_target;
        self.edit(cx, |core| {
            change(core);
            link_targets(core, is_known_target);
        });
    }

    /// Follows up on the caret being somewhere else.
    fn caret_moved(&mut self, cx: &mut Context<Self>) {
        self.keep_caret_in_body();
        self.caret_at_row_end = false;
        self.goal_x = None;
        self.composing = None;
        self.filter_insert_menu();
        self.reveal_caret = true;
        self.blink.update(cx, Blink::restart);
        cx.notify();
    }

    fn on_blur(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.blink.update(cx, Blink::stop);
        self.insert_menu = None;
        self.composing = None;
        cx.notify();
    }

    /// The engine has a title above the body, where a note has nothing.
    fn keep_caret_in_body(&mut self) {
        let Selection { anchor, head } = self.core.sel;
        if anchor.block != TITLE && head.block != TITLE {
            return;
        }
        let Some(first) = self.core.units().into_iter().find(|unit| unit.id != TITLE) else { return };
        let start = Pos::new(first.id, 0);
        let in_body = |pos: Pos| if pos.block == TITLE { start } else { pos };
        self.core.sel = Selection { anchor: in_body(anchor), head: in_body(head) };
    }

    /// Brings the drawn lines in step with the document.
    fn sync_lines(&mut self) {
        let lines = outline::lines(&self.core.doc);
        let (old, new) = outline::difference(&self.lines, &lines);
        if !(old.is_empty() && new.is_empty()) {
            self.list.splice(old, new.len());
        }
        self.lines = lines.into();
        self.tables.content_changed();
    }

    /// Everything the caret can stop at, without the title.
    fn units(&self) -> Vec<Unit> {
        self.core.units().into_iter().filter(|unit| unit.id != TITLE).collect()
    }

    fn caret_stop(&self) -> CaretStop {
        CaretStop { offset: self.core.sel.head.offset, at_row_end: self.caret_at_row_end }
    }

    fn text_of(&self, block: BlockId) -> &str {
        self.core.text_of(block).map_or("", |text| &text.text)
    }

    /// Where the caret was last drawn.
    fn caret_bounds(&self) -> Option<Bounds<Pixels>> {
        let block = self.core.sel.head.block;
        if let Some(layout) = self.layouts.borrow().get(&block) {
            return Some(layout.caret_bounds(self.caret_stop()));
        }
        self.block_bounds.borrow().get(&block).copied()
    }

    /// The line that draws a block, which for a table's cell is its row.
    fn line_of(&self, block: BlockId) -> Option<usize> {
        let Some((table, in_row, _)) = self.core.cell_of(block) else {
            return self.lines.iter().position(|line| line.id == block);
        };
        self.lines.iter().position(|line| {
            line.id == table && matches!(line.role, outline::Role::TableRow { row, .. } if row == in_row)
        })
    }
}

/// An editing core for a body without a title, its caret at the start.
fn body_core(document: Document) -> Core {
    let mut core = Core::new(document);
    core.markdown = true;
    core
}
