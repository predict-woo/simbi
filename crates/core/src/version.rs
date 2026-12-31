use objc2_foundation::{NSBundle, NSString, ns_string};

/// The version of the running app, or `None` outside a bundle, as in development.
pub fn running_version() -> Option<String> {
    let version = NSBundle::mainBundle().objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?;
    version.downcast::<NSString>().ok().map(|version| version.to_string())
}
