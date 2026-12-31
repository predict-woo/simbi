use std::fmt;

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_foundation::{NSString, NSUserDefaults};

/// The user defaults: small per-machine values that live outside the notes folder.
///
/// The app picks one at launch and hands it down. Only the installed app may use
/// [`Defaults::standard`]; development builds and tests have a suite of their own.
#[derive(Clone)]
pub struct Defaults(Retained<NSUserDefaults>);

impl Defaults {
    /// The defaults of the running app, by its bundle identifier.
    pub fn standard() -> Self {
        Self(NSUserDefaults::standardUserDefaults())
    }

    /// Separate defaults called `name`. `None` when macOS reserves that name; the
    /// running app's own bundle identifier is one of those.
    pub fn suite(name: &str) -> Option<Self> {
        NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&NSString::from_str(name))).map(Self)
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.0.stringForKey(&NSString::from_str(key)).map(|value| value.to_string())
    }

    pub fn set_string(&self, key: &str, value: &str) {
        let value = NSString::from_str(value);
        // SAFETY: a string is one of the property list types the defaults can store.
        unsafe { self.0.setObject_forKey(Some(&value), &NSString::from_str(key)) };
    }

    /// 0 when nothing is stored.
    pub fn integer(&self, key: &str) -> i64 {
        self.0.integerForKey(&NSString::from_str(key)) as i64
    }

    pub fn set_integer(&self, key: &str, value: i64) {
        self.0.setInteger_forKey(value as isize, &NSString::from_str(key));
    }

    pub fn remove(&self, key: &str) {
        self.0.removeObjectForKey(&NSString::from_str(key));
    }
}

impl fmt::Debug for Defaults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Defaults")
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::TemporaryDefaults;

    #[test]
    fn values_are_stored_and_removed() {
        let defaults = TemporaryDefaults::new();
        assert_eq!(defaults.string("name"), None);
        assert_eq!(defaults.integer("count"), 0);

        defaults.set_string("name", "회의");
        defaults.set_integer("count", 3);
        assert_eq!(defaults.string("name").as_deref(), Some("회의"));
        assert_eq!(defaults.integer("count"), 3);

        defaults.remove("name");
        assert_eq!(defaults.string("name"), None);
    }
}
