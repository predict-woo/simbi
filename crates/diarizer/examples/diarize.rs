//! Diarizes a raw 16 kHz mono float32 file and writes the logits next to it, to
//! compare this port with another implementation:
//!
//! `cargo run --release -p simbi-diarizer --example diarize -- <bundle> <audio.f32> <logits.f32> [block]`

use std::path::Path;
use std::{env, fs};

use simbi_diarizer::{StreamingDiarizer, StreamingMode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    let [bundle, audio, output, rest @ ..] = &arguments[..] else {
        return Err("usage: diarize <bundle> <audio.f32> <logits.f32> [block]".into());
    };
    let block = rest.first().map_or(Ok(1_600), |block| block.parse())?;
    let samples = fs::read(audio)?.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<_>>();

    let mut diarizer = StreamingDiarizer::load(Path::new(bundle), StreamingMode::LowLatency)?;
    let mut logits = Vec::new();
    for block in samples.chunks(block) {
        logits.extend(diarizer.push(block)?);
    }
    logits.extend(diarizer.finish()?);
    fs::write(output, logits.iter().flat_map(|logit| logit.to_le_bytes()).collect::<Vec<_>>())?;
    println!("{} rows of {} speakers", logits.len() / diarizer.speakers(), diarizer.speakers());
    Ok(())
}
