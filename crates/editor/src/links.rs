//! What a link in a note points at.

/// The scheme the engine gives a `[[target]]` link.
pub(crate) const NOTE_SCHEME: &str = "quiet-wiki:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget<'a> {
    /// `[[target]]`, such as the `[[12:34]]` of a moment in the recording.
    Note(&'a str),
    Url(&'a str),
}

impl<'a> LinkTarget<'a> {
    pub fn parse(link: &'a str) -> Self {
        match link.strip_prefix(NOTE_SCHEME) {
            Some(inside) => Self::Note(target_and_shown(inside).0),
            None => Self::Url(link),
        }
    }
}

/// Where `[[inside]]` leads and what it says, which differ in `[[target|shown]]`.
pub(crate) fn target_and_shown(inside: &str) -> (&str, &str) {
    inside.split_once('|').unwrap_or((inside, inside))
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
