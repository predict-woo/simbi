//! Code block syntax colouring: fdl_core's lexer (fdl_core::highlight) names the token classes,
//! coloured here: muted red keywords, olive names, ochre strings, blue types, violet numbers.

use crate::theme::c;
use fdl_core::highlight::Tok;
use gpui::Hsla;
use std::ops::Range;

/// A coloured range; `true` = italic (comments).
pub(crate) type Span = (Range<usize>, Hsla, bool);

pub(crate) fn color(t: Tok) -> Hsla {
    c(match t {
        Tok::Comment => 0x8d9096,
        Tok::Keyword | Tok::Tag => 0xb2565c,
        Tok::Literal | Tok::Number => 0x9759b3,
        Tok::String => 0x89713a,
        Tok::Type | Tok::Attr => 0x3878b1,
        Tok::BuiltIn | Tok::Title => 0x5f7e43,
    })
}

pub(crate) fn spans(lang: &str, text: &str) -> Vec<Span> {
    fdl_core::highlight::spans(lang, text).into_iter().map(|(r, t)| (r, color(t), t == Tok::Comment)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: &str, text: &str) -> Vec<(String, u32)> {
        spans(lang, text)
            .into_iter()
            .map(|(r, h, _)| {
                let rgb: gpui::Rgba = h.into();
                let v = ((rgb.r * 255.).round() as u32) << 16
                    | ((rgb.g * 255.).round() as u32) << 8
                    | (rgb.b * 255.).round() as u32;
                (text[r].to_string(), v)
            })
            .collect()
    }

    #[test]
    fn rust() {
        let k = kinds("Rust", "fn main() {\n    println!(\"hi\"); // x\n    let n: u8 = 3;\n}");
        assert_eq!(
            k,
            vec![
                ("fn".into(), 0xb2565c),
                ("main".into(), 0x5f7e43),
                ("println!".into(), 0x5f7e43),
                ("\"hi\"".into(), 0x89713a),
                ("// x".into(), 0x8d9096),
                ("let".into(), 0xb2565c),
                ("u8".into(), 0x3878b1),
                ("3".into(), 0x9759b3),
            ]
        );
    }

    #[test]
    fn markup_tags() {
        let k = kinds("HTML", "<a href=\"x\">t</a>");
        assert_eq!(k[0], ("a".into(), 0xb2565c));
        assert_eq!(k[1], ("href".into(), 0x3878b1));
        assert_eq!(k[2], ("\"x\"".into(), 0x89713a));
        assert_eq!(k[3], ("a".into(), 0xb2565c));
    }

    #[test]
    fn python_strings() {
        let k = kinds("Python", "x = f\"a{b}\"\n\"\"\"l1\nl2\"\"\"");
        assert_eq!(k, vec![("f\"a{b}\"".into(), 0x89713a), ("\"\"\"l1\nl2\"\"\"".into(), 0x89713a)]);
    }

    #[test]
    fn objective_c() {
        let src = "#import \"Loggin.h\"\n#import <Foundation/Foundation.h>\n@protocol Loggin <NSObject>\n- (void)log;\n@end\n@interface Animal : NSObject <Loggin>\n@property (nonatomic, copy) NSString *name;\n@end\n- (id)init { self = [super init]; NSLog(@\"hi %@\", self.name); return self ? self : nil; } // x\nBOOL ok = YES;";
        let words: std::collections::HashMap<String, u32> = kinds("Objective-C", src).into_iter().collect();
        let (kw, string, ty, title, lit, func) = (0xb2565c, 0x89713a, 0x3878b1, 0x5f7e43, 0x9759b3, 0x5f7e43);
        for (w, c) in [
            ("#import", kw),
            ("\"Loggin.h\"", string),
            ("<Foundation/Foundation.h>", string),
            ("@protocol", kw),
            ("@end", kw),
            ("@interface", kw),
            ("Animal", title),
            ("NSObject", ty),
            ("@property", kw),
            ("nonatomic", kw),
            ("copy", kw),
            ("NSString", ty),
            ("void", ty),
            ("id", ty),
            ("self", kw),
            ("super", kw),
            ("NSLog", func),
            ("@\"hi %@\"", string),
            ("nil", lit),
            ("YES", lit),
            ("BOOL", ty),
            ("// x", 0x8d9096),
        ] {
            assert_eq!(words.get(w), Some(&c), "{w}");
        }
    }

    #[test]
    fn plain_is_uncoloured() {
        assert!(spans("Plain Text", "fn main() {}").is_empty());
    }
}
