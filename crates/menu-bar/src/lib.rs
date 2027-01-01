//! An item in the menu bar that opens a menu or a panel, and the panel's looks: a sheet of glass
//! that grows out of the item and shrinks back into it.
//!
//! What the panel shows is not decided here. It can be any window that draws into a view.

mod elsewhere;
mod item;
mod motion;
mod panel;
mod picture;
mod target;

pub use item::{Anchor, Entry, Event, StatusItem};
pub use motion::SHRINKING;
pub use panel::{Look, Margin, Panel};
pub use picture::Picture;
