/// Where on the note's timeline playback is. Sessions can leave gaps in the file, which
/// are skipped, so what was played doesn't say where that is.
#[derive(Debug, Default)]
pub(super) struct Timeline {
    /// In the order in which they are played.
    stretches: Vec<Stretch>,
    position: u64,
}

/// Sound without a gap.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    /// Samples played before it.
    played: u64,
    position: u64,
}

impl Timeline {
    pub(super) fn starting_at(position: u64) -> Self {
        Self { stretches: Vec::new(), position }
    }

    /// The last known position.
    pub(super) fn position(&self) -> u64 {
        self.position
    }

    /// The sound after `played` samples belongs at `position`.
    pub(super) fn add(&mut self, played: u64, position: u64) {
        let expected = self.stretches.last().map(|last| last.position + (played - last.played));
        if expected != Some(position) {
            self.stretches.push(Stretch { played, position });
        }
    }

    pub(super) fn update(&mut self, played: u64) {
        let current = self.stretches.iter().rev().find(|stretch| stretch.played <= played);
        if let Some(current) = current {
            self.position = current.position + (played - current.played);
        }
    }

    pub(super) fn finish(&mut self, end: u64) {
        self.position = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_jumps_over_what_is_not_in_the_file() {
        let mut timeline = Timeline::starting_at(50);
        timeline.update(10);
        assert_eq!(timeline.position(), 50, "nothing is known yet");
        timeline.add(0, 50);
        timeline.add(100, 150);
        assert_eq!(timeline.stretches.len(), 1);
        timeline.add(200, 1000);
        // Sessions can also overlap a little.
        timeline.add(300, 1090);
        for (played, position) in [(0, 50), (199, 249), (200, 1000), (299, 1099), (300, 1090), (310, 1100)] {
            timeline.update(played);
            assert_eq!(timeline.position(), position);
        }
    }
}
