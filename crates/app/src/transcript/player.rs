//! Playing the note's recording.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui_kit::{AppContext as _, Context, Entity, Subscription, Task};
use simbi_audio::Playback;
use simbi_core::Changes;

use crate::app::Simbi;
use crate::disk::Disk;

/// How often the position is looked up while playing.
const TICK: Duration = Duration::from_millis(100);

/// How far the arrow keys skip.
const SKIP: Duration = Duration::from_secs(5);

/// `audio.webm` and where in it the user is.
pub struct Player {
    file: PathBuf,
    /// Tells one version of the file from the next; `None` while there is none.
    version: Option<Version>,
    /// Belongs to one version of the file.
    playback: Option<Playback>,
    opening: Option<Task<()>>,
    /// Someone is writing the file, so it isn't worth reading.
    is_busy: bool,
    position: Duration,
    /// Where to play from as soon as the file is open.
    start_at: Option<Duration>,
    /// Follows the position. There is one exactly while it plays.
    playing: Option<Task<()>>,
    /// Why the recording can't be heard.
    failure: Option<&'static str>,
    _changes: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Version {
    length: u64,
    modified: Option<SystemTime>,
}

impl Player {
    pub fn new(file: PathBuf, disk: &Entity<Disk>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(disk, |this, _, changes: &Changes, cx| {
            if changes.affect(&this.file) {
                this.refresh(cx);
            }
        });
        let mut player = Self {
            file,
            version: None,
            playback: None,
            opening: None,
            is_busy: false,
            position: Duration::ZERO,
            start_at: None,
            playing: None,
            failure: None,
            _changes: changes,
        };
        player.refresh(cx);
        player
    }

    pub fn has_audio(&self) -> bool {
        self.version.is_some()
    }

    /// Whether the user can listen to the recording.
    pub fn is_available(&self) -> bool {
        self.has_audio() && !self.is_busy
    }

    /// `None` until the file has been read.
    pub fn duration(&self) -> Option<Duration> {
        self.playback.as_ref().map(Playback::duration)
    }

    /// What is heard now, or where Play goes on.
    pub fn position(&self) -> Duration {
        self.position
    }

    /// Why the recording can't be heard, for the user.
    pub fn failure(&self) -> Option<&'static str> {
        self.failure.filter(|_| self.is_available())
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    /// The note is at another path now.
    pub fn moved(&mut self, file: PathBuf) {
        // An open file stays open.
        self.file = file;
    }

    /// Falls silent while someone writes the file, and reads it again afterwards.
    pub fn set_busy(&mut self, is_busy: bool, cx: &mut Context<Self>) {
        if self.is_busy != is_busy {
            self.is_busy = is_busy;
            self.close();
            self.refresh(cx);
            cx.notify();
        }
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.is_playing() { self.pause(cx) } else { self.play_from(self.position, cx) }
    }

    pub fn play_from(&mut self, position: Duration, cx: &mut Context<Self>) {
        let Some(playback) = &mut self.playback else {
            self.start_at = Some(position);
            if self.opening.is_none() {
                self.open(cx);
            }
            return;
        };
        self.failure = None;
        // After the end it starts over.
        self.position = if position < playback.duration() { position } else { Duration::ZERO };
        self.playing = match playback.play_from(self.position) {
            Ok(()) => Some(Self::follow(playback, cx)),
            Err(error) => {
                tracing::error!("playing the recording failed: {error:?}");
                self.failure = Some("The recording can't be played right now. Check the Mac's sound output.");
                None
            }
        };
        cx.notify();
    }

    pub fn skip_back(&mut self, cx: &mut Context<Self>) {
        self.seek(self.position.saturating_sub(SKIP), cx);
    }

    pub fn skip_forward(&mut self, cx: &mut Context<Self>) {
        self.seek(self.position + SKIP, cx);
    }

    /// Goes to `position`, or to the end if that comes first, and keeps playing if it is.
    pub fn seek(&mut self, position: Duration, cx: &mut Context<Self>) {
        let end = self.duration().unwrap_or(Duration::MAX);
        if self.is_playing() && position < end {
            return self.play_from(position, cx);
        }
        self.pause(cx);
        self.position = position.min(end);
    }

    fn pause(&mut self, cx: &mut Context<Self>) {
        if let Some(playback) = &mut self.playback {
            playback.pause();
            self.update_position();
        }
        self.playing = None;
        cx.notify();
    }

    fn update_position(&mut self) {
        self.position = self.playback.as_ref().map(Playback::position).unwrap_or_default();
    }

    fn follow(playback: &Playback, cx: &mut Context<Self>) -> Task<()> {
        let is_playing = playback.is_playing();
        cx.spawn(async move |this, cx| {
            while *is_playing.borrow() {
                cx.background_executor().timer(TICK).await;
                let shown = this.update(cx, |this, cx| {
                    this.update_position();
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            // It came to the end, or the headphones were unplugged.
            _ = this.update(cx, |this, cx| {
                this.update_position();
                this.playing = None;
                cx.notify();
            });
        })
    }

    /// Looks whether the file is another one now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let latest =
            fs::metadata(&self.file).ok().map(|file| Version { length: file.len(), modified: file.modified().ok() });
        if self.version != latest {
            self.version = latest;
            self.close();
            cx.notify();
        }
        if self.is_available() && self.playback.is_none() && self.opening.is_none() {
            self.open(cx);
        }
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        let opening = cx.background_spawn(Simbi::global(cx).sound.open_playback(self.file.clone()));
        self.opening = Some(cx.spawn(async move |this, cx| {
            let playback = opening.await;
            // The note was closed.
            _ = this.update(cx, |this, cx| {
                this.opening = None;
                match playback {
                    Ok(playback) => {
                        this.playback = Some(playback);
                        if let Some(position) = this.start_at.take() {
                            this.play_from(position, cx);
                        }
                    }
                    Err(error) => {
                        tracing::error!("the recording can't be opened: {error:?}");
                        this.failure = Some("The recording can't be opened. The file audio.webm may be damaged.");
                        this.start_at = None;
                    }
                }
                cx.notify();
            });
        }));
    }

    fn close(&mut self) {
        (self.playback, self.opening, self.playing, self.start_at) = (None, None, None, None);
        self.failure = None;
        self.position = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use gpui_kit::TestAppContext;
    use simbi_audio::webm::write_clip;

    use super::*;
    use crate::testing::TestApp;

    fn player(app: &TestApp, file: PathBuf, cx: &mut TestAppContext) -> Entity<Player> {
        let player = cx.new(|cx| Player::new(file, &app.simbi.disk, cx));
        app.settle(cx);
        player
    }

    #[gpui_kit::test]
    fn a_damaged_recording_is_reported_until_there_is_a_good_one(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let file = app.path("audio.webm");
        fs::write(&file, "not a recording").unwrap();
        let player = player(&app, file.clone(), cx);
        player.update(cx, Player::toggle);
        app.settle(cx);
        assert!(player.read_with(cx, |player, _| player.failure().is_some() && !player.is_playing()));

        write_clip(&file, &[0.; 32_000]).unwrap();
        app.disk_changed(cx);
        player.read_with(cx, |player, _| {
            assert_eq!((player.failure(), player.duration()), (None, Some(Duration::from_secs(2))));
        });
    }

    #[gpui_kit::test]
    fn skipping_stops_at_both_ends_of_the_recording(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let file = app.path("audio.webm");
        write_clip(&file, &[0.; 12 * 16_000]).unwrap();
        let player = player(&app, file, cx);
        let after = |act: fn(&mut Player, &mut Context<Player>), cx: &mut TestAppContext| {
            player.update(cx, act);
            player.read_with(cx, |player, _| player.position().as_secs())
        };
        assert_eq!(after(Player::skip_back, cx), 0);
        assert_eq!(after(Player::skip_forward, cx), 5);

        player.update(cx, Player::toggle);
        assert_eq!(after(Player::skip_forward, cx), 10);
        player.read_with(cx, |player, _| {
            // A Mac without a sound output can only try.
            assert!(player.is_playing() || player.failure().is_some());
        });
        assert_eq!(after(Player::skip_forward, cx), 12);
        assert!(player.read_with(cx, |player, _| !player.is_playing()), "there is nothing left to play");
        assert_eq!(after(Player::skip_back, cx), 7);
        assert_eq!(after(Player::skip_forward, cx), 12);
        assert_eq!(after(Player::toggle, cx), 0, "it starts over");
    }

    #[gpui_kit::test]
    fn a_recording_that_was_heard_to_the_end_stays_there_until_it_is_played_again(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let file = app.path("audio.webm");
        write_clip(&file, &[0.; 4_800]).unwrap();
        let player = player(&app, file, cx);
        player.update(cx, Player::toggle);
        for _ in 0..200 {
            if player.read_with(cx, |player, _| !player.is_playing()) {
                break;
            }
            // The sound takes its own time.
            thread::sleep(Duration::from_millis(20));
            cx.executor().advance_clock(TICK);
        }
        let end = player.read_with(cx, |player, _| (player.position(), player.duration().unwrap(), player.failure()));
        if end.2.is_none() {
            assert_eq!(end.0, end.1);
            player.update(cx, Player::toggle);
            assert_eq!(player.read_with(cx, |player, _| player.position()), Duration::ZERO);
        }
    }

    #[gpui_kit::test]
    fn nothing_is_played_while_the_recording_grows(cx: &mut TestAppContext) {
        let app = TestApp::start(cx);
        let file = app.path("audio.webm");
        write_clip(&file, &[0.; 32_000]).unwrap();
        let player = player(&app, file, cx);
        player.update(cx, |player, cx| player.seek(Duration::from_secs(1), cx));
        assert_eq!(player.read_with(cx, |player, _| player.position()), Duration::from_secs(1));
        player.update(cx, |player, cx| player.set_busy(true, cx));
        assert!(player.read_with(cx, |player, _| !player.is_available() && player.has_audio()));
        player.update(cx, |player, cx| player.set_busy(false, cx));
        app.settle(cx);
        assert!(player.read_with(cx, |player, _| player.is_available() && player.duration().is_some()));
    }
}
