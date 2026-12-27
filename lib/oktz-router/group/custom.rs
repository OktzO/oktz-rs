use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::mini_regex::MiniRegex;
use super::types::CustomRule;

// ---------------------------------------------------------------------------
// Security analysis for admin-defined AntiCustom patterns. Rejects patterns
// (fail-closed) that could cause exponential backtracking: nested
// quantifiers, repeated groups that can match empty, overlapping alternation
// branches under a quantifier, overlapping stacked quantifiers,
// backreferences, and oversized patterns.
// ---------------------------------------------------------------------------

pub const CUSTOM_MAX_PATTERN_LEN: usize = 120;
pub const CUSTOM_MAX_SUBJECT_LEN: usize = 512;
pub const CUSTOM_MAX_RULES: usize = 50;
pub const CUSTOM_MAX_UNBOUNDED_QUANTIFIERS: usize = 6;
/// Milidetik — `CUSTOM_MATCH_BUDGET_MS`.
pub const CUSTOM_MATCH_BUDGET_MS: u64 = 20;
const CUSTOM_REGEX_CACHE_CAP: usize = 200;

/// Apakah satu set karakter bisa kena whitespace —
/// `"only"` = hanya whitespace (`\s`), `"never"` = tidak pernah (`\S`),
/// `"maybe"` = tidak diketahui / semua karakter (`.`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WsMode {
    Only,
    Never,
    Maybe,
}

/// Over-approximated character set used for overlap analysis.
#[derive(Debug, Clone)]
struct CharSet {
    any: bool,
    chars: BTreeSet<char>,
    ws: WsMode,
}

fn char_set_any() -> CharSet {
    CharSet {
        any: true,
        chars: BTreeSet::new(),
        ws: WsMode::Maybe,
    }
}

/// Empty character set.
fn char_set_none() -> CharSet {
    CharSet {
        any: false,
        chars: BTreeSet::new(),
        ws: WsMode::Never,
    }
}

/// Any non-whitespace character set.
fn char_set_any_without_space() -> CharSet {
    CharSet {
        any: true,
        chars: BTreeSet::new(),
        ws: WsMode::Never,
    }
}

/// Whitespace characters understood by the analyzer.
const WHITESPACE_CHARS: &[char] = &[
    ' ', '\t', '\n', '\r', '\u{c}', '\u{b}', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2001}',
    '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}',
    '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{feff}',
];

fn char_set_of(chars: impl Iterator<Item = char>) -> CharSet {
    let set: BTreeSet<char> = chars.collect();
    let ws = ws_mode_of(&set);
    CharSet {
        any: false,
        chars: set,
        ws,
    }
}

fn ws_mode_of(chars: &BTreeSet<char>) -> WsMode {
    let mut has_space = false;
    let mut has_other = false;
    for c in chars {
        if WHITESPACE_CHARS.contains(c) {
            has_space = true;
        } else {
            has_other = true;
        }
    }
    if !has_space {
        return WsMode::Never;
    }
    if !has_other {
        return WsMode::Only;
    }
    WsMode::Maybe
}

/// Character set for a literal under case-insensitive matching.
fn literal_set(c: char) -> CharSet {
    let lower = c.to_lowercase().next().unwrap_or(c);
    let upper = c.to_uppercase().next().unwrap_or(c);
    if lower == upper {
        char_set_of(std::iter::once(c))
    } else {
        char_set_of([lower, upper].into_iter())
    }
}

/// Character set for shorthand escapes.
fn shorthand_set(c: char) -> CharSet {
    match c {
        'd' => char_set_of("0123456789".chars()),
        'w' => {
            char_set_of("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_".chars())
        }
        's' => char_set_of(WHITESPACE_CHARS.iter().copied()),
        'S' => char_set_any_without_space(),
        _ => unreachable!("bukan shorthand"),
    }
}

/// Union `other` into `target`.
fn set_union(target: &mut CharSet, other: &CharSet) {
    if other.any {
        target.any = true;
        target.ws = WsMode::Maybe;
        return;
    }
    target.chars.extend(other.chars.iter().copied());
    target.ws = ws_mode_of(&target.chars);
}

/// Return true when two character sets can match a common character.
fn sets_overlap(a: &CharSet, b: &CharSet) -> bool {
    if a.any && b.any {
        return true;
    }
    if a.any {
        return if a.ws == WsMode::Maybe {
            true
        } else if a.ws == WsMode::Only {
            b.ws != WsMode::Never
        } else {
            b.ws != WsMode::Only
        };
    }
    if b.any {
        return if b.ws == WsMode::Maybe {
            true
        } else if b.ws == WsMode::Only {
            a.ws != WsMode::Never
        } else {
            a.ws != WsMode::Only
        };
    }
    a.chars.iter().any(|c| b.chars.contains(c))
}

fn set_is_empty(set: &CharSet) -> bool {
    !set.any && set.chars.is_empty()
}

/// Escape descriptor for analyzer parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EscapeKind {
    Char,
    Backref,
    Assert,
}

struct EscapeRead {
    kind: EscapeKind,
    set: CharSet,
    next: usize,
    broken: bool,
}

fn read_escape(src: &[char], start: usize) -> EscapeRead {
    let Some(&c) = src.get(start + 1) else {
        // Backslash di akhir pola — set kosong + broken.
        return EscapeRead {
            kind: EscapeKind::Char,
            set: char_set_of(std::iter::empty()),
            next: start + 1,
            broken: true,
        };
    };
    if ('1'..='9').contains(&c) {
        return EscapeRead {
            kind: EscapeKind::Backref,
            set: char_set_any(),
            next: start + 2,
            broken: false,
        };
    }
    if matches!(c, 'd' | 'w' | 's' | 'S') {
        return EscapeRead {
            kind: EscapeKind::Char,
            set: shorthand_set(c),
            next: start + 2,
            broken: false,
        };
    }
    if matches!(c, 'D' | 'W' | 'p' | 'P') {
        // `\D`/`\W` masih bisa cocok dengan whitespace → tetap "maybe".
        return EscapeRead {
            kind: EscapeKind::Char,
            set: char_set_any(),
            next: start + 2,
            broken: false,
        };
    }
    if c == 'b' || c == 'B' {
        // Assertion, bukan karakter: `\w+\b` idiom aman yang harus lolos.
        return EscapeRead {
            kind: EscapeKind::Assert,
            set: char_set_none(),
            next: start + 2,
            broken: false,
        };
    }
    if c == 'x'
        && let Some(ch) = hex_at(src, start + 2, 2)
    {
        return EscapeRead {
            kind: EscapeKind::Char,
            set: literal_set(ch),
            next: start + 4,
            broken: false,
        };
    }
    if c == 'u' {
        if src.get(start + 2) == Some(&'{') {
            if let Some(close) = src[start + 3..]
                .iter()
                .position(|&x| x == '}')
                .map(|p| start + 3 + p)
            {
                let body: String = src[start + 3..close].iter().collect();
                if let Some(ch) = (!body.is_empty() && body.chars().all(|h| h.is_ascii_hexdigit()))
                    .then(|| u32::from_str_radix(&body, 16).ok())
                    .flatten()
                    .and_then(char::from_u32)
                {
                    return EscapeRead {
                        kind: EscapeKind::Char,
                        set: literal_set(ch),
                        next: close + 1,
                        broken: false,
                    };
                }
                // Out-of-range code points make the pattern invalid.
                return EscapeRead {
                    kind: EscapeKind::Char,
                    set: char_set_any(),
                    next: start + 2,
                    broken: true,
                };
            }
        } else if let Some(ch) = hex_at(src, start + 2, 4) {
            return EscapeRead {
                kind: EscapeKind::Char,
                set: literal_set(ch),
                next: start + 6,
                broken: false,
            };
        }
    }
    // Map common control escapes; other escaped characters stay literal.
    let mapped = match c {
        'n' => '\n',
        'r' => '\r',
        't' => '\t',
        'f' => '\u{c}',
        'v' => '\u{b}',
        '0' => '\0',
        other => other,
    };
    EscapeRead {
        kind: EscapeKind::Char,
        set: literal_set(mapped),
        next: start + 2,
        broken: false,
    }
}

/// Baca `len` digit hex di `src[start..start+len]`.
fn hex_at(src: &[char], start: usize, len: usize) -> Option<char> {
    let slice = src.get(start..start + len)?;
    if slice.len() < len || !slice.iter().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let text: String = slice.iter().collect();
    char::from_u32(u32::from_str_radix(&text, 16).ok()?)
}

struct ClassRead {
    set: CharSet,
    next: usize,
    broken: bool,
}

/// Read a character class for security analysis only (over-approximation).
fn read_char_class(src: &[char], start: usize) -> ClassRead {
    let mut index = start + 1;
    let mut negated = false;
    if src.get(index) == Some(&'^') {
        negated = true;
        index += 1;
    }
    let mut set = char_set_of(std::iter::empty());
    let mut first = true;
    let mut closed = false;
    while index < src.len() {
        let c = src[index];
        if c == ']' && !first {
            closed = true;
            index += 1;
            break;
        }
        first = false;
        if c == '\\' {
            let escape = read_escape(src, index);
            if escape.kind == EscapeKind::Backref {
                return ClassRead {
                    set: char_set_any(),
                    next: index + 2,
                    broken: true,
                };
            }
            set_union(&mut set, &escape.set);
            index = escape.next;
            continue;
        }
        // Unsupported POSIX-style `[[:alpha:]]` classes widen to any.
        if c == '[' && src.get(index + 1) == Some(&':') {
            let close = src[index..]
                .iter()
                .position(|&x| x == ']')
                .map(|p| index + p);
            index = close.map_or(src.len(), |p| p + 1);
            set.any = true;
            continue;
        }
        if src.get(index + 1) == Some(&'-')
            && src.get(index + 2).is_some()
            && src.get(index + 2) != Some(&']')
        {
            let tail = src[index + 2];
            if tail == '\\' {
                set_union(&mut set, &literal_set(c));
                set_union(&mut set, &literal_set('-'));
                index += 2;
                continue;
            }
            let from = c as u32;
            let to = tail as u32;
            if to < from {
                set.any = true;
                index += 3;
                continue;
            }
            for code in from..=to {
                if let Some(ch) = char::from_u32(code) {
                    set.chars.insert(ch);
                }
            }
            index += 3;
            continue;
        }
        set.chars.insert(c);
        let lower = c.to_lowercase().next().unwrap_or(c);
        let upper = c.to_uppercase().next().unwrap_or(c);
        if lower != upper {
            set.chars.insert(lower);
            set.chars.insert(upper);
        }
        index += 1;
    }
    // Unterminated classes are invalid; analyze as "any" so no unsafe path
    // is accepted as safe.
    if !closed {
        return ClassRead {
            set: char_set_any(),
            next: index,
            broken: true,
        };
    }
    ClassRead {
        set: if negated { char_set_any() } else { set },
        next: index,
        broken: false,
    }
}

struct QuantRead {
    min: u32,
    /// `None` = tak terbatas (`*`, `+`, `{n,}`).
    max: Option<u32>,
    next: usize,
}

/// Read a quantifier at `start`.
fn read_quantifier(src: &[char], start: usize) -> Option<QuantRead> {
    match src.get(start) {
        Some('*') => Some(QuantRead {
            min: 0,
            max: None,
            next: start + 1,
        }),
        Some('+') => Some(QuantRead {
            min: 1,
            max: None,
            next: start + 1,
        }),
        Some('?') => Some(QuantRead {
            min: 0,
            max: Some(1),
            next: start + 1,
        }),
        Some('{') => {
            let mut i = start + 1;
            let mut min_text = String::new();
            while let Some(c) = src.get(i) {
                if c.is_ascii_digit() {
                    min_text.push(*c);
                    i += 1;
                } else {
                    break;
                }
            }
            if min_text.is_empty() {
                return None;
            }
            let min: u32 = min_text.parse().ok()?;
            if src.get(i) == Some(&',') {
                i += 1;
                let mut max_text = String::new();
                while let Some(c) = src.get(i) {
                    if c.is_ascii_digit() {
                        max_text.push(*c);
                        i += 1;
                    } else {
                        break;
                    }
                }
                if src.get(i) != Some(&'}') {
                    return None;
                }
                i += 1;
                let max = if max_text.is_empty() {
                    None
                } else {
                    Some(max_text.parse().ok()?)
                };
                Some(QuantRead { min, max, next: i })
            } else if src.get(i) == Some(&'}') {
                Some(QuantRead {
                    min,
                    max: Some(min),
                    next: i + 1,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Read one atom at `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtomKind {
    Char,
    Assert,
    Group,
    Broken,
}

struct AtomRead {
    kind: AtomKind,
    set: CharSet,
    next: usize,
    broken: bool,
    analysis: Option<Analysis>,
}

fn read_atom(src: &[char], start: usize) -> AtomRead {
    let Some(&c) = src.get(start) else {
        return AtomRead {
            kind: AtomKind::Broken,
            set: char_set_none(),
            next: start + 1,
            broken: true,
            analysis: None,
        };
    };
    match c {
        // Escapes are analyzed as character atoms, even assertions such as `\b`.
        '\\' => {
            let e = read_escape(src, start);
            AtomRead {
                kind: AtomKind::Char,
                set: e.set,
                next: e.next,
                broken: e.broken,
                analysis: None,
            }
        }
        '[' => {
            let parsed = read_char_class(src, start);
            AtomRead {
                kind: AtomKind::Char,
                set: parsed.set,
                next: parsed.next,
                broken: parsed.broken,
                analysis: None,
            }
        }
        '.' => AtomRead {
            kind: AtomKind::Char,
            set: char_set_any(),
            next: start + 1,
            broken: false,
            analysis: None,
        },
        '^' | '$' => AtomRead {
            kind: AtomKind::Assert,
            set: char_set_none(),
            next: start + 1,
            broken: false,
            analysis: None,
        },
        '(' => read_group_atom(src, start),
        ')' | '|' | ']' => AtomRead {
            kind: AtomKind::Broken,
            set: char_set_none(),
            next: start + 1,
            broken: true,
            analysis: None,
        },
        _ => AtomRead {
            kind: AtomKind::Char,
            set: literal_set(c),
            next: start + 1,
            broken: false,
            analysis: None,
        },
    }
}

/// Find the closing `)` matching the group starting at `start`.
fn find_group_end(src: &[char], start: usize) -> Option<usize> {
    let mut depth: i32 = 0;
    let mut index = start;
    let mut in_class = false;
    while index < src.len() {
        let c = src[index];
        if in_class {
            if c == '\\' {
                index += 1;
            } else if c == ']' {
                in_class = false;
            }
            index += 1;
            continue;
        }
        match c {
            '\\' => {
                index += 2;
                continue;
            }
            '[' => in_class = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Read one group atom and analyze its contents.
fn read_group_atom(src: &[char], start: usize) -> AtomRead {
    let mut inner = start + 1;
    if src.get(inner) == Some(&'?') {
        if src.get(inner + 1) == Some(&'<')
            && src.get(inner + 2) != Some(&'=')
            && src.get(inner + 2) != Some(&'!')
        {
            // `(?<nama>...)` — lompati nama.
            let close = src[inner + 2..]
                .iter()
                .position(|&x| x == '>')
                .map(|p| inner + 2 + p);
            inner = close.map_or(inner + 1, |p| p + 1);
        } else {
            inner += 2;
        }
    }
    let Some(end) = find_group_end(src, start) else {
        return AtomRead {
            kind: AtomKind::Broken,
            set: char_set_any(),
            next: src.len(),
            broken: true,
            analysis: Some(empty_group_analysis()),
        };
    };
    let analysis = analyze_alternation(&src[inner..end]);
    AtomRead {
        kind: AtomKind::Group,
        set: analysis.first.clone(),
        next: end + 1,
        broken: analysis.broken,
        analysis: Some(analysis),
    }
}

/// Analysis value for malformed/unclosed groups (widened to any, broken).
fn empty_group_analysis() -> Analysis {
    Analysis {
        first: char_set_any(),
        broken: true,
        reason: None,
        has_quantifier: false,
        can_match_empty: true,
        overlapping_branches: false,
        has_unbounded_quantifier: false,
        single_char: false,
        unbounded: 0,
    }
}

/// Length of a consecutive literal run starting at `start`, so a long literal
/// after a quantifier is not treated as ambiguous.
fn literal_run_length(src: &[char], start: usize) -> usize {
    if src[start] == '\\' {
        return 1;
    }
    let mut index = start;
    while index < src.len() {
        let c = src[index];
        if matches!(c, '[' | '(' | ')' | '|' | '.' | '^' | '$' | '*' | '+' | '?') {
            break;
        }
        if read_quantifier(src, index + 1).is_some() {
            break;
        }
        index += 1;
    }
    index - start
}

/// Analyzed item from one alternation branch.
struct BranchItem {
    set: CharSet,
    quantified: bool,
    unbounded: bool,
    expansive: bool,
    single_char: bool,
    can_match_empty: bool,
}

/// Analysis state shared across branches.
struct AnalysisState {
    unbounded: usize,
    broken: bool,
}

struct BranchRead {
    items: Vec<BranchItem>,
    reason: Option<String>,
}

/// Shared rejection reasons shown to admins.
fn reject_overlap_stacked() -> String {
    "dua kuantifier bertumpuk menebak karakter yang sama (mis. `a*a*`)".into()
}

fn reject_overlap_swallow() -> String {
    "karakter setelah kuantifier bisa ikut ditelan kuantifier itu (mis. `.*a`)".into()
}

fn reject_nested_quantifier() -> String {
    "ada kuantifier di dalam kelompok yang juga diulang (mis. `(a+)+`)".into()
}

fn reject_empty_group() -> String {
    "isi kelompok yang diulang bisa kosong (mis. `(a*|b)+`)".into()
}

fn reject_overlapping_branches() -> String {
    "dua cabang alternasi di bawah kuantifier bisa cocok dengan teks yang sama (mis. `(a|ab)+`)"
        .into()
}

/// Analyze one alternation branch.
fn analyze_branch(src: &[char], state: &mut AnalysisState) -> BranchRead {
    let mut items: Vec<BranchItem> = Vec::new();
    let mut reason: Option<String> = None;
    let mut index = 0usize;
    while index < src.len() {
        let c = src[index];
        if c == '|' || c == ')' {
            return BranchRead { items, reason };
        }
        let atom = read_atom(src, index);
        if atom.broken {
            state.broken = true;
        }
        let mut next = atom.next;
        let quantifier = read_quantifier(src, next);
        if let Some(q) = &quantifier {
            next = q.next;
        }
        if atom.kind == AtomKind::Assert {
            index = next;
            continue;
        }
        let quantified = quantifier.is_some();
        let unbounded = matches!(&quantifier, Some(q) if q.max.is_none());
        let run_length = if atom.kind == AtomKind::Char
            && !quantified
            && src[index] != '\\'
            && src[index] != '['
        {
            literal_run_length(src, index)
        } else {
            0
        };
        let is_group = atom.kind == AtomKind::Group;
        let analysis = atom.analysis.clone().unwrap_or_else(empty_group_analysis);
        if is_group {
            state.unbounded += analysis.unbounded;
            if quantified {
                // Kelompok yang diulang + isi yang bisa diulang/dikosongkan =
                // backtracking eksponensial.
                if analysis.has_quantifier && reason.is_none() {
                    reason = Some(reject_nested_quantifier());
                }
                if analysis.can_match_empty && reason.is_none() {
                    reason = Some(reject_empty_group());
                }
                if analysis.overlapping_branches && reason.is_none() {
                    reason = Some(reject_overlapping_branches());
                }
            }
        }
        let expansive = unbounded || (is_group && analysis.has_unbounded_quantifier);
        let single_char = if is_group {
            analysis.single_char
        } else if run_length > 0 {
            run_length <= 1
        } else {
            true
        };
        let can_match_empty = if quantified {
            quantifier.as_ref().map(|q| q.min == 0).unwrap_or(false)
                || (is_group && analysis.can_match_empty)
        } else if is_group {
            analysis.can_match_empty
        } else {
            set_is_empty(&atom.set)
        };
        let item = BranchItem {
            set: atom.set.clone(),
            quantified,
            unbounded,
            expansive,
            single_char,
            can_match_empty,
        };
        index = if run_length > 0 {
            index + run_length
        } else {
            next
        };
        if let Some(previous) = items.last()
            && previous.expansive
            && sets_overlap(&previous.set, &item.set)
        {
            if item.quantified {
                if reason.is_none() {
                    reason = Some(reject_overlap_stacked());
                }
            } else if (item.expansive || item.single_char) && reason.is_none() {
                reason = Some(reject_overlap_swallow());
            }
        }
        if unbounded {
            state.unbounded += 1;
        }
        items.push(item);
    }
    BranchRead { items, reason }
}

/// Split on top-level `|`, respecting escapes, classes, and parentheses.
fn split_alternation(src: &[char]) -> Vec<&[char]> {
    let mut branches = Vec::new();
    let mut depth: i32 = 0;
    let mut start = 0usize;
    let mut in_class = false;
    let mut index = 0usize;
    while index < src.len() {
        let c = src[index];
        if in_class {
            if c == '\\' {
                index += 1;
            } else if c == ']' {
                in_class = false;
            }
            index += 1;
            continue;
        }
        match c {
            '\\' => {
                index += 2;
                continue;
            }
            '[' => in_class = true,
            '(' => depth += 1,
            ')' => depth -= 1,
            '|' if depth == 0 => {
                branches.push(&src[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    branches.push(&src[start..]);
    branches
}

/// Aggregated result of analyzing an alternation.
#[derive(Clone)]
struct Analysis {
    first: CharSet,
    broken: bool,
    reason: Option<String>,
    has_quantifier: bool,
    can_match_empty: bool,
    overlapping_branches: bool,
    has_unbounded_quantifier: bool,
    single_char: bool,
    unbounded: usize,
}

/// Analyze all top-level alternation branches.
fn analyze_alternation(src: &[char]) -> Analysis {
    let mut state = AnalysisState {
        unbounded: 0,
        broken: false,
    };
    let branches = split_alternation(src);
    let mut first = char_set_of(std::iter::empty());
    let mut all_single_char = true;
    let mut can_match_empty = false;
    let mut has_quantifier = false;
    let mut has_unbounded_quantifier = false;
    let mut overlapping_branches = false;
    let mut reason: Option<String> = None;
    let mut previous_first: Option<CharSet> = None;
    for branch in &branches {
        let result = analyze_branch(branch, &mut state);
        if result.reason.is_some() && reason.is_none() {
            reason = result.reason;
        }
        if state.broken && reason.is_none() {
            reason = Some("pola tidak bisa diurai (kurung kurawal tidak seimbang)".into());
        }
        if result.items.is_empty() {
            can_match_empty = true;
            all_single_char = false;
            continue;
        }
        let head = &result.items[0];
        if head.quantified {
            all_single_char = false;
            has_quantifier = true;
        }
        if !head.single_char {
            all_single_char = false;
        }
        if head.can_match_empty {
            can_match_empty = true;
        }
        if result.items.iter().any(|i| i.quantified) {
            has_quantifier = true;
        }
        if result.items.iter().any(|i| i.unbounded) {
            has_unbounded_quantifier = true;
        }
        if result.items.iter().all(|i| i.can_match_empty) {
            can_match_empty = true;
        }
        if let Some(pf) = &previous_first
            && sets_overlap(pf, &head.set)
        {
            overlapping_branches = true;
        }
        set_union(&mut first, &head.set);
        previous_first = Some(head.set.clone());
    }
    Analysis {
        first,
        broken: state.broken,
        reason,
        has_quantifier,
        can_match_empty,
        overlapping_branches,
        has_unbounded_quantifier,
        single_char: all_single_char,
        unbounded: state.unbounded,
    }
}

/// Validate an admin-defined pattern for safe matching.
/// `Ok(())` means accepted; `Err(reason)` explains why it was rejected.
pub fn analyze_custom_pattern(pattern: &str) -> Result<(), String> {
    if pattern.trim().is_empty() {
        return Err("pola kosong".to_string());
    }
    let source: Vec<char> = pattern.chars().collect();
    if pattern.chars().count() > CUSTOM_MAX_PATTERN_LEN {
        return Err(format!(
            "pola terlalu panjang (maks {CUSTOM_MAX_PATTERN_LEN} karakter)"
        ));
    }
    let analysis = analyze_alternation(&source);
    if analysis.broken {
        return Err("pola tidak bisa diurai (kurung kurawal tidak seimbang)".to_string());
    }
    if let Some(r) = analysis.reason {
        return Err(r);
    }
    if analysis.unbounded > CUSTOM_MAX_UNBOUNDED_QUANTIFIERS {
        return Err(format!(
            "terlalu banyak kuantifier tak terbatas (maks {CUSTOM_MAX_UNBOUNDED_QUANTIFIERS})"
        ));
    }
    // Validate syntax; unsupported constructs fail closed.
    if MiniRegex::new(pattern, "i").is_err() {
        return Err("regex tidak valid".to_string());
    }
    Ok(())
}

/// Keep supported, non-stateful flags; default to `"i"`. Returns `None` for
/// the invalid `uv` combination.
fn sanitize_custom_flags(flags: Option<&str>) -> Option<Cow<'static, str>> {
    let raw = flags.unwrap_or("i");
    if raw.is_empty() || raw == "i" {
        return Some(Cow::Borrowed("i"));
    }
    let mut keep: Vec<char> = Vec::new();
    for f in raw.chars() {
        if matches!(f, 'i' | 'm' | 's' | 'u' | 'v') && !keep.contains(&f) {
            keep.push(f);
        }
    }
    if keep.contains(&'u') && keep.contains(&'v') {
        return None;
    }
    if keep.is_empty() {
        return Some(Cow::Borrowed("i"));
    }
    if keep.len() == 1 && keep[0] == 'i' {
        return Some(Cow::Borrowed("i"));
    }
    Some(Cow::Owned(keep.into_iter().collect()))
}

#[derive(Default)]
struct CustomRegexCache {
    per_flags: HashMap<String, HashMap<String, Option<Arc<MiniRegex>>>>,
    len: usize,
}

impl CustomRegexCache {
    fn get(&self, flags: &str, pattern: &str) -> Option<Option<Arc<MiniRegex>>> {
        self.per_flags.get(flags)?.get(pattern).cloned()
    }

    fn insert(&mut self, flags: String, pattern: String, regex: Option<Arc<MiniRegex>>) {
        if self.len >= CUSTOM_REGEX_CACHE_CAP {
            self.per_flags.clear();
            self.len = 0;
        }
        let bucket = self.per_flags.entry(flags).or_default();
        if bucket.insert(pattern, regex).is_none() {
            self.len += 1;
        }
    }
}

/// Compile a custom regex rule once and cache the result, including cached
/// rejection for unsafe or invalid patterns.
///
/// `ponytail:` when the cache reaches its cap it is cleared wholesale instead
/// of evicting the oldest entry.
fn custom_regex(rule: &CustomRule) -> Option<Arc<MiniRegex>> {
    static CACHE: OnceLock<Mutex<CustomRegexCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(CustomRegexCache::default()));
    let flags = sanitize_custom_flags(rule.flags.as_deref())?;
    {
        let map = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = map.get(flags.as_ref(), &rule.pattern) {
            return cached;
        }
    }
    let compiled = if analyze_custom_pattern(&rule.pattern).is_ok() {
        MiniRegex::new(&rule.pattern, flags.as_ref())
            .ok()
            .map(Arc::new)
    } else {
        None
    };
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = map.get(flags.as_ref(), &rule.pattern) {
        return cached;
    }
    map.insert(flags.into_owned(), rule.pattern.clone(), compiled.clone());
    compiled
}

fn lower_pattern_cached(pattern: &str) -> Arc<str> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<str>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let map = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(lower) = map.get(pattern) {
            return Arc::clone(lower);
        }
    }
    let lower: Arc<str> = pattern.to_lowercase().into();
    let mut map = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = map.get(pattern) {
        return Arc::clone(cached);
    }
    if map.len() >= CUSTOM_REGEX_CACHE_CAP {
        map.clear();
    }
    map.insert(pattern.to_string(), Arc::clone(&lower));
    lower
}

/// Match a message against group AntiCustom rules. Work is bounded per
/// message: subject truncated to 512 characters, at most 50 rules, 20 ms
/// total match budget.
pub fn match_custom_rule<'r>(text: &str, rules: &'r [CustomRule]) -> Option<&'r CustomRule> {
    if text.is_empty() || rules.is_empty() {
        return None;
    }
    let subject: String = text.chars().take(CUSTOM_MAX_SUBJECT_LEN).collect();
    let lower = subject.to_lowercase();
    let deadline = Instant::now() + Duration::from_millis(CUSTOM_MATCH_BUDGET_MS);
    let limit = rules.len().min(CUSTOM_MAX_RULES);
    for (index, rule) in rules.iter().enumerate().take(limit) {
        if index > 0 && Instant::now() > deadline {
            break;
        }
        if rule.pattern.is_empty() {
            continue;
        }
        if rule.rule_type == "regex" {
            if let Some(re) = custom_regex(rule)
                && re.test(&subject)
            {
                return Some(rule);
            }
            continue;
        }
        if lower.contains(lower_pattern_cached(&rule.pattern).as_ref()) {
            return Some(rule);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_flags_mempertahankan_default_dan_menolak_uv() {
        assert_eq!(sanitize_custom_flags(None).as_deref(), Some("i"));
        assert_eq!(sanitize_custom_flags(Some("")).as_deref(), Some("i"));
        assert_eq!(sanitize_custom_flags(Some("gi")).as_deref(), Some("i"));
        assert_eq!(sanitize_custom_flags(Some("ism")).as_deref(), Some("ism"));
        assert!(sanitize_custom_flags(Some("uv")).is_none());
    }

    #[test]
    fn cache_regex_dan_pattern_lower_memakai_arc_yang_sama() {
        let rule = CustomRule {
            pattern: "anjing|goblok".into(),
            rule_type: "regex".into(),
            flags: Some("i".into()),
            ..Default::default()
        };
        let a = custom_regex(&rule).expect("regex valid");
        let b = custom_regex(&rule).expect("regex valid");
        assert!(Arc::ptr_eq(&a, &b));

        let invalid = CustomRule {
            pattern: "(a+)+$".into(),
            rule_type: "regex".into(),
            ..Default::default()
        };
        assert!(custom_regex(&invalid).is_none());
        assert!(custom_regex(&invalid).is_none());

        let x = lower_pattern_cached("Goblok");
        let y = lower_pattern_cached("Goblok");
        assert!(Arc::ptr_eq(&x, &y));
        assert_eq!(x.as_ref(), "goblok");
    }

    #[test]
    fn match_custom_rule_contains_unicode_casefold() {
        let rule = CustomRule {
            pattern: "ÄÖ".into(),
            rule_type: "contains".into(),
            ..Default::default()
        };
        assert!(match_custom_rule("halo äö", std::slice::from_ref(&rule)).is_some());
        assert!(match_custom_rule("halo bersih", &[rule]).is_none());
    }
}
