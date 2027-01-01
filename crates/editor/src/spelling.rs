//! The Mac's own spell and grammar checker, with the languages and the words it was taught.

use std::cell::Cell;
use std::ops::Range;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::RcBlock;
use fdl_core::proofing;
pub(crate) use fdl_core::proofing::{Issue, Kind};
use futures_channel::oneshot;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSSpellChecker, NSTextCheckingOrthographyKey};
use objc2_foundation::{
    NSArray, NSDictionary, NSInteger, NSOrthography, NSRange, NSString, NSTextCheckingResult, NSTextCheckingType,
    NSValue,
};

// What a grammar mistake is described with; missing from the bindings.
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSGrammarRange: &'static NSString;
    static NSGrammarUserDescription: &'static NSString;
    static NSGrammarCorrections: &'static NSString;
}

/// The most suggestions for one word.
const MAX_GUESSES: usize = 6;

/// What stands for a language that could not be told.
const UNDETERMINED: &str = "und";

/// Counts the words taught, because what was found before may not be a mistake any more.
static TAUGHT: AtomicU64 = AtomicU64::new(0);

/// What an answer of the checker depends on besides the text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Rules {
    pub grammar: bool,
    taught: u64,
}

impl Rules {
    pub fn now() -> Self {
        Self { grammar: crate::prefs::grammar_check(), taught: TAUGHT.load(Ordering::Relaxed) }
    }
}

/// The spell checker, as one page uses it.
#[derive(Clone)]
pub(crate) struct Checker {
    checker: Retained<NSSpellChecker>,
    document: Rc<OpenDocument>,
}

/// The checker keeps things for each text until it is closed.
struct OpenDocument(NSInteger);

impl Drop for OpenDocument {
    fn drop(&mut self) {
        if MainThreadMarker::new().is_some() {
            NSSpellChecker::sharedSpellChecker().closeSpellDocumentWithTag(self.0);
        }
    }
}

/// What the checker says about a text, and the language it seems to be written in.
#[derive(Default)]
struct Answer {
    issues: Vec<Issue>,
    language: Option<String>,
}

impl Checker {
    /// None outside the main thread, where the checker can't be used. Tests run there.
    pub fn new() -> Option<Self> {
        MainThreadMarker::new()?;
        let document = Rc::new(OpenDocument(NSSpellChecker::uniqueSpellDocumentTag()));
        Some(Self { checker: NSSpellChecker::sharedSpellChecker(), document })
    }

    /// The mistakes in `prose`, less the words never worth flagging (acronyms, identifiers and the
    /// like). The answer comes from another process.
    pub async fn check(&self, prose: &str, grammar: bool) -> Vec<Issue> {
        if !proofing::has_words(prose) {
            return vec![];
        }
        let spelling = self.ask(prose, NSTextCheckingType::Spelling.0, None).await;
        let mut issues = spelling.issues;
        // Grammar is only checked in a language that is named, and together with the spelling.
        if grammar && let Some(language) = spelling.language {
            let both = NSTextCheckingType::Spelling.0 | NSTextCheckingType::Grammar.0;
            issues = self.ask(prose, both, Some(&language)).await.issues;
        }
        issues.retain(|issue| issue.kind == Kind::Grammar || proofing::worth_flagging(&prose[issue.range.clone()]));
        issues
    }

    fn ask(&self, prose: &str, types: u64, language: Option<&str>) -> impl Future<Output = Answer> + use<> {
        let string = NSString::from_str(prose);
        let whole = NSRange::new(0, string.length());
        let options = language.map(|language| {
            let orthography = NSOrthography::defaultOrthographyForLanguage(&NSString::from_str(language));
            // SAFETY: the key is a constant of AppKit's.
            let key = unsafe { NSTextCheckingOrthographyKey };
            NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[orthography.as_ref()])
        });
        let (sender, receiver) = oneshot::channel();
        let sender = Cell::new(Some((sender, prose.to_owned())));
        let answer = RcBlock::new(
            move |_: NSInteger,
                  results: NonNull<NSArray<NSTextCheckingResult>>,
                  orthography: NonNull<NSOrthography>,
                  _: NSInteger| {
                // SAFETY: AppKit passes valid objects that live until this block returns.
                let (results, orthography) = unsafe { (results.as_ref(), orthography.as_ref()) };
                if let Some((sender, prose)) = sender.take() {
                    let language = orthography.dominantLanguage().to_string();
                    // Nobody waits any more when the page is closed.
                    _ = sender.send(Answer {
                        issues: results.iter().flat_map(|result| issues(&prose, &result)).collect(),
                        language: (language != UNDETERMINED).then_some(language),
                    });
                }
            },
        );
        // SAFETY: the only option is an orthography under its own key. AppKit calls the block once,
        // on another thread, which what it holds may be sent to.
        unsafe {
            self.checker.requestCheckingOfString_range_types_options_inSpellDocumentWithTag_completionHandler(
                &string,
                whole,
                types,
                options.as_deref(),
                self.document.0,
                Some(&answer),
            );
        }
        async move { receiver.await.unwrap_or_default() }
    }

    /// What the word at `range` could have been meant to be, the likeliest first.
    pub fn guesses(&self, text: &str, range: Range<usize>) -> Vec<String> {
        let units = |text: &str| text.encode_utf16().count();
        let word = NSRange::new(units(&text[..range.start]), units(&text[range]));
        let guesses = self.checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(
            word,
            &NSString::from_str(text),
            None,
            self.document.0,
        );
        guesses.iter().flatten().take(MAX_GUESSES).map(|guess| guess.to_string()).collect()
    }

    /// `word` is right, in every app.
    pub fn learn(&self, word: &str) {
        self.checker.learnWord(&NSString::from_str(word));
        TAUGHT.fetch_add(1, Ordering::Relaxed);
    }
}

/// The mistakes one result stands for. There are results for the language as well.
fn issues(prose: &str, result: &NSTextCheckingResult) -> Vec<Issue> {
    let (kind, whole) = (result.resultType(), result.range());
    if kind == NSTextCheckingType::Spelling {
        let range = in_bytes(prose, whole);
        return range
            .map(|range| Issue { range, kind: Kind::Spelling, detail: String::new(), guesses: vec![] })
            .into_iter()
            .collect();
    }
    if kind != NSTextCheckingType::Grammar {
        return vec![];
    }
    let details = result.grammarDetails();
    details.iter().flatten().filter_map(|detail| grammar_issue(prose, whole, &detail)).collect()
}

/// A detail says where it is counted from the start of its sentence.
fn grammar_issue(prose: &str, sentence: NSRange, detail: &NSDictionary<NSString, AnyObject>) -> Option<Issue> {
    // SAFETY: the keys are constants of AppKit's.
    let (place, description, corrections) = unsafe { (NSGrammarRange, NSGrammarUserDescription, NSGrammarCorrections) };
    let place = detail.objectForKey(place)?.downcast::<NSValue>().ok()?.get_range()?;
    let words = detail.objectForKey(description).and_then(|words| words.downcast::<NSString>().ok());
    let corrections = detail.objectForKey(corrections).and_then(|list| list.downcast::<NSArray>().ok());
    let guesses = corrections.iter().flat_map(|list| list.iter());
    Some(Issue {
        range: in_bytes(prose, NSRange::new(sentence.location + place.location, place.length))?,
        kind: Kind::Grammar,
        detail: words.map(|words| words.to_string()).unwrap_or_default(),
        guesses: guesses.filter_map(|guess| Some(guess.downcast::<NSString>().ok()?.to_string())).collect(),
    })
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

    #[test]
    fn a_grammar_detail_is_placed_in_its_sentence() {
        let prose = "Hé. I has an apple.";
        // SAFETY: the keys are constants of AppKit's.
        let (place, description, corrections) =
            unsafe { (NSGrammarRange, NSGrammarUserDescription, NSGrammarCorrections) };
        let range = NSValue::new(NSRange::new(2, 3));
        let guesses = NSArray::from_retained_slice(&[NSString::from_str("have")]);
        let detail = NSDictionary::<NSString, AnyObject>::from_slices(
            &[place, description, corrections],
            &[range.as_ref(), NSString::from_str("They disagree.").as_ref(), guesses.as_ref()],
        );
        let issue = grammar_issue(prose, NSRange::new(4, 15), &detail).expect("it says where");
        assert_eq!(&prose[issue.range.clone()], "has");
        assert_eq!((issue.detail.as_str(), issue.guesses), ("They disagree.", vec!["have".to_owned()]));
    }
}
