use std::panic::AssertUnwindSafe;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::AnyThread as _;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_avf_audio::{
    AVAudioEngine, AVAudioEngineConfigurationChangeNotification, AVAudioFormat, AVAudioPCMBuffer, AVAudioPlayerNode,
    AVAudioPlayerNodeCompletionCallbackType,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol};

use super::PlaybackError;
use crate::SAMPLE_RATE;

/// macOS's audio engine with one player that takes 16 kHz mono blocks.
pub(super) struct Engine {
    engine: Retained<AVAudioEngine>,
    player: Retained<AVAudioPlayerNode>,
    format: Retained<AVAudioFormat>,
    /// When a block counts as heard.
    heard: AVAudioPlayerNodeCompletionCallbackType,
    configuration_observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

// SAFETY: AVFAudio locks its engine and player internally: completion handlers, which
// run on its own threads, are meant to schedule more. The format never changes, and
// the observer is only touched when this is dropped.
unsafe impl Send for Engine {}
// SAFETY: as above.
unsafe impl Sync for Engine {}

/// Where the sound goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Output {
    /// The system's output device.
    Device,
    /// Nowhere: [`Engine::render`] returns it.
    #[cfg(test)]
    Offline,
}

#[cfg(test)]
const MAX_RENDERED: u32 = 4096;

impl Engine {
    /// `on_lost` is called when the engine stopped by itself, because the output device
    /// went away or changed. It can come from any thread.
    pub(super) fn new(output: Output, on_lost: impl Fn() + Send + Sync + 'static) -> Result<Self, PlaybackError> {
        // SAFETY: a rate and a number of channels that every Mac supports.
        let format = unsafe {
            AVAudioFormat::initStandardFormatWithSampleRate_channels(AVAudioFormat::alloc(), f64::from(SAMPLE_RATE), 1)
        };
        let format = format.ok_or_else(|| PlaybackError::Engine("no 16 kHz format".into()))?;
        // SAFETY: no conditions.
        let (engine, player) = unsafe { (AVAudioEngine::new(), AVAudioPlayerNode::new()) };
        let heard = match output {
            Output::Device => AVAudioPlayerNodeCompletionCallbackType::DataPlayedBack,
            #[cfg(test)]
            // SAFETY: the engine isn't running, and the format is a plain one.
            Output::Offline => unsafe {
                use objc2_avf_audio::AVAudioEngineManualRenderingMode as Mode;
                engine
                    .enableManualRenderingMode_format_maximumFrameCount_error(Mode::Offline, &format, MAX_RENDERED)
                    .map_err(|error| PlaybackError::Engine(error.localizedDescription().to_string()))?;
                // Nothing is ever played back without a device.
                AVAudioPlayerNodeCompletionCallbackType::DataRendered
            },
        };
        catch(|| {
            // SAFETY: both nodes belong to this engine, and the format fits them.
            unsafe {
                engine.attachNode(&player);
                engine.connect_to_format(&player, &engine.mainMixerNode(), Some(&format));
            }
        })?;
        let configuration_observer = observe_configuration(&engine, on_lost);
        Ok(Self { engine, player, format, heard, configuration_observer })
    }

    pub(super) fn mute(&self) {
        // SAFETY: no conditions.
        unsafe { self.engine.mainMixerNode().setOutputVolume(0.0) };
    }

    /// Opens the output device, unless it is open.
    pub(super) fn start(&self) -> Result<(), PlaybackError> {
        // SAFETY: the engine is set up.
        let started = catch(|| unsafe { self.engine.startAndReturnError() })?;
        started.map_err(|error| PlaybackError::Engine(error.localizedDescription().to_string()))
    }

    /// Starts to play what was handed over. From here on time passes for
    /// [`Engine::played`], with or without sound.
    pub(super) fn play(&self) -> Result<(), PlaybackError> {
        // Raises if the output device has vanished since the start.
        // SAFETY: the player is attached.
        catch(|| unsafe { self.player.play() })
    }

    /// Forgets all blocks. Whether their callbacks are still called is up to macOS.
    pub(super) fn clear(&self) {
        // SAFETY: no conditions. The callbacks don't call back into the engine, which
        // would wait forever.
        unsafe { self.player.stop() };
    }

    /// Closes the output device. Opening it again takes tens of milliseconds.
    pub(super) fn stop(&self) {
        // SAFETY: as above.
        unsafe { self.engine.stop() };
    }

    /// Adds `samples` to what is to be played. `on_played` is called when they have
    /// been heard.
    pub(super) fn hand_over(&self, samples: &[f32], on_played: impl Fn() + Send + Sync + 'static) {
        autoreleasepool(|_| {
            let Some(buffer) = self.buffer(samples) else {
                tracing::error!(samples = samples.len(), "no memory for sound to play");
                return on_played();
            };
            let block = RcBlock::new(move |_: AVAudioPlayerNodeCompletionCallbackType| on_played());
            // SAFETY: the buffer has the player's format, and the block may run on any
            // thread.
            unsafe {
                self.player.scheduleBuffer_completionCallbackType_completionHandler(
                    &buffer,
                    self.heard,
                    RcBlock::as_ptr(&block),
                );
            }
        });
    }

    /// Samples heard since [`Engine::play`]. `None` when it isn't playing.
    pub(super) fn played(&self) -> Option<u64> {
        autoreleasepool(|_| {
            // SAFETY: a time without a valid sample time would raise, so it's checked.
            let (time, rate) = unsafe {
                let node_time = self.player.lastRenderTime().filter(|time| time.isSampleTimeValid())?;
                let time = self.player.playerTimeForNodeTime(&node_time)?;
                (time.sampleTime(), time.sampleRate())
            };
            // Negative until the first block starts.
            (time >= 0 && rate > 0.0).then(|| (time as f64 * f64::from(SAMPLE_RATE) / rate) as u64)
        })
    }

    fn buffer(&self, samples: &[f32]) -> Option<Retained<AVAudioPCMBuffer>> {
        let frames = u32::try_from(samples.len()).ok()?;
        // SAFETY: the buffer has room for all samples, in one channel of floats.
        unsafe {
            let buffer =
                AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &self.format, frames)?;
            buffer.setFrameLength(frames);
            let channel = NonNull::new(buffer.floatChannelData())?.read();
            channel.copy_from_nonoverlapping(NonNull::from(samples).cast::<f32>(), samples.len());
            Some(buffer)
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: the observer that was added.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(self.configuration_observer.as_ref()) };
    }
}

fn observe_configuration(
    engine: &Retained<AVAudioEngine>,
    on_lost: impl Fn() + Send + Sync + 'static,
) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let block = {
        let engine = engine.clone();
        RcBlock::new(move |_: NonNull<NSNotification>| {
            // SAFETY: no conditions.
            if !unsafe { engine.isRunning() } {
                on_lost();
            }
        })
    };
    // SAFETY: the block may run on any thread: see `Sync` above.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(AVAudioEngineConfigurationChangeNotification),
            Some(engine),
            None,
            &block,
        )
    }
}

/// AVFAudio reports some failures by raising an exception, which must not get into Rust.
fn catch<R>(call: impl FnOnce() -> R) -> Result<R, PlaybackError> {
    objc2::exception::catch(AssertUnwindSafe(call)).map_err(|exception| {
        PlaybackError::Engine(exception.map_or_else(|| "unknown exception".into(), |exception| exception.to_string()))
    })
}

#[cfg(test)]
impl Engine {
    /// The next `frames` of what would be heard, or less.
    pub(super) fn render(&self, frames: u32) -> Vec<f32> {
        use objc2::msg_send;
        use objc2_foundation::NSError;

        let buffer = self.buffer(&vec![0.0; frames as usize]).unwrap();
        let mut error: *mut NSError = std::ptr::null_mut();
        // SAFETY: the method's documented signature; the buffer has the engine's format.
        let status: isize =
            unsafe { msg_send![&*self.engine, renderOffline: frames, toBuffer: &*buffer, error: &mut error] };
        // Other than 0 is an engine that has nothing to render, or doesn't run.
        if status != 0 {
            return Vec::new();
        }
        // SAFETY: as many floats as the buffer says.
        unsafe {
            let channel = NonNull::new(buffer.floatChannelData()).unwrap().read();
            std::slice::from_raw_parts(channel.as_ptr(), buffer.frameLength() as usize).to_vec()
        }
    }

    /// Like when the output device changes.
    pub(super) fn lose_device(&self) {
        // SAFETY: a notification of the engine's own.
        unsafe {
            self.engine.stop();
            NSNotificationCenter::defaultCenter()
                .postNotificationName_object(AVAudioEngineConfigurationChangeNotification, Some(&self.engine));
        }
    }
}
