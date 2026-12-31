//! The Mac's own spell checker, with the languages and the words it was taught.

use std::cell::Cell;
use std::ops::Range;
use std::ptr::NonNull;

use block2::RcBlock;
use futures_channel::oneshot;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{
    NSArray, NSInteger, NSOrthography, NSRange, NSString, NSTextCheckingResult, NSTextCheckingType,
};

/// The most suggestions for one word.
const MAX_GUESSES: usize = 5;

/// What stands for a language that could not be told.
const UNDETERMINED: &str = "und";

/// The spell checker, as one text uses it: what is ignored in it still counts elsewhere.
pub(crate) struct Checker {
    checker: Retained<NSSpellChecker>,
    text: NSInteger,
}

/// What the checker says about a text.
#[derive(Clone, Debug, Default)]
pub(crate) struct Findings {
    /// Where the misspelled words are.
    pub mistakes: Vec<Range<usize>>,
    /// The language it seems to be written in.
    pub language: Option<String>,
}

impl Findings {
    fn new(text: &str, results: &NSArray<NSTextCheckingResult>, orthography: &NSOrthography) -> Self {
        // There is a result for the language as well.
        let mistakes = results.iter().filter(|result| result.resultType() == NSTextCheckingType::Spelling);
        let language = orthography.dominantLanguage().to_string();
        Self {
            mistakes: mistakes.filter_map(|result| in_bytes(text, result.range())).collect(),
            language: (language != UNDETERMINED).then_some(language),
        }
    }
}

impl Checker {
    /// None outside the main thread, where the checker can't be used. Tests run there.
    pub fn new() -> Option<Self> {
        MainThreadMarker::new()?;
        Some(Self { checker: NSSpellChecker::sharedSpellChecker(), text: NSSpellChecker::uniqueSpellDocumentTag() })
    }

    /// Reads `text`. The answer comes from another process.
    pub fn check(&self, text: &str) -> impl Future<Output = Findings> + use<> {
        let string = NSString::from_str(text);
        let whole = NSRange::new(0, string.length());
        let (sender, receiver) = oneshot::channel();
        let sender = Cell::new(Some((sender, text.to_owned())));
        let answer = RcBlock::new(
            move |_: NSInteger,
                  results: NonNull<NSArray<NSTextCheckingResult>>,
                  orthography: NonNull<NSOrthography>,
                  _: NSInteger| {
                // SAFETY: AppKit passes valid objects that live until this block returns.
                let (results, orthography) = unsafe { (results.as_ref(), orthography.as_ref()) };
                if let Some((sender, text)) = sender.take() {
                    // Nobody waits any more when the text has changed.
                    _ = sender.send(Findings::new(&text, results, orthography));
                }
            },
        );
        // SAFETY: there are no options whose types could be wrong. AppKit calls the block once,
        // on another thread, which what it holds may be sent to.
        unsafe {
            self.checker.requestCheckingOfString_range_types_options_inSpellDocumentWithTag_completionHandler(
                &string,
                whole,
                NSTextCheckingType::Spelling.0,
                None,
                self.text,
                Some(&answer),
            );
        }
        async move { receiver.await.unwrap_or_default() }
    }

    /// What the word at `range` could have been meant to be, the likeliest first.
    pub fn guesses(&self, text: &str, range: Range<usize>, language: Option<&str>) -> Vec<String> {
        let units = |text: &str| text.encode_utf16().count();
        let word = NSRange::new(units(&text[..range.start]), units(&text[range]));
        let guesses = self.checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(
            word,
            &NSString::from_str(text),
            language.map(NSString::from_str).as_deref(),
            self.text,
        );
        guesses.iter().flatten().take(MAX_GUESSES).map(|guess| guess.to_string()).collect()
    }

    /// `word` is right, in every app.
    pub fn learn(&self, word: &str) {
        self.checker.learnWord(&NSString::from_str(word));
    }

    /// `word` is right in this text.
    pub fn ignore(&self, word: &str) {
        self.checker.ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), self.text);
    }
}

impl Drop for Checker {
    fn drop(&mut self) {
        self.checker.closeSpellDocumentWithTag(self.text);
    }
}

/// AppKit counts in UTF-16.
fn in_bytes(text: &str, range: NSRange) -> Option<Range<usize>> {
    let byte = |units: usize| {
        let mut left = units;
        let mut ends = text.char_indices().chain([(text.len(), '\0')]);
        ends.find_map(|(at, c)| {
            if left == 0 {
                return Some(at);
            }
            left = left.checked_sub(c.len_utf16())?;
            None
        })
    };
    Some(byte(range.location)?..byte(range.end())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_translated_from_utf_16() {
        let text = "a 😀 wörd x";
        assert_eq!(in_bytes(text, NSRange::new(5, 4)).map(|range| &text[range]), Some("wörd"));
        assert_eq!(in_bytes(text, NSRange::new(10, 1)).map(|range| &text[range]), Some("x"));
        assert_eq!(in_bytes(text, NSRange::new(10, 9)), None);
    }
}
