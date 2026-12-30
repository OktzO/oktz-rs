use ib_romaji::HepburnRomanizer;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

use crate::types::{AlignedLine, CaptionLine, Word};

#[derive(Debug, Clone, Default)]
pub struct BuiltWords {
    pub words: Vec<Word>,
    pub captions: Vec<CaptionLine>,
}

pub struct TextProcessor {
    romanizer: HepburnRomanizer,
}

impl Default for TextProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl TextProcessor {
    pub fn new() -> Self {
        Self {
            romanizer: HepburnRomanizer::default(),
        }
    }

    pub fn romanize_word(&self, word: &str, japanese: bool) -> String {
        if word.chars().all(|c| c.is_ascii()) {
            return word.to_string();
        }
        let has_han = word.chars().any(|c| {
            ('\u{3400}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{faff}').contains(&c)
        });
        let has_kana = word.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
        if japanese && (has_kana || has_han) {
            if word == "は" {
                return "wa".into();
            }
            if word == "を" {
                return "o".into();
            }
            if word == "へ" {
                return "e".into();
            }
            let mut out = String::new();
            let mut rest = word;
            while !rest.is_empty() {
                let candidates = self.romanizer.romanize_vec(rest);
                if let Some((len, romaji)) = candidates.iter().find(|(len, _)| *len <= rest.len()) {
                    out.push_str(romaji);
                    if *len == 0 {
                        break;
                    }
                    rest = &rest[*len..];
                } else {
                    let ch = rest.chars().next().unwrap();
                    out.push(ch);
                    rest = &rest[ch.len_utf8()..];
                }
            }
            return out;
        }
        if has_han {
            return word.to_string();
        }
        word.nfkd().filter(|c| !is_combining_mark(*c)).collect()
    }
}

pub fn romanize_word(word: &str, japanese: bool) -> String {
    TextProcessor::new().romanize_word(word, japanese)
}

pub fn norm_text(s: &str) -> String {
    let nfkc: String = s.nfkc().collect::<String>().to_lowercase();
    let mut out = String::new();
    for ch in nfkc.chars() {
        if ch.is_alphanumeric() || is_combining_mark(ch) {
            out.push(ch);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_cjk_or_thai(s: &str) -> bool {
    s.chars().any(|c| {
        ('\u{3040}'..='\u{30ff}').contains(&c)
            || ('\u{3400}'..='\u{9fff}').contains(&c)
            || ('\u{0e00}'..='\u{0e7f}').contains(&c)
    })
}

pub fn split_words(line: &str) -> Vec<String> {
    const SUFFIXES: &[&str] = &[
        "っ",
        "て",
        "って",
        "た",
        "った",
        "だ",
        "んだ",
        "い",
        "ます",
        "まし",
        "ました",
        "ない",
        "なかった",
        "る",
        "れる",
        "られる",
        "ている",
        "ていた",
    ];
    let mut out = Vec::new();
    for chunk in line.split_whitespace().filter(|s| !s.is_empty()) {
        if !has_cjk_or_thai(chunk) {
            out.push(chunk.to_string());
            continue;
        }
        let mut parts: Vec<String> = Vec::new();
        for seg in chunk.graphemes(true) {
            let is_word_like = seg.chars().any(|c| c.is_alphanumeric());
            let suffix = SUFFIXES.contains(&seg);
            if (!is_word_like || suffix) && !parts.is_empty() {
                if let Some(last) = parts.last_mut() {
                    last.push_str(seg);
                }
            } else {
                parts.push(seg.to_string());
            }
        }
        out.extend(parts);
    }
    out
}

fn chars_no_space(s: &str) -> usize {
    s.chars().filter(|c| !c.is_whitespace()).count()
}

impl TextProcessor {
    pub fn build_words(
        &self,
        lines: &[AlignedLine],
        lang: Option<&str>,
        start: f64,
        end: f64,
        offset: f64,
    ) -> BuiltWords {
        self.build_words_mode(lines, lang, start, end, offset, false)
    }

    /// Varian lyrictk (buildWords JS): case asli dipertahankan (gaya
    /// lower/caps/tall diputuskan plan) dan tanda baca `,.:!?` tidak
    /// dibuang karena dipakai logika flip latar; yang dibuang hanya
    /// `"“”、。;()[]` persis JS.
    pub fn build_words_kinetic(
        &self,
        lines: &[AlignedLine],
        lang: Option<&str>,
        start: f64,
        end: f64,
        offset: f64,
    ) -> BuiltWords {
        self.build_words_mode(lines, lang, start, end, offset, true)
    }

    fn build_words_mode(
        &self,
        lines: &[AlignedLine],
        lang: Option<&str>,
        start: f64,
        end: f64,
        offset: f64,
        kinetic: bool,
    ) -> BuiltWords {
        let japanese = lang == Some("ja");
        let mut words = Vec::new();
        let mut captions = Vec::new();
        for (id, line) in lines.iter().enumerate() {
            let mut pos = 0usize;
            let mut tokens = Vec::new();
            for raw in split_words(&line.text) {
                let n = chars_no_space(&raw);
                let seg = if pos < line.chars.len() {
                    &line.chars[pos..(pos + n).min(line.chars.len())]
                } else {
                    &[]
                };
                pos += n;
                let romanized = self.romanize_word(&raw, japanese);
                let text = if kinetic {
                    romanized
                        .chars()
                        .filter(|c| {
                            !matches!(
                                c,
                                '"' | '“' | '”' | '、' | '。' | ';' | '(' | ')' | '[' | ']'
                            )
                        })
                        .collect::<String>()
                        .trim()
                        .to_string()
                } else {
                    romanized
                        .chars()
                        .filter(|c| {
                            !matches!(
                                c,
                                '.' | ',' | '!' | '?' | ';' | ':' | '"' | '“' | '”' | '、' | '。'
                            )
                        })
                        .collect::<String>()
                        .trim()
                        .to_uppercase()
                };
                if seg.is_empty() || text.is_empty() {
                    continue;
                }
                let tok = tokens.len();
                tokens.push(text.clone());
                let s = seg[0][0] + offset;
                let e = seg[seg.len() - 1][1] + offset;
                if s < start - 0.05 || s >= end {
                    continue;
                }
                words.push(Word {
                    text,
                    s: (s - start).max(0.0),
                    e: e - start,
                    line_id: id,
                    from: tok,
                    to: tok,
                });
            }
            captions.push(CaptionLine { id, tokens });
        }
        words.sort_by(|a, b| a.s.total_cmp(&b.s));
        let mut out: Vec<Word> = Vec::new();
        for w in words {
            if let Some(p) = out.last_mut() {
                // JS lyrictk: (p.text + w.text).length <= 16 tanpa spasi gabungan.
                // Ambang gabung kinetik diperketat dari 0.24 ke 0.16 detik:
                // di audio cepat kata 0.2 detik/kata harus tampil sendiri
                // mengikuti suara, bukan digabung jadi satu kartu lama.
                let merged_len =
                    p.text.chars().count() + w.text.chars().count() + if kinetic { 0 } else { 1 };
                let merge_gap = if kinetic { 0.16 } else { 0.24 };
                if p.line_id == w.line_id && w.s - p.s < merge_gap && merged_len <= 16 {
                    p.text.push(' ');
                    p.text.push_str(&w.text);
                    p.e = w.e;
                    p.to = w.to;
                    continue;
                }
            }
            out.push(w);
        }
        BuiltWords {
            words: out,
            captions,
        }
    }
}

pub fn build_words(
    lines: &[AlignedLine],
    lang: Option<&str>,
    start: f64,
    end: f64,
    offset: f64,
) -> BuiltWords {
    TextProcessor::new().build_words(lines, lang, start, end, offset)
}

pub fn build_words_kinetic(
    lines: &[AlignedLine],
    lang: Option<&str>,
    start: f64,
    end: f64,
    offset: f64,
) -> BuiltWords {
    TextProcessor::new().build_words_kinetic(lines, lang, start, end, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_text_nfkc() {
        assert_eq!(norm_text("ＡＢＣ!!  test"), "abc test");
    }

    #[test]
    fn split_words_jp_suffix_and_punct() {
        let parts = split_words("今日は いい日");
        assert!(!parts.is_empty());
        let parts2 = split_words("食べている");
        assert!(parts2.iter().any(|p| p.contains("ている")), "{parts2:?}");
    }

    #[test]
    fn romanize_ja_and_zh_and_latin() {
        assert_eq!(romanize_word("は", true), "wa");
        assert_eq!(romanize_word("を", true), "o");
        assert_eq!(romanize_word("へ", true), "e");
        assert!(!romanize_word("日本語", true).is_empty());
        assert_eq!(romanize_word("你好", false), "你好");
        assert_eq!(romanize_word("café", false), "cafe");
    }

    #[test]
    fn build_words_kinetic_keeps_case_and_punct() {
        let lines = vec![AlignedLine {
            text: "Hello, World! (yeah)".into(),
            chars: (0..19)
                .map(|i| [i as f64 * 0.2, i as f64 * 0.2 + 0.2])
                .collect(),
            ..Default::default()
        }];
        let built = build_words_kinetic(&lines, Some("en"), 0.0, 10.0, 0.0);
        let texts: Vec<&str> = built.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, vec!["Hello,", "World!", "yeah"]);
    }

    #[test]
    fn build_words_maps_times_and_merges() {
        let lines = vec![AlignedLine {
            text: "hello world".into(),
            chars: vec![
                [0.0, 0.1],
                [0.1, 0.2],
                [0.2, 0.3],
                [0.3, 0.4],
                [0.4, 0.5],
                [0.5, 0.6],
                [0.6, 0.7],
                [0.7, 0.8],
                [0.8, 0.9],
                [0.9, 1.0],
                [1.0, 1.1],
            ],
            ..Default::default()
        }];
        let built = build_words(&lines, Some("en"), 0.0, 10.0, 0.0);
        assert_eq!(built.words.len(), 2);
        assert_eq!(built.words[0].text, "HELLO");
        assert!((built.words[0].s - 0.0).abs() < 1e-9);
        assert_eq!(built.words[1].text, "WORLD");
        assert_eq!(built.captions[0].tokens, vec!["HELLO", "WORLD"]);
    }
}
