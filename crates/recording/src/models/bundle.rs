//! The model files Simbi downloads: where they are and what has to be in them.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

/// One model at one revision. A new revision comes with new files, so change both
/// together.
#[derive(Clone, Debug)]
pub(super) struct Bundle {
    /// The same for every revision. Contains no `-`.
    pub family: &'static str,
    pub revision: &'static str,
    /// The folder that holds `files`.
    pub url: String,
    pub files: Vec<ModelFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ModelFile {
    /// Both inside the bundle and under its URL.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

impl Bundle {
    /// Nemotron-3-Diarization for the Neural Engine, from 2026-11-26. It tells speakers
    /// apart.
    pub fn speakers() -> Self {
        const REVISION: &str = "593ff026dde36ceed0492a1cba7b34a9afbb68c5";
        Self {
            family: "Nemotron3Diarization",
            revision: REVISION,
            url: format!(
                "https://huggingface.co/predict-woo/Nemotron-3-Diarization-CoreML/resolve/{REVISION}/Nemotron3Diarization"
            ),
            files: files(&[
                ("config.json", 846, "85a714e37e29347580892d2d341a755e38f6c3acfc96c5533eab4ebe4dbda5be"),
                ("window.f32", 1_600, "60820fd1cd49d913e42210fe5b879855393a43b14e83a2044d560585be3b04cb"),
                ("silence_embeds.f32", 2_048, "d4417b3c0eabdf7c47032fac2b5b5a7ee83d819a6ddda8fd8eaf74e2b5cc4ac7"),
                ("mel_filters.f32", 131_584, "bce5ec5f194a5913f6508cee5a85512e7bad2352db8fc28f5c6ff75af8b09137"),
                ("stacking_weight.f32", 2_097_152, "add02ccfa230d319e82b55a49e6e2b0ae3d01fb326621b10e04e5aa5dd03d651"),
                (
                    "Encoder.mlmodelc/coremldata.bin",
                    756,
                    "bb30c94eae75c6e8b19c206ffa0e0e6d5c910f3ee61ebeb549e84a5f4c3da326",
                ),
                (
                    "Encoder.mlmodelc/analytics/coremldata.bin",
                    243,
                    "41c68e9076fb73b2a6916191402fd7f9831534f1e7ea9c29022d0273f3f55024",
                ),
                (
                    "Encoder.mlmodelc/model.mil",
                    4_146_716,
                    "501034a5d307f8f69239d8673156e054d748ca06c303ade14d87cdae143deef9",
                ),
                (
                    "Encoder.mlmodelc/weights/weight.bin",
                    201_299_520,
                    "669c1bb47e6b34b4c135b6f1f2ef450c7f5c4ceac7714634875b5e756d5100f9",
                ),
            ]),
        }
    }

    /// Silero VAD for steps of 256 ms, from 2026-06-23. It tells voices from noise.
    pub fn voice() -> Self {
        const REVISION: &str = "b419383c55c110e2c9271fa6ee0ea83d03c70d96";
        Self {
            family: "SileroVad",
            revision: REVISION,
            url: format!("https://huggingface.co/FluidInference/silero-vad-coreml/resolve/{REVISION}"),
            files: files(&[
                (
                    "silero-vad-unified-256ms-v6.2.1.mlmodelc/metadata.json",
                    3_335,
                    "2740be542c611e1ba358e1849b4e265c65cdf0b17192767e1e5de86a31ac94d6",
                ),
                (
                    "silero-vad-unified-256ms-v6.2.1.mlmodelc/coremldata.bin",
                    625,
                    "7db35a4fd995222a7fb0129713473b15d1462572ab4a2e5e4d56bcaad9e40f41",
                ),
                (
                    "silero-vad-unified-256ms-v6.2.1.mlmodelc/analytics/coremldata.bin",
                    243,
                    "8067594eb3126ab8318af507f0c00cabfed40d5fedb8a0ee5075dd02e903d909",
                ),
                (
                    "silero-vad-unified-256ms-v6.2.1.mlmodelc/model.mil",
                    176_918,
                    "c6a9d1bf22d413265da0a07a1d14151c3ea2fad296b3aa5859275b33ef1c3270",
                ),
                (
                    "silero-vad-unified-256ms-v6.2.1.mlmodelc/weights/weight.bin",
                    882_304,
                    "53ecc8b5081146140ab654c89109cf001f2183abddd7a2411c5081feeffff063",
                ),
            ]),
        }
    }

    /// The model itself inside a [`Bundle::voice`].
    pub const VOICE_MODEL: &str = "silero-vad-unified-256ms-v6.2.1.mlmodelc";

    /// The folder it is installed in. Revisions live side by side, so that an older
    /// Simbi keeps its own.
    pub fn folder_name(&self) -> String {
        format!("{}-{}", self.family, &self.revision[..8])
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }
}

fn files(files: &[(&str, u64, &str)]) -> Vec<ModelFile> {
    let file = |&(path, size, sha256): &(&str, u64, &str)| ModelFile { path: path.into(), size, sha256: sha256.into() };
    files.iter().map(file).collect()
}

impl ModelFile {
    /// Whether the file at `path` has the right size, which is quick to tell.
    pub fn has_size(&self, path: &Path) -> bool {
        path.metadata().is_ok_and(|metadata| metadata.len() == self.size)
    }

    /// Whether the file at `path` is exactly this one. Reads it whole.
    pub fn matches(&self, path: &Path) -> io::Result<bool> {
        let mut hasher = Sha256::new();
        let mut file = File::open(path)?;
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => break,
                length => hasher.update(&buffer[..length]),
            }
        }
        let digest: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(self.has_size(path) && digest == self.sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundles_hold_everything_the_models_read() {
        let speakers = Bundle::speakers();
        for path in ["config.json", "window.f32", "mel_filters.f32", "stacking_weight.f32", "silence_embeds.f32"] {
            assert!(speakers.files.iter().any(|file| file.path == path), "{path}");
        }
        assert_eq!(speakers.folder_name(), "Nemotron3Diarization-593ff026", "Simbi's older versions share it");
        assert_eq!(speakers.size(), 207_680_465);

        let voice = Bundle::voice();
        assert!(voice.files.iter().all(|file| file.path.starts_with(Bundle::VOICE_MODEL)));
        assert_eq!(voice.folder_name(), "SileroVad-b419383c");
        for file in speakers.files.iter().chain(&voice.files) {
            assert_eq!(file.sha256.len(), 64, "{}", file.path);
        }
    }
}
