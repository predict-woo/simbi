use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// A moment as Simbi's files record it: to the second.
///
/// The transcript shows it in local time with its UTC offset (`Display`), JSON
/// files store it in UTC. Both forms read back as the same moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WallClock(Timestamp);

impl WallClock {
    pub fn now() -> Self {
        Timestamp::now().into()
    }

    pub fn timestamp(self) -> Timestamp {
        self.0
    }

    fn write(self, offset: Offset, f: &mut impl fmt::Write) -> fmt::Result {
        if offset.is_zero() { write!(f, "{}", self.0) } else { write!(f, "{}", self.0.display_with_offset(offset)) }
    }
}

impl From<Timestamp> for WallClock {
    fn from(timestamp: Timestamp) -> Self {
        Self(Timestamp::from_second(timestamp.as_second()).expect("a timestamp's seconds are a timestamp"))
    }
}

impl fmt::Display for WallClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(TimeZone::system().to_offset(self.0), f)
    }
}

impl FromStr for WallClock {
    type Err = jiff::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse::<Timestamp>().map(Self::from)
    }
}

impl Serialize for WallClock {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for WallClock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(moment: WallClock, offset: Offset) -> String {
        let mut text = String::new();
        moment.write(offset, &mut text).unwrap();
        text
    }

    #[test]
    fn fractions_of_a_second_are_dropped() {
        let precise = Timestamp::from_millisecond(1_755_400_000_987).unwrap();
        assert_eq!(serde_json::to_string(&WallClock::from(precise)).unwrap(), r#""2025-08-17T03:06:40Z""#);
        assert_eq!(serde_json::from_str::<WallClock>(r#""2025-08-17T03:06:40.987Z""#).unwrap(), precise.into());
    }

    #[test]
    fn local_time_carries_its_offset_and_utc_a_z() {
        let moment: WallClock = "2026-07-15T13:40:00+09:00".parse().unwrap();
        assert_eq!(written(moment, jiff::tz::offset(9)), "2026-07-15T13:40:00+09:00");
        assert_eq!(written(moment, jiff::tz::offset(-7)), "2026-07-14T21:40:00-07:00");
        assert_eq!(written(moment, Offset::UTC), "2026-07-15T04:40:00Z");
        assert_eq!(moment.to_string().parse::<WallClock>().unwrap(), moment);
    }
}
