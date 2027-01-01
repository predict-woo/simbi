//! The Mac's own file manager.

use std::path::PathBuf;

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSURL};

/// Shows `items` in the Finder, all selected.
pub fn reveal_in_finder(items: &[PathBuf]) {
    let urls: Vec<_> = items.iter().filter_map(NSURL::from_file_path).collect();
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&urls));
}
