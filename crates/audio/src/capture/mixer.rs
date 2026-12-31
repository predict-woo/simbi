use std::collections::VecDeque;

use crate::SAMPLE_RATE;

/// How much of the system's audio waits for the microphone at most, while both deliver.
const MAX_LAG: usize = SAMPLE_RATE as usize / 4;

/// What two clocks can drift apart between two blocks, with room to spare.
const DRIFT: usize = SAMPLE_RATE as usize / 50;

/// Adds the microphone and the system's audio up into one recording.
///
/// The two have clocks of their own and deliver when they like. The microphone sets the
/// pace: each of its blocks is joined by as much of the system's audio as is there, and
/// by silence for the rest. What the system delivers beyond that waits. If its clock is
/// faster, more and more would, so single samples are skipped: nobody hears that. If the
/// microphone hangs, what waited too long goes out without it, and nothing is lost.
#[derive(Debug, Default)]
pub(super) struct Mixer {
    /// The system's audio still to be used.
    system: VecDeque<f32>,
}

impl Mixer {
    pub(super) fn mix(&mut self, microphone: &[f32], system: &[f32]) -> Vec<f32> {
        self.system.extend(system);
        let excess = self.system.len().saturating_sub(microphone.len() + MAX_LAG);
        let mut alone = 0;
        if excess > MAX_LAG {
            alone = excess;
        } else if excess <= DRIFT && !microphone.is_empty() {
            self.system.drain(..excess);
        }
        let microphone = microphone.iter().copied().chain(std::iter::repeat_n(0.0, alone));
        microphone.map(|sample| soft_clip(sample + self.system.pop_front().unwrap_or(0.0))).collect()
    }

    /// Everything that waits, for while there is no microphone.
    pub(super) fn take_system(&mut self) -> Vec<f32> {
        self.system.drain(..).map(soft_clip).collect()
    }
}

/// Keeps two loud sources within -1 to 1, and leaves speech nearly as it is.
fn soft_clip(sample: f32) -> f32 {
    sample.tanh()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(mixed: &[f32], expected: &[f32]) -> bool {
        mixed.len() == expected.len() && mixed.iter().zip(expected).all(|(a, b)| (a - b.tanh()).abs() < 1e-6)
    }

    #[test]
    fn both_sources_add_up() {
        let mixed = Mixer::default().mix(&[0.1, 0.2], &[0.4, -0.4]);
        assert!(near(&mixed, &[0.5, -0.2]));
    }

    #[test]
    fn two_loud_sources_stay_in_range_and_speech_stays_as_it_is() {
        let loud = Mixer::default().mix(&[1.0, -1.0], &[1.0, -1.0]);
        assert!((0.9..1.0).contains(&loud[0]) && (0.9..1.0).contains(&-loud[1]));
        assert!((soft_clip(0.2) - 0.2).abs() < 0.01);
    }

    #[test]
    fn the_microphone_goes_on_alone_when_the_system_is_silent() {
        assert!(near(&Mixer::default().mix(&[0.3, -0.3], &[]), &[0.3, -0.3]));
    }

    #[test]
    fn system_audio_that_came_early_waits_for_the_microphone() {
        let mut mixer = Mixer::default();
        assert!(mixer.mix(&[], &[0.1, 0.2]).is_empty());
        assert!(near(&mixer.mix(&[0.0, 0.0], &[0.3]), &[0.1, 0.2]));
        assert!(near(&mixer.mix(&[0.0, 0.0], &[]), &[0.3, 0.0]));
    }

    #[test]
    fn a_hanging_microphone_holds_nothing_up_for_long_and_loses_nothing() {
        let mut mixer = Mixer::default();
        let system = (0..2 * MAX_LAG + 100).map(|i| i as f32 / 10_000.0).collect::<Vec<_>>();
        assert!(mixer.mix(&[], &system[..2 * MAX_LAG]).is_empty());
        let alone = mixer.mix(&[], &system[2 * MAX_LAG..]);
        assert!(near(&alone, &system[..MAX_LAG + 100]));
        assert!(near(&mixer.mix(&[0.0; 5], &[]), &system[MAX_LAG + 100..MAX_LAG + 105]));
        assert!(near(&mixer.take_system(), &system[MAX_LAG + 105..]));
        assert!(mixer.take_system().is_empty());
    }

    /// Hours of recording with clocks that differ by much more than real ones do.
    #[test]
    fn different_clocks_neither_pile_up_nor_change_the_microphone() {
        for system_block in [319, 321] {
            let mut mixer = Mixer::default();
            for _ in 0..50_000 {
                let mixed = mixer.mix(&[0.0; 320], &vec![0.1; system_block]);
                assert_eq!(mixed.len(), 320);
                assert!(mixer.system.len() <= MAX_LAG);
            }
        }
    }

    /// Bluetooth microphones deliver rarely, and then much at once.
    #[test]
    fn a_microphone_with_large_blocks_is_not_taken_for_a_hanging_one() {
        let mut mixer = Mixer::default();
        for _ in 0..50_000 {
            assert!(mixer.mix(&[], &[0.1; 321]).is_empty());
            assert!(mixer.mix(&[], &[0.1; 321]).is_empty());
            assert_eq!(mixer.mix(&[0.0; 960], &[0.1; 321]).len(), 960);
        }
        assert!(mixer.system.len() <= MAX_LAG);
    }
}
