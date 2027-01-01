//! Positions in a recording as people write them: `12:34`, or `1:02:33` past an
//! hour. AI notes cite the transcript with them, as in `[[12:34]]`.

use std::time::Duration;

use super::parse::number;

/// The position a link target stands for. Anything that isn't exactly `m:ss` or
/// `h:mm:ss` is a link to a page and gives `None`.
pub fn parse(target: &str) -> Option<Duration> {
    // `12:3` is someone who is still writing.
    let is_padded = target.split(':').skip(1).all(|part| part.len() == 2);
    let parts = target.split(':').map(number).collect::<Option<Vec<_>>>().filter(|_| is_padded)?;
    let (hours, minutes, seconds) = match parts[..] {
        [minutes, seconds] => (0, minutes, seconds),
        [hours, minutes, seconds] if minutes < 60 => (hours, minutes, seconds),
        _ => return None,
    };
    (seconds < 60).then(|| Duration::from_secs(hours * 3600 + minutes * 60 + seconds))
}

/// The second that `position` lies in, in the form [`parse`] reads. AI notes round down as
/// well, so a line and what cites it show the same time.
pub fn render(position: Duration) -> String {
    let total = position.as_secs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_and_hours_are_understood() {
        for (target, seconds) in [("12:34", 754), ("0:05", 5), ("1:02:33", 3753), ("00:00", 0), ("90:00", 5400)] {
            assert_eq!(parse(target), Some(Duration::from_secs(seconds)), "{target}");
        }
    }

    #[test]
    fn anything_else_is_not_a_position() {
        for target in [
            "12:71",
            "1:62:00",
            "::",
            "",
            "notes",
            "1:2:3:4",
            "-1:00",
            "1:-2",
            "+1:00",
            "5",
            "99999999999:00",
            "12:3",
            "12:034",
            "1:2:03",
            "1:02:3",
            ":34",
        ] {
            assert_eq!(parse(target), None, "{target}");
        }
    }

    #[test]
    fn what_is_rendered_reads_back() {
        for (seconds, text) in [(754, "12:34"), (5, "0:05"), (3753, "1:02:33"), (0, "0:00")] {
            assert_eq!(render(Duration::from_secs(seconds)), text);
        }
        for seconds in [0, 5, 59, 60, 754, 3599, 3600, 3753, 7325] {
            let position = Duration::from_secs(seconds);
            assert_eq!(parse(&render(position)), Some(position));
        }
        assert_eq!(render(Duration::from_millis(59_900)), "0:59");
    }
}
