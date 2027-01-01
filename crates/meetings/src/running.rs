//! Which app a process belongs to.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSFileManager, NSString};

use crate::App;

/// These make the calls of FaceTime, and of an iPhone nearby.
const CALL_DAEMONS: &[&str] =
    &["/usr/libexec/avconferenced", "com.apple.TelephonyUtilities", "com.apple.avconferenced"];
const FACETIME: &str = "com.apple.FaceTime";
const PHONE: &str = "com.apple.mobilephone";

/// Safari and other apps have the web's sound recorded by a process of the system's.
const WEBKIT: &str = "com.apple.WebKit.";

impl App {
    /// The app that the user would name if the process with this id used the microphone. `None` if
    /// there is no such process any more.
    pub fn using(process: i32) -> Option<Self> {
        let executable = executable(process);
        if let Some(app) = executable.as_deref().and_then(outermost_app).and_then(|bundle| Self::in_bundle(&bundle)) {
            return Some(app);
        }
        let running = NSRunningApplication::runningApplicationWithProcessIdentifier(process);
        let id = running.as_ref().and_then(|running| running.bundleIdentifier()).map(|id| id.to_string());
        let name = running.as_ref().and_then(|running| running.localizedName()).map(|name| name.to_string());
        if let (Some(id), Some(name)) = (&id, &name)
            && id.starts_with(WEBKIT)
            && let Some(owner) = owner_of_web_process(name)
        {
            return Some(owner);
        }
        let id = id.or_else(|| Some(executable.as_ref()?.to_string_lossy().into_owned()))?;
        if CALL_DAEMONS.iter().any(|daemon| id.starts_with(daemon)) {
            return Some(Self::of_call_daemon());
        }
        let name = name.or_else(|| Some(executable?.file_name()?.to_string_lossy().into_owned()));
        Some(Self::new(id.clone(), name.unwrap_or(id)))
    }

    /// The app with this identifier, whether or not it is on this Mac.
    pub fn with_id(id: &str) -> Self {
        let place = NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(id));
        let installed = place.and_then(|url| Self::in_bundle(&url.to_file_path()?));
        installed.unwrap_or_else(|| Self::new(id, id))
    }

    fn in_bundle(path: &Path) -> Option<Self> {
        let path = NSString::from_str(path.to_str()?);
        let id = NSBundle::bundleWithPath(&path)?.bundleIdentifier()?.to_string();
        let name = NSFileManager::defaultManager().displayNameAtPath(&path).to_string();
        // Some users have the Finder show it.
        Some(Self::new(id, name.strip_suffix(".app").unwrap_or(&name)))
    }

    fn of_call_daemon() -> Self {
        let is_running = |id: &str| {
            !NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(id)).is_empty()
        };
        let id = if is_running(PHONE) && !is_running(FACETIME) { PHONE } else { FACETIME };
        Self::new(id, id)
    }
}

fn executable(process: i32) -> Option<PathBuf> {
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: it writes at most as many bytes as the buffer is said to have.
    let length = unsafe { libc::proc_pidpath(process, path.as_mut_ptr().cast(), path.len() as u32) };
    let path = path.get(..usize::try_from(length).ok()?).filter(|path| !path.is_empty())?;
    Some(OsStr::from_bytes(path).into())
}

/// Apps have others inside them, for their helpers.
fn outermost_app(executable: &Path) -> Option<PathBuf> {
    let is_app = |path: &&Path| path.extension().is_some_and(|extension| extension == "app");
    executable.ancestors().filter(is_app).last().map(Path::to_owned)
}

/// Such a process is called "Safari Graphics and Media", so its app's name comes first in every
/// language that puts it there.
fn owner_of_web_process(name: &str) -> Option<App> {
    let running = NSWorkspace::sharedWorkspace().runningApplications();
    let owners = running.iter().filter_map(|app| {
        let id = app.bundleIdentifier()?.to_string();
        let owner = app.localizedName()?.to_string();
        (!id.starts_with(WEBKIT) && name.starts_with(&owner)).then(|| App::new(id, owner))
    });
    owners.max_by_key(|app| app.name.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_belongs_to_the_app_around_it() {
        let helper = "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/\
                      Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
        assert_eq!(outermost_app(Path::new(helper)), Some("/Applications/Google Chrome.app".into()));
        assert_eq!(outermost_app(Path::new("/usr/libexec/avconferenced")), None);
    }

    #[test]
    fn a_program_that_is_no_app_goes_by_its_path() {
        let this_test = App::using(std::process::id() as i32).unwrap();
        let path = std::env::current_exe().unwrap();
        assert_eq!(this_test.id, path.to_str().unwrap());
        assert_eq!(this_test.name, path.file_name().unwrap().to_str().unwrap());
    }

    #[test]
    fn a_process_that_is_gone_has_no_app() {
        assert_eq!(App::using(i32::MAX), None);
    }

    #[test]
    fn an_app_goes_by_its_identifier_and_the_name_in_the_finder() {
        let app = App::in_bundle(Path::new("/System/Applications/FaceTime.app")).unwrap();
        assert_eq!(app, App { id: FACETIME.into(), name: "FaceTime".into() });
        assert_eq!(App::with_id(FACETIME), app);
        assert_eq!(App::with_id("com.example.calls").name, "com.example.calls");
    }
}
