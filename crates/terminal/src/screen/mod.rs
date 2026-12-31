//! The terminal engine, and the only place that touches it.
//!
//! The engine's types belong to the thread that made them, so a [`Screen`] lives in the view and is fed there. That keeps
//! everything that depends on the terminal's state in order: a key is encoded for the modes the program has set by then,
//! and a selection is made in the text that is on the screen. Reading output is fast enough for it: a full screen takes
//! well under a millisecond.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use libghostty_vt::{
    Terminal, TerminalOptions,
    error::Result,
    focus, paste,
    screen::Screen as ActiveScreen,
    style::RgbColor,
    terminal::{ColorScheme, Mode, ScrollViewport, Scrollbar},
};

use crate::{
    keys::{KeyEncoder, KeyInput, OptionKey},
    links::{self, Link},
    metrics::{CellPosition, GridSize},
    mouse::{MouseEncoder, MouseReport},
    theme::TerminalColors,
};

mod effects;
mod frame;
mod selection;

use effects::EffectSink;
pub(crate) use effects::Effects;
use frame::FrameReader;
pub(crate) use frame::{Cell as FrameCell, Cursor, CursorShape, Frame, Row, Span};
use selection::SelectionGesture;
pub(crate) use selection::viewport_point;

/// Memory for the rows above the visible ones, as much as Ghostty uses. The engine counts it in bytes, although its Rust
/// documentation says lines.
const SCROLLBACK_BYTES: usize = 10_000_000;

/// Added to a bracketed paste: `ESC [200~` before it and `ESC [201~` after it.
const PASTE_BRACKETS: usize = 12;

/// Where the mouse is: in device pixels from the top left of the grid, and the cell nearest to that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerPosition {
    pub x: f64,
    pub y: f64,
    pub cell: CellPosition,
}

pub(crate) struct Screen {
    terminal: Terminal<'static, 'static>,
    sink: Rc<EffectSink>,
    reader: FrameReader,
    frame: Frame,
    keys: KeyEncoder,
    mouse: MouseEncoder,
    selection: SelectionGesture,
}

impl Screen {
    pub fn new(size: GridSize, colors: &TerminalColors) -> Result<Self> {
        let mut terminal =
            Terminal::new(TerminalOptions { cols: size.columns, rows: size.rows, max_scrollback: SCROLLBACK_BYTES })?;
        terminal.resize(size.columns, size.rows, size.cell_width, size.cell_height)?;
        let sink = Rc::new(EffectSink {
            collected: RefCell::default(),
            size: Cell::new(size),
            appearance: Cell::new(colors.appearance),
        });
        sink.connect(&mut terminal)?;
        // Counts an emoji made of several code points as one character two columns wide. Programs count it that way too.
        terminal.set_mode(Mode::GRAPHEME_CLUSTER, true)?;
        let mut screen = Self {
            terminal,
            sink,
            reader: FrameReader::new()?,
            frame: Frame::default(),
            keys: KeyEncoder::new()?,
            mouse: MouseEncoder::new()?,
            selection: SelectionGesture::new()?,
        };
        screen.apply_colors(colors)?;
        Ok(screen)
    }

    /// Reads output of the program.
    pub fn feed(&mut self, output: &[u8]) {
        self.terminal.vt_write(output);
    }

    /// What the output read since the last call asks for.
    pub fn take_effects(&mut self) -> Effects {
        self.sink.collected.take()
    }

    pub fn size(&self) -> GridSize {
        self.sink.size.get()
    }

    pub fn resize(&mut self, size: GridSize) {
        // The engine answers a program that wants to be told while it resizes, so the new size has to be known by then.
        self.sink.size.set(size);
        let result = self.terminal.resize(size.columns, size.rows, size.cell_width, size.cell_height);
        log_failure("resize", result);
    }

    /// Replaces the colors, and returns what to tell a program that wants to know whether they are light or dark.
    pub fn set_colors(&mut self, colors: &TerminalColors) -> Vec<u8> {
        log_failure("set the colors of", self.apply_colors(colors));
        if self.sink.appearance.replace(colors.appearance) == colors.appearance
            || !self.has_mode(Mode::COLOR_SCHEME_REPORT)
        {
            return Vec::new();
        }
        let mut report = [0; 16];
        let length = ColorScheme::from(colors.appearance).encode_report(&mut report);
        length.map_or_else(|_| Vec::new(), |length| report[..length].to_vec())
    }

    fn apply_colors(&mut self, colors: &TerminalColors) -> Result<()> {
        let mut palette = self.terminal.default_color_palette()?;
        for (entry, color) in palette.0.iter_mut().zip(colors.ansi) {
            *entry = engine_color(color);
        }
        self.terminal
            .set_default_color_palette(Some(palette))?
            .set_default_fg_color(Some(engine_color(colors.foreground)))?
            .set_default_bg_color(Some(engine_color(colors.background)))?
            .set_default_cursor_color(Some(engine_color(colors.cursor)))?;
        Ok(())
    }

    /// Whether the program is in the middle of drawing and wants the last finished frame to stay up.
    pub fn is_updating(&self) -> bool {
        self.has_mode(Mode::SYNC_OUTPUT)
    }

    /// Shows what the program has drawn so far, for one that never finishes.
    pub fn end_update(&mut self) {
        log_failure("end the update of", self.terminal.set_mode(Mode::SYNC_OUTPUT, false).map(drop));
    }

    /// What to paint: the current contents, or the last finished ones while the program is updating them.
    pub fn frame(&mut self) -> &Frame {
        if !self.is_updating() || self.frame.rows.is_empty() {
            log_failure("read", self.reader.read(&self.terminal, &mut self.frame));
        }
        &self.frame
    }

    pub fn encode_key(&mut self, input: &KeyInput, option: OptionKey) -> Vec<u8> {
        self.keys.encode(&self.terminal, input, option).unwrap_or_else(|error| {
            tracing::warn!("a key could not be encoded: {error}");
            Vec::new()
        })
    }

    /// Text to send for a paste, with marks around it if the program wants to tell it from typing.
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        let mut text = text.as_bytes().to_vec();
        let mut encoded = vec![0; text.len() + PASTE_BRACKETS];
        match paste::encode(&mut text, self.has_mode(Mode::BRACKETED_PASTE), &mut encoded) {
            Ok(length) => encoded.truncate(length),
            Err(error) => {
                tracing::warn!("a paste could not be encoded: {error}");
                encoded.clear();
            }
        }
        encoded
    }

    /// What to tell a program that wants to know when the terminal gains or loses the keyboard.
    pub fn encode_focus(&self, focused: bool) -> Vec<u8> {
        if !self.has_mode(Mode::FOCUS_EVENT) {
            return Vec::new();
        }
        let event = if focused { focus::Event::Gained } else { focus::Event::Lost };
        let mut report = [0; 8];
        event.encode(&mut report).map_or_else(|_| Vec::new(), |length| report[..length].to_vec())
    }

    /// Whether the program wants the mouse for itself.
    pub fn tracks_mouse(&self) -> bool {
        self.terminal.is_mouse_tracking().unwrap_or(false)
    }

    pub fn encode_mouse(&mut self, report: &MouseReport) -> Vec<u8> {
        self.mouse.encode(&self.terminal, report, self.sink.size.get()).unwrap_or_else(|error| {
            tracing::warn!("a mouse event could not be encoded: {error}");
            Vec::new()
        })
    }
}

/// Scrolling.
impl Screen {
    /// Moves through the scrollback, up for positive rows.
    pub fn scroll(&mut self, rows: i32) {
        self.terminal.scroll_viewport(ScrollViewport::Delta(-(rows as isize)));
    }

    pub fn scroll_to_row(&mut self, row: u64) {
        self.terminal.scroll_viewport(ScrollViewport::Row(usize::try_from(row).unwrap_or(usize::MAX)));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.terminal.scroll_viewport(ScrollViewport::Bottom);
    }

    /// Where the visible rows are among all rows. `None` when they are all there is.
    pub fn scroll_position(&self) -> Option<Scrollbar> {
        self.terminal.scrollbar().ok().filter(|position| position.total > position.len)
    }

    /// Whether the wheel should move through a full-screen program with the arrow keys. Such programs have no scrollback,
    /// and most of them scroll with these keys.
    pub fn scrolls_with_arrow_keys(&self) -> bool {
        self.terminal.active_screen().is_ok_and(|screen| screen == ActiveScreen::Alternate)
            && self.has_mode(Mode::ALT_SCROLL)
    }
}

/// Selecting text and following links.
impl Screen {
    pub fn press(&mut self, pointer: PointerPosition, click_count: usize) {
        log_failure("select in", self.selection.press(&self.terminal, pointer, self.sink.size.get(), click_count));
    }

    pub fn drag(&mut self, pointer: PointerPosition, rectangle: bool) {
        log_failure("select in", self.selection.drag(&self.terminal, pointer, self.sink.size.get(), rectangle));
    }

    pub fn release(&mut self, pointer: PointerPosition) {
        log_failure("select in", self.selection.release(&self.terminal, pointer));
    }

    /// Scrolls while a selection is dragged past the top or bottom. Returns whether it is.
    pub fn autoscroll(&mut self, pointer: PointerPosition, rectangle: bool) -> bool {
        let size = self.sink.size.get();
        self.selection.autoscroll(&mut self.terminal, pointer, size, rectangle).unwrap_or(false)
    }

    pub fn select_all(&mut self) {
        let result = self.terminal.select_all().and_then(|all| self.terminal.set_selection(all.as_ref()));
        log_failure("select all of", result.map(drop));
    }

    pub fn clear_selection(&mut self) {
        log_failure("clear the selection of", self.terminal.set_selection(None).map(drop));
    }

    pub fn selected_text(&self) -> Option<String> {
        selection::selected_text(&self.terminal).unwrap_or(None)
    }

    pub fn link_at(&self, cell: CellPosition) -> Option<Link> {
        links::link_at(&self.terminal, cell).unwrap_or(None)
    }

    fn has_mode(&self, mode: Mode) -> bool {
        self.terminal.mode(mode).unwrap_or(false)
    }
}

/// The engine fails when it runs out of memory or is used wrongly. Neither is worth taking the terminal down for: the
/// next output or keystroke tries again.
fn log_failure(what: &str, result: Result<()>) {
    if let Err(error) = result {
        tracing::warn!("could not {what} the terminal: {error}");
    }
}

fn engine_color(color: gpui_kit::Rgba) -> RgbColor {
    let channel = |value: f32| (value * 255.).round() as u8;
    RgbColor { r: channel(color.r), g: channel(color.g), b: channel(color.b) }
}

#[cfg(test)]
mod tests;
