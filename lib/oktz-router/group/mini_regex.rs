use std::collections::HashSet;

use super::scanners::{is_regex_whitespace, is_word};

// ---------------------------------------------------------------------------
// Minimal regex engine used by built-in detectors and custom rules.
//
// Supported: literals, `[...]` classes, `\d \w \s \D \W \S`, `.`,
// `\b`/`\B`, `^`/`$`, groups with alternation `(a|b)` / `(?:...)` /
// `(?<name>...)`, quantifiers `* + ? {n} {n,} {n,m}` (including lazy `?`),
// and escapes `\xHH`/`\uHHHH`/`\u{...}`.
//
// Unsupported constructs fail closed: backreferences, lookahead/lookbehind,
// and invalid unicode flag combinations make a rule invalid and inert.
//
// Execution uses a backtracking VM with failure memoization (`visited` never
// explores the same `(pc, pos)` twice). Since backreferences are not
// supported, each state's outcome depends only on that state, making
// memoization safe and avoiding exponential backtracking on admin patterns.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum ClassItem {
    Char(char),
    Range(char, char),
    /// `\d` (false) / `\D` (true) di dalam kelas.
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClassSpec {
    negated: bool,
    items: Vec<ClassItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AtomAst {
    Char(char),
    Any,
    Class(ClassSpec),
    /// `\b` (true) / `\B` (false).
    WordBoundary(bool),
    AnchorStart,
    AnchorEnd,
    Group(Vec<Vec<Node>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Atom(AtomAst),
    Repeat {
        atom: Box<Node>,
        min: u32,
        max: Option<u32>,
        lazy: bool,
    },
}

/// Instruksi VM hasil kompaksi AST.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Inst {
    Char {
        c: char,
        fold: bool,
    },
    Any {
        dot_all: bool,
    },
    Class {
        spec: ClassSpec,
        fold: bool,
    },
    WordBoundary(bool),
    AnchorStart {
        multiline: bool,
    },
    AnchorEnd {
        multiline: bool,
    },
    /// Try the first branch first, preserving alternation priority.
    Split(usize, usize),
    Jump(usize),
    Match,
}

/// Batas instruksi hasil unroll kuantifier `{n,m}` — pola yang butuh lebih
/// dinyatakan tidak valid (fail-closed) alih-alih memakan memori.
const MAX_INSTS: usize = 50_000;

struct Parser<'a> {
    src: &'a [char],
    pos: usize,
    ignore_case: bool,
    dot_all: bool,
    multiline: bool,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.src.get(self.pos).copied()
    }

    fn peek_at(&self, off: usize) -> Option<char> {
        self.src.get(self.pos + off).copied()
    }

    /// Baca 2/4 digit hex di `pos` (tanpa menggeser pos).
    fn hex_here(&self, len: usize) -> Option<char> {
        let slice = self.src.get(self.pos..self.pos + len)?;
        if slice.len() < len || !slice.iter().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let text: String = slice.iter().collect();
        char::from_u32(u32::from_str_radix(&text, 16).ok()?)
    }

    /// `\cX` → karakter kontrol; `X` bukan huruf → literal `c` (Annex B).
    fn control_escape(&mut self) -> Result<char, ()> {
        match self.peek() {
            Some(c) if c.is_ascii_alphabetic() => {
                self.pos += 1;
                Ok((c as u8 & 0x1F) as char)
            }
            _ => Ok('c'),
        }
    }

    fn parse_alt(&mut self) -> Result<Vec<Vec<Node>>, ()> {
        let mut alts = vec![self.parse_seq()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            alts.push(self.parse_seq()?);
        }
        Ok(alts)
    }

    fn parse_seq(&mut self) -> Result<Vec<Node>, ()> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            nodes.push(self.parse_quantifier(atom)?);
        }
        Ok(nodes)
    }

    /// Quantifier after an atom. A `{` that does not form `{n[,[m]]}` is
    /// treated as a literal character.
    fn parse_quantifier(&mut self, atom: Node) -> Result<Node, ()> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.pos += 1;
                (0, None)
            }
            Some('+') => {
                self.pos += 1;
                (1, None)
            }
            Some('?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some('{') => match self.try_brace()? {
                Some((min, max, next)) => {
                    self.pos = next;
                    (min, max)
                }
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        let lazy = if self.peek() == Some('?') {
            self.pos += 1;
            true
        } else {
            false
        };
        Ok(Node::Repeat {
            atom: Box::new(atom),
            min,
            max,
            lazy,
        })
    }

    fn try_brace(&mut self) -> Result<Option<(u32, Option<u32>, usize)>, ()> {
        let mut i = self.pos + 1;
        let mut min_text = String::new();
        while let Some(c) = self.src.get(i) {
            if c.is_ascii_digit() {
                min_text.push(*c);
                i += 1;
            } else {
                break;
            }
        }
        if min_text.is_empty() {
            return Ok(None);
        }
        let min: u32 = min_text.parse().map_err(|_| ())?;
        if self.src.get(i) == Some(&',') {
            i += 1;
            let mut max_text = String::new();
            while let Some(c) = self.src.get(i) {
                if c.is_ascii_digit() {
                    max_text.push(*c);
                    i += 1;
                } else {
                    break;
                }
            }
            if self.src.get(i) != Some(&'}') {
                return Ok(None);
            }
            i += 1;
            // `{n,}` → max tak terbatas; `{n,}` dengan angka → Some(n).
            let max = if max_text.is_empty() {
                None
            } else {
                Some(max_text.parse().map_err(|_| ())?)
            };
            if max.is_some_and(|value| value < min) {
                return Err(());
            }
            Ok(Some((min, max, i)))
        } else if self.src.get(i) == Some(&'}') {
            Ok(Some((min, Some(min), i + 1)))
        } else {
            Ok(None)
        }
    }

    fn parse_atom(&mut self) -> Result<Node, ()> {
        let c = self.peek().ok_or(())?;
        let atom = match c {
            '(' => {
                self.pos += 1;
                if self.peek() == Some('?') {
                    match self.peek_at(1) {
                        Some(':') => self.pos += 2,
                        // Lookahead/lookbehind tidak didukung → tidak valid.
                        Some('=') | Some('!') => return Err(()),
                        Some('<') if matches!(self.peek_at(2), Some('=') | Some('!')) => {
                            return Err(());
                        }
                        // `(?<nama>...)` — lompati nama, semantik sama `(`.
                        Some('<') => {
                            self.pos += 2;
                            while let Some(ch) = self.peek() {
                                self.pos += 1;
                                if ch == '>' {
                                    break;
                                }
                            }
                        }
                        _ => return Err(()),
                    }
                }
                let alts = self.parse_alt()?;
                if self.peek() != Some(')') {
                    return Err(());
                }
                self.pos += 1;
                AtomAst::Group(alts)
            }
            '[' => self.parse_class()?,
            '.' => {
                self.pos += 1;
                AtomAst::Any
            }
            '^' => {
                self.pos += 1;
                AtomAst::AnchorStart
            }
            '$' => {
                self.pos += 1;
                AtomAst::AnchorEnd
            }
            '\\' => self.parse_escape_atom()?,
            // Quantifier without an atom is invalid.
            '*' | '+' | '?' => return Err(()),
            c => {
                self.pos += 1;
                AtomAst::Char(c)
            }
        };
        Ok(Node::Atom(atom))
    }

    fn parse_escape_atom(&mut self) -> Result<AtomAst, ()> {
        self.pos += 1; // backslash
        let c = self.peek().ok_or(())?;
        self.pos += 1;
        Ok(match c {
            'd' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Digit(false)],
            }),
            'D' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Digit(true)],
            }),
            'w' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Word(false)],
            }),
            'W' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Word(true)],
            }),
            's' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Space(false)],
            }),
            'S' => AtomAst::Class(ClassSpec {
                negated: false,
                items: vec![ClassItem::Space(true)],
            }),
            'b' => AtomAst::WordBoundary(true),
            'B' => AtomAst::WordBoundary(false),
            'n' => AtomAst::Char('\n'),
            'r' => AtomAst::Char('\r'),
            't' => AtomAst::Char('\t'),
            'f' => AtomAst::Char('\u{c}'),
            'v' => AtomAst::Char('\u{b}'),
            '0' => AtomAst::Char('\0'),
            'x' => {
                let ch = self.hex_here(2).ok_or(())?;
                self.pos += 2;
                AtomAst::Char(ch)
            }
            'u' => {
                if self.peek_at(0) == Some('{') {
                    // \u{...} — cari '}' lalu parse hex di dalamnya.
                    let close = self.src[self.pos + 1..]
                        .iter()
                        .position(|&x| x == '}')
                        .map(|p| self.pos + 1 + p)
                        .ok_or(())?;
                    let body: String = self.src[self.pos + 1..close].iter().collect();
                    if body.is_empty() || !body.chars().all(|h| h.is_ascii_hexdigit()) {
                        return Err(());
                    }
                    let ch =
                        char::from_u32(u32::from_str_radix(&body, 16).map_err(|_| ())?).ok_or(())?;
                    self.pos = close + 1;
                    AtomAst::Char(ch)
                } else {
                    let ch = self.hex_here(4).ok_or(())?;
                    self.pos += 4;
                    AtomAst::Char(ch)
                }
            }
            // Backreference tidak didukung (analyzer menolaknya juga).
            '1'..='9' => return Err(()),
            'c' => AtomAst::Char(self.control_escape()?),
            // \. \/ \- dll — escape identitas.
            other => AtomAst::Char(other),
        })
    }

    /// Satu elemen kelas: item kelas (`\d` dll) atau satu char literal.
    fn read_class_element(&mut self) -> Result<ClassItem, ()> {
        let c = self.peek().ok_or(())?;
        if c != '\\' {
            self.pos += 1;
            return Ok(ClassItem::Char(c));
        }
        self.pos += 1;
        let e = self.peek().ok_or(())?;
        self.pos += 1;
        Ok(match e {
            'd' => ClassItem::Digit(false),
            'D' => ClassItem::Digit(true),
            'w' => ClassItem::Word(false),
            'W' => ClassItem::Word(true),
            's' => ClassItem::Space(false),
            'S' => ClassItem::Space(true),
            // Inside a class, `\b` means backspace rather than boundary.
            'b' => ClassItem::Char('\u{8}'),
            'n' => ClassItem::Char('\n'),
            'r' => ClassItem::Char('\r'),
            't' => ClassItem::Char('\t'),
            'f' => ClassItem::Char('\u{c}'),
            'v' => ClassItem::Char('\u{b}'),
            '0' => ClassItem::Char('\0'),
            'x' => {
                let ch = self.hex_here(2).ok_or(())?;
                self.pos += 2;
                ClassItem::Char(ch)
            }
            'u' => {
                if self.peek_at(0) == Some('{') {
                    let close = self.src[self.pos + 1..]
                        .iter()
                        .position(|&x| x == '}')
                        .map(|p| self.pos + 1 + p)
                        .ok_or(())?;
                    let body: String = self.src[self.pos + 1..close].iter().collect();
                    if body.is_empty() || !body.chars().all(|h| h.is_ascii_hexdigit()) {
                        return Err(());
                    }
                    let ch =
                        char::from_u32(u32::from_str_radix(&body, 16).map_err(|_| ())?).ok_or(())?;
                    self.pos = close + 1;
                    ClassItem::Char(ch)
                } else {
                    let ch = self.hex_here(4).ok_or(())?;
                    self.pos += 4;
                    ClassItem::Char(ch)
                }
            }
            'c' => ClassItem::Char(self.control_escape()?),
            '1'..='9' => return Err(()),
            other => ClassItem::Char(other),
        })
    }

    fn parse_class(&mut self) -> Result<AtomAst, ()> {
        self.pos += 1; // '['
        let mut negated = false;
        if self.peek() == Some('^') {
            negated = true;
            self.pos += 1;
        }
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                // Unterminated class is invalid.
                return Err(());
            };
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            let lo = self.read_class_element()?;
            // A range requires literal character endpoints; `a-\d` instead
            // treats `-` literally and parses the escape on the next iteration.
            if matches!(lo, ClassItem::Char(_))
                && self.peek() == Some('-')
                && self.peek_at(1).is_some()
                && self.peek_at(1) != Some(']')
            {
                let next = self.peek_at(1).unwrap();
                if next == '\\' {
                    let ClassItem::Char(lo_c) = lo else {
                        unreachable!()
                    };
                    items.push(ClassItem::Char(lo_c));
                    items.push(ClassItem::Char('-'));
                    self.pos += 1; // konsumsi '-' saja; escape dibaca berikutnya
                    continue;
                }
                self.pos += 2; // '-' dan hi
                let ClassItem::Char(lo_c) = lo else {
                    unreachable!()
                };
                // Reversed ranges treat `-` as a literal.
                if next < lo_c {
                    items.push(ClassItem::Char(lo_c));
                    items.push(ClassItem::Char('-'));
                    items.push(ClassItem::Char(next));
                } else {
                    items.push(ClassItem::Range(lo_c, next));
                }
            } else {
                items.push(lo);
            }
        }
        Ok(AtomAst::Class(ClassSpec { negated, items }))
    }
}

/// Atom tidak mengonsumsi karakter (assertion) — repetition atas atom semacam
/// ini tidak mengubah apa pun, cukup dicek sekali.
fn atom_is_zero_width(node: &Node) -> bool {
    matches!(
        node,
        Node::Atom(AtomAst::WordBoundary(_) | AtomAst::AnchorStart | AtomAst::AnchorEnd)
    )
}

struct Compiler {
    insts: Vec<Inst>,
    ignore_case: bool,
    dot_all: bool,
    multiline: bool,
}

impl Compiler {
    fn compile(
        alts: &[Vec<Node>],
        ignore_case: bool,
        dot_all: bool,
        multiline: bool,
    ) -> Result<(Vec<Inst>, usize), ()> {
        let mut c = Self {
            insts: Vec::new(),
            ignore_case,
            dot_all,
            multiline,
        };
        // `Match` adalah continuation bersama untuk semua cabang. Kompilasi
        // dilakukan dengan continuation eksplisit supaya cabang alternasi
        // dan kuantifier selalu kembali ke titik yang benar setelah sukses.
        let end = c.emit(Inst::Match)?;
        let entry = c.compile_alts(alts, end)?;
        Ok((c.insts, entry))
    }

    fn emit(&mut self, inst: Inst) -> Result<usize, ()> {
        if self.insts.len() >= MAX_INSTS {
            return Err(());
        }
        self.insts.push(inst);
        Ok(self.insts.len() - 1)
    }

    /// Kompilasi alternasi dengan continuation `cont`.
    ///
    /// `Split` menyimpan cabang kedua di stack. Jika cabang pertama gagal,
    /// VM popping stack tries the next branch. If the first branch succeeds,
    /// the alternative remains on the stack so a failing continuation can
    /// still backtrack to it.
    fn compile_alts(&mut self, alts: &[Vec<Node>], cont: usize) -> Result<usize, ()> {
        if alts.is_empty() {
            return Ok(cont);
        }
        if alts.len() == 1 {
            return self.compile_seq(&alts[0], cont);
        }

        let split = self.emit(Inst::Split(0, 0))?;
        let first = self.compile_seq(&alts[0], cont)?;
        let rest = self.compile_alts(&alts[1..], cont)?;
        self.insts[split] = Inst::Split(first, rest);
        Ok(split)
    }

    /// Kompilasi sequence dari kanan ke kiri. Continuation setiap atom adalah
    /// entry atom berikutnya; ini mencegah `a?` melompati assertion yang
    /// mengikuti kuantifier.
    fn compile_seq(&mut self, nodes: &[Node], cont: usize) -> Result<usize, ()> {
        let mut entry = cont;
        for node in nodes.iter().rev() {
            entry = self.compile_node(node, entry)?;
        }
        Ok(entry)
    }

    fn compile_node(&mut self, node: &Node, cont: usize) -> Result<usize, ()> {
        match node {
            Node::Atom(a) => self.compile_atom(a, cont),
            Node::Repeat {
                atom,
                min,
                max,
                lazy,
            } => {
                // Repeating a zero-width assertion is equivalent to checking
                // it once.
                if atom_is_zero_width(atom) {
                    if *min >= 1 {
                        return self.compile_node(atom, cont);
                    }
                    return Ok(cont);
                }

                let mut next = match max {
                    Some(mx) => {
                        let extra = mx.saturating_sub(*min);
                        self.compile_optional(atom, extra, *lazy, cont)?
                    }
                    None => self.compile_unbounded(atom, *lazy, cont)?,
                };
                // Kuantifier minimum wajib: setiap salinan memakai continuation
                // ke bagian repeat berikutnya.
                for _ in 0..*min {
                    next = self.compile_node(atom, next)?;
                }
                Ok(next)
            }
        }
    }

    /// Kuantifier tak terbatas. Body kembali ke `split`, sedangkan cabang
    /// skip langsung ke continuation setelah repeat.
    fn compile_unbounded(&mut self, atom: &Node, lazy: bool, cont: usize) -> Result<usize, ()> {
        let split = self.emit(Inst::Split(0, 0))?;
        let body = self.compile_node(atom, split)?;
        self.insts[split] = if lazy {
            Inst::Split(cont, body)
        } else {
            Inst::Split(body, cont)
        };
        Ok(split)
    }

    /// Kuantifier finite `{min,max}`. Setiap opsional adalah Split dengan
    /// branch body dan branch skip; branch skip melompat ke akhir seluruh
    /// repeat, bukan ke body berikutnya.
    fn compile_optional(
        &mut self,
        atom: &Node,
        count: u32,
        lazy: bool,
        cont: usize,
    ) -> Result<usize, ()> {
        if count == 0 {
            return Ok(cont);
        }
        let split = self.emit(Inst::Split(0, 0))?;
        let body_cont = self.compile_optional(atom, count - 1, lazy, cont)?;
        let body = self.compile_node(atom, body_cont)?;
        self.insts[split] = if lazy {
            Inst::Split(cont, body)
        } else {
            Inst::Split(body, cont)
        };
        Ok(split)
    }

    fn compile_atom(&mut self, atom: &AtomAst, cont: usize) -> Result<usize, ()> {
        match atom {
            AtomAst::Group(alts) => self.compile_alts(alts, cont),
            _ => {
                let inst = match atom {
                    AtomAst::Char(c) => Inst::Char {
                        c: *c,
                        fold: self.ignore_case,
                    },
                    AtomAst::Any => Inst::Any {
                        dot_all: self.dot_all,
                    },
                    AtomAst::Class(spec) => Inst::Class {
                        spec: spec.clone(),
                        fold: self.ignore_case,
                    },
                    AtomAst::WordBoundary(b) => Inst::WordBoundary(*b),
                    AtomAst::AnchorStart => Inst::AnchorStart {
                        multiline: self.multiline,
                    },
                    AtomAst::AnchorEnd => Inst::AnchorEnd {
                        multiline: self.multiline,
                    },
                    AtomAst::Group(_) => unreachable!(),
                };
                let at = self.emit(inst)?;
                self.emit(Inst::Jump(cont))?;
                Ok(at)
            }
        }
    }
}

/// Line terminators recognized by the regex engine: LF, CR, U+2028, U+2029.
fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn class_item_hit(item: &ClassItem, c: char) -> bool {
    match item {
        ClassItem::Char(x) => *x == c,
        ClassItem::Range(a, b) => *a <= c && c <= *b,
        ClassItem::Digit(neg) => c.is_ascii_digit() != *neg,
        ClassItem::Word(neg) => (c.is_ascii_alphanumeric() || c == '_') != *neg,
        ClassItem::Space(neg) => is_regex_whitespace(c) != *neg,
    }
}

/// Uji char terhadap kelas, dengan fold sederhana bila flag `i` aktif.
fn class_matches(spec: &ClassSpec, c: char, fold: bool) -> bool {
    let raw_hit = |ch: char| spec.items.iter().any(|item| class_item_hit(item, ch));
    let mut hit = raw_hit(c);
    if !hit && fold {
        if let Some(lo) = c.to_lowercase().next() {
            hit = raw_hit(lo);
        }
        if !hit && let Some(up) = c.to_uppercase().next() {
            hit = raw_hit(up);
        }
    }
    hit != spec.negated
}

fn char_eq_fold(a: char, b: char, fold: bool) -> bool {
    if a == b {
        return true;
    }
    fold && a.to_lowercase().eq(b.to_lowercase())
}

/// Regex terkompilasi — imutabel dan `Clone` (untuk cache rule custom).
#[derive(Debug, Clone)]
pub struct MiniRegex {
    insts: Vec<Inst>,
    /// Entry program; `Match` berada di indeks 0, sedangkan entry bisa
    /// berada setelah instruksi continuation.
    entry: usize,
}

impl MiniRegex {
    pub(super) fn new(source: &str, flags: &str) -> Result<Self, ()> {
        let chars: Vec<char> = source.chars().collect();
        let mut p = Parser {
            src: &chars,
            pos: 0,
            ignore_case: flags.contains('i'),
            dot_all: flags.contains('s'),
            multiline: flags.contains('m'),
        };
        let alts = p.parse_alt()?;
        // Trailing characters such as an unmatched `)` make the pattern invalid.
        if p.pos != chars.len() {
            return Err(());
        }
        let (insts, entry) = Compiler::compile(&alts, p.ignore_case, p.dot_all, p.multiline)?;
        Ok(Self { insts, entry })
    }

    /// Return true if the pattern matches anywhere in `text`.
    pub(super) fn test(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        self.find_from(&chars, 0).is_some()
    }

    /// Return `(start, end)` of the first match at or after `from` (char
    /// indices).
    fn find_from(&self, chars: &[char], from: usize) -> Option<(usize, usize)> {
        let mut vm = Vm {
            prog: &self.insts,
            chars,
            entry: self.entry,
            visited: HashSet::new(),
        };
        for start in from..=chars.len() {
            if let Some(end) = vm.run(start) {
                return Some((start, end));
            }
        }
        None
    }

    /// Replace non-overlapping matches; replacement text is not rescanned.
    pub(super) fn replace_all(&self, text: &str, f: impl Fn(&str) -> String) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut copied = 0usize;
        let mut from = 0usize;
        while from <= chars.len() {
            let Some((s, e)) = self.find_from(&chars, from) else {
                break;
            };
            out.extend(&chars[copied..s]);
            out.push_str(&f(&chars[s..e].iter().collect::<String>()));
            copied = e;
            // Advance past zero-width matches to avoid looping forever.
            from = if e > s { e } else { e + 1 };
        }
        out.extend(&chars[copied.min(chars.len())..]);
        out
    }
}

/// Mesin backtracking dengan memoisasi kegagalan.
struct Vm<'p> {
    prog: &'p [Inst],
    chars: &'p [char],
    entry: usize,
    visited: HashSet<(usize, usize)>,
}

impl<'p> Vm<'p> {
    /// Jalankan dari `start`; kembalikan posisi SELESAI match bila berhasil.
    fn run(&mut self, start: usize) -> Option<usize> {
        let mut stack: Vec<(usize, usize)> = vec![(self.entry, start)];
        while let Some((mut pc, mut pos)) = stack.pop() {
            loop {
                // State (pc, pos) yang pernah dieksplorasi tidak pernah
                // berujung lain — lewati (juga memutus loop zero-width).
                if !self.visited.insert((pc, pos)) {
                    break;
                }
                match &self.prog[pc] {
                    Inst::Match => return Some(pos),
                    Inst::Char { c, fold } => {
                        let Some(&got) = self.chars.get(pos) else {
                            break;
                        };
                        if char_eq_fold(got, *c, *fold) {
                            pc += 1;
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Any { dot_all } => {
                        let Some(&got) = self.chars.get(pos) else {
                            break;
                        };
                        if !*dot_all && is_line_terminator(got) {
                            break;
                        }
                        pc += 1;
                        pos += 1;
                    }
                    Inst::Class { spec, fold } => {
                        let Some(&got) = self.chars.get(pos) else {
                            break;
                        };
                        if class_matches(spec, got, *fold) {
                            pc += 1;
                            pos += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::WordBoundary(expected) => {
                        let before = pos > 0 && is_word(self.chars[pos - 1]);
                        let after = pos < self.chars.len() && is_word(self.chars[pos]);
                        if (before != after) == *expected {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::AnchorStart { multiline } => {
                        let after_terminator = pos > 0
                            && self
                                .chars
                                .get(pos - 1)
                                .is_some_and(|c| is_line_terminator(*c));
                        if pos == 0 || (*multiline && after_terminator) {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::AnchorEnd { multiline } => {
                        let before_terminator =
                            self.chars.get(pos).is_some_and(|c| is_line_terminator(*c));
                        if pos == self.chars.len() || (*multiline && before_terminator) {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Split(a, b) => {
                        // Alternatif b ditumpuk; thread sekarang lanjut ke a.
                        stack.push((*b, pos));
                        pc = *a;
                    }
                    Inst::Jump(t) => pc = *t,
                }
            }
        }
        None
    }
}
