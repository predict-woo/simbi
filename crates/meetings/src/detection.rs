//! When to ask the user.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::App;

/// Within this time after the user was asked about an app, it is most likely still the same meeting:
/// some apps let go of the microphone while one is muted.
const SAME_MEETING: Duration = Duration::from_secs(10 * 60);

/// Follows who uses the microphone, and says when that looks like a meeting. Every use of it counts
/// at most once.
#[derive(Default)]
pub struct Detection {
    uses: Vec<Use>,
    asked: HashMap<String, Instant>,
}

/// An app that is using the microphone now.
struct Use {
    app: App,
    /// When it looks like a meeting. `None` if it never will, or did already.
    counts_from: Option<Instant>,
}

impl Detection {
    /// These `apps` use the microphone, and no others. The user doesn't want to hear about the
    /// `ignored` ones.
    pub fn microphone_used_by(&mut self, apps: &[App], ignored: &[String], now: Instant) {
        self.asked.retain(|_, asked| now.saturating_duration_since(*asked) < SAME_MEETING);
        self.uses.retain(|known| apps.contains(&known.app));
        for app in apps {
            if self.uses.iter().any(|known| known.app == *app) {
                continue;
            }
            let is_unwanted = ignored.contains(&app.id) || self.asked.contains_key(&app.id);
            let counts_from = app.patience().filter(|_| !is_unwanted).map(|patience| now + patience);
            self.uses.push(Use { app: app.clone(), counts_from });
        }
    }

    /// When to call [`Self::due`] next.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.uses.iter().filter_map(|known| known.counts_from).min()
    }

    /// The app that by now looks like a meeting. With several at once it is the first one, as there is
    /// only one meeting to ask about.
    pub fn due(&mut self, now: Instant) -> Option<App> {
        let mut due = self.uses.iter_mut().filter(|known| known.counts_from.is_some_and(|from| from <= now));
        let app = due.next().map(|first| {
            first.counts_from = None;
            first.app.clone()
        })?;
        due.for_each(|other| other.counts_from = None);
        self.asked.insert(app.id.clone(), now);
        Some(app)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn zoom() -> App {
        App::new("us.zoom.xos", "zoom.us")
    }

    fn slack() -> App {
        App::new("com.tinyspeck.slackmacgap", "Slack")
    }

    #[test]
    fn an_app_has_to_stay_with_the_microphone_for_a_moment() {
        let start = Instant::now();
        let mut detection = Detection::default();
        detection.microphone_used_by(&[zoom()], &[], start);
        assert_eq!(detection.due(start + 2 * SECOND), None);
        // The same again, as someone else came and went.
        detection.microphone_used_by(&[zoom()], &[], start + 2 * SECOND);
        assert_eq!(detection.next_deadline(), Some(start + 3 * SECOND));
        assert_eq!(detection.due(start + 3 * SECOND), Some(zoom()));
        assert_eq!(detection.next_deadline(), None, "once is enough");
    }

    #[test]
    fn a_short_sound_check_is_no_meeting() {
        let start = Instant::now();
        let mut detection = Detection::default();
        detection.microphone_used_by(&[zoom()], &[], start);
        detection.microphone_used_by(&[], &[], start + SECOND);
        assert_eq!(detection.next_deadline(), None);
        detection.microphone_used_by(&[zoom()], &[], start + 20 * SECOND);
        assert_eq!(detection.next_deadline(), Some(start + 23 * SECOND), "it starts from the beginning");
    }

    #[test]
    fn muting_for_a_while_is_no_new_meeting() {
        let start = Instant::now();
        let mut detection = Detection::default();
        detection.microphone_used_by(&[zoom()], &[], start);
        let asked = start + 3 * SECOND;
        assert!(detection.due(asked).is_some());
        detection.microphone_used_by(&[], &[], asked + 60 * SECOND);
        detection.microphone_used_by(&[zoom()], &[], asked + 90 * SECOND);
        assert_eq!(detection.next_deadline(), None);

        detection.microphone_used_by(&[], &[], asked + 120 * SECOND);
        detection.microphone_used_by(&[zoom()], &[], asked + SAME_MEETING);
        assert_eq!(detection.next_deadline(), Some(asked + SAME_MEETING + 3 * SECOND));
    }

    #[test]
    fn a_long_meeting_is_asked_about_only_once() {
        let start = Instant::now();
        let mut detection = Detection::default();
        detection.microphone_used_by(&[zoom()], &[], start);
        assert!(detection.due(start + 3 * SECOND).is_some());
        // Slack rings an hour into it.
        let later = start + 3600 * SECOND;
        detection.microphone_used_by(&[zoom(), slack()], &[], later);
        assert_eq!(detection.due(later + 3 * SECOND), Some(slack()));
        assert_eq!(detection.next_deadline(), None);
    }

    #[test]
    fn two_apps_at_once_are_one_meeting() {
        let start = Instant::now();
        let mut detection = Detection::default();
        detection.microphone_used_by(&[zoom(), slack()], &[], start);
        assert_eq!(detection.due(start + 3 * SECOND), Some(zoom()));
        assert_eq!(detection.due(start + 4 * SECOND), None);
    }

    #[test]
    fn ignored_apps_and_dictation_never_count() {
        let start = Instant::now();
        let mut detection = Detection::default();
        let dictation = App::new("com.apple.inputmethod.ironwood", "DictationIM");
        detection.microphone_used_by(&[zoom(), dictation], &[zoom().id], start);
        assert_eq!(detection.next_deadline(), None);
    }
}
