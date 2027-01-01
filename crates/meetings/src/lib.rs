//! Notices when a meeting may have started.
//!
//! A meeting can't be seen from outside, but an app that starts to use the microphone and goes on
//! with it can. [`App::using`] says which app that is, and [`Detection`] when it is worth asking the
//! user about it.
//!
//! The rules and the lists of apps are adapted from [anarlog](https://github.com/fastrepl/anarlog),
//! see `LICENSE`.

mod apps;
mod detection;
mod running;

pub use apps::App;
pub use detection::Detection;
