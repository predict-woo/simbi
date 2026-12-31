//! Which copy of Simbi is running.

use objc2_foundation::{NSBundle, NSString, ns_string};

/// What macOS knows the released app by. Its settings and permissions hang on it.
const RELEASED: &str = "app.getsimbi.mac";

/// Whether this is the app that people install. Any other copy, such as one that `cargo run`
/// starts, keeps its settings, its log and its models apart from that one's.
pub fn is_released_app() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some_and(|identifier| identifier.to_string() == RELEASED)
}

/// The version of the running app, or `None` outside a bundle.
pub fn running_version() -> Option<String> {
    let version = NSBundle::mainBundle().objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?;
    version.downcast::<NSString>().ok().map(|version| version.to_string())
}
