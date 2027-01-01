use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

use tokio::task::yield_now;
use tokio::time::{Instant, advance, sleep, timeout};

use super::*;
use crate::testing::{loudness, tone};
use crate::{SAMPLE_RATE, duration_of};

const MONO: Format = Format { sample_rate: SAMPLE_RATE, channels: 1 };
const BOTH: Sources = Sources { microphone: Some(Microphone::SystemDefault), system_audio: true };
const MICROPHONE: Sources = Sources { microphone: Some(Microphone::SystemDefault), system_audio: false };
const SYSTEM_AUDIO: Sources = Sources { microphone: None, system_audio: true };

/// Devices that do what the test says, one after the other. Without a next one, opening
/// fails.
#[derive(Default)]
struct Script {
    microphones: Mutex<VecDeque<(TestDevice, bool)>>,
    system_audio: Mutex<VecDeque<TestDevice>>,
}

/// Another handle to a device that a recording has open.
#[derive(Clone)]
struct TestDevice(Arc<Mutex<DeviceState>>);

struct DeviceState {
    format: Format,
    sound: Vec<f32>,
    status: InputStatus,
    closed: bool,
    /// Closing waits for a message from here.
    hang: Option<std::sync::mpsc::Receiver<()>>,
}

impl TestDevice {
    fn new(format: Format) -> Self {
        Self(Arc::new(Mutex::new(DeviceState {
            format,
            sound: Vec::new(),
            status: InputStatus::Open,
            closed: false,
            hang: None,
        })))
    }

    fn deliver(&self, sound: &[f32]) {
        self.0.lock().unwrap().sound.extend(sound);
    }

    fn end(&self) {
        self.0.lock().unwrap().status = InputStatus::Ended;
    }

    fn hang_until(&self, message: std::sync::mpsc::Receiver<()>) {
        self.0.lock().unwrap().hang = Some(message);
    }

    fn is_closed(&self) -> bool {
        self.0.lock().unwrap().closed
    }
}

struct TestInput(TestDevice);

impl Input for TestInput {
    fn format(&self) -> Format {
        self.0.0.lock().unwrap().format
    }

    fn read(&mut self, sound: &mut Vec<f32>) -> InputStatus {
        let mut device = self.0.0.lock().unwrap();
        sound.append(&mut device.sound);
        device.status
    }
}

impl Drop for TestInput {
    fn drop(&mut self) {
        let hang = self.0.0.lock().unwrap().hang.take();
        if let Some(message) = hang {
            message.recv().unwrap();
        }
        self.0.0.lock().unwrap().closed = true;
    }
}

impl Devices for Script {
    fn open_microphone(&self, _: &Microphone) -> Result<OpenMicrophone, OpenError> {
        let (device, stands_in) = self.microphones.lock().unwrap().pop_front().ok_or(OpenError::NoMicrophone)?;
        Ok(OpenMicrophone { input: Box::new(TestInput(device)), stands_in })
    }

    fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
        let device = self.system_audio.lock().unwrap().pop_front().ok_or(OpenError::SystemAudioDenied)?;
        Ok(Box::new(TestInput(device)))
    }
}

impl Script {
    fn add_microphone(&self, format: Format, stands_in: bool) -> TestDevice {
        let device = TestDevice::new(format);
        self.microphones.lock().unwrap().push_back((device.clone(), stands_in));
        device
    }

    fn add_system_audio(&self) -> TestDevice {
        let device = TestDevice::new(MONO);
        self.system_audio.lock().unwrap().push_back(device.clone());
        device
    }
}

/// What a recording sent within some time.
#[derive(Debug, Default, PartialEq)]
struct Heard {
    sound: Vec<f32>,
    states: Vec<(Source, SourceState)>,
}

impl Heard {
    fn add(&mut self, event: CaptureEvent) {
        match event {
            CaptureEvent::Sound(sound) => self.sound.extend(sound),
            CaptureEvent::Source(source, state) => self.states.push((source, state)),
        }
    }
}

async fn listen(capture: &mut Capture, duration: Duration) -> Heard {
    let end = Instant::now() + duration;
    let mut heard = Heard::default();
    while let Ok(event) = timeout(end - Instant::now(), capture.next()).await {
        heard.add(event.expect("the recording goes on"));
    }
    heard
}

async fn listen_to_the_end(capture: &mut Capture) -> Heard {
    let mut heard = Heard::default();
    while let Some(event) = capture.next().await {
        heard.add(event);
    }
    heard
}

const MOMENT: Duration = Duration::from_millis(100);

#[tokio::test(start_paused = true)]
async fn one_source_is_recorded_exactly_as_it_is() {
    for (sources, source) in [(MICROPHONE, Source::Microphone), (SYSTEM_AUDIO, Source::SystemAudio)] {
        let script = Arc::new(Script::default());
        let device = if sources == MICROPHONE { script.add_microphone(MONO, false) } else { script.add_system_audio() };
        let mut capture = Capture::start(sources, script).await.unwrap();
        device.deliver(&[0.1, 0.9]);
        device.deliver(&[-0.9]);
        let heard = listen(&mut capture, MOMENT).await;
        assert_eq!(heard, Heard { sound: vec![0.1, 0.9, -0.9], states: vec![(source, SourceState::Live)] });
        device.deliver(&[0.5]);
        capture.stop();
        assert_eq!(listen_to_the_end(&mut capture).await, Heard { sound: vec![0.5], states: vec![] });
        assert!(device.is_closed());
    }
}

#[tokio::test(start_paused = true)]
async fn two_sources_are_mixed() {
    let script = Arc::new(Script::default());
    let (microphone, system) = (script.add_microphone(MONO, false), script.add_system_audio());
    let mut capture = Capture::start(BOTH, script).await.unwrap();
    microphone.deliver(&[0.1; 320]);
    system.deliver(&[0.2; 320]);
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard.sound, [0.3_f32.tanh(); 320]);
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Live), (Source::SystemAudio, SourceState::Live)]);
}

#[tokio::test(start_paused = true)]
async fn a_muted_microphone_records_silence_and_the_system_goes_on() {
    let script = Arc::new(Script::default());
    let (microphone, system) = (script.add_microphone(MONO, false), script.add_system_audio());
    let mut capture = Capture::start(BOTH, script).await.unwrap();
    let mute = capture.mute();
    let mut heard_with = async |is_muted| {
        mute.set(is_muted);
        microphone.deliver(&[0.1; 320]);
        system.deliver(&[0.2; 320]);
        listen(&mut capture, MOMENT).await.sound
    };
    assert_eq!(heard_with(true).await, [0.2_f32.tanh(); 320]);
    assert_eq!(heard_with(false).await, [0.3_f32.tanh(); 320]);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_heard_of_a_muted_microphone_up_to_the_end() {
    let script = Arc::new(Script::default());
    let microphone = script.add_microphone(MONO, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    capture.mute().set(true);
    microphone.deliver(&[0.1; 320]);
    assert_eq!(listen(&mut capture, MOMENT).await.sound, [0.0; 320], "the recording keeps time");
    microphone.deliver(&[0.1; 10]);
    capture.stop();
    assert_eq!(listen_to_the_end(&mut capture).await.sound, [0.0; 10]);
}

#[tokio::test(start_paused = true)]
async fn sound_in_any_format_becomes_16_khz_mono() {
    let script = Arc::new(Script::default());
    let device = script.add_microphone(Format { sample_rate: 48_000, channels: 2 }, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    let interleaved = crate::testing::sine(440.0, 48_000, 1.0).into_iter().flat_map(|sample| [0.0, sample]);
    // Blocks don't have to end with a whole frame.
    for block in interleaved.collect::<Vec<_>>().chunks(1023) {
        device.deliver(block);
        sleep(Duration::from_millis(10)).await;
    }
    capture.stop();
    let sound = listen_to_the_end(&mut capture).await.sound;
    assert_eq!(sound.len(), 16_000);
    assert!((loudness(&sound) - loudness(&tone(1.0)) / 2.0).abs() < 0.001);
}

#[tokio::test(start_paused = true)]
async fn a_recording_goes_on_with_the_next_microphone_in_another_format() {
    let script = Arc::new(Script::default());
    let first = script.add_microphone(MONO, false);
    let second = script.add_microphone(Format { sample_rate: 48_000, channels: 1 }, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    first.deliver(&[0.5; 100]);
    first.end();
    listen(&mut capture, MOMENT).await;
    assert!(first.is_closed());
    second.deliver(&[0.0; 48_000]);
    let heard = listen(&mut capture, Duration::from_secs(1)).await;
    assert!(heard.sound.len() > 15_000);
    // A device that is back at once is no news.
    assert_eq!(heard.states, []);
}

#[tokio::test(start_paused = true)]
async fn a_microphone_that_is_gone_is_reported_and_replaced_when_there_is_one() {
    let script = Arc::new(Script::default());
    let first = script.add_microphone(MONO, false);
    let mut capture = Capture::start(MICROPHONE, script.clone()).await.unwrap();
    listen(&mut capture, MOMENT).await;
    first.end();
    let heard = listen(&mut capture, Duration::from_secs(60)).await;
    // Once, not with every attempt.
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Interrupted)]);

    let next = script.add_microphone(MONO, true);
    // One that opens but doesn't deliver isn't back yet.
    assert_eq!(listen(&mut capture, Duration::from_secs(1)).await, Heard::default());
    next.deliver(&[0.5; 10]);
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard, Heard { sound: vec![0.5; 10], states: vec![(Source::Microphone, SourceState::StandIn)] });
}

#[tokio::test(start_paused = true)]
async fn the_preferred_microphone_takes_over_from_its_stand_in() {
    let script = Arc::new(Script::default());
    let stand_in = script.add_microphone(MONO, true);
    let preferred = script.add_microphone(MONO, false);
    let sources = Sources { microphone: Some(Microphone::Preferred("usb".into())), system_audio: false };
    let mut capture = Capture::start(sources, script).await.unwrap();
    assert_eq!(listen(&mut capture, MOMENT).await.states, [(Source::Microphone, SourceState::StandIn)]);
    stand_in.end();
    preferred.deliver(&[0.5; 10]);
    let heard = listen(&mut capture, Duration::from_secs(1)).await;
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Live)]);
}

#[tokio::test(start_paused = true)]
async fn a_microphone_that_hangs_is_replaced() {
    let script = Arc::new(Script::default());
    let hanging = script.add_microphone(MONO, false);
    let next = script.add_microphone(MONO, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    hanging.deliver(&[0.1; 10]);
    let heard = listen(&mut capture, Duration::from_millis(2900)).await;
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Live)]);
    let heard = listen(&mut capture, Duration::from_secs(1)).await;
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Interrupted)]);
    assert!(hanging.is_closed());
    next.deliver(&[0.2; 10]);
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard, Heard { sound: vec![0.2; 10], states: vec![(Source::Microphone, SourceState::Live)] });
}

/// Core Audio can take its time.
#[tokio::test(start_paused = true)]
async fn a_device_that_takes_long_to_open_is_reported_and_used_in_the_end() {
    struct Slow {
        script: Script,
        /// Opening the second microphone waits for this.
        ready: Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl Devices for Slow {
        fn open_microphone(&self, microphone: &Microphone) -> Result<OpenMicrophone, OpenError> {
            _ = self.ready.lock().unwrap().recv();
            self.script.open_microphone(microphone)
        }
        fn open_system_audio(&self) -> Result<Box<dyn Input>, OpenError> {
            self.script.open_system_audio()
        }
    }
    let script = Script::default();
    let (first, second) = (script.add_microphone(MONO, false), script.add_microphone(MONO, false));
    let (open_next, ready) = std::sync::mpsc::channel();
    open_next.send(()).unwrap();
    let devices = Arc::new(Slow { script, ready: Mutex::new(ready) });
    let mut capture = Capture::start(MICROPHONE, devices).await.unwrap();
    assert_eq!(capture.next().await, Some(CaptureEvent::Source(Source::Microphone, SourceState::Live)));
    first.end();
    // The clock doesn't move by itself while a thread is blocked.
    let interrupted = async {
        loop {
            advance(MOMENT).await;
            yield_now().await;
        }
    };
    let news = tokio::select! {
        news = capture.next() => news,
        () = interrupted => None,
    };
    assert_eq!(news, Some(CaptureEvent::Source(Source::Microphone, SourceState::Interrupted)));
    open_next.send(()).unwrap();
    second.deliver(&[0.5; 10]);
    assert_eq!(capture.next().await, Some(CaptureEvent::Source(Source::Microphone, SourceState::Live)));
    assert_eq!(capture.next().await, Some(CaptureEvent::Sound(vec![0.5; 10])));
}

#[tokio::test(start_paused = true)]
async fn quiet_system_audio_is_nothing_to_worry_about() {
    let script = Arc::new(Script::default());
    let system = script.add_system_audio();
    let mut capture = Capture::start(SYSTEM_AUDIO, script.clone()).await.unwrap();
    let heard = listen(&mut capture, Duration::from_secs(3600)).await;
    assert_eq!(heard.states, [(Source::SystemAudio, SourceState::Live)]);
    assert!(!system.is_closed());

    // It is back when it can be opened, whether something plays or not.
    system.end();
    let heard = listen(&mut capture, Duration::from_secs(1)).await;
    assert_eq!(heard.states, [(Source::SystemAudio, SourceState::Interrupted)]);
    script.add_system_audio();
    let heard = listen(&mut capture, Duration::from_secs(1)).await;
    assert_eq!(heard.states, [(Source::SystemAudio, SourceState::Live)]);
}

#[tokio::test(start_paused = true)]
async fn system_audio_goes_on_while_the_microphone_is_gone() {
    let script = Arc::new(Script::default());
    let (microphone, system) = (script.add_microphone(MONO, false), script.add_system_audio());
    let mut capture = Capture::start(BOTH, script.clone()).await.unwrap();
    microphone.end();
    listen(&mut capture, MOMENT).await;
    for _ in 0..50 {
        system.deliver(&[0.1; 320]);
        sleep(Duration::from_millis(20)).await;
    }
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard.sound, vec![0.1_f32.tanh(); 16_000]);
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Interrupted)]);

    let next = script.add_microphone(MONO, false);
    listen(&mut capture, Duration::from_secs(1)).await;
    next.deliver(&[0.2; 320]);
    system.deliver(&[0.1; 320]);
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard.sound, [(0.2_f32 + 0.1).tanh(); 320]);
}

#[tokio::test(start_paused = true)]
async fn the_microphone_goes_on_when_system_audio_is_refused_or_disappears() {
    let script = Arc::new(Script::default());
    let microphone = script.add_microphone(MONO, false);
    let mut capture = Capture::start(BOTH, script).await.unwrap();
    microphone.deliver(&[0.9; 10]);
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard.sound, [0.9; 10]);
    let refused = SourceState::Unavailable(OpenError::SystemAudioDenied);
    assert_eq!(heard.states, [(Source::Microphone, SourceState::Live), (Source::SystemAudio, refused)]);

    let script = Arc::new(Script::default());
    let (microphone, system) = (script.add_microphone(MONO, false), script.add_system_audio());
    let mut capture = Capture::start(BOTH, script).await.unwrap();
    listen(&mut capture, MOMENT).await;
    system.end();
    for _ in 0..50 {
        microphone.deliver(&[0.1; 320]);
        sleep(Duration::from_millis(20)).await;
    }
    let heard = listen(&mut capture, MOMENT).await;
    assert_eq!(heard.sound.len(), 16_000);
    assert_eq!(heard.states, [(Source::SystemAudio, SourceState::Interrupted)]);
}

#[tokio::test(start_paused = true)]
async fn a_recording_without_its_microphone_or_any_source_does_not_start() {
    let start = |sources, script: &Arc<Script>| Capture::start(sources, script.clone());
    let script = Arc::new(Script::default());
    let system = script.add_system_audio();
    assert!(matches!(start(BOTH, &script).await, Err(CaptureError::Open(OpenError::NoMicrophone))));
    assert!(!system.is_closed() && script.system_audio.lock().unwrap().len() == 1, "it isn't even opened");

    let nothing = Sources { microphone: None, system_audio: false };
    assert!(matches!(start(nothing, &script).await, Err(CaptureError::NoSources)));
    script.system_audio.lock().unwrap().clear();
    assert!(matches!(start(SYSTEM_AUDIO, &script).await, Err(CaptureError::Open(OpenError::SystemAudioDenied))));

    script.add_microphone(Format { sample_rate: 0, channels: 0 }, false);
    assert!(matches!(start(MICROPHONE, &script).await, Err(CaptureError::Open(OpenError::MicrophoneFailed(_)))));
}

#[tokio::test(start_paused = true)]
async fn stopping_works_while_no_device_is_there() {
    let script = Arc::new(Script::default());
    let device = script.add_microphone(MONO, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    device.deliver(&[0.5; 10]);
    device.end();
    sleep(Duration::from_secs(5)).await;
    capture.stop();
    capture.stop();
    let heard = listen_to_the_end(&mut capture).await;
    assert_eq!(heard.sound, [0.5; 10]);
    assert_eq!(heard.states.last(), Some(&(Source::Microphone, SourceState::Interrupted)));
}

#[tokio::test(start_paused = true)]
async fn a_device_that_hangs_while_closing_does_not_hold_up_the_end() {
    let script = Arc::new(Script::default());
    let device = script.add_microphone(MONO, false);
    let mut capture = Capture::start(MICROPHONE, script).await.unwrap();
    device.deliver(&[0.5; 10]);
    let (closes, hang) = std::sync::mpsc::channel();
    device.hang_until(hang);
    capture.stop();
    let end = tokio::spawn(async move { listen_to_the_end(&mut capture).await });
    // The clock doesn't advance by itself while a thread is blocked.
    while !end.is_finished() {
        advance(MOMENT).await;
        tokio::task::yield_now().await;
    }
    assert_eq!(end.await.unwrap().sound, [0.5; 10]);
    assert!(!device.is_closed());
    closes.send(()).unwrap();
}

#[tokio::test(start_paused = true)]
async fn dropping_a_recording_closes_its_devices() {
    let script = Arc::new(Script::default());
    let (microphone, system) = (script.add_microphone(MONO, false), script.add_system_audio());
    drop(Capture::start(BOTH, script).await.unwrap());
    sleep(MOMENT).await;
    assert!(microphone.is_closed() && system.is_closed());
}

#[tokio::test(start_paused = true)]
async fn clips_stand_in_for_devices_until_they_have_played_out() {
    let devices = |pace| ClipDevices {
        microphone: Some(Clip::new(vec![0.1; 48_000])),
        system_audio: Some(Clip::new(vec![0.2; 16_000])),
        pace,
    };
    let [real_time, full_speed] = [Pace::RealTime, Pace::FullSpeed].map(|pace| async move {
        let started = Instant::now();
        let mut capture = Capture::start(BOTH, Arc::new(devices(pace))).await.unwrap();
        let sound = listen_to_the_end(&mut capture).await.sound;
        assert_eq!(sound.len(), 48_000);
        assert_eq!((sound[0], sound[47_999]), ((0.1_f32 + 0.2).tanh(), 0.1_f32.tanh()));
        started.elapsed()
    });
    let real_time = real_time.await;
    assert!(real_time >= duration_of(48_000) && real_time < duration_of(48_000) + MOMENT);
    assert!(full_speed.await < MOMENT);

    let without = ClipDevices { microphone: None, system_audio: None, pace: Pace::RealTime };
    assert!(Capture::start(MICROPHONE, Arc::new(without)).await.is_err());
}

#[tokio::test]
async fn the_audio_of_a_note_can_be_a_clip() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("audio.webm");
    crate::webm::write_clip(&path, &tone(1.0)).unwrap();
    let clip = Clip::load(&path).await.unwrap();
    let devices = ClipDevices { microphone: Some(clip), system_audio: None, pace: Pace::FullSpeed };
    let mut capture = Capture::start(MICROPHONE, Arc::new(devices)).await.unwrap();
    let sound = listen_to_the_end(&mut capture).await.sound;
    assert_eq!(sound.len(), 16_000);
    assert!(loudness(&sound) > 0.3);
    std::fs::write(&path, "not a recording").unwrap();
    assert!(Clip::load(&path).await.is_err());
}
