//! Selecting text with the mouse.

use std::time::Duration;

use libghostty_vt::{
    Terminal,
    error::Result,
    fmt::Format,
    selection::{
        FormatOptions,
        gesture::{Autoscroll, AutoscrollTickEvent, DragEvent, Geometry, Gesture, PressEvent, ReleaseEvent},
    },
    terminal::{Point, PointCoordinate, ScrollViewport},
};

use super::PointerPosition;
use crate::metrics::{CellPosition, GridSize};

/// The engine counts presses by comparing their times, but the system already counted them with the user's own
/// double-click speed. So the engine is given invented times: the same for presses that belong together, and further
/// apart than this otherwise.
const REPEAT_INTERVAL: Duration = Duration::from_millis(1);

/// Turns a press, drag and release into a selection. One press selects by character, two by word and three by line.
pub(super) struct SelectionGesture {
    gesture: Gesture<'static>,
    press: PressEvent<'static>,
    drag: DragEvent<'static>,
    release: ReleaseEvent<'static>,
    tick: AutoscrollTickEvent<'static>,
    clock: Duration,
}

impl SelectionGesture {
    pub fn new() -> Result<Self> {
        let mut press = PressEvent::new()?;
        press.set_repeat_interval(REPEAT_INTERVAL)?;
        Ok(Self {
            gesture: Gesture::new()?,
            press,
            drag: DragEvent::new()?,
            release: ReleaseEvent::new()?,
            tick: AutoscrollTickEvent::new()?,
            clock: Duration::ZERO,
        })
    }

    pub fn press(
        &mut self,
        terminal: &Terminal<'_, '_>,
        pointer: PointerPosition,
        grid: GridSize,
        click_count: usize,
    ) -> Result<()> {
        if click_count <= 1 {
            self.clock += REPEAT_INTERVAL * 2;
        }
        let cell = terminal.grid_ref(viewport_point(pointer.cell))?;
        self.press
            .set_position(pointer.x, pointer.y)?
            .set_time(self.clock)?
            .set_repeat_distance(grid.cell_width.into())?;
        let selection = self.press.apply(&mut self.gesture, terminal, cell)?;
        terminal.set_selection(selection.as_ref())?;
        Ok(())
    }

    /// Extends the selection to the pointer, as a rectangle of columns if asked to.
    pub fn drag(
        &mut self,
        terminal: &Terminal<'_, '_>,
        pointer: PointerPosition,
        grid: GridSize,
        rectangle: bool,
    ) -> Result<()> {
        let cell = terminal.grid_ref(viewport_point(pointer.cell))?;
        self.drag.set_position(pointer.x, pointer.y)?.set_rectangle(rectangle)?;
        let selection = self.drag.apply(&mut self.gesture, terminal, cell, geometry(grid))?;
        terminal.set_selection(selection.as_ref())?;
        Ok(())
    }

    pub fn release(&mut self, terminal: &Terminal<'_, '_>, pointer: PointerPosition) -> Result<()> {
        let cell = terminal.grid_ref(viewport_point(pointer.cell))?;
        self.release.apply(&mut self.gesture, terminal, Some(cell))
    }

    /// Scrolls a line and extends the selection while the pointer is held above or below the terminal. Returns whether it
    /// is.
    pub fn autoscroll(
        &mut self,
        terminal: &mut Terminal<'_, '_>,
        pointer: PointerPosition,
        grid: GridSize,
        rectangle: bool,
    ) -> Result<bool> {
        let lines = match self.gesture.autoscroll(terminal)? {
            Autoscroll::Up => -1,
            Autoscroll::Down => 1,
            _ => return Ok(false),
        };
        terminal.scroll_viewport(ScrollViewport::Delta(lines));
        self.tick.set_position(pointer.x, pointer.y)?.set_rectangle(rectangle)?;
        let cell = coordinate(pointer.cell);
        let selection = self.tick.apply(&mut self.gesture, terminal, cell, geometry(grid))?;
        terminal.set_selection(selection.as_ref())?;
        Ok(true)
    }
}

/// The selected text, with lines the terminal wrapped joined again.
pub(super) fn selected_text(terminal: &Terminal<'_, '_>) -> Result<Option<String>> {
    let options = FormatOptions::new().with_emit_format(Format::Plain).with_unwrap(true).with_trim(true);
    let text = terminal.format_selection_alloc(None, options)?;
    Ok(text.map(|text| String::from_utf8_lossy(&text).into_owned()).filter(|text| !text.is_empty()))
}

pub(crate) fn viewport_point(cell: CellPosition) -> Point {
    Point::Viewport(coordinate(cell))
}

fn coordinate(cell: CellPosition) -> PointCoordinate {
    PointCoordinate { x: cell.column, y: cell.row.into() }
}

fn geometry(grid: GridSize) -> Geometry {
    Geometry {
        columns: grid.columns.into(),
        cell_width: grid.cell_width,
        padding_left: 0,
        screen_height: u32::from(grid.rows) * grid.cell_height,
    }
}
