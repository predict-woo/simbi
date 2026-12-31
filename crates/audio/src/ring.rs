use std::collections::VecDeque;
use std::ops::Range;

/// The recent past of a recording, addressed by position in its session.
///
/// It keeps the newest `target` samples and everything from the floor on, whichever is
/// more: what is still needed is never dropped, however long that gets.
#[derive(Clone, Debug)]
pub struct SampleRing {
    samples: VecDeque<f32>,
    /// Position of the oldest sample kept.
    start: usize,
    target: usize,
    floor: usize,
}

impl SampleRing {
    pub fn new(target: usize) -> Self {
        Self { samples: VecDeque::new(), start: 0, target, floor: 0 }
    }

    /// Position after the newest sample.
    pub fn end(&self) -> usize {
        self.start + self.samples.len()
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.samples.extend(samples);
        self.drop_unneeded();
    }

    /// Nothing before `floor` will be asked for again.
    pub fn set_floor(&mut self, floor: usize) {
        self.floor = floor;
        self.drop_unneeded();
    }

    /// Copies out `range`. Panics if part of it is dropped or not there yet.
    pub fn slice(&self, range: Range<usize>) -> Vec<f32> {
        let kept = self.start..self.end();
        assert!(kept.start <= range.start && range.end <= kept.end, "{range:?} is outside of what is kept, {kept:?}");
        self.samples.range(range.start - self.start..range.end - self.start).copied().collect()
    }

    fn drop_unneeded(&mut self) {
        let start = self.floor.min(self.end().saturating_sub(self.target));
        if let Some(unneeded) = start.checked_sub(self.start) {
            self.samples.drain(..unneeded);
            self.start = start;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_stay_valid_while_old_samples_are_dropped() {
        let mut ring = SampleRing::new(1000);
        ring.push(&[1.0; 500]);
        ring.push(&(0..500).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(ring.end(), 1000);
        assert_eq!(ring.slice(500..503), [0.0, 1.0, 2.0]);

        // The target is kept whatever the floor allows.
        ring.set_floor(800);
        assert_eq!(ring.start, 0);
        ring.push(&[2.0; 600]);
        assert_eq!((ring.start, ring.end()), (600, 1600));
        assert_eq!(ring.slice(800..802), [300.0, 301.0]);
    }

    #[test]
    fn nothing_after_the_floor_is_dropped_however_much_that_is() {
        let mut ring = SampleRing::new(100);
        ring.push(&[0.0; 1000]);
        ring.set_floor(50);
        ring.push(&[1.0; 500]);
        assert_eq!(ring.start, 50);
        assert_eq!(ring.slice(50..51), [0.0]);
        ring.set_floor(1400);
        assert_eq!((ring.start, ring.samples.len()), (1400, 100));
        // A floor that steps back can't bring anything back.
        ring.set_floor(0);
        assert_eq!(ring.start, 1400);
    }

    #[test]
    #[should_panic(expected = "outside of what is kept")]
    fn asking_for_dropped_samples_is_a_bug() {
        let mut ring = SampleRing::new(10);
        ring.push(&[0.0; 100]);
        ring.set_floor(100);
        ring.slice(50..60);
    }
}
