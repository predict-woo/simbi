//! The real models on the Neural Engine. They need about a minute after every new
//! build, and a folder that has the models or may get them:
//!
//! `SIMBI_MODELS=<folder> cargo test -p simbi-recording --test real_models -- --ignored`

use simbi_recording::grid::{FRAME_SAMPLES, VOICE_CHUNK_SAMPLES};
use simbi_recording::models::{ModelStatus, ModelStore, SpeechModels};
use simbi_recording::speech::{LATENCY, Probabilities};

/// 20 seconds of noise that comes and goes like speech, always the same.
fn noise() -> Vec<f32> {
    let mut state = 7_u32;
    let mut noise = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as f32 / 32_768.0 - 1.0
    };
    (0..20 * 16_000).map(|sample| if sample / 8_000 % 3 == 2 { 0.0 } else { 0.3 * noise() }).collect()
}

struct Heard {
    voice: Vec<bool>,
    speakers: Vec<Probabilities>,
}

/// Runs both models over `audio` in blocks and checks that no answer comes too late.
async fn listen(models: &SpeechModels, audio: &[f32], block: usize) -> Heard {
    let mut detectors = models.check_out().await.unwrap();
    let mut heard = Heard { voice: Vec::new(), speakers: Vec::new() };
    let mut samples = 0;
    for block in audio.chunks(block) {
        samples += block.len();
        heard.voice.extend(detectors.voice.push(block).unwrap());
        heard.speakers.extend(detectors.speakers.push(block).unwrap());
        assert_eq!(heard.voice.len(), samples / VOICE_CHUNK_SAMPLES);
        let due = (samples / FRAME_SAMPLES).saturating_sub(LATENCY - 1);
        assert!(heard.speakers.len() >= due, "{} of {due} frames after {samples} samples", heard.speakers.len());
    }
    heard.speakers.extend(detectors.speakers.finish().unwrap());
    heard
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real models"]
async fn the_real_models_answer_in_time_for_every_frame_whatever_the_block_size() {
    let folder = std::env::var_os("SIMBI_MODELS").expect("SIMBI_MODELS is a folder for the models");
    let models = SpeechModels::new(ModelStore::new(folder));
    let audio = noise();
    let whole = listen(&models, &audio, audio.len()).await;
    assert_eq!(*models.status().borrow(), ModelStatus::Ready);
    assert_eq!(whole.speakers.len(), audio.len() / FRAME_SAMPLES);
    assert!(whole.speakers.iter().flatten().all(|probability| (0.0..=1.0).contains(probability)));

    // The same model once more, which must have forgotten the first time.
    let small = listen(&models, &audio, 1_600).await;
    assert_eq!(small.voice, whole.voice);
    assert!(small.speakers == whole.speakers);
}
