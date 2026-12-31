//! The mouse, for programs that ask to be told about it.
//!
//! The wheel handling is adapted from herdr-app's `terminal.rs` (<https://github.com/herdrdev/herdr-app>, Apache-2.0).

use gpui_kit::{Modifiers, MouseButton, Pixels, Point, ScrollDelta, Size, TouchPhase, point};
use libghostty_vt::{
    Terminal,
    error::Result,
    key::Mods,
    mouse::{Action, Button, Encoder, EncoderSize, Event, Position},
};

use crate::{metrics::GridSize, screen::PointerPosition};

/// How far one notch of a mouse wheel scrolls, as in Ghostty.
const LINES_PER_NOTCH: f32 = 3.;

/// Something the mouse did.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MouseReport {
    pub action: Action,
    /// The button pressed, released or, while moving, held.
    pub button: Option<Button>,
    pub modifiers: Modifiers,
    pub pointer: PointerPosition,
}

/// Encodes what the mouse did in whichever protocol the program asked for, or as nothing if it did not ask.
pub(crate) struct MouseEncoder {
    encoder: Encoder<'static>,
    event: Event<'static>,
}

impl MouseEncoder {
    pub fn new() -> Result<Self> {
        let mut encoder = Encoder::new()?;
        // Reports a move once per cell and not once per pixel.
        encoder.set_track_last_cell(true);
        Ok(Self { encoder, event: Event::new()? })
    }

    pub fn encode(&mut self, terminal: &Terminal<'_, '_>, report: &MouseReport, grid: GridSize) -> Result<Vec<u8>> {
        self.encoder
            .set_options_from_terminal(terminal)
            .set_size(EncoderSize {
                screen_width: u32::from(grid.columns) * grid.cell_width,
                screen_height: u32::from(grid.rows) * grid.cell_height,
                cell_width: grid.cell_width,
                cell_height: grid.cell_height,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            })
            .set_any_button_pressed(report.button.is_some() && report.action != Action::Release);
        let mut mods = Mods::empty();
        mods.set(Mods::SHIFT, report.modifiers.shift);
        mods.set(Mods::ALT, report.modifiers.alt);
        mods.set(Mods::CTRL, report.modifiers.control);
        self.event
            .set_action(report.action)
            .set_button(report.button)
            .set_mods(mods)
            .set_position(Position { x: report.pointer.x as f32, y: report.pointer.y as f32 });
        let mut bytes = Vec::new();
        self.encoder.encode_to_vec(&self.event, &mut bytes)?;
        Ok(bytes)
    }
}

/// The engine's name for a button, for those programs can be told about.
pub(crate) fn button(button: MouseButton) -> Option<Button> {
    match button {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Right => Some(Button::Right),
        MouseButton::Middle => Some(Button::Middle),
        MouseButton::Navigate(_) => None,
    }
}

/// Programs know the wheel as four more buttons, pressed once per step.
pub(crate) fn wheel_buttons(steps: Point<i32>) -> impl Iterator<Item = Button> {
    let vertical = if steps.y > 0 { Button::Four } else { Button::Five };
    let horizontal = if steps.x > 0 { Button::Six } else { Button::Seven };
    let presses = |button, steps: i32| std::iter::repeat_n(button, steps.unsigned_abs() as usize);
    presses(vertical, steps.y).chain(presses(horizontal, steps.x))
}

/// Turns wheel and trackpad movement into whole cells.
#[derive(Debug, Default)]
pub(crate) struct WheelSteps {
    /// The part of a cell a trackpad gesture has moved without reaching the next one.
    remainder: Point<f32>,
}

impl WheelSteps {
    /// The columns and rows to scroll by. Positive steps move toward the start of the line and the oldest output.
    pub fn advance(&mut self, delta: ScrollDelta, phase: TouchPhase, cell: Size<Pixels>) -> Point<i32> {
        match delta {
            ScrollDelta::Lines(notches) => point(notch_steps(notches.x, 1.), notch_steps(notches.y, LINES_PER_NOTCH)),
            ScrollDelta::Pixels(moved) => {
                if phase == TouchPhase::Started {
                    self.remainder = Point::default();
                }
                self.remainder.x += moved.x / cell.width;
                self.remainder.y += moved.y / cell.height;
                let steps = self.remainder.map(f32::trunc);
                self.remainder.x -= steps.x;
                self.remainder.y -= steps.y;
                steps.map(|steps| steps as i32)
            }
        }
    }
}

/// macOS reports a slowly turned notch as a fraction of one, which still has to scroll.
fn notch_steps(notches: f32, lines_per_notch: f32) -> i32 {
    if notches == 0. { 0 } else { (notches.signum() * notches.abs().max(1.) * lines_per_notch) as i32 }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{px, size};
    use libghostty_vt::TerminalOptions;

    use super::*;
    use crate::metrics::CellPosition;

    const GRID: GridSize = GridSize { columns: 80, rows: 24, cell_width: 10, cell_height: 20 };

    fn encode_after(setup: &str, report: &MouseReport) -> String {
        let mut terminal = Terminal::new(TerminalOptions { cols: 80, rows: 24, max_scrollback: 0 }).unwrap();
        terminal.vt_write(setup.as_bytes());
        String::from_utf8(MouseEncoder::new().unwrap().encode(&terminal, report, GRID).unwrap()).unwrap()
    }

    fn report(action: Action, button: Option<Button>) -> MouseReport {
        let pointer = PointerPosition { x: 25., y: 45., cell: CellPosition { column: 2, row: 2 } };
        MouseReport { action, button, modifiers: Modifiers::default(), pointer }
    }

    #[test]
    fn a_program_that_did_not_ask_is_told_nothing() {
        assert_eq!(encode_after("", &report(Action::Press, Some(Button::Left))), "");
    }

    #[test]
    fn presses_and_releases_are_reported_with_their_cell() {
        let setup = "\x1b[?1000h\x1b[?1006h";
        assert_eq!(encode_after(setup, &report(Action::Press, Some(Button::Left))), "\x1b[<0;3;3M");
        assert_eq!(encode_after(setup, &report(Action::Release, Some(Button::Left))), "\x1b[<0;3;3m");
        assert_eq!(encode_after(setup, &report(Action::Motion, Some(Button::Left))), "");
    }

    #[test]
    fn dragging_and_hovering_are_reported_when_asked_for() {
        assert_eq!(
            encode_after("\x1b[?1002h\x1b[?1006h", &report(Action::Motion, Some(Button::Left))),
            "\x1b[<32;3;3M"
        );
        assert_eq!(encode_after("\x1b[?1003h\x1b[?1006h", &report(Action::Motion, None)), "\x1b[<35;3;3M");
    }

    #[test]
    fn a_trackpad_adds_up_small_moves_and_starts_over_with_each_gesture() {
        let cell = size(px(10.), px(20.));
        let mut wheel = WheelSteps::default();
        let mut moved = |y, phase| wheel.advance(ScrollDelta::Pixels(point(px(0.), px(y))), phase, cell).y;
        assert_eq!(moved(12., TouchPhase::Started), 0);
        assert_eq!(moved(12., TouchPhase::Moved), 1);
        assert_eq!(moved(-45., TouchPhase::Moved), -2);
        assert_eq!(moved(19., TouchPhase::Started), 0);
    }

    #[test]
    fn the_slowest_notch_of_a_wheel_still_scrolls() {
        let cell = size(px(10.), px(20.));
        let steps = WheelSteps::default().advance(ScrollDelta::Lines(point(0., -0.1)), TouchPhase::Moved, cell);
        assert_eq!(steps, point(0, -3));
        assert_eq!(wheel_buttons(steps).collect::<Vec<_>>(), [Button::Five; 3]);
    }
}
