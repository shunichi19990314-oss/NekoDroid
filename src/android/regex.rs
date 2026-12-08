//! A compact backtracking regular-expression engine (fork
//! milestone 15), backing the `java.util.regex` HLE surface.
//!
//! Third-party apps compile patterns in class initializers and
//! would NPE (or fail `<clinit>`) if `Pattern.compile` returned
//! null, so compile *always* produces a pattern object. The
//! grammar covered is the one ordinary app code uses:
//!
//! - literals, `.`, character classes (`[a-z]`, `[^…]`, escapes
//!   and class kinds inside), `\d \D \s \S \w \W`, `\b \B`,
//!   `\A \z`, `^ $`, `\Q…\E`, `\xHH`, `\uXXXX`, octal escapes
//! - greedy / lazy quantifiers `* + ? {n} {n,} {n,m}` (possessive
//!   forms are parsed and treated as greedy — the difference only
//!   shows in patterns engineered to backtrack catastrophically)
//! - capturing groups, `(?:…)`, alternation, backreferences
//!   `\1`–`\9`, inline flags `(?i)`, `(?s)`, `(?m)`, `(?x)` and
//!   scoped `(?i:…)`, plus the `Pattern` flag bits
//!   (CASE_INSENSITIVE, MULTILINE, DOTALL, LITERAL, COMMENTS)
//!
//! Constructs outside the grammar (lookahead/lookbehind, `\p{…}`
//! Unicode categories, named groups, atomic groups) make the
//! pattern *never match* rather than fail compilation: a syntax
//! highlighter whose pattern we cannot run then simply highlights
//! nothing, and the host logs the pattern (see `Regex::supported`).
//! Matching runs over UTF-16 code units, so `Matcher.start()` /
//! `end()` return the same indices Java would.

/// `Pattern.CASE_INSENSITIVE`.
pub const FLAG_CASE_INSENSITIVE: i32 = 2;
/// `Pattern.MULTILINE`.
pub const FLAG_MULTILINE: i32 = 8;
/// `Pattern.DOTALL`.
pub const FLAG_DOTALL: i32 = 32;
/// `Pattern.LITERAL`.
pub const FLAG_LITERAL: i32 = 16;
/// `Pattern.COMMENTS`.
pub const FLAG_COMMENTS: i32 = 4;
/// `Pattern.UNICODE_CASE`.
pub const FLAG_UNICODE_CASE: i32 = 64;
/// `Pattern.UNICODE_CHARACTER_CLASS`.
pub const FLAG_UNICODE_CLASS: i32 = 256;

#[derive(Debug, Clone, PartialEq)]
pub enum ClassItem {
    Range(u16, u16),
    Digit(bool),
    Space(bool),
    Word(bool),
}

#[derive(Debug, Clone)]
pub enum Ast {
    Empty,
    Char(u16, bool), // value, case-insensitive
    AnyChar,         // . (no newline)
    AnyCharNl,       // . with DOTALL
    Class {
        neg: bool,
        ci: bool,
        uword: bool,
        items: Vec<ClassItem>,
    },
    StartText,
    EndText,
    StartLine,
    EndLine,
    WordBoundary(bool, bool), // \b or \B; unicode-word flag
    Group(Option<usize>, Box<Ast>),
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat {
        inner: Box<Ast>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Backref(usize, bool), // index, case-insensitive
}

pub type Caps = Vec<Option<(usize, usize)>>;

#[derive(Debug, Clone)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub caps: Caps,
}

#[derive(Debug, Clone, Copy, Default)]
struct Flags {
    ci: bool,
    dotall: bool,
    multiline: bool,
    comments: bool,
    unicode_word: bool,
}

#[derive(Debug, Clone)]
pub struct Regex {
    source: String,
    flags: i32,
    ast: Option<Ast>,
    groups: usize,
    multiline: bool,
}

impl Regex {
    /// Compile; never fails. An unsupported or invalid pattern
    /// yields `ast: None` (never matches).
    pub fn compile(source: &str, flags: i32) -> Regex {
        let base = Flags {
            ci: flags & (FLAG_CASE_INSENSITIVE | FLAG_UNICODE_CASE) != 0,
            dotall: flags & FLAG_DOTALL != 0,
            multiline: flags & FLAG_MULTILINE != 0,
            comments: flags & FLAG_COMMENTS != 0,
            unicode_word: flags & FLAG_UNICODE_CLASS != 0,
        };
        if flags & FLAG_LITERAL != 0 {
            let units: Vec<u16> = source.encode_utf16().collect();
            let ast = Ast::Concat(
                units
                    .iter()
                    .map(|&u| Ast::Char(u, base.ci))
                    .collect(),
            );
            return Regex {
                source: source.to_string(),
                flags,
                ast: Some(ast),
                groups: 0,
                multiline: base.multiline,
            };
        }
        let units: Vec<u16> = source.encode_utf16().collect();
        let mut parser = Parser {
            s: &units,
            pos: 0,
            groups: 0,
        };
        let mut parse_flags = base;
        let parsed = parser.parse_alt(&mut parse_flags).and_then(|ast| {
            if parser.pos == units.len() {
                Ok(ast)
            } else {
                Err(())
            }
        });
        match parsed {
            Ok(ast) => Regex {
                source: source.to_string(),
                flags,
                ast: Some(ast),
                groups: parser.groups,
                multiline: base.multiline,
            },
            Err(()) => Regex {
                source: source.to_string(),
                flags,
                ast: None,
                groups: 0,
                multiline: base.multiline,
            },
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }

    /// Whether the pattern is inside the supported grammar.
    pub fn supported(&self) -> bool {
        self.ast.is_some()
    }

    pub fn group_count(&self) -> usize {
        self.groups
    }

    /// The leftmost match starting at or after `from`.
    pub fn find_from(&self, text: &[u16], from: usize) -> Option<Match> {
        let ast = self.ast.as_ref()?;
        let ctx = Ctx {
            text,
            multiline: self.multiline,
        };
        let mut start = from;
        while start <= text.len() {
            let mut caps: Caps = vec![None; self.groups + 1];
            if let Some(end) = ctx.seq(std::slice::from_ref(ast), start, &mut caps, true) {
                caps[0] = Some((start, end));
                return Some(Match { start, end, caps });
            }
            start += 1;
        }
        None
    }

    /// A match anchored at position 0, required to consume the
    /// whole input (`Matcher.matches`). The end-of-input
    /// requirement is part of the match continuation, so
    /// backtracking explores longer alternatives (e.g. `a|ab`
    /// matches "ab").
    pub fn matches_all(&self, text: &[u16]) -> Option<Match> {
        let ast = self.ast.as_ref()?;
        let ctx = Ctx {
            text,
            multiline: self.multiline,
        };
        let mut caps: Caps = vec![None; self.groups + 1];
        let len = text.len();
        let end = ctx.seq_k(
            std::slice::from_ref(ast),
            0,
            &mut caps,
            &mut |_, p| if p == len { Some(p) } else { None },
        )?;
        caps[0] = Some((0, end));
        Some(Match { start: 0, end, caps })
    }

    /// A match anchored at position 0, any length
    /// (`Matcher.lookingAt`).
    pub fn looking_at(&self, text: &[u16]) -> Option<Match> {
        let ast = self.ast.as_ref()?;
        let ctx = Ctx {
            text,
            multiline: self.multiline,
        };
        let mut caps: Caps = vec![None; self.groups + 1];
        let end = ctx.seq(std::slice::from_ref(ast), 0, &mut caps, true)?;
        caps[0] = Some((0, end));
        Some(Match { start: 0, end, caps })
    }
}

fn is_word_unit(u: u16, unicode: bool) -> bool {
    (b'a' as u16..=b'z' as u16).contains(&u)
        || (b'A' as u16..=b'Z' as u16).contains(&u)
        || (b'0' as u16..=b'9' as u16).contains(&u)
        || u == b'_' as u16
        || (unicode
            && u >= 0x80
            && char::from_u32(u as u32).is_some_and(|c| c.is_alphanumeric()))
}

fn is_digit_unit(u: u16) -> bool {
    (b'0' as u16..=b'9' as u16).contains(&u)
}

fn is_space_unit(u: u16) -> bool {
    matches!(u, 0x20 | 0x09 | 0x0A | 0x0B | 0x0C | 0x0D)
}

fn fold(u: u16) -> u16 {
    char::from_u32(u as u32)
        .map(|c| {
            let lower: Vec<char> = c.to_lowercase().collect();
            if lower.len() == 1 {
                lower[0] as u16
            } else {
                u
            }
        })
        .unwrap_or(u)
}

fn unit_eq(a: u16, b: u16, ci: bool) -> bool {
    a == b || (ci && fold(a) == fold(b))
}

fn class_matches(items: &[ClassItem], neg: bool, ci: bool, u: u16, unicode_word: bool) -> bool {
    let mut hit = false;
    for item in items {
        let m = match *item {
            ClassItem::Range(lo, hi) => {
                (lo <= u && u <= hi)
                    || (ci && (lo <= fold(u) && fold(u) <= hi))
            }
            ClassItem::Digit(n) => is_digit_unit(u) != n,
            ClassItem::Space(n) => is_space_unit(u) != n,
            ClassItem::Word(n) => is_word_unit(u, unicode_word) != n,
        };
        if m {
            hit = true;
            break;
        }
    }
    hit != neg
}

struct Ctx<'a> {
    text: &'a [u16],
    multiline: bool,
}

impl Ctx<'_> {
    /// Match the sequence `nodes` at `pos` with an accept-any-end
    /// continuation; on success return the end position.
    fn seq(
        &self,
        nodes: &[Ast],
        pos: usize,
        caps: &mut Caps,
        _prefix_ok: bool,
    ) -> Option<usize> {
        self.seq_k(nodes, pos, caps, &mut |_, p| Some(p))
    }

    fn seq_k(
        &self,
        nodes: &[Ast],
        pos: usize,
        caps: &mut Caps,
        k: &mut dyn FnMut(&mut Caps, usize) -> Option<usize>,
    ) -> Option<usize> {
        if nodes.is_empty() {
            return k(caps, pos);
        }
        self.node(&nodes[0], pos, caps, &mut |c, p| {
            self.seq_k(&nodes[1..], p, c, k)
        })
    }

    fn node(
        &self,
        node: &Ast,
        pos: usize,
        caps: &mut Caps,
        k: &mut dyn FnMut(&mut Caps, usize) -> Option<usize>,
    ) -> Option<usize> {
        match node {
            Ast::Empty => k(caps, pos),
            Ast::Char(want, ci) => {
                if pos < self.text.len() && unit_eq(self.text[pos], *want, *ci) {
                    k(caps, pos + 1)
                } else {
                    None
                }
            }
            Ast::AnyChar => {
                if pos < self.text.len() && self.text[pos] != b'\n' as u16 {
                    k(caps, pos + 1)
                } else {
                    None
                }
            }
            Ast::AnyCharNl => {
                if pos < self.text.len() {
                    k(caps, pos + 1)
                } else {
                    None
                }
            }
            Ast::Class {
                neg,
                ci,
                uword,
                items,
            } => {
                if pos < self.text.len()
                    && class_matches(items, *neg, *ci, self.text[pos], *uword)
                {
                    k(caps, pos + 1)
                } else {
                    None
                }
            }
            Ast::StartText => {
                if pos == 0 {
                    k(caps, pos)
                } else {
                    None
                }
            }
            Ast::EndText => {
                if pos == self.text.len() {
                    k(caps, pos)
                } else {
                    None
                }
            }
            Ast::StartLine => {
                let ok = pos == 0
                    || (self.multiline && self.text[pos - 1] == b'\n' as u16);
                if ok {
                    k(caps, pos)
                } else {
                    None
                }
            }
            Ast::EndLine => {
                let ok = pos == self.text.len()
                    || (self.multiline && pos < self.text.len()
                        && self.text[pos] == b'\n' as u16)
                    || (pos + 1 == self.text.len()
                        && self.text[pos] == b'\n' as u16);
                if ok {
                    k(caps, pos)
                } else {
                    None
                }
            }
            Ast::WordBoundary(want, uword) => {
                let before = pos > 0 && is_word_unit(self.text[pos - 1], *uword);
                let after =
                    pos < self.text.len() && is_word_unit(self.text[pos], *uword);
                if (before != after) == *want {
                    k(caps, pos)
                } else {
                    None
                }
            }
            Ast::Group(idx, inner) => {
                let saved = caps.clone();
                let start = pos;
                let idx = *idx;
                let r = self.node(inner, pos, caps, &mut |c, p| {
                    if let Some(i) = idx {
                        c[i] = Some((start, p));
                    }
                    k(c, p)
                });
                if r.is_none() {
                    *caps = saved;
                }
                r
            }
            Ast::Concat(nodes) => self.seq_k(nodes, pos, caps, k),
            Ast::Alt(branches) => {
                for branch in branches {
                    let saved = caps.clone();
                    if let Some(r) = self.node(branch, pos, caps, k) {
                        return Some(r);
                    }
                    *caps = saved;
                }
                None
            }
            Ast::Repeat {
                inner,
                min,
                max,
                greedy,
            } => self.repeat(inner, *min, *max, *greedy, 0, pos, caps, k),
            Ast::Backref(idx, ci) => match caps.get(*idx).copied().flatten() {
                Some((s, e)) => {
                    let len = e - s;
                    if pos + len <= self.text.len()
                        && (s..e).enumerate().all(|(off, ts)| {
                            unit_eq(self.text[pos + off], self.text[ts], *ci)
                        })
                    {
                        k(caps, pos + len)
                    } else {
                        None
                    }
                }
                // An unset group backreference matches empty in
                // Java's engine only when the group did not
                // participate; treat as failure (the common case
                // for alternation branches that did not run).
                None => None,
            },
        }
    }

    fn repeat(
        &self,
        inner: &Ast,
        min: u32,
        max: Option<u32>,
        greedy: bool,
        count: u32,
        pos: usize,
        caps: &mut Caps,
        k: &mut dyn FnMut(&mut Caps, usize) -> Option<usize>,
    ) -> Option<usize> {
        let can_more = max.map_or(true, |mx| count < mx);
        if greedy {
            if can_more {
                let saved = caps.clone();
                let start = pos;
                let r = self.node(inner, pos, caps, &mut |c, p| {
                    if p == start {
                        // Zero-width iteration: count it once and
                        // stop growing (Java loops forever here in
                        // theory; engines break the cycle).
                        if count + 1 >= min {
                            k(c, p)
                        } else {
                            None
                        }
                    } else {
                        self.repeat(inner, min, max, greedy, count + 1, p, c, k)
                    }
                });
                if r.is_some() {
                    return r;
                }
                *caps = saved;
            }
            if count >= min {
                return k(caps, pos);
            }
            None
        } else {
            if count >= min {
                if let Some(r) = k(caps, pos) {
                    return Some(r);
                }
            }
            if can_more {
                let start = pos;
                return self.node(inner, pos, caps, &mut |c, p| {
                    if p == start {
                        if count + 1 >= min {
                            k(c, p)
                        } else {
                            None
                        }
                    } else {
                        self.repeat(inner, min, max, greedy, count + 1, p, c, k)
                    }
                });
            }
            None
        }
    }
}

struct Parser<'a> {
    s: &'a [u16],
    pos: usize,
    groups: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u16> {
        self.s.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u16> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn eat(&mut self, c: u16) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// In COMMENTS mode, skip whitespace and `#` comments (outside
    /// character classes).
    fn skip_ws(&mut self, flags: Flags) {
        if !flags.comments {
            return;
        }
        loop {
            match self.peek() {
                Some(c) if is_space_unit(c) => {
                    self.pos += 1;
                }
                Some(c) if c == b'#' as u16 => {
                    while let Some(c) = self.peek() {
                        self.pos += 1;
                        if c == b'\n' as u16 {
                            break;
                        }
                    }
                }
                _ => return,
            }
        }
    }

    fn parse_alt(&mut self, flags: &mut Flags) -> Result<Ast, ()> {
        let mut branches = vec![self.parse_concat(flags)?];
        loop {
            self.skip_ws(*flags);
            if self.eat(b'|' as u16) {
                branches.push(self.parse_concat(flags)?);
            } else {
                break;
            }
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Ast::Alt(branches))
        }
    }

    fn parse_concat(&mut self, flags: &mut Flags) -> Result<Ast, ()> {
        let mut nodes = Vec::new();
        loop {
            self.skip_ws(*flags);
            match self.peek().map(ascii) {
                None | Some(b'|') | Some(b')') => break,
                _ => {}
            }
            let atom = self.parse_atom(flags)?;
            let atom = self.parse_quantifier(atom)?;
            nodes.push(atom);
        }
        Ok(match nodes.len() {
            0 => Ast::Empty,
            1 => nodes.pop().unwrap(),
            _ => Ast::Concat(nodes),
        })
    }

    fn parse_quantifier(&mut self, atom: Ast) -> Result<Ast, ()> {
        let (min, max) = match self.peek().map(ascii) {
            Some(b'*') => {
                self.pos += 1;
                (0, None)
            }
            Some(b'+') => {
                self.pos += 1;
                (1, None)
            }
            Some(b'?') => {
                self.pos += 1;
                (0, Some(1))
            }
            Some(b'{') => {
                // Try {n}, {n,}, {n,m}; a malformed brace is a
                // literal in Java, so rewind on failure.
                let save = self.pos;
                self.pos += 1;
                let n = self.parse_usize();
                if n.is_none() {
                    self.pos = save;
                    return Ok(atom);
                }
                let n = n.unwrap() as u32;
                let range = if self.eat(b',' as u16) {
                    match self.parse_usize() {
                        Some(m) => (n, Some(m as u32)),
                        None => (n, None),
                    }
                } else {
                    (n, Some(n))
                };
                if !self.eat(b'}' as u16) {
                    self.pos = save;
                    return Ok(atom);
                }
                range
            }
            _ => return Ok(atom),
        };
        let mut greedy = true;
        match self.peek().map(ascii) {
            Some(b'?') => {
                self.pos += 1;
                greedy = false;
            }
            Some(b'+') => {
                // Possessive: treated as greedy (documented).
                self.pos += 1;
            }
            _ => {}
        }
        Ok(Ast::Repeat {
            inner: Box::new(atom),
            min,
            max,
            greedy,
        })
    }

    fn parse_usize(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut v: usize = 0;
        while let Some(c) = self.peek() {
            if is_digit_unit(c) {
                v = v.saturating_mul(10).saturating_add((c - b'0' as u16) as usize);
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            None
        } else {
            Some(v)
        }
    }

    fn parse_atom(&mut self, flags: &mut Flags) -> Result<Ast, ()> {
        let c = self.next().ok_or(())?;
        match ascii(c) {
            b'(' => {
                if self.eat(b'?' as u16) {
                    match self.peek().map(ascii) {
                        Some(b':') => {
                            self.pos += 1;
                            let mut inner_flags = *flags;
                            let inner = self.parse_alt(&mut inner_flags)?;
                            if !self.eat(b')' as u16) {
                                return Err(());
                            }
                            Ok(inner)
                        }
                        Some(b'i') | Some(b's') | Some(b'm') | Some(b'x')
                        | Some(b'u') | Some(b'-') | Some(b'U') | Some(b'd') => {
                            let (new_flags, scoped) =
                                self.parse_flag_group(*flags)?;
                            if scoped {
                                let mut inner_flags = new_flags;
                                let inner = self.parse_alt(&mut inner_flags)?;
                                if !self.eat(b')' as u16) {
                                    return Err(());
                                }
                                Ok(inner)
                            } else {
                                // (?i): the flags apply to the rest
                                // of the enclosing group — mutate
                                // the caller's flags and contribute
                                // no atom.
                                *flags = new_flags;
                                Ok(Ast::Empty)
                            }
                        }
                        // Lookahead / lookbehind / atomic / named
                        // groups: unsupported.
                        _ => Err(()),
                    }
                } else {
                    self.groups += 1;
                    let idx = self.groups;
                    let mut inner_flags = *flags;
                    let inner = self.parse_alt(&mut inner_flags)?;
                    if !self.eat(b')' as u16) {
                        return Err(());
                    }
                    Ok(Ast::Group(Some(idx), Box::new(inner)))
                }
            }
            b'[' => self.parse_class(*flags),
            b'.' => Ok(if flags.dotall {
                Ast::AnyCharNl
            } else {
                Ast::AnyChar
            }),
            b'^' => Ok(Ast::StartLine),
            b'$' => Ok(Ast::EndLine),
            b'\\' => self.parse_escape(*flags, false),
            _ => Ok(Ast::Char(c, flags.ci)),
        }
    }

    /// Parse `(?flags)` or `(?flags:` — returns the adjusted flags
    /// and whether a `:` (scoped group) followed.
    fn parse_flag_group(&mut self, mut flags: Flags) -> Result<(Flags, bool), ()> {
        let mut negate = false;
        loop {
            match ascii(self.next().ok_or(())?) {
                b'i' => {
                    if negate {
                        flags.ci = false;
                    } else {
                        flags.ci = true;
                    }
                }
                b's' => flags.dotall = !negate,
                b'm' => flags.multiline = !negate,
                b'x' => flags.comments = !negate,
                b'u' | b'U' => flags.unicode_word = !negate,
                b'd' => {}
                b'-' => negate = true,
                b')' => return Ok((flags, false)),
                b':' => return Ok((flags, true)),
                _ => return Err(()),
            }
        }
    }

    fn parse_escape(&mut self, flags: Flags, in_class: bool) -> Result<Ast, ()> {
        let c = self.next().ok_or(())?;
        let node = match ascii(c) {
            b'd' => cls(ClassItem::Digit(false), flags),
            b'D' => cls(ClassItem::Digit(true), flags),
            b's' => cls(ClassItem::Space(false), flags),
            b'S' => cls(ClassItem::Space(true), flags),
            b'w' => cls(ClassItem::Word(false), flags),
            b'W' => cls(ClassItem::Word(true), flags),
            b'b' if !in_class => {
                Ast::WordBoundary(true, flags.unicode_word)
            }
            b'B' if !in_class => {
                Ast::WordBoundary(false, flags.unicode_word)
            }
            b'b' => Ast::Char(0x08, false), // backspace in class
            b'A' => Ast::StartText,
            b'z' => Ast::EndText,
            b'Z' => Ast::EndText,
            b'n' => Ast::Char(b'\n' as u16, false),
            b'r' => Ast::Char(b'\r' as u16, false),
            b't' => Ast::Char(b'\t' as u16, false),
            b'f' => Ast::Char(0x0C, false),
            b'a' => Ast::Char(0x07, false),
            b'e' => Ast::Char(0x1B, false),
            b'u' => {
                let mut v: u16 = 0;
                // Java allows \u with multiple u (e.g. \uu0041).
                while self.peek() == Some(b'u' as u16) {
                    self.pos += 1;
                }
                for _ in 0..4 {
                    let h = self.next().ok_or(())?;
                    v = v.wrapping_mul(16).wrapping_add(hex_val(h).ok_or(())?);
                }
                Ast::Char(v, flags.ci)
            }
            b'x' => {
                if self.eat(b'{' as u16) {
                    let mut v: u32 = 0;
                    loop {
                        let h = self.next().ok_or(())?;
                        if h == b'}' as u16 {
                            break;
                        }
                        v = v.wrapping_mul(16)
                            .wrapping_add(hex_val(h).ok_or(())? as u32);
                    }
                    if v > 0xFFFF {
                        return Err(()); // astral literals unsupported
                    }
                    Ast::Char(v as u16, flags.ci)
                } else {
                    let h1 = self.next().ok_or(())?;
                    let h2 = self.next().ok_or(())?;
                    let v = hex_val(h1).ok_or(())? * 16 + hex_val(h2).ok_or(())?;
                    Ast::Char(v, flags.ci)
                }
            }
            b'0' => {
                // Octal escape: up to two more digits (three when
                // the first is 0-3), per Java's rules — simplified
                // to at most three digits total value < 256.
                let mut v: u16 = 0;
                let mut n = 1;
                while n < 3 {
                    match self.peek() {
                        Some(d) if (b'0' as u16..=b'7' as u16).contains(&d) => {
                            let nv = v * 8 + (d - b'0' as u16);
                            if nv > 0xFF {
                                break;
                            }
                            v = nv;
                            n += 1;
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                Ast::Char(v, flags.ci)
            }
            b'1'..=b'9' if !in_class => {
                Ast::Backref((c - b'0' as u16) as usize, flags.ci)
            }
            b'Q' => {
                // \Q … \E literal run.
                let mut nodes = Vec::new();
                loop {
                    match self.next().map(ascii) {
                        None => break,
                        Some(b'\\') => {
                            if self.peek() == Some(b'E' as u16) {
                                self.pos += 1;
                                break;
                            }
                            nodes.push(Ast::Char(b'\\' as u16, flags.ci));
                        }
                        Some(ch) => nodes.push(Ast::Char(ch as u16, flags.ci)),
                    }
                }
                return Ok(Ast::Concat(nodes));
            }
            b'p' | b'P' => return Err(()), // \p{…} unsupported
            _ => Ast::Char(c, flags.ci),
        };
        Ok(node)
    }

    fn parse_class(&mut self, flags: Flags) -> Result<Ast, ()> {
        let mut neg = false;
        if self.peek() == Some(b'^' as u16) {
            neg = true;
            self.pos += 1;
        }
        let mut items: Vec<ClassItem> = Vec::new();
        let mut first = true;
        loop {
            let c = self.next().ok_or(())?;
            if c == b']' as u16 && !first {
                break;
            }
            first = false;
            // A ']' as the very first char is a literal (Java rule).
            let lo: ClassAtom = if c == b'\\' as u16 {
                match self.parse_escape(flags, true)? {
                    Ast::Class { items: sub, neg: n, .. } => {
                        if !n && sub.len() == 1 {
                            match sub[0] {
                                ClassItem::Range(a, b) if a == b => {
                                    ClassAtom::Ch(a)
                                }
                                _ => ClassAtom::Items(sub),
                            }
                        } else if n {
                            // \D inside a class is a negated kind;
                            // represent via items with the flag set.
                            ClassAtom::Items(sub)
                        } else {
                            ClassAtom::Items(sub)
                        }
                    }
                    Ast::Char(ch, _) => ClassAtom::Ch(ch),
                    _ => return Err(()),
                }
            } else {
                ClassAtom::Ch(c)
            };
            match lo {
                ClassAtom::Ch(a) => {
                    // Possible range a-z (a '-' not at the end).
                    if self.peek() == Some(b'-' as u16)
                        && self.s.get(self.pos + 1).is_some_and(|&n| n != b']' as u16)
                    {
                        self.pos += 1; // '-'
                        let hc = self.next().ok_or(())?;
                        let b = if hc == b'\\' as u16 {
                            match self.parse_escape(flags, true)? {
                                Ast::Char(ch, _) => ch,
                                _ => return Err(()),
                            }
                        } else {
                            hc
                        };
                        items.push(ClassItem::Range(a, b));
                    } else {
                        items.push(ClassItem::Range(a, a));
                    }
                }
                ClassAtom::Items(sub) => items.extend(sub),
            }
            // '&&' intersection is not supported.
            if self.peek() == Some(b'&' as u16)
                && self.s.get(self.pos + 1) == Some(&(b'&' as u16))
            {
                return Err(());
            }
        }
        Ok(Ast::Class {
            neg,
            ci: flags.ci,
            uword: flags.unicode_word,
            items,
        })
    }
}

enum ClassAtom {
    Ch(u16),
    Items(Vec<ClassItem>),
}

fn cls(item: ClassItem, flags: Flags) -> Ast {
    Ast::Class {
        neg: false,
        ci: flags.ci,
        uword: flags.unicode_word,
        items: vec![item],
    }
}

/// The ASCII byte of a code unit, or 0xFF for a non-ASCII unit —
/// lets the parser match on byte literals (patterns cannot contain
/// `as` casts, so `b'x' as u16` arms are not an option).
fn ascii(c: u16) -> u8 {
    if c < 0x80 {
        c as u8
    } else {
        0xFF
    }
}

fn hex_val(c: u16) -> Option<u16> {
    match ascii(c) {
        b'0'..=b'9' => Some(c - b'0' as u16),
        b'a'..=b'f' => Some(c - b'a' as u16 + 10),
        b'A'..=b'F' => Some(c - b'A' as u16 + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16s(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn finds(re: &Regex, text: &str) -> Vec<(usize, usize)> {
        let t = u16s(text);
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(m) = re.find_from(&t, from) {
            out.push((m.start, m.end));
            from = if m.end > m.start { m.end } else { m.end + 1 };
            if from > t.len() {
                break;
            }
        }
        out
    }

    #[test]
    fn word_pattern_counts() {
        let re = Regex::compile("\\w+", 0);
        assert!(re.supported());
        assert_eq!(finds(&re, "hello world from nekodroid").len(), 4);
    }

    #[test]
    fn literal_and_case_insensitive() {
        let re = Regex::compile("hello", FLAG_CASE_INSENSITIVE);
        assert_eq!(finds(&re, "say HeLLo there"), vec![(4, 9)]);
    }

    #[test]
    fn classes_alternation_groups_backref() {
        let re = Regex::compile("(ab|cd)+", 0);
        assert_eq!(finds(&re, "xxabcdabyy"), vec![(2, 8)]);
        let re2 = Regex::compile("(\\w+) \\1", 0);
        assert_eq!(finds(&re2, "hey hey you"), vec![(0, 7)]);
    }

    #[test]
    fn anchors_boundaries_lazy() {
        let re = Regex::compile("^\\S+", 0);
        assert_eq!(finds(&re, "abc def"), vec![(0, 3)]);
        let lazy = Regex::compile("a.*?b", 0);
        assert_eq!(finds(&lazy, "axbxb"), vec![(0, 3)]);
        let quoted = Regex::compile("\"[^\"]*\"", 0);
        assert_eq!(finds(&quoted, "a \"hi\" b"), vec![(2, 6)]);
    }

    #[test]
    fn matches_all_and_groups() {
        let re = Regex::compile("(\\d+)-(\\d+)", 0);
        let m = re.matches_all(&u16s("12-34")).expect("full match");
        assert_eq!(m.caps[1], Some((0, 2)));
        assert_eq!(m.caps[2], Some((3, 5)));
        assert!(re.matches_all(&u16s("12-34x")).is_none());
    }

    #[test]
    fn unsupported_never_matches() {
        let re = Regex::compile("(?=abc)abc", 0);
        assert!(!re.supported());
        assert_eq!(finds(&re, "abc"), vec![]);
    }

    #[test]
    fn keyword_alternation_with_boundaries() {
        let re = Regex::compile("\\b(class|int|void)\\b", 0);
        assert_eq!(finds(&re, "a class of int"), vec![(2, 7), (11, 14)]);
    }
}
