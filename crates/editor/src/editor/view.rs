//! The document editor entity: state, keyboard and mouse handling, and the
//! platform input handler (typing / IME). Rendering lives in `render.rs` and
//! the floating panels in `overlays.rs`.

use crate::editor::core::{Core, Pos, Selection, TITLE};
use crate::editor::pointer::Marquee;
use crate::editor::targets::link_targets;
use crate::editor::{keymap as k, menus, multi};
use crate::input::{TextField, TextFieldEvent};
use crate::model::{BlockId, Document, RichText};
use crate::options::PageOptions;
use crate::rich_text::layout::LayoutCache;
use crate::theme;
use fdl_core::editor::json::JsonFormat;
use gpui::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// How long a caret blinks after the last thing done at it (`Editor::restart_blink`).
const BLINK_FOR: Duration = Duration::from_secs(10);

pub(crate) enum EditorEvent {
    Changed,
    /// ⌘S: write to disk now instead of waiting for the autosave debounce.
    Save,
    /// A link that is not for the browser was clicked: what it says, as written.
    FollowLink(String),
    /// Files were dropped or pasted that the text can't show.
    OtherFiles(Vec<PathBuf>),
}

/// Open slash menu: `trigger` is the byte offset of `/` (or `、`), `start`
/// the offset right after it; the query is `text[start..caret]`.
#[derive(Clone, Debug)]
pub(crate) struct Slash {
    pub(crate) block: BlockId,
    pub(crate) trigger: usize,
    pub(crate) start: usize,
    pub(crate) selected: usize,
    /// → on Table or columns opened its size picker (the "+" panel shows it on hover; here Enter
    /// inserts the default and → asks for a size).
    pub(crate) pick: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum BlockSub {
    Indent,
    /// Add below: the insert panel, with its highlighted item.
    Add(usize),
}

/// Where a right-click landed: which menu it opens. A right-click inside the
/// selection keeps it, anywhere else moves the caret first (see
/// `Editor::on_right_click`), so the menu always describes what it will act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CtxKind {
    /// Text with a selection (or blocks selected as a whole).
    Selection,
    /// A caret in text: paste, insert and turn into.
    Caret,
    /// A caret in the title: paste and insert; the title is no block to
    /// turn, align or move.
    /// A read-only page: copy what is selected (`sel`), or select all.
    ReadOnly { sel: bool },
    /// A table cell, by slot. Right-clicking does not select the cell.
    Cell { block: BlockId, row: usize, col: usize },
}

/// An open submenu of the right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CtxSub {
    Insert,
    Turn,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Menu {
    /// "+" on an empty line: slash items without a trigger.
    Add {
        block: BlockId,
        selected: usize,
    },
    /// Right-click; `pos` is the page-local point the menu hangs from.
    Ctx {
        pos: Point<Pixels>,
        kind: CtxKind,
        sub: Option<CtxSub>,
    },
    /// Handle click.
    Block {
        block: BlockId,
        sub: Option<BlockSub>,
    },
    /// Toolbar dropdowns.
    TurnInto,
    OrderedNumber {
        block: BlockId,
        pos: Point<Pixels>,
        edit: bool,
        depth: usize,
    },
    Align,
    /// Link panel; `range` is empty when inserting a new link, `only_link`
    /// asks for the URL of a selection.
    Link {
        block: BlockId,
        range: Range<usize>,
        only_link: bool,
    },
    /// Toolbar More.
    TbMore,
    Lang {
        block: BlockId,
        selected: usize,
    },
    /// Emoji picker; `selected` is the highlighted search result.
    Emoji {
        target: super::emoji_picker::EmojiTarget,
        selected: usize,
    },
    /// The LaTeX editor of the equation at `offset`.
    Equation {
        block: BlockId,
        offset: usize,
    },
    /// Properties: the menu of the property named `key`.
    Prop {
        key: String,
    },
    /// A date Properties's calendar (shadcn's DatePicker), the month it shows.
    PropDate {
        key: String,
        month: (i64, u32),
    },
}

pub(crate) type BoundsMap = Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScrollIntent {
    RevealCaret,
    PreserveViewport,
}

pub(crate) struct Editor {
    pub(crate) core: Core,
    pub(crate) focus: FocusHandle,
    pub(crate) cache: LayoutCache,
    /// Window bounds of every rendered block wrapper (last frame).
    pub(crate) block_bounds: BoundsMap,
    /// The page is virtualized: one list item per visible top-level block
    /// (plus the title header and the click area below), so only what is on
    /// screen is laid out and painted.
    pub(crate) list: ListState,
    pub(super) items: Vec<crate::editor::rows::Item>,
    /// Per-item change keys of the last frame, diffed to re-measure only the
    /// items that changed.
    pub(super) item_keys: Vec<u64>,
    /// Everything `item_keys` was built from, hashed (`sync_items`).
    pub(super) items_key: Option<u64>,
    /// `item_keys` before the rows' editor-state nonces, and the generation and seed they were
    /// listed at: typing then hashes only the rows it typed in (`sync_items`).
    pub(super) items_base: (Option<(u64, u64)>, Vec<u64>),
    /// The top-level blocks' ids as `items` were listed for (`splice_rows`).
    pub(super) items_tops: Vec<BlockId>,
    /// Scroll request applied once this frame's layout is known.
    pub(super) reveal: Option<(crate::editor::reveal::Reveal, u8)>,
    pub(super) frame: super::render::Frame,
    /// The blocks holding more than words (`render::Rich`), for `plain_since`.
    pub(super) rich: crate::editor::rich::Rich,
    /// Wrapped rows per hard line of code blocks (last frame).
    pub(super) code_rows: HashMap<BlockId, Vec<usize>>,
    /// Slash / "+" menu list (keyboard selection is kept in view).
    pub(crate) slash_scroll: ScrollHandle,
    /// The slash menu's scrollbar: when the list last scrolled (or opened) and the offset then.
    pub(crate) slash_bar: std::rc::Rc<crate::design::ScrollBar>,
    /// Sideways scroll of each unwrapped code block, and its scrollbar.
    pub(crate) code_hscroll: RefCell<HashMap<BlockId, (ScrollHandle, Rc<super::scrollbar::Scrollbar>)>>,
    pub(crate) mention_scroll: ScrollHandle,
    /// What the "@" panel offers, the likeliest first.
    pub(crate) link_targets: Vec<super::mention::LinkTarget>,
    pub(crate) mention: Option<super::mention::Mention>,
    /// Window origin of the editor (last frame); overlays are placed relative
    /// to it.
    pub(crate) content_origin: Rc<Cell<Point<Pixels>>>,
    /// Last-frame layout lookups the overlays were positioned from.
    pub(crate) probes: RefCell<Vec<(super::overlays::Probe, Option<Bounds<Pixels>>)>>,
    pub(super) multi_drag: Option<multi::MultiDrag>,
    pub(super) multi_ends: Vec<Pos>,
    pub(super) multi_ime: Option<(Box<Core>, u64)>,
    pub(crate) marked: Option<(BlockId, Range<usize>)>,
    pub(crate) dragging: bool,
    /// A press beside the text column (`beside_column`): its drag selects blocks (`marquee_to`).
    pub(super) marquee: Option<Marquee>,
    /// Text drag: the pointer's last position and when the page last scrolled
    /// under it (`text_autoscroll`).
    pub(super) drag_at: Option<Point<Pixels>>,
    pub(super) drag_scrolled: Option<std::time::Instant>,
    /// The window was active when the page first scrolled under the drag.
    pub(super) drag_active: Option<bool>,
    /// A press in the gap between blocks, for `gap_release`.
    pub(crate) gap_press: Option<Point<Pixels>>,
    pub(crate) hover: Option<BlockId>,
    /// The hovered block's top has scrolled out of the page viewport (last frame).
    pub(crate) hover_clipped: bool,
    /// An edit since the pointer last moved: the hover handle hides until it moves.
    pub(crate) typing: bool,
    /// Blocks that can show the hover handle (set during render).
    pub(crate) handle_targets: Vec<BlockId>,
    /// Painted bounds of the callout bar and its colour panel (last frame).
    pub(crate) callout_zone: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    pub(crate) caret_visible: bool,
    blink: Option<Task<()>>,
    pub(crate) goal_x: Option<Pixels>,
    /// The caret was placed on a wrap boundary from the row above: draw it at
    /// that row's end instead of the next row's start (same text offset).
    pub(super) caret_row_end: Option<(BlockId, usize)>,
    pub(crate) slash: Option<Slash>,
    /// The moment the open insert menu is about.
    pub(super) moment: Option<SharedString>,
    pub(crate) menu: Option<Menu>,
    /// Another document closed the open menu, until the next frame.
    pub(super) menu_closed: bool,
    pub(crate) menu_hovered: bool,
    /// Toolbar suppressed after typing / Esc until the selection changes.
    pub(crate) toolbar_hidden: bool,
    /// Format painter in hand (`painter.rs`), and the format ⌃⌘⇧C took.
    pub(crate) painter: Option<super::painter::Painter>,
    pub(crate) copied_format: Option<super::core::Brush>,
    /// Typing hides the mouse pointer until it moves, as browsers do, so the
    /// I-beam left where the user clicked doesn't sit on top of the new text.
    pub(crate) pointer_hidden: bool,
    pub(crate) autoscroll: bool,
    /// Smooth caret: the caret on its way (caret_glide.rs).
    pub(super) caret_glide: crate::rich_text::caret_glide::CaretGlide,
    /// The space below the last block this frame (`below_height`).
    pub(super) below_h: f32,
    /// Paragraph focus: the rows kept clear this frame, and the ones before with when
    /// that changed while the fade runs (`sync_lit`).
    pub(super) lit: Option<(usize, usize)>,
    /// Typewriter mode: the caret's line was last brought to the middle (a wheel or a
    /// click puts it elsewhere); the page's size last frame.
    pub(super) tw_centred: bool,
    pub(super) tw_size: Option<Size<Pixels>>,
    pub(crate) last_lang: String,
    pub(crate) link_field: Entity<TextField>,
    pub(crate) link_text_field: Entity<TextField>,
    pub(super) link_ui: crate::editor::link::panel::LinkUi,
    pub(crate) eq_field: Entity<TextField>,
    pub(crate) number_field: Entity<TextField>,
    pub(crate) lang_field: Entity<TextField>,
    pub(crate) emoji_field: Entity<TextField>,
    pub(crate) emoji_scroll: ScrollHandle,
    pub(crate) emoji_bar: std::rc::Rc<crate::design::ScrollBar>,
    /// The emoji search box was clicked or typed into (draws its focus ring).
    pub(crate) emoji_search_active: bool,
    /// Properties panel under the title (`props.rs`).
    pub(super) props_ui: super::props::PropsUi,
    pub(crate) find: Option<super::find::Find>,
    pub(crate) find_field: Entity<TextField>,
    pub(crate) replace_field: Entity<TextField>,
    /// Where the file is.
    pub(crate) folder: PathBuf,
    pub(super) spoken: Option<Rc<super::spoken::SpokenText>>,
    /// What the app around the page adds.
    pub(crate) options: PageOptions,
    /// Side margins and catalogue state for this frame's pane width.
    pub(super) layout: crate::editor::outline::PageLayout,
    /// Outline pinned open (per document).
    pub(crate) cat_pinned: bool,
    pub(super) cat_entries: Rc<Vec<crate::editor::outline::entries::CatEntry>>,
    /// The rows `cat_entries` are on are to be found once the rows are listed (`settle_cat_items`).
    pub(super) cat_stale: bool,
    /// The `[TOC]` lines (toc.rs), and the `core.generation` they were found at.
    pub(super) tocs: (Option<u64>, Vec<BlockId>),
    /// The `core.generation` `cat_entries` was built from.
    pub(super) cat_generation: Option<u64>,
    /// The outline's measured width, and the UI font it was measured for (None: its labels changed).
    pub(super) cat_width: (Option<&'static str>, f32),
    /// Each outline label's semibold width as last measured, by label and size, for the UI font in
    /// `.0`: an edit measures only the labels it changed (shaping every heading of a long
    /// document took most of a keystroke).
    pub(super) cat_text_w: (&'static str, rustc_hash::FxHashMap<(SharedString, u32), f32>),
    /// The outline row with a formula under the pointer: its rich label takes the hover colour.
    pub(super) cat_hover: Option<BlockId>,
    /// A heading being dragged in the outline, and the rows as last drawn.
    pub(super) cat_drag: Option<crate::editor::outline::drag::CatDrag>,
    pub(super) cat_rows: Vec<(BlockId, usize)>,
    pub(super) cat_list_top: Rc<Cell<Pixels>>,
    /// Where the outline floating over the text was drawn last frame (window coords): no block
    /// handle shows under it, and the pointer over it hovers no block.
    pub(super) cat_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where the unpinned Show outline button was drawn last frame (window coords): hovering it hides
    /// any overlapping block handle so the button is always clickable.
    pub(super) cat_pin_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Headings folded in the catalogue only.
    pub(super) cat_collapsed: std::collections::HashSet<BlockId>,
    pub(super) cat_active: Option<BlockId>,
    /// Active row the catalogue list was last scrolled to.
    pub(super) cat_shown_active: Option<BlockId>,
    /// Page scroll position and caret block of the last frame.
    pub(super) cat_seen: ((usize, u32), BlockId),
    /// Heading just clicked in the catalogue.
    pub(super) cat_jump: Option<BlockId>,
    pub(super) cat_scroll: UniformListScrollHandle,
    /// The outline's scrollbar (the shared one).
    pub(super) cat_bar: Rc<crate::design::ScrollBar>,
    pub(super) scrollbar: Rc<super::scrollbar::Scrollbar>,
    /// Blocks moved by their handle.
    pub(super) block_drag: Option<super::drag::BlockDrag>,
    /// Blocks sliding aside for dragged blocks and gliding in once dropped.
    pub(super) drag_fx: RefCell<crate::editor::drag::motion::DragFx>,
    /// The first and last top-level blocks the page drew rows of this frame.
    pub(super) rendered_top: Cell<Option<(usize, usize)>>,
    /// Blocks just dropped, flashing since.
    pub(super) drop_flash: Option<(Vec<BlockId>, std::time::Instant)>,
    /// The fold arrow turning after a click: block → start.
    pub(super) fold_anim: Option<(BlockId, std::time::Instant)>,
    /// Table chrome: insert-point hover, bar / resize drags, bar geometry.
    pub(super) tables: super::table::TableUi,
    /// Name / description fields of code blocks and images (`caption.rs`).
    pub(super) captions: HashMap<BlockId, (Entity<TextField>, Vec<Subscription>)>,
    /// The caption field holding focus this frame: it shows its source while
    /// the other captions render their inline formulas.
    pub(super) caption_editing: Option<BlockId>,
    /// Code blocks' language buttons, window bounds as last drawn: the language menu hangs from them.
    pub(super) lang_btns: Rc<RefCell<HashMap<BlockId, Bounds<Pixels>>>>,
    pub(super) img: crate::editor::picture::ImageUi,
    /// Numbers of auto-numbered headings, refreshed each frame.
    pub(super) heading_orders: rustc_hash::FxHashMap<BlockId, String>,
    /// (rows, cols) under the pointer in the "+" panel's table / column size picker.
    pub(super) size_pick: (usize, usize),
    /// read-only mode (`reading.rs`), and the document as it was when it began.
    pub(crate) read_only: bool,
    /// The document as it stays while the page is read only.
    pub(super) unchanged: Option<Document>,
    /// the reading place: where to put the page once this document's rows are laid out
    /// (item index, offset in item). Applied by the next render, then dropped.
    pub(crate) restore_top: Option<(usize, f32)>,
    /// Vim editing mode (the preferences): its mode, pending keys and register (src/editor/vim.rs).
    pub(super) vim: fdl_core::editor::vim::VimState,
    /// Spelling and grammar: what was found per paragraph, what waits to be checked (editor/proof.rs).
    pub(super) spell: super::proof::SpellState,
    /// Vim's which-key card is up: a pending key held past `vim::WHICH_KEY_DELAY` (the timer);
    /// and whether the window was active at the last frame (a window going to the back takes the card).
    pub(super) which_key: (bool, Option<Task<()>>, bool),
    _subs: Vec<Subscription>,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(super) fn looks_like_url(q: &str) -> bool {
    q.contains("://") || q.starts_with("www.") || (q.contains('@') && q.contains('.'))
}

impl Editor {
    pub(crate) fn new(doc: Document, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let link_field = cx.new(|cx| {
            let mut f = TextField::new("Paste or enter a link", cx);
            f.tab_events = true;
            f
        });
        let link_text_field = cx.new(|cx| {
            let mut f = TextField::new("Enter text", cx);
            f.tab_events = true;
            f
        });
        let lang_field = cx.new(|cx| TextField::new("Search", cx));
        let emoji_field = cx.new(|cx| {
            let mut f = TextField::new("Search", cx);
            f.size = 16.;
            f.line_height = 24.;
            f
        });
        let find_field = cx.new(|cx| TextField::new("Find in document", cx));
        let replace_field = cx.new(|cx| TextField::new("Enter text", cx));
        let number_field = cx.new(|cx| TextField::new("Number", cx));
        let eq_field = cx.new(|cx| {
            let mut f = TextField::new("Enter an equation", cx);
            f.multiline = true;
            f.wrap = true;
            f.mono = true;
            f.max_len = Some(10000);
            f.placeholder_color = theme::ta(0xbb, 0xbf, 0xc4, 1.);
            f
        });
        let focus = cx.focus_handle().tab_stop(true);
        let subs = vec![
            // the caret blinks only while it is focused in the front window (`restart_blink`)
            cx.on_focus(&focus, window, |e, window, cx| {
                e.quiet_blur();
                e.restart_blink(window, cx)
            }),
            cx.observe_window_activation(window, |e, window, cx| {
                e.restart_blink(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&number_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                if !matches!(this.menu, Some(Menu::OrderedNumber { edit: true, .. })) {
                    return;
                }
                match ev {
                    TextFieldEvent::Submit => this.submit_ordered_number(window, cx),
                    TextFieldEvent::Cancel => this.close_menu_focus(window, cx),
                    _ => cx.notify(),
                }
            }),
            cx.subscribe_in(&find_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                this.on_find_event(ev, window, cx)
            }),
            cx.subscribe_in(&replace_field, window, |this, _, ev: &TextFieldEvent, window, cx| match ev {
                TextFieldEvent::Cancel => this.close_find(window, cx),
                _ => cx.notify(),
            }),
            cx.subscribe_in(&link_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                this.on_link_field(ev, false, window, cx)
            }),
            cx.subscribe_in(&link_text_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                this.on_link_field(ev, true, window, cx)
            }),
            cx.subscribe_in(&eq_field, window, |this, field, ev: &TextFieldEvent, window, cx| {
                let Some(Menu::Equation { block, offset }) = this.menu.clone() else { return };
                match ev {
                    TextFieldEvent::Changed => {
                        let (src, at_end) = {
                            let f = field.read(cx);
                            (f.text.clone(), f.caret() == f.text.len())
                        };
                        this.core.set_equation_source(Pos::new(block, offset), &src);
                        // typing or pasting at the end of a long source keeps it in sight
                        if at_end {
                            crate::design::scroll::handle("equation-input").scroll_to_bottom();
                        }
                        this.changed(window, cx);
                    }
                    TextFieldEvent::Cancel | TextFieldEvent::RightEdge => this.close_equation_editor(true, window, cx),
                    TextFieldEvent::LeftEdge => this.close_equation_editor(false, window, cx),
                    _ => {}
                }
            }),
            cx.subscribe_in(&emoji_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                this.on_emoji_field(ev, window, cx)
            }),
            cx.subscribe_in(&lang_field, window, |this, _, ev: &TextFieldEvent, window, cx| {
                let Some(Menu::Lang { block, selected }) = this.menu.clone() else { return };
                let n = menus::filter_languages(&this.lang_field.read(cx).query()).len();
                match ev {
                    TextFieldEvent::Changed => this.menu = Some(Menu::Lang { block, selected: 0 }),
                    TextFieldEvent::Up if n > 0 => {
                        this.menu = Some(Menu::Lang { block, selected: (selected + n - 1) % n })
                    }
                    TextFieldEvent::Down if n > 0 => {
                        this.menu = Some(Menu::Lang { block, selected: (selected + 1) % n })
                    }
                    TextFieldEvent::Submit => {
                        if let Some(l) = menus::filter_languages(&this.lang_field.read(cx).query()).get(selected) {
                            this.set_lang(block, l, window, cx);
                        }
                        return;
                    }
                    TextFieldEvent::Cancel => return this.close_menu_focus(window, cx),
                    _ => {}
                }
                cx.notify();
            }),
        ];
        let mut core = Core::new(doc);
        core.markdown = true;
        let mut e = Editor {
            core,
            focus: focus.clone(),
            cache: Default::default(),
            block_bounds: Default::default(),
            caret_glide: Default::default(),
            list: ListState::new(0, ListAlignment::Top, px(super::scrollbar::OVERDRAW)),
            items: vec![],
            item_keys: vec![],
            items_key: None,
            items_base: (None, vec![]),
            items_tops: vec![],
            rich: Default::default(),
            reveal: None,
            frame: Default::default(),
            code_rows: HashMap::new(),
            slash_scroll: ScrollHandle::new(),
            slash_bar: std::rc::Rc::new(crate::design::ScrollBar::rounded(crate::design::geo().menu_r)),
            code_hscroll: Default::default(),
            mention_scroll: ScrollHandle::new(),
            link_targets: Default::default(),
            mention: None,
            content_origin: Rc::new(Cell::new(Point::default())),
            probes: RefCell::new(vec![]),
            multi_drag: None,
            multi_ends: Vec::new(),
            multi_ime: None,
            marked: None,
            dragging: false,
            marquee: None,
            drag_at: None,
            drag_scrolled: None,
            drag_active: None,
            gap_press: None,
            hover: None,
            hover_clipped: false,
            typing: false,
            handle_targets: vec![],
            callout_zone: Rc::default(),
            caret_visible: true,
            blink: None,
            goal_x: None,
            caret_row_end: None,
            slash: None,
            moment: None,
            menu: None,
            menu_closed: false,
            menu_hovered: false,
            toolbar_hidden: false,
            painter: None,
            copied_format: None,
            pointer_hidden: false,
            autoscroll: false,
            below_h: 200.,
            lit: None,
            tw_centred: false,
            tw_size: None,
            last_lang: "Plain Text".into(),
            link_field,
            link_text_field,
            link_ui: Default::default(),
            eq_field,
            number_field,
            lang_field,
            emoji_field,
            emoji_scroll: ScrollHandle::new(),
            emoji_bar: std::rc::Rc::new(crate::design::ScrollBar::rounded(0.)),
            emoji_search_active: false,
            props_ui: Default::default(),
            find: None,
            find_field,
            replace_field,
            folder,
            spoken: None,
            options: PageOptions::default(),
            layout: Default::default(),
            cat_pinned: false,
            cat_entries: Rc::default(),
            cat_stale: false,
            tocs: Default::default(),
            cat_generation: None,
            cat_width: (None, 0.),
            cat_text_w: Default::default(),
            cat_hover: None,
            cat_drag: None,
            cat_rows: vec![],
            cat_list_top: Rc::default(),
            cat_rect: Rc::default(),
            cat_pin_rect: Rc::default(),
            cat_collapsed: Default::default(),
            cat_active: None,
            cat_shown_active: None,
            // An impossible scroll position: the first frame picks the
            // active heading from the viewport, not from the caret.
            cat_seen: ((usize::MAX, 0), TITLE),
            cat_jump: None,
            cat_scroll: UniformListScrollHandle::new(),
            cat_bar: Default::default(),
            scrollbar: Rc::default(),
            block_drag: None,
            drag_fx: Default::default(),
            rendered_top: Cell::new(None),
            drop_flash: None,
            fold_anim: None,
            tables: Default::default(),
            captions: HashMap::new(),
            caption_editing: None,
            lang_btns: Rc::default(),
            img: crate::editor::picture::ImageUi::new(window.window_handle(), cx),
            heading_orders: Default::default(),
            size_pick: (0, 0),
            read_only: false,
            unchanged: None,
            restore_top: None,
            vim: Default::default(),
            spell: Default::default(),
            which_key: (false, None, false),
            _subs: subs,
        };
        e.cat_seen.1 = e.core.sel.head.block;
        e.restart_blink(window, cx);
        e
    }

    pub(crate) fn restart_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.caret_visible = true;
        // only a caret the user is typing at blinks, in the focused editor of the front
        // window, and only for BLINK_FOR after the last keystroke, click or caret move (GTK's
        // cursor-blink-timeout). Then, and anywhere else, it
        // stays still and no timer runs: each blink draws the window and wakes the app twice a
        // second. Typing, a click, focus or the window coming back starts it again.
        if !self.blinks(window) {
            self.blink = None;
            return;
        }
        let since = std::time::Instant::now();
        self.blink = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let go_on = this.update_in(cx, |e, window, cx| {
                    let on = e.blinks(window) && since.elapsed() < BLINK_FOR;
                    e.caret_visible = !e.caret_visible || !on;
                    cx.notify();
                    on
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    fn blinks(&self, window: &Window) -> bool {
        window.is_window_active() && self.focus.is_focused(window)
    }

    pub(crate) fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.core.dirty && self.marked.is_none() {
            link_targets(&mut self.core, self.options.is_known_target);
        }
        self.changed_with_scroll(ScrollIntent::RevealCaret, window, cx);
    }

    /// The selection and the text it is in, for [`Self::went_through_history`].
    pub(super) fn at_caret(&self) -> (Selection, Option<RichText>) {
        (self.core.sel, self.core.text_of(self.core.sel.head.block).cloned())
    }

    /// After undo and redo, which bring text back just as it was: a link on its way to being one
    /// stays half done. What was done with the mouse may be far from the caret, so the page only
    /// scrolls to the caret if something changed there since `before`.
    pub(super) fn went_through_history(
        &mut self,
        before: (Selection, Option<RichText>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_elsewhere = self.at_caret() == before;
        let intent = if is_elsewhere { ScrollIntent::PreserveViewport } else { ScrollIntent::RevealCaret };
        self.changed_with_scroll(intent, window, cx);
    }

    /// Pointer edits to an independent target must not scroll to an old caret.
    pub(super) fn changed_preserving_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.changed_with_scroll(ScrollIntent::PreserveViewport, window, cx);
    }

    fn changed_with_scroll(&mut self, intent: ScrollIntent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.core.extra.is_empty() && !self.multi_allowed() {
            self.core.extra.clear();
        }
        let reveal = intent == ScrollIntent::RevealCaret;
        // `$x$` typed delimiters first turns into an equation once the caret leaves it.
        self.core.equation_on_leave();
        self.keep_out_of_title();
        if reveal {
            self.core.reveal_caret();
        }
        // A folded code block opens once the caret is inside it.
        if reveal && !self.core.in_block_mode() && self.core.set_code_folded(self.core.sel.head.block, false) {
            self.keep_read_only_fold();
        }
        if self.core.dirty {
            self.multi_ends.clear();
            // The rows move under the caret: an old row end no longer applies.
            self.caret_row_end = None;
            self.core.dirty = false;
            self.typing = true;
            self.hide_link_card(cx);
            self.link_ui.target = None;
            cx.emit(EditorEvent::Changed);
            self.refresh_find(false, cx);
        }
        self.sync_slash();
        self.sync_mention();
        self.autoscroll = reveal;
        if !reveal && matches!(self.reveal, Some((crate::editor::reveal::Reveal::Caret, _))) {
            self.reveal = None;
        }
        self.restart_blink(window, cx);
        cx.notify();
    }

    /// The wheel takes over from a glide under way: the page stays where the
    /// user scrolled it until the caret moves again.
    pub(super) fn wheel_stops_glide(&mut self) {
        self.tw_centred = false;
    }

    pub(super) fn guard(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        // a right-click or block menu is in front: the page takes no keys (Radix's menu has them)
        if self.menu_holds_keys() && self.focus.is_focused(window) {
            false
        } else if self.focus.is_focused(window) {
            true
        } else {
            cx.propagate();
            false
        }
    }

    /// The right-click menu or a block handle's menu is open: keys don't reach the page behind it.
    pub(super) fn menu_holds_keys(&self) -> bool {
        matches!(self.menu, Some(Menu::Ctx { .. } | Menu::Block { .. }))
    }

    pub(crate) fn close_menu_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.menu_hovered = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn on_save(&mut self, _: &k::Save, window: &mut Window, cx: &mut Context<Self>) {
        if !self.guard(window, cx) {
            return;
        }
        self.core.break_coalescing();
        cx.emit(EditorEvent::Save);
    }

    /// Attach every editor action to the root element.
    pub(crate) fn register_actions(&self, d: Div, cx: &mut Context<Self>) -> Div {
        d.on_action(guard(cx, Self::on_move_left))
            .on_action(guard(cx, Self::on_move_right))
            .on_action(guard(cx, Self::on_move_up))
            .on_action(guard(cx, Self::on_move_down))
            .on_action(guard(cx, Self::on_select_left))
            .on_action(guard(cx, Self::on_select_right))
            .on_action(guard(cx, Self::on_select_up))
            .on_action(guard(cx, Self::on_select_down))
            .on_action(guard(cx, Self::on_word_left))
            .on_action(guard(cx, Self::on_word_right))
            .on_action(guard(cx, Self::on_select_word_left))
            .on_action(guard(cx, Self::on_select_word_right))
            .on_action(guard(cx, Self::on_line_start))
            .on_action(guard(cx, Self::on_line_end))
            .on_action(guard(cx, Self::on_select_line_start))
            .on_action(guard(cx, Self::on_select_line_end))
            .on_action(guard(cx, Self::on_doc_start))
            .on_action(guard(cx, Self::on_page_up))
            .on_action(guard(cx, Self::on_page_down))
            .on_action(guard(cx, Self::on_select_page_up))
            .on_action(guard(cx, Self::on_select_page_down))
            .on_action(guard(cx, Self::on_doc_end))
            .on_action(guard(cx, Self::on_select_to_doc_start))
            .on_action(guard(cx, Self::on_select_to_doc_end))
            .on_action(guard(cx, |e, _: &k::VimCtrlR, w, cx| e.vim_ctrl('r', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlD, w, cx| e.vim_ctrl('d', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlU, w, cx| e.vim_ctrl('u', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlO, w, cx| e.vim_ctrl('o', w, cx)))
            .on_action(guard(cx, |e, _: &k::VimCtrlI, w, cx| {
                // off the Mac Italic is Ctrl+I too: in Visual, where there is nowhere to jump, it is that
                e.vim_ctrl('i', w, cx)
            }))
            .on_action(guard(cx, Self::on_backspace))
            .on_action(guard(cx, Self::on_delete))
            .on_action(guard(cx, Self::on_delete_word_back))
            .on_action(guard(cx, Self::on_delete_word_forward))
            .on_action(guard(cx, Self::on_delete_to_line_start))
            .on_action(guard(cx, Self::on_delete_to_line_end))
            .on_action(guard(cx, Self::on_enter))
            .on_action(guard(cx, Self::on_soft_break))
            .on_action(guard(cx, Self::on_toggle_todo))
            .on_action(guard(cx, Self::on_tab))
            .on_action(guard(cx, Self::on_shift_tab))
            .on_action(guard(cx, Self::on_escape))
            .on_action(guard(cx, |e, _: &k::NextOccurrence, w, cx| e.multi_key("next", w, cx)))
            .on_action(guard(cx, |e, _: &k::SplitSelection, w, cx| e.multi_key("split", w, cx)))
            .on_action(guard(cx, |e, _: &k::CaretAbove, w, cx| e.multi_key("above", w, cx)))
            .on_action(guard(cx, |e, _: &k::CaretBelow, w, cx| e.multi_key("below", w, cx)))
            .on_action(guard(cx, Self::on_select_all))
            // Also while the keyboard is in the search field.
            .on_action(cx.listener(|e, _: &k::Find, w, cx| e.open_find(false, w, cx)))
            .on_action(cx.listener(|e, _: &k::FindAndReplace, w, cx| e.open_find(!e.read_only, w, cx)))
            .on_action(cx.listener(|e, _: &k::FindNext, w, cx| e.step_find(true, w, cx)))
            .on_action(cx.listener(|e, _: &k::FindPrevious, w, cx| e.step_find(false, w, cx)))
            .on_action(guard(cx, Self::on_copy))
            .on_action(guard(cx, Self::on_copy_markdown))
            .on_action(guard(cx, Self::on_space_cjk))
            .on_action(guard(cx, |e, _: &k::FormatJson, w, cx| e.format_json(JsonFormat::Pretty, w, cx)))
            .on_action(guard(cx, |e, _: &k::CompactJson, w, cx| e.format_json(JsonFormat::Compact, w, cx)))
            .on_action(guard(cx, Self::on_cut))
            .on_action(guard(cx, Self::on_paste))
            .on_action(guard(cx, Self::on_paste_plain))
            .on_action(guard(cx, Self::on_undo))
            .on_action(guard(cx, Self::on_redo))
            .on_action(guard(cx, Self::on_save))
            .on_action(guard(cx, Self::on_bold))
            .on_action(guard(cx, Self::on_italic))
            .on_action(guard(cx, Self::on_underline))
            .on_action(guard(cx, Self::on_strike))
            .on_action(guard(cx, Self::on_inline_code))
            .on_action(guard(cx, Self::on_link))
            .on_action(guard(cx, Self::on_copy_format))
            .on_action(guard(cx, Self::on_paste_format))
            .on_action(guard(cx, Self::on_turn_text))
            .on_action(guard(cx, Self::on_turn_h1))
            .on_action(guard(cx, Self::on_turn_h2))
            .on_action(guard(cx, Self::on_turn_h3))
            .on_action(guard(cx, Self::on_turn_h4))
            .on_action(guard(cx, Self::on_turn_h5))
            .on_action(guard(cx, Self::on_turn_h6))
            .on_action(guard(cx, Self::on_turn_h7))
            .on_action(guard(cx, Self::on_turn_h8))
            .on_action(guard(cx, Self::on_turn_h9))
            .on_action(guard(cx, Self::on_turn_ordered))
            .on_action(guard(cx, Self::on_turn_bullet))
            .on_action(guard(cx, Self::on_turn_todo))
            .on_action(guard(cx, Self::on_turn_code))
            .on_action(guard(cx, Self::on_turn_quote))
            .on_action(guard(cx, Self::on_insert_divider))
            .on_action(guard(cx, Self::on_insert_table))
            .on_action(guard(cx, Self::on_align_left))
            .on_action(guard(cx, Self::on_align_center))
            .on_action(guard(cx, Self::on_align_right))
            .on_action(guard(cx, Self::on_move_block_up))
            .on_action(guard(cx, Self::on_move_block_down))
    }
}

/// An editor action handler, which first puts back what several carets were composing.
fn guard<A: Action, F: Fn(&mut Editor, &A, &mut Window, &mut Context<Editor>) + 'static>(
    cx: &mut Context<Editor>,
    f: F,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |e, a: &A, w, cx| {
        e.restore_multi_ime();
        f(e, a, w, cx)
    })
}

/// `f` on this editor, for what a component calls without a view at hand (a modal menu's `close`:
/// `Popover::modal`).
pub(crate) fn on_editor(
    cx: &Context<Editor>,
    f: impl Fn(&mut Editor, &mut Context<Editor>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let ed = cx.entity().downgrade();
    move |_, cx| {
        let _ = ed.update(cx, |e, cx| f(e, cx));
    }
}
