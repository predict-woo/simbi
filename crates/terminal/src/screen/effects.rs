//! What a program's output asks of the terminal besides drawing: answers, a new title, the bell.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use libghostty_vt::{
    Terminal,
    terminal::{
        ClipboardLocation, ClipboardWrite, ClipboardWriteError, ColorScheme, ConformanceLevel, DeviceAttributeFeature,
        DeviceAttributes, DeviceType, PrimaryDeviceAttributes, SecondaryDeviceAttributes, SizeReportSize,
        TertiaryDeviceAttributes,
    },
};

use crate::{metrics::GridSize, theme::Appearance};

/// Collected while the engine reads a chunk of output, and taken once it is done.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Effects {
    /// Answers to the program's questions, to send as input.
    pub replies: Vec<u8>,
    pub bell: bool,
    pub title: Option<String>,
    /// Text the program copied.
    pub clipboard: Option<String>,
}

/// The state the engine's callbacks share with the [`Screen`](super::Screen) that owns the engine. The engine calls them
/// only while it reads output, on the same thread.
pub(super) struct EffectSink {
    pub collected: RefCell<Effects>,
    pub size: Cell<GridSize>,
    pub appearance: Cell<Appearance>,
}

impl EffectSink {
    pub fn connect(self: &Rc<Self>, terminal: &mut Terminal<'static, 'static>) -> libghostty_vt::error::Result<()> {
        let sink = self.clone();
        terminal.on_pty_write(move |_, reply: &[u8]| sink.collected.borrow_mut().replies.extend_from_slice(reply))?;
        let sink = self.clone();
        terminal.on_bell(move |_| sink.collected.borrow_mut().bell = true)?;
        let sink = self.clone();
        terminal.on_title_changed(move |terminal| {
            sink.collected.borrow_mut().title = Some(terminal.title().unwrap_or_default().to_owned());
        })?;
        let sink = self.clone();
        terminal.on_clipboard_write(move |_, write: ClipboardWrite<'_>| sink.copy(&write))?;
        let sink = self.clone();
        terminal.on_size(move |_| Some(sink.size.get().into()))?;
        let sink = self.clone();
        terminal.on_color_scheme(move |_| Some(sink.appearance.get().into()))?;
        terminal.on_xtversion(|_| Some(concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"))))?;
        terminal.on_device_attributes(|_| Some(device_attributes()))?;
        Ok(())
    }

    fn copy(&self, write: &ClipboardWrite<'_>) -> Result<(), ClipboardWriteError> {
        // macOS has one clipboard, and no counterpart to the selections X11 keeps next to it.
        if write.location() != ClipboardLocation::Standard {
            return Err(ClipboardWriteError::Unsupported);
        }
        let text = write.contents().find(|content| content.mime.starts_with("text/plain"));
        let text = text.ok_or(ClipboardWriteError::Unsupported)?;
        self.collected.borrow_mut().clipboard = Some(text.data.to_owned());
        Ok(())
    }
}

/// A VT220 with color, as Ghostty reports itself. Programs send this query after others that a terminal may not know, and
/// take its answer to mean that no other answer will come.
fn device_attributes() -> DeviceAttributes {
    DeviceAttributes {
        primary: PrimaryDeviceAttributes::new(ConformanceLevel::VT220, &[DeviceAttributeFeature::ANSI_COLOR]),
        secondary: SecondaryDeviceAttributes { device_type: DeviceType::VT220, firmware_version: 10, rom_cartridge: 0 },
        tertiary: TertiaryDeviceAttributes { unit_id: 0 },
    }
}

impl From<GridSize> for SizeReportSize {
    fn from(size: GridSize) -> Self {
        Self { rows: size.rows, columns: size.columns, cell_width: size.cell_width, cell_height: size.cell_height }
    }
}

impl From<Appearance> for ColorScheme {
    fn from(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::Light,
            Appearance::Dark => Self::Dark,
        }
    }
}
