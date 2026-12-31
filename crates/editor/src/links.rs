//! What a link in a note points at.

/// The scheme the engine gives a `[[target]]` link.
const NOTE_SCHEME: &str = "quiet-wiki:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget<'a> {
    /// `[[target]]`, such as the `[[12:34]]` of a moment in the recording.
    Note(&'a str),
    Url(&'a str),
}

impl<'a> LinkTarget<'a> {
    pub fn parse(link: &'a str) -> Self {
        match link.strip_prefix(NOTE_SCHEME) {
            // `[[target|shown]]` keeps both parts.
            Some(target) => Self::Note(target.split('|').next().unwrap_or(target)),
            None => Self::Url(link),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_bracket_link_is_told_apart_from_a_url() {
        assert_eq!(LinkTarget::parse("quiet-wiki:12:34"), LinkTarget::Note("12:34"));
        assert_eq!(LinkTarget::parse("quiet-wiki:12:34|the launch"), LinkTarget::Note("12:34"));
        assert_eq!(LinkTarget::parse("https://example.com"), LinkTarget::Url("https://example.com"));
    }
}
