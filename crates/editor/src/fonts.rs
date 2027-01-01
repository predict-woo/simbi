//! Full-width punctuation, which the interface font would squeeze.

/// Full-width CJK punctuation (、。〈〉《》「」『』【】〔〕（）：，… in U+3001–301B / U+FF01–FF65).
pub(crate) fn is_cjk_punct(ch: char) -> bool {
    matches!(ch, '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301B}'
        | '\u{FF01}'..='\u{FF0F}' | '\u{FF1A}'..='\u{FF20}' | '\u{FF3B}'..='\u{FF40}' | '\u{FF5B}'..='\u{FF65}')
}

/// Draws full-width punctuation, and curly quotes in Chinese text. Falling back from the interface
/// font, CoreText squeezes these: an opening bracket after a Chinese character loses about 5px.
pub(crate) const CJK_PUNCT_FONT: &str = "PingFang SC";
