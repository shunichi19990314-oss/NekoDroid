//! A small, real in-memory SQL engine (fork milestone 19): the
//! slice of SQLite that `SQLiteOpenHelper`-style apps actually
//! speak, implemented as a tokenizer + recursive-descent parser +
//! executor over host-side tables — not pattern matching on
//! expected queries.
//!
//! ## Coverage (real)
//!
//! - `CREATE TABLE` (column types, `PRIMARY KEY` incl. the
//!   `INTEGER PRIMARY KEY [AUTOINCREMENT]` rowid alias, `NOT NULL`,
//!   `UNIQUE`, literal `DEFAULT`s, table-level `PRIMARY KEY (…)`),
//!   `DROP TABLE`, `CREATE [UNIQUE] INDEX` (accepted, unmodelled —
//!   indexes change speed, not results), `PRAGMA user_version`.
//! - `INSERT` / `REPLACE` with column lists and multiple `VALUES`
//!   tuples, `OR REPLACE` / `OR IGNORE` conflict handling, and
//!   UNIQUE / PRIMARY KEY / NOT NULL enforcement with SQLite's
//!   error wording.
//! - `SELECT` over one table: `*` / column / expression projection
//!   with aliases, `DISTINCT`, `WHERE`, `GROUP BY` with the
//!   aggregate family (`COUNT`, `SUM`, `AVG`, `MIN`, `MAX`,
//!   `TOTAL`, `GROUP_CONCAT`), `HAVING`, `ORDER BY` (column, alias
//!   or ordinal, `ASC`/`DESC`), `LIMIT` / `OFFSET`.
//! - `UPDATE … SET … [WHERE]`, `DELETE … [WHERE]`, both returning
//!   affected-row counts.
//! - Expressions: column refs, literals, `?` parameters, the
//!   comparison family (`=`, `==`, `!=`, `<>`, `<`, `<=`, `>`,
//!   `>=`, `IS [NOT] NULL`, `[NOT] LIKE`, `[NOT] IN (…)`,
//!   `[NOT] BETWEEN`), `AND` / `OR` / `NOT`, arithmetic
//!   (`+ - * / %`), string concatenation (`||`), unary minus, and
//!   the scalar functions `length`, `lower`, `upper`, `substr`,
//!   `instr`, `trim`/`ltrim`/`rtrim`, `replace`, `coalesce`,
//!   `ifnull`, `nullif`, `abs`, `round`, `typeof`.
//! - Transactions as a snapshot stack: `begin` clones the tables,
//!   `end` without `set successful` restores the clone — the
//!   `SQLiteDatabase` contract.
//!
//! ## Deliberately unsupported (fail loudly, naming the SQL)
//!
//! JOINs and subqueries, `ALTER TABLE`, views/triggers, `CASE`,
//! `CAST`, `GLOB`, `EXISTS`, window functions, `ATTACH`. An
//! unsupported construct is an `Err` whose message names the
//! statement — never a silently wrong result.
//!
//! ## Type model
//!
//! Values are `INTEGER` / `REAL` / `TEXT` / `BLOB` / `NULL` with a
//! deliberately simple affinity: a column's declared type picks an
//! affinity (INT → integer, CHAR/CLOB/TEXT → text, REAL/FLOA/DOUB
//! → real, else numeric), applied to values written to the column
//! and to the other operand of a comparison against that column —
//! the two places affinity is observable in ordinary app SQL.

use std::cmp::Ordering;

/// One SQL value, in SQLite's five storage classes.
#[derive(Debug, Clone, PartialEq)]
pub enum DbValue {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl DbValue {
    pub fn is_null(&self) -> bool {
        matches!(self, DbValue::Null)
    }

    /// The value as an integer, SQLite-cast style: reals truncate,
    /// text parses a numeric prefix, null and blobs give `None`.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            DbValue::Int(i) => Some(*i),
            DbValue::Real(f) => Some(*f as i64),
            DbValue::Text(s) => parse_int_prefix(s),
            _ => None,
        }
    }

    /// The value as a real, SQLite-cast style.
    pub fn as_real(&self) -> Option<f64> {
        match self {
            DbValue::Int(i) => Some(*i as f64),
            DbValue::Real(f) => Some(*f),
            DbValue::Text(s) => parse_real_prefix(s),
            _ => None,
        }
    }

    /// The value's text form, as `||` and TEXT affinity see it.
    /// Reals render the SQLite way (`1.0`, not `1`).
    pub fn as_text(&self) -> Option<String> {
        match self {
            DbValue::Text(s) => Some(s.clone()),
            DbValue::Int(i) => Some(i.to_string()),
            DbValue::Real(f) => Some(sql_real_text(*f)),
            _ => None,
        }
    }

    /// Truthiness for `WHERE`: numbers are true when non-zero,
    /// text is cast to a number first, null is never true.
    pub fn truthy(&self) -> bool {
        match self {
            DbValue::Null => false,
            DbValue::Int(i) => *i != 0,
            DbValue::Real(f) => *f != 0.0,
            DbValue::Text(s) => parse_real_prefix(s).map(|f| f != 0.0).unwrap_or(false),
            DbValue::Blob(_) => false,
        }
    }
}

/// SQLite renders integral reals with a trailing `.0`.
pub fn sql_real_text(f: f64) -> String {
    if f == f.trunc() && f.is_finite() && f.abs() < 1e15 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

fn parse_int_prefix(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let mut end = 0;
    for (i, c) in t.char_indices() {
        if c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')) {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    t[..end].parse::<i64>().ok().or_else(|| {
        // Overflow of i64 in SQLite becomes a real.
        t[..end].parse::<f64>().ok().map(|f| f as i64)
    })
}

fn parse_real_prefix(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let mut end = 0;
    let mut seen_digit = false;
    for (i, c) in t.char_indices() {
        let ok = c.is_ascii_digit()
            || (i == 0 && (c == '-' || c == '+'))
            || (c == '.' && seen_digit)
            || ((c == 'e' || c == 'E') && seen_digit);
        if ok {
            if c.is_ascii_digit() {
                seen_digit = true;
            }
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    if !seen_digit {
        return None;
    }
    t[..end].parse::<f64>().ok()
}

/// Total ordering across storage classes, SQLite's `ORDER BY`
/// order: NULL < numbers < text < blob; numbers compare
/// numerically across INTEGER/REAL.
pub fn cmp_values(a: &DbValue, b: &DbValue) -> Ordering {
    fn rank(v: &DbValue) -> u8 {
        match v {
            DbValue::Null => 0,
            DbValue::Int(_) | DbValue::Real(_) => 1,
            DbValue::Text(_) => 2,
            DbValue::Blob(_) => 3,
        }
    }
    let (ra, rb) = (rank(a), rank(b));
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (DbValue::Int(x), DbValue::Int(y)) => x.cmp(y),
        (DbValue::Int(x), DbValue::Real(y)) => cmp_num(*x as f64, *y),
        (DbValue::Real(x), DbValue::Int(y)) => cmp_num(*x, *y as f64),
        (DbValue::Real(x), DbValue::Real(y)) => cmp_num(*x, *y),
        (DbValue::Text(x), DbValue::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
        (DbValue::Blob(x), DbValue::Blob(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}

fn cmp_num(x: f64, y: f64) -> Ordering {
    x.partial_cmp(&y).unwrap_or(Ordering::Equal)
}

/// Equality as `WHERE a = b` sees it: never true across the
/// number/text divide, numeric across INTEGER/REAL, and NULL is
/// not equal to anything (callers special-case `IS NULL`).
pub fn values_equal(a: &DbValue, b: &DbValue) -> bool {
    match (a, b) {
        (DbValue::Int(x), DbValue::Int(y)) => x == y,
        (DbValue::Int(x), DbValue::Real(y)) => (*x as f64) == *y,
        (DbValue::Real(x), DbValue::Int(y)) => *x == (*y as f64),
        (DbValue::Real(x), DbValue::Real(y)) => x == y,
        (DbValue::Text(x), DbValue::Text(y)) => x == y,
        (DbValue::Blob(x), DbValue::Blob(y)) => x == y,
        _ => false,
    }
}

/// Column affinity, from the declared type (SQLite's rules).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Affinity {
    Integer,
    Text,
    Real,
    Numeric,
    None,
}

fn affinity_of(decl: &str) -> Affinity {
    let t = decl.to_ascii_uppercase();
    if t.contains("INT") {
        Affinity::Integer
    } else if t.contains("CHAR") || t.contains("CLOB") || t.contains("TEXT") {
        Affinity::Text
    } else if t.contains("BLOB") || t.is_empty() {
        Affinity::None
    } else if t.contains("REAL") || t.contains("FLOA") || t.contains("DOUB") {
        Affinity::Real
    } else {
        Affinity::Numeric
    }
}

/// Apply an affinity to a value being stored into, or compared
/// against, a column of that affinity.
fn apply_affinity(aff: Affinity, v: &DbValue) -> DbValue {
    match aff {
        Affinity::None | Affinity::Text => match (aff, v) {
            (Affinity::Text, DbValue::Int(i)) => DbValue::Text(i.to_string()),
            (Affinity::Text, DbValue::Real(f)) => DbValue::Text(sql_real_text(*f)),
            _ => v.clone(),
        },
        Affinity::Integer | Affinity::Numeric => match v {
            DbValue::Text(s) => {
                if let Some(i) = parse_int_prefix(s).filter(|_| fully_numeric(s, true)) {
                    DbValue::Int(i)
                } else if let Some(f) = parse_real_prefix(s).filter(|_| fully_numeric(s, false)) {
                    if aff == Affinity::Integer && f == f.trunc() && f.is_finite() {
                        DbValue::Int(f as i64)
                    } else {
                        DbValue::Real(f)
                    }
                } else {
                    v.clone()
                }
            }
            DbValue::Real(f) => {
                if aff == Affinity::Integer && *f == f.trunc() && f.is_finite() {
                    DbValue::Int(*f as i64)
                } else {
                    v.clone()
                }
            }
            _ => v.clone(),
        },
        Affinity::Real => match v {
            DbValue::Int(i) => DbValue::Real(*i as f64),
            DbValue::Text(s) => parse_real_prefix(s)
                .filter(|_| fully_numeric(s, false))
                .map(DbValue::Real)
                .unwrap_or_else(|| v.clone()),
            _ => v.clone(),
        },
    }
}

/// Is the whole string (modulo surrounding spaces) one number?
/// Affinity conversion only fires for fully-numeric text.
fn fully_numeric(s: &str, _int_only: bool) -> bool {
    let t = s.trim();
    if t.is_empty() || parse_real_prefix(t).is_none() {
        return false;
    }
    // The numeric token must reach the end of the trimmed string.
    let mut end = 0;
    for (i, c) in t.char_indices() {
        if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E') {
            end = i + 1;
        } else {
            break;
        }
    }
    end == t.len()
}

/// One table column.
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub decl_type: String,
    pub primary_key: bool,
    pub autoincrement: bool,
    pub not_null: bool,
    pub unique: bool,
    pub default: Option<DbValue>,
    /// `DEFAULT CURRENT_TIMESTAMP` and friends: evaluated at
    /// insert time rather than parse time.
    pub default_now: Option<&'static str>,
}

impl Column {
    fn affinity(&self) -> Affinity {
        affinity_of(&self.decl_type)
    }
    /// An `INTEGER PRIMARY KEY` column aliases the rowid.
    fn is_rowid_alias(&self) -> bool {
        self.primary_key
            && self.decl_type.trim().eq_ignore_ascii_case("INTEGER")
    }
}

/// One table: column definitions plus rows in rowid order.
#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<(i64, Vec<DbValue>)>,
    pub next_rowid: i64,
}

impl Table {
    pub fn column_index(&self, name: &str) -> Option<usize> {
        if name.eq_ignore_ascii_case("rowid")
            || name.eq_ignore_ascii_case("_rowid_")
            || name.eq_ignore_ascii_case("oid")
        {
            // Only when no real column shadows the alias.
            if !self
                .columns
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(name))
            {
                return None; // resolved specially by the caller
            }
        }
        self.columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
    }
}

/// A whole database file, as the host keeps it: tables plus the
/// `PRAGMA user_version` word and the transaction snapshot stack.
#[derive(Debug, Clone)]
pub struct Database {
    pub tables: Vec<Table>,
    /// Indexes created by `CREATE INDEX` (fork milestone 19),
    /// as (name, table) pairs: index definitions are not
    /// modelled (scans are full scans), but the namespace is,
    /// so `DROP INDEX`, duplicate-name errors and the
    /// drop-with-table rule behave like SQLite's.
    pub indexes: Vec<(String, String)>,
    pub version: i32,
    /// The rowid of the most recent successful insert
    /// (`SQLiteDatabase.insert`'s return value).
    pub last_rowid: i64,
    /// Snapshot stack for nested `beginTransaction` calls: one
    /// entry per open level, `Some` snapshot + success flag.
    txn_stack: Vec<(Vec<Table>, bool)>,
}

impl Default for Database {
    fn default() -> Self {
        Self::new()
    }
}

impl Database {
    pub fn new() -> Self {
        Database {
            tables: Vec::new(),
            indexes: Vec::new(),
            version: 0,
            last_rowid: 0,
            txn_stack: Vec::new(),
        }
    }

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    fn table_mut(&mut self, name: &str) -> Option<&mut Table> {
        self.tables
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn in_transaction(&self) -> bool {
        !self.txn_stack.is_empty()
    }

    pub fn begin_transaction(&mut self) {
        self.txn_stack.push((self.tables.clone(), false));
    }

    pub fn set_transaction_successful(&mut self) {
        if let Some(top) = self.txn_stack.last_mut() {
            top.1 = true;
        }
    }

    /// End the innermost transaction. Without the success mark
    /// its snapshot is restored (and, as in Android, an unmarked
    /// level also poisons every level outside it — modelled by
    /// clearing their success flags).
    pub fn end_transaction(&mut self) {
        if let Some((snapshot, successful)) = self.txn_stack.pop() {
            if !successful {
                self.tables = snapshot;
                for level in self.txn_stack.iter_mut() {
                    level.1 = false;
                }
            }
        }
    }
}

/// What a statement produced.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlOutcome {
    /// DDL and other statements with nothing to report.
    None,
    /// Rows changed by INSERT/UPDATE/DELETE/REPLACE.
    Affected(usize),
    /// A query result: column names plus rows.
    Query {
        columns: Vec<String>,
        rows: Vec<Vec<DbValue>>,
    },
}

type SqlResult<T> = Result<T, String>;

// ----------------------------------------------------------------
// Tokenizer
// ----------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    /// A double-quoted token: an identifier if it resolves to
    /// one, otherwise a string literal (SQLite's DQS fallback —
    /// migration SQL in the wild writes `SET description = ""`).
    DqStr(String),
    Str(String),
    Int(i64),
    Real(f64),
    Blob(Vec<u8>),
    Param,
    Sym(char),
    Op(&'static str),
    Eof,
}

fn tokenize(sql: &str) -> SqlResult<Vec<Tok>> {
    let b = sql.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        match c {
            ' ' | '\t' | '\n' | '\r' => i += 1,
            '-' if i + 1 < b.len() && b[i + 1] == b'-' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            '/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(b.len());
            }
            '(' | ')' | ',' | ';' | '*' | '+' | '-' | '%' | '/' | '.' => {
                toks.push(Tok::Sym(c));
                i += 1;
            }
            '|' => {
                if i + 1 < b.len() && b[i + 1] == b'|' {
                    toks.push(Tok::Op("||"));
                    i += 2;
                } else {
                    return Err(format!("near \"|\": syntax error in: {sql}"));
                }
            }
            '=' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    i += 2;
                } else {
                    i += 1;
                }
                toks.push(Tok::Op("="));
            }
            '!' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    toks.push(Tok::Op("!="));
                    i += 2;
                } else {
                    return Err(format!("near \"!\": syntax error in: {sql}"));
                }
            }
            '<' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    toks.push(Tok::Op("<="));
                    i += 2;
                } else if i + 1 < b.len() && b[i + 1] == b'>' {
                    toks.push(Tok::Op("<>"));
                    i += 2;
                } else if i + 1 < b.len() && b[i + 1] == b'<' {
                    toks.push(Tok::Op("<<"));
                    i += 2;
                } else {
                    toks.push(Tok::Op("<"));
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < b.len() && b[i + 1] == b'=' {
                    toks.push(Tok::Op(">="));
                    i += 2;
                } else if i + 1 < b.len() && b[i + 1] == b'>' {
                    toks.push(Tok::Op(">>"));
                    i += 2;
                } else {
                    toks.push(Tok::Op(">"));
                    i += 1;
                }
            }
            '?' => {
                toks.push(Tok::Param);
                i += 1;
            }
            '\'' => {
                let mut s = String::new();
                i += 1;
                loop {
                    if i >= b.len() {
                        return Err(format!("unterminated string in: {sql}"));
                    }
                    if b[i] == b'\'' {
                        if i + 1 < b.len() && b[i + 1] == b'\'' {
                            s.push('\'');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        // Consume one UTF-8 char.
                        let ch_len = utf8_len(b[i]);
                        s.push_str(&sql[i..i + ch_len]);
                        i += ch_len;
                    }
                }
                toks.push(Tok::Str(s));
            }
            '"' | '`' => {
                // Quoted identifier. Double quotes additionally
                // carry SQLite's string-literal fallback (see
                // `Tok::DqStr`); backticks are always names.
                let close = c as u8;
                let start = i + 1;
                let mut j = start;
                let mut name = String::new();
                loop {
                    if j >= b.len() {
                        return Err(format!("unterminated quoted name in: {sql}"));
                    }
                    if b[j] == close {
                        if j + 1 < b.len() && b[j + 1] == close {
                            name.push(c);
                            j += 2;
                        } else {
                            break;
                        }
                    } else {
                        let ch_len = utf8_len(b[j]);
                        name.push_str(&sql[j..j + ch_len]);
                        j += ch_len;
                    }
                }
                if c == '"' {
                    toks.push(Tok::DqStr(name));
                } else {
                    toks.push(Tok::Ident(name));
                }
                i = j + 1;
            }
            '[' => {
                let start = i + 1;
                let mut j = start;
                while j < b.len() && b[j] != b']' {
                    j += 1;
                }
                toks.push(Tok::Ident(sql[start..j].to_string()));
                i = (j + 1).min(b.len());
            }
            'x' | 'X' if i + 1 < b.len() && b[i + 1] == b'\'' => {
                let mut hex = String::new();
                let mut j = i + 2;
                while j < b.len() && b[j] != b'\'' {
                    hex.push(b[j] as char);
                    j += 1;
                }
                let mut bytes = Vec::new();
                let hb = hex.as_bytes();
                let mut k = 0;
                while k + 1 < hb.len() {
                    let hi = (hb[k] as char).to_digit(16);
                    let lo = (hb[k + 1] as char).to_digit(16);
                    match (hi, lo) {
                        (Some(h), Some(l)) => bytes.push((h * 16 + l) as u8),
                        _ => return Err(format!("invalid blob literal in: {sql}")),
                    }
                    k += 2;
                }
                toks.push(Tok::Blob(bytes));
                i = (j + 1).min(b.len());
            }
            _ if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && (b[i + 1] as char).is_ascii_digit()) => {
                let start = i;
                let mut is_real = false;
                if c == '0' && i + 1 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') {
                    let mut j = i + 2;
                    while j < b.len() && (b[j] as char).is_ascii_hexdigit() {
                        j += 1;
                    }
                    let v = i64::from_str_radix(&sql[i + 2..j], 16)
                        .map_err(|_| format!("invalid hex literal in: {sql}"))?;
                    toks.push(Tok::Int(v));
                    i = j;
                    continue;
                }
                while i < b.len() {
                    let ch = b[i] as char;
                    if ch.is_ascii_digit() {
                        i += 1;
                    } else if ch == '.' {
                        is_real = true;
                        i += 1;
                    } else if ch == 'e' || ch == 'E' {
                        is_real = true;
                        i += 1;
                        if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                            i += 1;
                        }
                    } else {
                        break;
                    }
                }
                let text = &sql[start..i];
                if is_real {
                    toks.push(Tok::Real(
                        text.parse().map_err(|_| format!("bad number in: {sql}"))?,
                    ));
                } else {
                    match text.parse::<i64>() {
                        Ok(v) => toks.push(Tok::Int(v)),
                        Err(_) => toks.push(Tok::Real(
                            text.parse().map_err(|_| format!("bad number in: {sql}"))?,
                        )),
                    }
                }
            }
            _ if c.is_alphabetic() || c == '_' || (c as u32) > 127 => {
                let start = i;
                while i < b.len() {
                    let ch = b[i] as char;
                    if ch.is_alphanumeric() || ch == '_' || ch == '$' {
                        i += utf8_len(b[i]);
                    } else {
                        break;
                    }
                }
                toks.push(Tok::Ident(sql[start..i].to_string()));
            }
            _ => {
                return Err(format!("near \"{c}\": syntax error in: {sql}"));
            }
        }
    }
    toks.push(Tok::Eof);
    Ok(toks)
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

// ----------------------------------------------------------------
// Parser + executor
// ----------------------------------------------------------------

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    /// Bound `?` arguments, consumed in order.
    args: std::collections::VecDeque<DbValue>,
    /// The statement text, for error messages.
    sql: String,
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos.min(self.toks.len() - 1)]
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos.min(self.toks.len() - 1)].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_kw(&self, kw: &str) -> bool {
        matches!(self.peek(), Tok::Ident(s) if s.eq_ignore_ascii_case(kw))
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        if self.is_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_kw(&mut self, kw: &str) -> SqlResult<()> {
        if self.eat_kw(kw) {
            Ok(())
        } else {
            Err(format!("expected {kw} in: {}", self.sql))
        }
    }
    fn eat_sym(&mut self, c: char) -> bool {
        if matches!(self.peek(), Tok::Sym(s) if *s == c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect_sym(&mut self, c: char) -> SqlResult<()> {
        if self.eat_sym(c) {
            Ok(())
        } else {
            Err(format!("expected '{c}' in: {}", self.sql))
        }
    }
    fn ident(&mut self) -> SqlResult<String> {
        match self.next() {
            Tok::Ident(s) | Tok::DqStr(s) => Ok(s),
            t => Err(format!("expected identifier, found {t:?} in: {}", self.sql)),
        }
    }
    /// An identifier that may also be a keyword used as a name
    /// (SQLite is lenient about most keywords as column names).
    fn name(&mut self) -> SqlResult<String> {
        self.ident()
    }
}

/// An expression tree. Column references resolve against the
/// table being scanned; aggregates are recognised at projection
/// time and evaluated per group.
#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Literal(DbValue),
    Param,
    Column(Option<String>, String),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    Like(Box<Expr>, Box<Expr>, bool),
    InList(Box<Expr>, Vec<Expr>, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
    Func(String, Vec<Expr>, bool), // name, args, distinct
    Star,
    /// A double-quoted token in expression position: a column
    /// reference when the name resolves against the scanned
    /// table, a string literal otherwise (SQLite's DQS rule).
    QuotedName(String),
    /// `(SELECT ...)` in scalar position: the first column of
    /// the first row, or NULL when the query is empty.
    Subquery(Box<SelectAst>),
    /// `expr [NOT] IN (SELECT ...)`.
    InSubquery(Box<Expr>, Box<SelectAst>, bool),
    /// `EXISTS (SELECT ...)`.
    ExistsSubquery(Box<SelectAst>),
}

/// A parsed SELECT statement (fork milestone 19): split from
/// execution so expressions can embed one (subqueries) and
/// `INSERT INTO ... SELECT` can consume one. `SELECT` itself is
/// consumed by the caller before `parse_select` runs.
#[derive(Debug, Clone, PartialEq)]
struct SelectAst {
    distinct: bool,
    projections: Vec<Projection>,
    table_name: String,
    where_expr: Option<Expr>,
    group_by: Vec<Expr>,
    having: Option<Expr>,
    order_by: Vec<(Expr, bool)>,
    limit_expr: Option<Expr>,
    offset_expr: Option<Expr>,
}

fn parse_expr(p: &mut Parser) -> SqlResult<Expr> {
    parse_or(p)
}

fn parse_or(p: &mut Parser) -> SqlResult<Expr> {
    let mut lhs = parse_and(p)?;
    while p.eat_kw("OR") {
        let rhs = parse_and(p)?;
        lhs = Expr::Binary("OR", Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_and(p: &mut Parser) -> SqlResult<Expr> {
    let mut lhs = parse_not(p)?;
    while p.eat_kw("AND") {
        let rhs = parse_not(p)?;
        lhs = Expr::Binary("AND", Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_not(p: &mut Parser) -> SqlResult<Expr> {
    if p.eat_kw("NOT") {
        let inner = parse_not(p)?;
        return Ok(Expr::Unary("NOT", Box::new(inner)));
    }
    parse_cmp(p)
}

fn parse_cmp(p: &mut Parser) -> SqlResult<Expr> {
    let mut lhs = parse_add(p)?;
    loop {
        if p.eat_kw("IS") {
            let negated = p.eat_kw("NOT");
            if p.eat_kw("NULL") {
                lhs = Expr::IsNull(Box::new(lhs), negated);
                continue;
            }
            // IS / IS NOT as equality (SQLite extension of =).
            let rhs = parse_add(p)?;
            lhs = Expr::Binary(
                if negated { "IS NOT" } else { "IS" },
                Box::new(lhs),
                Box::new(rhs),
            );
            continue;
        }
        let negated = if p.is_kw("NOT") {
            // NOT LIKE / NOT IN / NOT BETWEEN
            let save = p.pos;
            p.pos += 1;
            let is_op = p.is_kw("LIKE") || p.is_kw("IN") || p.is_kw("BETWEEN") || p.is_kw("GLOB");
            if is_op {
                true
            } else {
                p.pos = save;
                false
            }
        } else {
            false
        };
        if p.eat_kw("LIKE") {
            let rhs = parse_add(p)?;
            // Optional ESCAPE: only a literal single char is
            // supported by the matcher; anything else is ignored
            // (documented simplification).
            if p.eat_kw("ESCAPE") {
                let _ = parse_add(p)?;
            }
            lhs = Expr::Like(Box::new(lhs), Box::new(rhs), negated);
            continue;
        }
        if p.eat_kw("GLOB") {
            return Err(format!("GLOB is not supported in: {}", p.sql));
        }
        if p.eat_kw("IN") {
            p.expect_sym('(')?;
            if p.is_kw("SELECT") {
                p.eat_kw("SELECT");
                let ast = parse_select(p)?;
                p.expect_sym(')')?;
                lhs = Expr::InSubquery(Box::new(lhs), Box::new(ast), negated);
                continue;
            }
            let mut items = Vec::new();
            if !p.eat_sym(')') {
                loop {
                    items.push(parse_expr(p)?);
                    if p.eat_sym(',') {
                        continue;
                    }
                    p.expect_sym(')')?;
                    break;
                }
            }
            lhs = Expr::InList(Box::new(lhs), items, negated);
            continue;
        }
        if p.eat_kw("BETWEEN") {
            let lo = parse_add(p)?;
            p.expect_kw("AND")?;
            let hi = parse_add(p)?;
            lhs = Expr::Between(Box::new(lhs), Box::new(lo), Box::new(hi), negated);
            continue;
        }
        if negated {
            return Err(format!("expected LIKE/IN/BETWEEN after NOT in: {}", p.sql));
        }
        let op = match p.peek().clone() {
            Tok::Op(o @ ("=" | "!=" | "<>" | "<" | "<=" | ">" | ">=")) => {
                p.pos += 1;
                o
            }
            _ => break,
        };
        let rhs = parse_add(p)?;
        lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_add(p: &mut Parser) -> SqlResult<Expr> {
    let mut lhs = parse_mul(p)?;
    loop {
        let op = if p.eat_sym('+') {
            "+"
        } else if p.eat_sym('-') {
            "-"
        } else if matches!(p.peek(), Tok::Op("||")) {
            p.pos += 1;
            "||"
        } else {
            break;
        };
        let rhs = parse_mul(p)?;
        lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_mul(p: &mut Parser) -> SqlResult<Expr> {
    let mut lhs = parse_unary(p)?;
    loop {
        let op = if p.eat_sym('*') {
            "*"
        } else if p.eat_sym('/') {
            "/"
        } else if p.eat_sym('%') {
            "%"
        } else {
            break;
        };
        let rhs = parse_unary(p)?;
        lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
    }
    Ok(lhs)
}

fn parse_unary(p: &mut Parser) -> SqlResult<Expr> {
    if p.eat_sym('-') {
        let inner = parse_unary(p)?;
        return Ok(Expr::Unary("-", Box::new(inner)));
    }
    if p.eat_sym('+') {
        return parse_unary(p);
    }
    parse_primary(p)
}

fn parse_primary(p: &mut Parser) -> SqlResult<Expr> {
    match p.next() {
        Tok::Int(i) => Ok(Expr::Literal(DbValue::Int(i))),
        Tok::Real(f) => Ok(Expr::Literal(DbValue::Real(f))),
        Tok::Str(s) => Ok(Expr::Literal(DbValue::Text(s))),
        Tok::Blob(b) => Ok(Expr::Literal(DbValue::Blob(b))),
        Tok::Param => Ok(Expr::Param),
        Tok::Sym('(') => {
            if p.is_kw("SELECT") {
                p.eat_kw("SELECT");
                let ast = parse_select(p)?;
                p.expect_sym(')')?;
                return Ok(Expr::Subquery(Box::new(ast)));
            }
            let e = parse_expr(p)?;
            p.expect_sym(')')?;
            Ok(e)
        }
        Tok::DqStr(s) => Ok(Expr::QuotedName(s)),
        Tok::Sym('*') => Ok(Expr::Star),
        Tok::Ident(name) => {
            if name.eq_ignore_ascii_case("NULL") {
                return Ok(Expr::Literal(DbValue::Null));
            }
            if name.eq_ignore_ascii_case("TRUE") {
                return Ok(Expr::Literal(DbValue::Int(1)));
            }
            if name.eq_ignore_ascii_case("FALSE") {
                return Ok(Expr::Literal(DbValue::Int(0)));
            }
            if name.eq_ignore_ascii_case("CASE") {
                return Err(format!("CASE expressions are not supported in: {}", p.sql));
            }
            if name.eq_ignore_ascii_case("CAST") {
                return Err(format!("CAST is not supported in: {}", p.sql));
            }
            if name.eq_ignore_ascii_case("EXISTS") {
                if p.eat_sym('(') && p.is_kw("SELECT") {
                    p.eat_kw("SELECT");
                    let ast = parse_select(p)?;
                    p.expect_sym(')')?;
                    return Ok(Expr::ExistsSubquery(Box::new(ast)));
                }
                return Err(format!(
                    "EXISTS is only supported over a subquery in: {}",
                    p.sql
                ));
            }
            // Function call?
            if p.eat_sym('(') {
                let distinct = p.eat_kw("DISTINCT");
                let mut args = Vec::new();
                if p.eat_sym('*') {
                    args.push(Expr::Star);
                } else if !matches!(p.peek(), Tok::Sym(')')) {
                    loop {
                        args.push(parse_expr(p)?);
                        if p.eat_sym(',') {
                            continue;
                        }
                        break;
                    }
                }
                p.expect_sym(')')?;
                return Ok(Expr::Func(name, args, distinct));
            }
            // table.column ?
            if p.eat_sym('.') {
                if p.eat_sym('*') {
                    return Ok(Expr::Star);
                }
                let col = p.ident()?;
                return Ok(Expr::Column(Some(name), col));
            }
            Ok(Expr::Column(None, name))
        }
        t => Err(format!("unexpected token {t:?} in: {}", p.sql)),
    }
}

/// Bind `?` parameters: the parser recorded `Expr::Param` nodes;
/// evaluation pulls from the queue in encounter order, which is
/// parse order — matching SQLite's left-to-right numbering for
/// the anonymous form.
struct RowCtx<'a> {
    table: &'a Table,
    rowid: i64,
    row: &'a [DbValue],
}

fn eval(db: &Database, e: &Expr, ctx: &RowCtx, args: &mut std::collections::VecDeque<DbValue>) -> SqlResult<DbValue> {
    match e {
        Expr::Literal(v) => Ok(v.clone()),
        Expr::Param => args
            .pop_front()
            .ok_or_else(|| "wrong number of bind arguments".to_string()),
        Expr::Column(table_ref, name) => {
            let _ = table_ref;
            if let Some(idx) = ctx.table.column_index(name) {
                return Ok(ctx.row[idx].clone());
            }
            if name.eq_ignore_ascii_case("rowid")
                || name.eq_ignore_ascii_case("_rowid_")
                || name.eq_ignore_ascii_case("oid")
            {
                return Ok(DbValue::Int(ctx.rowid));
            }
            Err(format!("no such column: {name}"))
        }
        Expr::Unary("NOT", inner) => {
            let v = eval(db, inner, ctx, args)?;
            Ok(DbValue::Int(if v.truthy() { 0 } else { 1 }))
        }
        Expr::Unary("-", inner) => {
            let v = eval(db, inner, ctx, args)?;
            match v {
                DbValue::Int(i) => Ok(DbValue::Int(-i)),
                DbValue::Real(f) => Ok(DbValue::Real(-f)),
                DbValue::Text(ref s) => match parse_real_prefix(s) {
                    Some(f) => {
                        if let Some(i) = parse_int_prefix(s).filter(|_| fully_numeric(s, true)) {
                            Ok(DbValue::Int(-i))
                        } else {
                            Ok(DbValue::Real(-f))
                        }
                    }
                    None => Ok(DbValue::Int(0)),
                },
                _ => Ok(DbValue::Null),
            }
        }
        Expr::Unary(_, _) => unreachable!(),
        Expr::IsNull(inner, negated) => {
            let v = eval(db, inner, ctx, args)?;
            let is = v.is_null();
            Ok(DbValue::Int(if is != *negated { 1 } else { 0 }))
        }
        Expr::Like(value, pattern, negated) => {
            let v = eval(db, value, ctx, args)?;
            let pat = eval(db, pattern, ctx, args)?;
            let matched = match (v.as_text(), pat.as_text()) {
                (Some(text), Some(p)) => like_match(&p, &text),
                _ => false,
            };
            if v.is_null() || pat.is_null() {
                return Ok(DbValue::Null);
            }
            Ok(DbValue::Int(if matched != *negated { 1 } else { 0 }))
        }
        Expr::InList(value, items, negated) => {
            let v = eval(db, value, ctx, args)?;
            if v.is_null() {
                return Ok(DbValue::Null);
            }
            let mut found = false;
            for item in items {
                let iv = eval(db, item, ctx, args)?;
                // Column affinity of a compared column applies in
                // eval_binary; IN lists of literals get plain
                // equality, which is what app SQL relies on.
                if values_equal(&v, &iv) {
                    found = true;
                    break;
                }
            }
            Ok(DbValue::Int(if found != *negated { 1 } else { 0 }))
        }
        Expr::Between(value, lo, hi, negated) => {
            let v = eval(db, value, ctx, args)?;
            let lo = eval(db, lo, ctx, args)?;
            let hi = eval(db, hi, ctx, args)?;
            if v.is_null() || lo.is_null() || hi.is_null() {
                return Ok(DbValue::Null);
            }
            let inside = cmp_values(&v, &lo) != Ordering::Less
                && cmp_values(&v, &hi) != Ordering::Greater;
            Ok(DbValue::Int(if inside != *negated { 1 } else { 0 }))
        }
        Expr::Binary(op, l, r) => eval_binary(db, op, l, r, ctx, args),
        Expr::Func(name, fargs, _distinct) => eval_scalar_func(db, name, fargs, ctx, args),
        Expr::QuotedName(name) => {
            // SQLite's DQS rule: a double-quoted token that
            // names a column of the scanned table is a column
            // reference; anything else is a string literal.
            if let Some(idx) = ctx.table.column_index(name) {
                return Ok(ctx.row[idx].clone());
            }
            if name.eq_ignore_ascii_case("rowid")
                || name.eq_ignore_ascii_case("_rowid_")
                || name.eq_ignore_ascii_case("oid")
            {
                return Ok(DbValue::Int(ctx.rowid));
            }
            Ok(DbValue::Text(name.clone()))
        }
        Expr::Subquery(ast) => {
            let mut sub_args = take_subquery_args(ast, args)?;
            let (columns, rows) = run_select(db, ast, &mut sub_args)?;
            if columns.len() != 1 {
                return Err(format!(
                    "sub-select returns {} columns - expected 1",
                    columns.len()
                ));
            }
            Ok(rows
                .into_iter()
                .next()
                .and_then(|r| r.into_iter().next())
                .unwrap_or(DbValue::Null))
        }
        Expr::InSubquery(value, ast, negated) => {
            let v = eval(db, value, ctx, args)?;
            let mut sub_args = take_subquery_args(ast, args)?;
            let (_, rows) = run_select(db, ast, &mut sub_args)?;
            if rows.is_empty() {
                return Ok(DbValue::Int(if *negated { 1 } else { 0 }));
            }
            if v.is_null() {
                return Ok(DbValue::Null);
            }
            let mut saw_null = false;
            for row in &rows {
                let iv = row.first().cloned().unwrap_or(DbValue::Null);
                if iv.is_null() {
                    saw_null = true;
                } else if values_equal(&v, &iv) {
                    return Ok(DbValue::Int(if *negated { 0 } else { 1 }));
                }
            }
            if saw_null {
                return Ok(DbValue::Null);
            }
            Ok(DbValue::Int(if *negated { 1 } else { 0 }))
        }
        Expr::ExistsSubquery(ast) => {
            let mut sub_args = take_subquery_args(ast, args)?;
            let (_, rows) = run_select(db, ast, &mut sub_args)?;
            Ok(DbValue::Int(if rows.is_empty() { 0 } else { 1 }))
        }
        Expr::Star => Err("internal: * outside projection".to_string()),
    }
}

/// How many `?` parameters a parsed SELECT consumes, in the
/// engine's phase order (WHERE, GROUP BY, HAVING, projections,
/// ORDER BY, LIMIT/OFFSET) — the order `run_select` binds them.
fn select_param_count(ast: &SelectAst) -> usize {
    let mut n = ast.where_expr.as_ref().map(count_params).unwrap_or(0);
    n += ast.group_by.iter().map(count_params).sum::<usize>();
    n += ast.having.as_ref().map(count_params).unwrap_or(0);
    n += ast
        .projections
        .iter()
        .map(|pr| count_params(&pr.expr))
        .sum::<usize>();
    n += ast.order_by.iter().map(|(e, _)| count_params(e)).sum::<usize>();
    n += ast.limit_expr.as_ref().map(count_params).unwrap_or(0);
    n += ast.offset_expr.as_ref().map(count_params).unwrap_or(0);
    n
}

/// Pop the parameters belonging to a subquery off the caller's
/// queue. Subquery parameters bind at the point the subquery
/// expression is evaluated, in the subquery's own phase order —
/// exact for the shapes app SQL uses (parameters inside the
/// subquery's WHERE, or none); see the module docs.
fn take_subquery_args(
    ast: &SelectAst,
    args: &mut std::collections::VecDeque<DbValue>,
) -> SqlResult<std::collections::VecDeque<DbValue>> {
    let n = select_param_count(ast);
    let mut out = std::collections::VecDeque::with_capacity(n);
    for _ in 0..n {
        match args.pop_front() {
            Some(v) => out.push_back(v),
            None => return Err("wrong number of bind arguments".to_string()),
        }
    }
    Ok(out)
}

fn eval_binary(
    db: &Database,
    op: &str,
    l: &Expr,
    r: &Expr,
    ctx: &RowCtx,
    args: &mut std::collections::VecDeque<DbValue>,
) -> SqlResult<DbValue> {
    match op {
        "AND" => {
            let lv = eval(db, l, ctx, args)?;
            let rv = eval(db, r, ctx, args)?;
            return Ok(match (lv.is_null(), rv.is_null()) {
                (true, true) => DbValue::Null,
                (true, _) => {
                    if rv.truthy() {
                        DbValue::Null
                    } else {
                        DbValue::Int(0)
                    }
                }
                (_, true) => {
                    if lv.truthy() {
                        DbValue::Null
                    } else {
                        DbValue::Int(0)
                    }
                }
                _ => DbValue::Int(if lv.truthy() && rv.truthy() { 1 } else { 0 }),
            });
        }
        "OR" => {
            let lv = eval(db, l, ctx, args)?;
            let rv = eval(db, r, ctx, args)?;
            return Ok(match (lv.is_null(), rv.is_null()) {
                (true, true) => DbValue::Null,
                (true, _) => {
                    if rv.truthy() {
                        DbValue::Int(1)
                    } else {
                        DbValue::Null
                    }
                }
                (_, true) => {
                    if lv.truthy() {
                        DbValue::Int(1)
                    } else {
                        DbValue::Null
                    }
                }
                _ => DbValue::Int(if lv.truthy() || rv.truthy() { 1 } else { 0 }),
            });
        }
        _ => {}
    }
    let mut lv = eval(db, l, ctx, args)?;
    let mut rv = eval(db, r, ctx, args)?;
    // Column affinity: a comparison against a column coerces the
    // other operand with the column's affinity (SQLite's rule).
    if let Expr::Column(_, name) = l {
        if let Some(idx) = ctx.table.column_index(name) {
            rv = apply_affinity(ctx.table.columns[idx].affinity(), &rv);
        }
    }
    if let Expr::Column(_, name) = r {
        if let Some(idx) = ctx.table.column_index(name) {
            lv = apply_affinity(ctx.table.columns[idx].affinity(), &lv);
        }
    }
    match op {
        "=" | "==" => Ok(bool_val(!lv.is_null() && !rv.is_null() && values_equal(&lv, &rv))),
        "!=" | "<>" => Ok(bool_val(!lv.is_null() && !rv.is_null() && !values_equal(&lv, &rv))),
        "IS" => Ok(bool_val(values_equal(&lv, &rv) || (lv.is_null() && rv.is_null()))),
        "IS NOT" => Ok(bool_val(!(values_equal(&lv, &rv) || (lv.is_null() && rv.is_null())))),
        "<" => Ok(bool_val(!lv.is_null() && !rv.is_null() && cmp_values(&lv, &rv) == Ordering::Less)),
        "<=" => Ok(bool_val(
            !lv.is_null() && !rv.is_null() && cmp_values(&lv, &rv) != Ordering::Greater,
        )),
        ">" => Ok(bool_val(
            !lv.is_null() && !rv.is_null() && cmp_values(&lv, &rv) == Ordering::Greater,
        )),
        ">=" => Ok(bool_val(
            !lv.is_null() && !rv.is_null() && cmp_values(&lv, &rv) != Ordering::Less,
        )),
        "||" => {
            if lv.is_null() || rv.is_null() {
                return Ok(DbValue::Null);
            }
            // With a BLOB operand, SQLite concatenates raw
            // bytes (the other side in its text form) — the
            // `hex(randomblob(16) || id)` UUID-seeding idiom
            // depends on the bytes surviving. Keep the result a
            // Blob then; the byte content is exact even though
            // SQLite would tag the mixed result TEXT.
            if matches!(lv, DbValue::Blob(_)) || matches!(rv, DbValue::Blob(_)) {
                let mut bytes = value_bytes(&lv);
                bytes.extend_from_slice(&value_bytes(&rv));
                return Ok(DbValue::Blob(bytes));
            }
            let lt = lv.as_text().unwrap_or_default();
            let rt = rv.as_text().unwrap_or_default();
            Ok(DbValue::Text(format!("{lt}{rt}")))
        }
        "+" | "-" | "*" | "/" | "%" => {
            if lv.is_null() || rv.is_null() {
                return Ok(DbValue::Null);
            }
            Ok(arith(op, &lv, &rv))
        }
        _ => Err(format!("unsupported operator {op}")),
    }
}

fn bool_val(b: bool) -> DbValue {
    DbValue::Int(if b { 1 } else { 0 })
}

/// A value's byte form for `||` concatenation and `hex()`:
/// blobs give their raw bytes, everything else its text form.
fn value_bytes(v: &DbValue) -> Vec<u8> {
    match v {
        DbValue::Blob(b) => b.clone(),
        DbValue::Text(s) => s.as_bytes().to_vec(),
        other => other.as_text().unwrap_or_default().into_bytes(),
    }
}

fn arith(op: &str, l: &DbValue, r: &DbValue) -> DbValue {
    // Integer arithmetic stays integer unless a real intrudes;
    // division by zero yields NULL, as in SQLite.
    match (l, r) {
        (DbValue::Int(a), DbValue::Int(b)) => match op {
            "+" => DbValue::Int(a.wrapping_add(*b)),
            "-" => DbValue::Int(a.wrapping_sub(*b)),
            "*" => DbValue::Int(a.wrapping_mul(*b)),
            "/" => {
                if *b == 0 {
                    DbValue::Null
                } else {
                    DbValue::Int(a.wrapping_div(*b))
                }
            }
            "%" => {
                if *b == 0 {
                    DbValue::Null
                } else {
                    DbValue::Int(a.wrapping_rem(*b))
                }
            }
            _ => DbValue::Null,
        },
        _ => {
            let (Some(a), Some(b)) = (l.as_real(), r.as_real()) else {
                return DbValue::Null;
            };
            match op {
                "+" => DbValue::Real(a + b),
                "-" => DbValue::Real(a - b),
                "*" => DbValue::Real(a * b),
                "/" => {
                    if b == 0.0 {
                        DbValue::Null
                    } else {
                        DbValue::Real(a / b)
                    }
                }
                "%" => {
                    if b == 0.0 {
                        DbValue::Null
                    } else {
                        DbValue::Real(a % b)
                    }
                }
                _ => DbValue::Null,
            }
        }
    }
}

/// SQLite `LIKE`: `%` any run, `_` one char, ASCII
/// case-insensitive.
fn like_match(pattern: &str, text: &str) -> bool {
    fn inner(p: &[char], t: &[char]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        match p[0] {
            '%' => {
                for skip in 0..=t.len() {
                    if inner(&p[1..], &t[skip..]) {
                        return true;
                    }
                }
                false
            }
            '_' => !t.is_empty() && inner(&p[1..], &t[1..]),
            c => {
                !t.is_empty()
                    && c.eq_ignore_ascii_case(&t[0])
                    && inner(&p[1..], &t[1..])
            }
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    inner(&p, &t)
}

const AGGREGATES: [&str; 7] = [
    "COUNT", "SUM", "AVG", "MIN", "MAX", "TOTAL", "GROUP_CONCAT",
];

fn is_aggregate(e: &Expr) -> bool {
    match e {
        Expr::Func(name, _, _) => AGGREGATES.contains(&name.to_ascii_uppercase().as_str()),
        Expr::Binary(_, l, r) => is_aggregate(l) || is_aggregate(r),
        Expr::Unary(_, inner) => is_aggregate(inner),
        _ => false,
    }
}

fn eval_scalar_func(
    db: &Database,
    name: &str,
    fargs: &[Expr],
    ctx: &RowCtx,
    args: &mut std::collections::VecDeque<DbValue>,
) -> SqlResult<DbValue> {
    let upper = name.to_ascii_uppercase();
    if AGGREGATES.contains(&upper.as_str()) {
        return Err(format!("aggregate {name} used outside a query projection"));
    }
    let mut vals = Vec::with_capacity(fargs.len());
    for a in fargs {
        vals.push(eval(db, a, ctx, args)?);
    }
    let text = |i: usize| vals.get(i).and_then(|v| v.as_text());
    Ok(match upper.as_str() {
        "LENGTH" => match vals.first() {
            Some(DbValue::Text(s)) => DbValue::Int(s.chars().count() as i64),
            Some(DbValue::Blob(b)) => DbValue::Int(b.len() as i64),
            Some(DbValue::Null) | None => DbValue::Null,
            Some(v) => DbValue::Int(v.as_text().map(|s| s.chars().count() as i64).unwrap_or(0)),
        },
        "LOWER" => text(0).map(|s| DbValue::Text(s.to_lowercase())).unwrap_or(DbValue::Null),
        "UPPER" => text(0).map(|s| DbValue::Text(s.to_uppercase())).unwrap_or(DbValue::Null),
        "TRIM" => text(0).map(|s| DbValue::Text(s.trim().to_string())).unwrap_or(DbValue::Null),
        "LTRIM" => text(0)
            .map(|s| DbValue::Text(s.trim_start().to_string()))
            .unwrap_or(DbValue::Null),
        "RTRIM" => text(0)
            .map(|s| DbValue::Text(s.trim_end().to_string()))
            .unwrap_or(DbValue::Null),
        "REPLACE" => match (text(0), text(1), text(2)) {
            (Some(s), Some(from), Some(to)) => {
                if from.is_empty() {
                    DbValue::Text(s)
                } else {
                    DbValue::Text(s.replace(&from, &to))
                }
            }
            _ => DbValue::Null,
        },
        "SUBSTR" => {
            let Some(s) = text(0) else { return Ok(DbValue::Null) };
            let chars: Vec<char> = s.chars().collect();
            let start = vals.get(1).and_then(|v| v.as_int()).unwrap_or(1);
            // SQLite substr is 1-based; negative counts from the end.
            let begin = if start > 0 {
                (start - 1).max(0) as usize
            } else if start < 0 {
                chars.len().saturating_sub((-start) as usize)
            } else {
                0
            };
            let out: String = match vals.get(2) {
                Some(len_v) => {
                    let len = len_v.as_int().unwrap_or(0);
                    if len < 0 {
                        // Negative length: that many chars before begin.
                        let end = begin;
                        let start2 = end.saturating_sub((-len) as usize);
                        chars[start2..end.min(chars.len())].iter().collect()
                    } else {
                        chars.iter().skip(begin).take(len as usize).collect()
                    }
                }
                None => chars.iter().skip(begin).collect(),
            };
            DbValue::Text(out)
        }
        "INSTR" => match (text(0), text(1)) {
            (Some(s), Some(sub)) => {
                if sub.is_empty() {
                    DbValue::Int(1)
                } else {
                    match s.find(&sub) {
                        Some(byte) => {
                            DbValue::Int(s[..byte].chars().count() as i64 + 1)
                        }
                        None => DbValue::Int(0),
                    }
                }
            }
            _ => DbValue::Null,
        },
        "ABS" => match vals.first() {
            Some(DbValue::Int(i)) => DbValue::Int(i.abs()),
            Some(DbValue::Real(f)) => DbValue::Real(f.abs()),
            Some(DbValue::Text(s)) => parse_real_prefix(s)
                .map(|f| DbValue::Real(f.abs()))
                .unwrap_or(DbValue::Int(0)),
            _ => DbValue::Null,
        },
        "ROUND" => match vals.first().and_then(|v| v.as_real()) {
            Some(f) => {
                let digits = vals.get(1).and_then(|v| v.as_int()).unwrap_or(0) as i32;
                let m = 10f64.powi(digits);
                DbValue::Real((f * m).round() / m)
            }
            None => DbValue::Null,
        },
        "COALESCE" | "IFNULL" => vals
            .into_iter()
            .find(|v| !v.is_null())
            .unwrap_or(DbValue::Null),
        "NULLIF" => {
            let a = vals.first().cloned().unwrap_or(DbValue::Null);
            let b = vals.get(1).cloned().unwrap_or(DbValue::Null);
            if values_equal(&a, &b) {
                DbValue::Null
            } else {
                a
            }
        }
        "TYPEOF" => DbValue::Text(
            match vals.first() {
                Some(DbValue::Null) | None => "null",
                Some(DbValue::Int(_)) => "integer",
                Some(DbValue::Real(_)) => "real",
                Some(DbValue::Text(_)) => "text",
                Some(DbValue::Blob(_)) => "blob",
            }
            .to_string(),
        ),
        // hex(X): the uppercase hex of X's byte form (text is
        // its UTF-8 bytes; a number is its text form's bytes).
        // hex(NULL) is the empty string, as in SQLite.
        "HEX" => {
            let bytes: Vec<u8> = match vals.first() {
                Some(DbValue::Blob(b)) => b.clone(),
                Some(DbValue::Text(s)) => s.as_bytes().to_vec(),
                Some(DbValue::Null) | None => Vec::new(),
                Some(v) => v.as_text().unwrap_or_default().into_bytes(),
            };
            let mut out = String::with_capacity(bytes.len() * 2);
            for b in bytes {
                out.push_str(&format!("{b:02X}"));
            }
            DbValue::Text(out)
        }
        // randomblob(N): N pseudo-random bytes. The bytes only
        // feed app-level uniqueness (uhabits seeds row UUIDs
        // with `lower(hex(randomblob(16) || id))`, where the id
        // already disambiguates), so a xorshift PRNG seeded
        // from the clock and a call counter is sufficient.
        "RANDOMBLOB" => {
            let n = vals
                .first()
                .and_then(|v| v.as_int())
                .unwrap_or(0)
                .clamp(0, 1024 * 1024) as usize;
            DbValue::Blob(random_bytes(n))
        }
        "ZEROBLOB" => {
            let n = vals
                .first()
                .and_then(|v| v.as_int())
                .unwrap_or(0)
                .clamp(0, 1024 * 1024) as usize;
            DbValue::Blob(vec![0u8; n])
        }
        _ => return Err(format!("no such function: {name}")),
    })
}

/// Execute one SQL statement against `db`, with `?` parameters
/// bound from `args` in order. This is the engine's single entry
/// point; the Android API layer (`SQLiteDatabase.execSQL`,
/// `rawQuery`, `compileStatement`, …) funnels through it.
pub fn execute(db: &mut Database, sql: &str, args: &[DbValue]) -> SqlResult<SqlOutcome> {
    let toks = tokenize(sql)?;
    let mut p = Parser {
        toks,
        pos: 0,
        args: args.iter().cloned().collect(),
        sql: sql.to_string(),
    };
    let outcome = execute_stmt(db, &mut p)?;
    // Trailing semicolons are fine; trailing content is not.
    while p.eat_sym(';') {}
    if !matches!(p.peek(), Tok::Eof) {
        return Err(format!("multiple statements in one call are not supported: {sql}"));
    }
    Ok(outcome)
}

fn execute_stmt(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    if p.eat_kw("CREATE") {
        return exec_create(db, p);
    }
    if p.eat_kw("DROP") {
        if p.eat_kw("INDEX") {
            let if_exists = if p.eat_kw("IF") {
                p.expect_kw("EXISTS")?;
                true
            } else {
                false
            };
            let name = p.name()?;
            return match db
                .indexes
                .iter()
                .position(|(n, _)| n.eq_ignore_ascii_case(&name))
            {
                Some(i) => {
                    db.indexes.remove(i);
                    Ok(SqlOutcome::None)
                }
                None if if_exists => Ok(SqlOutcome::None),
                None => Err(format!("no such index: {name}")),
            };
        }
        p.expect_kw("TABLE")?;
        let if_exists = if p.eat_kw("IF") {
            p.expect_kw("EXISTS")?;
            true
        } else {
            false
        };
        let name = p.name()?;
        return match db.tables.iter().position(|t| t.name.eq_ignore_ascii_case(&name)) {
            Some(i) => {
                db.tables.remove(i);
                // A table's indexes die with it (SQLite rule;
                // migration chains recreate them afterwards).
                db.indexes.retain(|(_, t)| !t.eq_ignore_ascii_case(&name));
                Ok(SqlOutcome::None)
            }
            None if if_exists => Ok(SqlOutcome::None),
            None => Err(format!("no such table: {name}")),
        };
    }
    if p.eat_kw("INSERT") || p.is_kw("REPLACE") {
        return exec_insert(db, p);
    }
    if p.eat_kw("SELECT") || p.is_kw("WITH") {
        if p.is_kw("WITH") {
            return Err(format!("WITH/CTEs are not supported in: {}", p.sql));
        }
        return exec_select(db, p);
    }
    if p.eat_kw("UPDATE") {
        return exec_update(db, p);
    }
    if p.eat_kw("DELETE") {
        return exec_delete(db, p);
    }
    if p.eat_kw("PRAGMA") {
        return exec_pragma(db, p);
    }
    if p.eat_kw("BEGIN") {
        let _ = p.eat_kw("DEFERRED") || p.eat_kw("IMMEDIATE") || p.eat_kw("EXCLUSIVE");
        let _ = p.eat_kw("TRANSACTION");
        db.begin_transaction();
        return Ok(SqlOutcome::None);
    }
    if p.eat_kw("COMMIT") || p.eat_kw("END") {
        let _ = p.eat_kw("TRANSACTION");
        // COMMIT in SQLite commits the whole transaction.
        while db.in_transaction() {
            db.set_transaction_successful();
            db.end_transaction();
        }
        return Ok(SqlOutcome::None);
    }
    if p.eat_kw("ROLLBACK") {
        let _ = p.eat_kw("TRANSACTION");
        while db.in_transaction() {
            db.end_transaction();
        }
        return Ok(SqlOutcome::None);
    }
    if p.eat_kw("ALTER") {
        return exec_alter(db, p);
    }
    if p.is_kw("VACUUM") || p.is_kw("ATTACH") || p.is_kw("REINDEX") {
        let kw = match p.next() {
            Tok::Ident(s) => s,
            _ => unreachable!(),
        };
        return Err(format!("{kw} is not supported in: {}", p.sql));
    }
    Err(format!("unsupported SQL statement: {}", p.sql))
}

/// `ALTER TABLE` (fork milestone 19): the forms real schema
/// migrations use — `ADD COLUMN` (the workhorse of every
/// versioned migration chain) and `RENAME TO` / `RENAME
/// COLUMN` (the table-rebuild shuffle). `DROP COLUMN` and
/// constraint changes stay loudly unsupported.
fn exec_alter(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    p.expect_kw("TABLE")?;
    let name = p.name()?;
    if p.eat_kw("ADD") {
        let _ = p.eat_kw("COLUMN");
        let col = parse_column_def(p)?;
        if col.primary_key || col.unique {
            return Err(format!(
                "cannot add a PRIMARY KEY or UNIQUE column in: {}",
                p.sql
            ));
        }
        let tpos = db
            .tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&name))
            .ok_or_else(|| format!("no such table: {name}"))?;
        let table = &mut db.tables[tpos];
        if table
            .columns
            .iter()
            .any(|c| c.name.eq_ignore_ascii_case(&col.name))
        {
            return Err(format!("duplicate column name: {}", col.name));
        }
        // Existing rows read the column's default (SQLite back-
        // fills logically; materialising it is equivalent).
        let fill = if let Some(now) = col.default_now {
            DbValue::Text(now_text(now))
        } else {
            col.default.clone().unwrap_or(DbValue::Null)
        };
        if col.not_null && fill.is_null() && !table.rows.is_empty() {
            return Err(format!(
                "Cannot add a NOT NULL column with non-constant default: {}.{}",
                table.name, col.name
            ));
        }
        table.columns.push(col);
        for (_, row) in table.rows.iter_mut() {
            row.push(fill.clone());
        }
        return Ok(SqlOutcome::None);
    }
    if p.eat_kw("RENAME") {
        if p.eat_kw("TO") {
            let new_name = p.name()?;
            if db.table(&new_name).is_some() {
                return Err(format!("there is already a table named {new_name}"));
            }
            let table = db
                .table_mut(&name)
                .ok_or_else(|| format!("no such table: {name}"))?;
            table.name = new_name.clone();
            for (_, t) in db.indexes.iter_mut() {
                if t.eq_ignore_ascii_case(&name) {
                    *t = new_name.clone();
                }
            }
            return Ok(SqlOutcome::None);
        }
        let _ = p.eat_kw("COLUMN");
        let old = p.name()?;
        p.expect_kw("TO")?;
        let new_name = p.name()?;
        let table = db
            .table_mut(&name)
            .ok_or_else(|| format!("no such table: {name}"))?;
        let idx = table
            .column_index(&old)
            .ok_or_else(|| format!("no such column: {old}"))?;
        table.columns[idx].name = new_name;
        return Ok(SqlOutcome::None);
    }
    Err(format!("unsupported ALTER TABLE form in: {}", p.sql))
}

fn exec_create(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    if p.eat_kw("UNIQUE") || p.is_kw("INDEX") {
        p.expect_kw("INDEX")?;
        let if_not_exists = if p.eat_kw("IF") {
            p.expect_kw("NOT")?;
            p.expect_kw("EXISTS")?;
            true
        } else {
            false
        };
        let index_name = p.name()?;
        p.expect_kw("ON")?;
        let table_name = p.name()?;
        // The column list (plain columns, `expr` entries and
        // collations all live inside the parens).
        skip_parens(p)?;
        if p.eat_kw("WHERE") {
            // Partial index predicate: parsed, not modelled.
            let _ = parse_expr(p)?;
        }
        // Indexes do not change results in this engine (every
        // scan is a full scan anyway); only the namespace is
        // tracked, for DROP INDEX and duplicate-name errors.
        if db
            .indexes
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case(&index_name))
        {
            if !if_not_exists {
                return Err(format!("index {index_name} already exists"));
            }
        } else {
            db.indexes.push((index_name, table_name));
        }
        return Ok(SqlOutcome::None);
    }
    if p.is_kw("VIEW") || p.is_kw("TRIGGER") {
        return Err(format!("views/triggers are not supported in: {}", p.sql));
    }
    p.expect_kw("TABLE")?;
    let if_not_exists = if p.eat_kw("IF") {
        p.expect_kw("NOT")?;
        p.expect_kw("EXISTS")?;
        true
    } else {
        false
    };
    let name = p.name()?;
    if db.table(&name).is_some() {
        if if_not_exists {
            return Ok(SqlOutcome::None);
        }
        return Err(format!("table {name} already exists"));
    }
    p.expect_sym('(')?;
    let mut columns: Vec<Column> = Vec::new();
    let mut table_pk: Vec<String> = Vec::new();
    loop {
        if p.is_kw("PRIMARY") || p.is_kw("CONSTRAINT") || p.is_kw("FOREIGN") || p.is_kw("UNIQUE") {
            // Table-level constraint.
            if p.eat_kw("CONSTRAINT") {
                let _ = p.name()?; // constraint name
            }
            if p.eat_kw("PRIMARY") {
                p.expect_kw("KEY")?;
                p.expect_sym('(')?;
                loop {
                    table_pk.push(p.name()?);
                    let _ = p.eat_kw("ASC") || p.eat_kw("DESC");
                    if p.eat_sym(',') {
                        continue;
                    }
                    break;
                }
                p.expect_sym(')')?;
            } else if p.eat_kw("FOREIGN") {
                // FOREIGN KEY (cols) REFERENCES t (cols) [actions]:
                // parsed and skipped — referential actions are
                // not modelled (documented).
                skip_parens(p)?;
                p.expect_kw("REFERENCES")?;
                let _ = p.name()?;
                skip_parens(p)?;
                // Trailing ON DELETE/UPDATE clauses.
                while p.eat_kw("ON") {
                    let _ = p.eat_kw("DELETE") || p.eat_kw("UPDATE");
                    let _ = p.eat_kw("CASCADE")
                        || p.eat_kw("RESTRICT")
                        || p.eat_kw("SET")
                        || p.eat_kw("NO");
                    let _ = p.eat_kw("NULL") || p.eat_kw("DEFAULT") || p.eat_kw("ACTION");
                }
            } else if p.eat_kw("UNIQUE") {
                skip_parens(p)?;
            } else if p.eat_kw("CHECK") {
                skip_parens(p)?;
            } else {
                return Err(format!("unsupported table constraint in: {}", p.sql));
            }
        } else {
            columns.push(parse_column_def(p)?);
        }
        if p.eat_sym(',') {
            continue;
        }
        break;
    }
    p.expect_sym(')')?;
    for pk_name in &table_pk {
        if let Some(col) = columns
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(pk_name))
        {
            col.primary_key = true;
        }
    }
    db.tables.push(Table {
        name,
        columns,
        rows: Vec::new(),
        next_rowid: 1,
    });
    Ok(SqlOutcome::None)
}

/// Skip a balanced parenthesised group (the '(' is next).
fn skip_parens(p: &mut Parser) -> SqlResult<()> {
    p.expect_sym('(')?;
    let mut depth = 1;
    while depth > 0 {
        match p.next() {
            Tok::Sym('(') => depth += 1,
            Tok::Sym(')') => depth -= 1,
            Tok::Eof => return Err(format!("unbalanced parens in: {}", p.sql)),
            _ => {}
        }
    }
    Ok(())
}

fn parse_column_def(p: &mut Parser) -> SqlResult<Column> {
    let name = p.name()?;
    // Type name: a run of identifier tokens (and a parenthesised
    // size) up to the first constraint keyword.
    let mut type_parts: Vec<String> = Vec::new();
    loop {
        match p.peek().clone() {
            Tok::Ident(w) => {
                let u = w.to_ascii_uppercase();
                if matches!(
                    u.as_str(),
                    "PRIMARY" | "NOT" | "NULL" | "UNIQUE" | "DEFAULT" | "CHECK"
                        | "REFERENCES" | "COLLATE" | "GENERATED" | "AUTOINCREMENT"
                ) {
                    break;
                }
                type_parts.push(w);
                p.pos += 1;
            }
            Tok::Sym('(') => {
                // e.g. VARCHAR(10) — the size is decorative here.
                p.pos += 1;
                let mut inner = String::new();
                while !p.eat_sym(')') {
                    match p.next() {
                        Tok::Int(i) => inner.push_str(&i.to_string()),
                        Tok::Sym(',') => inner.push(','),
                        Tok::Eof => {
                            return Err(format!("unbalanced type size in: {}", p.sql))
                        }
                        _ => {}
                    }
                }
                if let Some(last) = type_parts.last_mut() {
                    *last = format!("{last}({inner})");
                }
            }
            _ => break,
        }
    }
    let mut col = Column {
        name,
        decl_type: type_parts.join(" "),
        primary_key: false,
        autoincrement: false,
        not_null: false,
        unique: false,
        default: None,
        default_now: None,
    };
    loop {
        if p.eat_kw("PRIMARY") {
            p.expect_kw("KEY")?;
            col.primary_key = true;
            let _ = p.eat_kw("ASC") || p.eat_kw("DESC");
            if p.eat_kw("AUTOINCREMENT") {
                col.autoincrement = true;
            }
            if p.eat_kw("ON") {
                p.expect_kw("CONFLICT")?;
                let _ = p.name()?;
            }
        } else if p.eat_kw("AUTOINCREMENT") {
            col.autoincrement = true;
        } else if p.eat_kw("NOT") {
            p.expect_kw("NULL")?;
            col.not_null = true;
        } else if p.eat_kw("NULL") {
            // explicit nullable
        } else if p.eat_kw("UNIQUE") {
            col.unique = true;
            if p.eat_kw("ON") {
                p.expect_kw("CONFLICT")?;
                let _ = p.name()?;
            }
        } else if p.eat_kw("DEFAULT") {
            match p.next() {
                Tok::Int(i) => col.default = Some(DbValue::Int(i)),
                Tok::Real(f) => col.default = Some(DbValue::Real(f)),
                Tok::Str(s) | Tok::DqStr(s) => col.default = Some(DbValue::Text(s)),
                Tok::Sym('-') => match p.next() {
                    Tok::Int(i) => col.default = Some(DbValue::Int(-i)),
                    Tok::Real(f) => col.default = Some(DbValue::Real(-f)),
                    t => return Err(format!("bad DEFAULT in: {} ({t:?})", p.sql)),
                },
                Tok::Sym('(') => {
                    // DEFAULT (expr): only literals are modelled.
                    let e = parse_expr(p)?;
                    p.expect_sym(')')?;
                    match e {
                        Expr::Literal(v) => col.default = Some(v),
                        _ => {
                            return Err(format!(
                                "non-literal DEFAULT is not supported in: {}",
                                p.sql
                            ))
                        }
                    }
                }
                Tok::Ident(w) => {
                    let u = w.to_ascii_uppercase();
                    match u.as_str() {
                        "NULL" => col.default = Some(DbValue::Null),
                        "TRUE" => col.default = Some(DbValue::Int(1)),
                        "FALSE" => col.default = Some(DbValue::Int(0)),
                        "CURRENT_TIMESTAMP" => col.default_now = Some("timestamp"),
                        "CURRENT_DATE" => col.default_now = Some("date"),
                        "CURRENT_TIME" => col.default_now = Some("time"),
                        _ => {
                            return Err(format!(
                                "unsupported DEFAULT {w} in: {}",
                                p.sql
                            ))
                        }
                    }
                }
                t => return Err(format!("bad DEFAULT token {t:?} in: {}", p.sql)),
            }
        } else if p.eat_kw("CHECK") {
            skip_parens(p)?;
        } else if p.eat_kw("REFERENCES") {
            let _ = p.name()?;
            if matches!(p.peek(), Tok::Sym('(')) {
                skip_parens(p)?;
            }
            while p.eat_kw("ON") {
                let _ = p.eat_kw("DELETE") || p.eat_kw("UPDATE");
                let _ = p.eat_kw("CASCADE") || p.eat_kw("RESTRICT") || p.eat_kw("SET") || p.eat_kw("NO");
                let _ = p.eat_kw("NULL") || p.eat_kw("DEFAULT") || p.eat_kw("ACTION");
            }
        } else if p.eat_kw("COLLATE") {
            let _ = p.name()?;
        } else if p.eat_kw("GENERATED") {
            return Err(format!("generated columns are not supported in: {}", p.sql));
        } else if p.eat_kw("ON") {
            p.expect_kw("CONFLICT")?;
            let _ = p.name()?;
        } else {
            break;
        }
    }
    Ok(col)
}

/// Pseudo-random bytes for `randomblob` (fork milestone 19):
/// a xorshift64* generator re-seeded per call from the wall
/// clock and a process-wide counter, so consecutive calls in
/// the same nanosecond still differ.
fn random_bytes(n: usize) -> Vec<u8> {
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let tick = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut state = nanos ^ tick.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491_4F6C_DD1D;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        // xorshift64*
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        let v = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.truncate(n);
    out
}

/// The current UTC timestamp in SQLite's `CURRENT_TIMESTAMP`
/// format. Falls back to the epoch on platforms without a clock
/// (the value only feeds `DEFAULT CURRENT_TIMESTAMP` columns).
fn now_text(kind: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Civil-from-days (Howard Hinnant's algorithm).
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    match kind {
        "date" => format!("{year:04}-{m:02}-{d:02}"),
        "time" => format!("{:02}:{:02}:{:02}", tod / 3600, (tod / 60) % 60, tod % 60),
        _ => format!(
            "{year:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
            tod / 3600,
            (tod / 60) % 60,
            tod % 60
        ),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Conflict {
    Abort,
    Ignore,
    Replace,
}

fn exec_insert(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    // The leading INSERT (or REPLACE) keyword was consumed by
    // the dispatcher.
    let mut conflict = Conflict::Abort;
    if p.eat_kw("REPLACE") {
        conflict = Conflict::Replace;
    } else {
        if p.eat_kw("OR") {
            if p.eat_kw("REPLACE") {
                conflict = Conflict::Replace;
            } else if p.eat_kw("IGNORE") {
                conflict = Conflict::Ignore;
            } else if p.eat_kw("FAIL") || p.eat_kw("ABORT") || p.eat_kw("ROLLBACK") {
                conflict = Conflict::Abort;
            } else {
                return Err(format!("unsupported conflict clause in: {}", p.sql));
            }
        }
    }
    p.expect_kw("INTO")?;
    let table_name = p.name()?;
    let tpos = db
        .tables
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(&table_name))
        .ok_or_else(|| format!("no such table: {table_name}"))?;
    // Column list.
    let mut col_names: Vec<String> = Vec::new();
    if p.eat_sym('(') {
        loop {
            col_names.push(p.name()?);
            if p.eat_sym(',') {
                continue;
            }
            break;
        }
        p.expect_sym(')')?;
    }
    if p.is_kw("SELECT") {
        // INSERT INTO t [(cols)] SELECT ... (fork milestone
        // 19): the table-rebuild migrations copy whole tables
        // this way (`insert into Repetitions select * from
        // RepetitionsBak`).
        p.eat_kw("SELECT");
        let ast = parse_select(p)?;
        let (_, rows) = run_select(db, &ast, &p.args)?;
        if col_names.is_empty() {
            col_names = db.tables[tpos]
                .columns
                .iter()
                .map(|c| c.name.clone())
                .collect();
        }
        let mut inserted = 0usize;
        let mut last_rowid = 0i64;
        for values in &rows {
            let row = {
                let table = &db.tables[tpos];
                materialize_row(table, &col_names, values)?
            };
            match insert_row(db, tpos, row, conflict)? {
                Some(rid) => {
                    inserted += 1;
                    last_rowid = rid;
                }
                None => { /* ignored by OR IGNORE */ }
            }
        }
        if inserted > 0 {
            db.last_rowid = last_rowid;
        }
        return Ok(SqlOutcome::Affected(inserted));
    }
    // Rows of value expressions.
    let mut value_rows: Vec<Vec<Expr>> = Vec::new();
    if p.eat_kw("VALUES") {
        loop {
            p.expect_sym('(')?;
            let mut row = Vec::new();
            if !p.eat_sym(')') {
                loop {
                    row.push(parse_expr(p)?);
                    if p.eat_sym(',') {
                        continue;
                    }
                    p.expect_sym(')')?;
                    break;
                }
            }
            value_rows.push(row);
            if p.eat_sym(',') {
                continue;
            }
            break;
        }
    } else if p.eat_kw("DEFAULT") {
        p.expect_kw("VALUES")?;
        value_rows.push(Vec::new());
        col_names = db.tables[tpos]
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect();
    } else {
        return Err(format!("expected VALUES in: {}", p.sql));
    }
    if col_names.is_empty() {
        col_names = db.tables[tpos]
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect();
    }
    let mut inserted = 0usize;
    let mut last_rowid = 0i64;
    for exprs in &value_rows {
        let table = &db.tables[tpos];
        if exprs.len() != col_names.len() {
            return Err(format!(
                "table {} has {} columns but {} values were supplied",
                table.name,
                col_names.len(),
                exprs.len()
            ));
        }
        // Evaluate against an empty row context (expressions in
        // VALUES may only use literals/params in practice).
        let empty_row: Vec<DbValue> = vec![DbValue::Null; table.columns.len()];
        let ctx = RowCtx {
            table,
            rowid: 0,
            row: &empty_row,
        };
        let mut values = Vec::with_capacity(exprs.len());
        for e in exprs {
            values.push(eval(db, e, &ctx, &mut p.args)?);
        }
        let row = materialize_row(table, &col_names, &values)?;
        match insert_row(db, tpos, row, conflict)? {
            Some(rid) => {
                inserted += 1;
                last_rowid = rid;
            }
            None => { /* ignored by OR IGNORE */ }
        }
    }
    if inserted > 0 {
        db.last_rowid = last_rowid;
    }
    Ok(SqlOutcome::Affected(inserted))
}

/// Build a stored row from target column names and supplied
/// values: columns not named take their defaults (or NULL),
/// named values are affinity-converted into their columns.
/// Shared by the VALUES path and `INSERT INTO ... SELECT`.
fn materialize_row(
    table: &Table,
    col_names: &[String],
    values: &[DbValue],
) -> SqlResult<Vec<DbValue>> {
    if values.len() != col_names.len() {
        return Err(format!(
            "table {} has {} columns but {} values were supplied",
            table.name,
            col_names.len(),
            values.len()
        ));
    }
    let mut row: Vec<DbValue> = table
        .columns
        .iter()
        .map(|c| {
            if let Some(now) = c.default_now {
                DbValue::Text(now_text(now))
            } else {
                c.default.clone().unwrap_or(DbValue::Null)
            }
        })
        .collect();
    for (i, name) in col_names.iter().enumerate() {
        let idx = table
            .column_index(name)
            .ok_or_else(|| format!("table {} has no column named {name}", table.name))?;
        row[idx] = apply_affinity(table.columns[idx].affinity(), &values[i]);
    }
    Ok(row)
}

/// Insert one fully-materialised row, enforcing NOT NULL and
/// UNIQUE/PRIMARY KEY constraints. Returns the rowid, or `None`
/// when an `OR IGNORE` conflict skipped the row.
fn insert_row(
    db: &mut Database,
    tpos: usize,
    mut row: Vec<DbValue>,
    conflict: Conflict,
) -> SqlResult<Option<i64>> {
    let table = &mut db.tables[tpos];
    // Rowid assignment: an INTEGER PRIMARY KEY column aliases it.
    let alias_idx = table.columns.iter().position(|c| c.is_rowid_alias());
    let mut rowid = table.next_rowid;
    if let Some(ai) = alias_idx {
        if row[ai].is_null() {
            row[ai] = DbValue::Int(rowid);
        } else if let Some(v) = row[ai].as_int() {
            rowid = v;
        }
    }
    // NOT NULL.
    for (i, col) in table.columns.iter().enumerate() {
        if col.not_null && row[i].is_null() {
            return match conflict {
                Conflict::Ignore => Ok(None),
                _ => Err(format!(
                    "NOT NULL constraint failed: {}.{} (code 1299)",
                    table.name, col.name
                )),
            };
        }
    }
    // UNIQUE / PRIMARY KEY.
    let unique_cols: Vec<usize> = table
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.unique || c.primary_key)
        .map(|(i, _)| i)
        .collect();
    let pk_cols: Vec<usize> = table
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.primary_key)
        .map(|(i, _)| i)
        .collect();
    // A multi-column PRIMARY KEY constrains the tuple; single
    // unique columns constrain individually.
    let mut conflict_rows: Vec<usize> = Vec::new();
    for (ri, (_, existing)) in table.rows.iter().enumerate() {
        let mut hit = false;
        if pk_cols.len() > 1 {
            hit = pk_cols
                .iter()
                .all(|&ci| !row[ci].is_null() && values_equal(&existing[ci], &row[ci]));
        }
        if !hit {
            for &ci in &unique_cols {
                if pk_cols.len() > 1 && pk_cols.contains(&ci) {
                    continue;
                }
                if !row[ci].is_null() && values_equal(&existing[ci], &row[ci]) {
                    hit = true;
                    break;
                }
            }
        }
        // Rowid alias duplicates are PK duplicates.
        if !hit {
            if let Some(ai) = alias_idx {
                if values_equal(&existing[ai], &row[ai]) {
                    hit = true;
                }
            }
        }
        if hit {
            conflict_rows.push(ri);
        }
    }
    if !conflict_rows.is_empty() {
        match conflict {
            Conflict::Ignore => return Ok(None),
            Conflict::Abort => {
                let col = table
                    .columns
                    .get(unique_cols.first().copied().unwrap_or(0))
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                return Err(format!(
                    "UNIQUE constraint failed: {}.{} (code 1555)",
                    table.name, col
                ));
            }
            Conflict::Replace => {
                let name = table.name.clone();
                let _ = name;
                for &ri in conflict_rows.iter().rev() {
                    table.rows.remove(ri);
                }
            }
        }
    }
    if rowid >= table.next_rowid {
        table.next_rowid = rowid + 1;
    }
    table.rows.push((rowid, row));
    Ok(Some(rowid))
}

#[derive(Debug, Clone, PartialEq)]
struct Projection {
    expr: Expr,
    name: String,
}

fn exec_select(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    let ast = parse_select(p)?;
    let (columns, rows) = run_select(db, &ast, &p.args)?;
    Ok(SqlOutcome::Query { columns, rows })
}

/// Parse a SELECT body (the `SELECT` keyword is already
/// consumed) into a `SelectAst` — no execution, so the result
/// can be embedded in an expression as a subquery.
fn parse_select(p: &mut Parser) -> SqlResult<SelectAst> {
    let distinct = p.eat_kw("DISTINCT");
    let _ = p.eat_kw("ALL");
    // Projection list.
    let mut projections: Vec<Projection> = Vec::new();
    loop {
        if p.eat_sym('*') {
            projections.push(Projection {
                expr: Expr::Star,
                name: "*".to_string(),
            });
        } else {
            let e = parse_expr(p)?;
            let mut name = expr_label(&e);
            if p.eat_kw("AS") {
                name = p.name()?;
            } else if let Tok::Ident(next) = p.peek().clone() {
                // Bare alias: `SELECT expr alias` — only when the
                // next token cannot continue the statement.
                let u = next.to_ascii_uppercase();
                if !matches!(
                    u.as_str(),
                    "FROM" | "WHERE" | "GROUP" | "ORDER" | "LIMIT" | "HAVING"
                ) {
                    name = next;
                    p.pos += 1;
                }
            }
            projections.push(Projection { expr: e, name });
        }
        if p.eat_sym(',') {
            continue;
        }
        break;
    }
    p.expect_kw("FROM")?;
    let table_name = p.name()?;
    // Optional table alias.
    if p.eat_kw("AS") {
        let _ = p.name()?;
    } else if let Tok::Ident(next) = p.peek().clone() {
        let u = next.to_ascii_uppercase();
        if !matches!(u.as_str(), "WHERE" | "GROUP" | "ORDER" | "LIMIT" | "HAVING" | "JOIN" | "LEFT" | "INNER" | "CROSS") {
            p.pos += 1;
        }
    }
    if p.is_kw("JOIN") || p.is_kw("LEFT") || p.is_kw("INNER") || p.is_kw("CROSS") {
        return Err(format!("JOINs are not supported in: {}", p.sql));
    }
    if p.eat_sym(',') {
        return Err(format!("multi-table FROM is not supported in: {}", p.sql));
    }
    let where_expr = if p.eat_kw("WHERE") {
        Some(parse_expr(p)?)
    } else {
        None
    };
    let mut group_by: Vec<Expr> = Vec::new();
    if p.eat_kw("GROUP") {
        p.expect_kw("BY")?;
        loop {
            group_by.push(parse_expr(p)?);
            if p.eat_sym(',') {
                continue;
            }
            break;
        }
    }
    let having = if p.eat_kw("HAVING") {
        Some(parse_expr(p)?)
    } else {
        None
    };
    let mut order_by: Vec<(Expr, bool)> = Vec::new(); // (expr, desc)
    if p.eat_kw("ORDER") {
        p.expect_kw("BY")?;
        loop {
            let e = parse_expr(p)?;
            let desc = if p.eat_kw("DESC") {
                true
            } else {
                let _ = p.eat_kw("ASC");
                false
            };
            order_by.push((e, desc));
            if p.eat_sym(',') {
                continue;
            }
            break;
        }
    }
    // LIMIT/OFFSET expressions are parsed now but evaluated
    // after the WHERE clause's parameters are accounted for —
    // `?` numbering is strictly left-to-right through the whole
    // statement.
    let mut limit_expr: Option<Expr> = None;
    let mut offset_expr: Option<Expr> = None;
    if p.eat_kw("LIMIT") {
        let first = parse_expr(p)?;
        if p.eat_sym(',') {
            // LIMIT offset, count
            offset_expr = Some(first);
            limit_expr = Some(parse_expr(p)?);
        } else {
            limit_expr = Some(first);
            if p.eat_kw("OFFSET") {
                offset_expr = Some(parse_expr(p)?);
            }
        }
    }

    Ok(SelectAst {
        distinct,
        projections,
        table_name,
        where_expr,
        group_by,
        having,
        order_by,
        limit_expr,
        offset_expr,
    })
}

/// Execute a parsed SELECT against `db`, binding `?` parameters
/// from `args_in` (the statement's queue at the point this
/// SELECT starts — subqueries receive the slice belonging to
/// them, see `take_subquery_args`). Returns the output column
/// names and rows.
fn run_select(
    db: &Database,
    ast: &SelectAst,
    args_in: &std::collections::VecDeque<DbValue>,
) -> SqlResult<(Vec<String>, Vec<Vec<DbValue>>)> {
    let distinct = ast.distinct;
    let projections = ast.projections.clone();
    let table_name = ast.table_name.clone();
    let where_expr = ast.where_expr.clone();
    let group_by = ast.group_by.clone();
    let having = ast.having.clone();
    let order_by = ast.order_by.clone();
    let limit_expr = ast.limit_expr.clone();
    let offset_expr = ast.offset_expr.clone();
    // The phase-shifted parameter queue (see the accounting
    // block below): phases pop from this base copy.
    let mut base_args = args_in.clone();

    let table = db
        .table(&table_name)
        .ok_or_else(|| format!("no such table: {table_name}"))?
        .clone();

    // Expand `*` against the table's columns.
    let mut projections_expanded: Vec<Projection> = Vec::new();
    for proj in &projections {
        if matches!(proj.expr, Expr::Star) {
            for col in &table.columns {
                projections_expanded.push(Projection {
                    expr: Expr::Column(None, col.name.clone()),
                    name: col.name.clone(),
                });
            }
        } else {
            projections_expanded.push(Projection {
                expr: proj.expr.clone(),
                name: proj.name.clone(),
            });
        }
    }
    let projections = projections_expanded;

    // Filter.
    let mut matched: Vec<(i64, Vec<DbValue>)> = Vec::new();
    for (rowid, row) in &table.rows {
        let ctx = RowCtx {
            table: &table,
            rowid: *rowid,
            row,
        };
        let keep = match &where_expr {
            Some(w) => {
                let mut args = base_args.clone();
                eval(db, w, &ctx, &mut args)?.truthy()
            }
            None => true,
        };
        if keep {
            matched.push((*rowid, row.clone()));
        }
    }
    // Parameter accounting. `?` numbering is strictly
    // left-to-right through the statement text (WHERE, GROUP BY,
    // HAVING, projections, ORDER BY, LIMIT). Each phase evaluates
    // on a clone of the post-WHERE queue shifted past the params
    // of every earlier phase, so a phase's first `?` binds the
    // right argument even though evaluation restarts per row.
    if let Some(w) = &where_expr {
        let n = count_params(w);
        for _ in 0..n {
            base_args.pop_front();
        }
    }
    let n_groupby: usize = group_by.iter().map(count_params).sum();
    let n_having: usize = having.as_ref().map(count_params).unwrap_or(0);
    let n_proj: usize = projections.iter().map(|pr| count_params(&pr.expr)).sum();
    let n_orderby: usize = order_by.iter().map(|(e, _)| count_params(e)).sum();
    let shifted = |skip: usize| -> std::collections::VecDeque<DbValue> {
        let mut q = base_args.clone();
        for _ in 0..skip {
            q.pop_front();
        }
        q
    };
    let mut limit: Option<i64> = None;
    let mut offset: i64 = 0;
    {
        let dummy = dummy_table();
        let empty: Vec<DbValue> = Vec::new();
        let ctx = RowCtx {
            table: &dummy,
            rowid: 0,
            row: &empty,
        };
        let base = n_groupby + n_having + n_proj + n_orderby;
        if let Some(e) = &offset_expr {
            let mut a = shifted(base);
            offset = eval(db, e, &ctx, &mut a)?.as_int().unwrap_or(0);
        }
        if let Some(e) = &limit_expr {
            let skip = base + offset_expr.as_ref().map(count_params).unwrap_or(0);
            let mut a = shifted(skip);
            limit = eval(db, e, &ctx, &mut a)?.as_int();
        }
    }

    let has_aggregates = projections.iter().any(|pr| is_aggregate(&pr.expr));
    let grouped = has_aggregates || !group_by.is_empty();

    // Each output row keeps a sort context: the source row (for
    // ORDER BY over non-projected columns) plus its output values.
    let mut out: Vec<(Vec<DbValue>, Option<(i64, Vec<DbValue>)>)> = Vec::new();
    if grouped {
        // Partition into groups, preserving first-seen order.
        let mut groups: Vec<(Vec<DbValue>, Vec<(i64, Vec<DbValue>)>)> = Vec::new();
        if group_by.is_empty() {
            groups.push((Vec::new(), matched.clone()));
        } else {
            for m in &matched {
                let ctx = RowCtx {
                    table: &table,
                    rowid: m.0,
                    row: &m.1,
                };
                let mut key = Vec::new();
                for g in &group_by {
                    let mut args = base_args.clone();
                    key.push(eval(db, g, &ctx, &mut args)?);
                }
                match groups.iter_mut().find(|(k, _)| {
                    k.len() == key.len()
                        && k.iter()
                            .zip(key.iter())
                            .all(|(a, b)| values_equal(a, b) || (a.is_null() && b.is_null()))
                }) {
                    Some((_, rows)) => rows.push(m.clone()),
                    None => groups.push((key, vec![m.clone()])),
                }
            }
        }
        for (_key, rows) in &groups {
            // HAVING evaluates over the group's first row with
            // aggregate access.
            if let Some(h) = &having {
                let keep =
                    eval_group_expr(db, h, &table, rows, &mut shifted(n_groupby))?.truthy();
                if !keep {
                    continue;
                }
            }
            let mut values = Vec::with_capacity(projections.len());
            let mut phase_args = shifted(n_groupby + n_having);
            for proj in &projections {
                values.push(eval_group_expr(db, &proj.expr, &table, rows, &mut phase_args)?);
            }
            out.push((values, rows.first().cloned()));
        }
    } else {
        for m in &matched {
            let ctx = RowCtx {
                table: &table,
                rowid: m.0,
                row: &m.1,
            };
            let mut values = Vec::with_capacity(projections.len());
            let mut phase_args = shifted(n_groupby + n_having);
            for proj in &projections {
                values.push(eval(db, &proj.expr, &ctx, &mut phase_args)?);
            }
            out.push((values, Some(m.clone())));
        }
    }

    if distinct {
        let mut seen: Vec<Vec<DbValue>> = Vec::new();
        out.retain(|(values, _)| {
            let dup = seen.iter().any(|s| {
                s.len() == values.len()
                    && s.iter()
                        .zip(values.iter())
                        .all(|(a, b)| values_equal(a, b) || (a.is_null() && b.is_null()))
            });
            if !dup {
                seen.push(values.clone());
            }
            !dup
        });
    }

    if !order_by.is_empty() {
        // Precompute sort keys.
        let mut keyed: Vec<(Vec<DbValue>, Vec<DbValue>, Option<(i64, Vec<DbValue>)>)> =
            Vec::with_capacity(out.len());
        for (values, src) in out {
            let mut keys = Vec::with_capacity(order_by.len());
            for (e, _desc) in &order_by {
                let key = match e {
                    // Ordinal: ORDER BY 1
                    Expr::Literal(DbValue::Int(n)) => {
                        let idx = (*n as usize).saturating_sub(1);
                        values.get(idx).cloned().unwrap_or(DbValue::Null)
                    }
                    // Alias or output column name.
                    Expr::Column(None, name) => {
                        if let Some(idx) = projections
                            .iter()
                            .position(|pr| pr.name.eq_ignore_ascii_case(name))
                        {
                            values[idx].clone()
                        } else if let Some((rowid, row)) = &src {
                            let ctx = RowCtx {
                                table: &table,
                                rowid: *rowid,
                                row,
                            };
                            eval(db, e, &ctx, &mut shifted(n_groupby + n_having + n_proj))?
                        } else {
                            DbValue::Null
                        }
                    }
                    _ => {
                        if let Some((rowid, row)) = &src {
                            let ctx = RowCtx {
                                table: &table,
                                rowid: *rowid,
                                row,
                            };
                            eval(db, e, &ctx, &mut shifted(n_groupby + n_having + n_proj))?
                        } else {
                            DbValue::Null
                        }
                    }
                };
                keys.push(key);
            }
            keyed.push((keys, values, src));
        }
        keyed.sort_by(|a, b| {
            for (i, (_, desc)) in order_by.iter().enumerate() {
                let ord = cmp_values(&a.0[i], &b.0[i]);
                let ord = if *desc { ord.reverse() } else { ord };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            Ordering::Equal
        });
        out = keyed
            .into_iter()
            .map(|(_, values, src)| (values, src))
            .collect();
    }

    let mut rows: Vec<Vec<DbValue>> = out.into_iter().map(|(values, _)| values).collect();
    if offset > 0 {
        rows = rows.into_iter().skip(offset as usize).collect();
    }
    if let Some(l) = limit {
        if l >= 0 {
            rows.truncate(l as usize);
        }
    }
    Ok((projections.iter().map(|pr| pr.name.clone()).collect(), rows))
}

fn dummy_table() -> Table {
    Table {
        name: String::new(),
        columns: Vec::new(),
        rows: Vec::new(),
        next_rowid: 1,
    }
}

fn count_params(e: &Expr) -> usize {
    match e {
        Expr::Param => 1,
        Expr::Literal(_) | Expr::Column(..) | Expr::Star | Expr::QuotedName(_) => 0,
        Expr::Unary(_, inner) => count_params(inner),
        Expr::Binary(_, l, r) => count_params(l) + count_params(r),
        Expr::IsNull(inner, _) => count_params(inner),
        Expr::Like(a, b, _) => count_params(a) + count_params(b),
        Expr::InList(v, items, _) => {
            count_params(v) + items.iter().map(count_params).sum::<usize>()
        }
        Expr::Between(v, lo, hi, _) => {
            count_params(v) + count_params(lo) + count_params(hi)
        }
        Expr::Func(_, args, _) => args.iter().map(count_params).sum(),
        Expr::Subquery(ast) | Expr::ExistsSubquery(ast) => select_param_count(ast),
        Expr::InSubquery(v, ast, _) => count_params(v) + select_param_count(ast),
    }
}

/// A human label for a projected expression (SQLite uses the
/// source text; a column keeps its name, and a function call is
/// labelled with its reconstructed call text, e.g. `count(*)`).
fn expr_label(e: &Expr) -> String {
    match e {
        Expr::Column(_, name) => name.clone(),
        Expr::Func(name, args, distinct) => {
            let inner: Vec<String> = args.iter().map(expr_label_text).collect();
            format!(
                "{}({}{})",
                name.to_ascii_lowercase(),
                if *distinct { "distinct " } else { "" },
                inner.join(", ")
            )
        }
        _ => "expr".to_string(),
    }
}

/// Render an expression back to SQL-ish text for column labels.
fn expr_label_text(e: &Expr) -> String {
    match e {
        Expr::Star => "*".to_string(),
        Expr::Column(_, name) => name.clone(),
        Expr::Literal(v) => match v {
            DbValue::Null => "NULL".to_string(),
            DbValue::Int(i) => i.to_string(),
            DbValue::Real(f) => format!("{f}"),
            DbValue::Text(s) => format!("'{s}'"),
            DbValue::Blob(b) => format!("X'{}'", b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
        },
        Expr::Param => "?".to_string(),
        other => expr_label(other),
    }
}

/// Evaluate an expression in a group context: aggregates consume
/// the whole group; plain column refs read the group's first row
/// (SQLite's bare-column rule).
fn eval_group_expr(
    db: &Database,
    e: &Expr,
    table: &Table,
    rows: &[(i64, Vec<DbValue>)],
    args: &mut std::collections::VecDeque<DbValue>,
) -> SqlResult<DbValue> {
    if let Expr::Func(name, fargs, distinct) = e {
        let upper = name.to_ascii_uppercase();
        if AGGREGATES.contains(&upper.as_str()) {
            return eval_aggregate(db, &upper, fargs, *distinct, table, rows, args);
        }
    }
    match e {
        Expr::Binary(op, l, r) => {
            if is_aggregate(l) || is_aggregate(r) {
                // Evaluate both sides in group context, then
                // combine with a scalar context over the first row.
                let lv = eval_group_expr(db, l, table, rows, args)?;
                let rv = eval_group_expr(db, r, table, rows, args)?;
                let (rowid, row) = first_row(table, rows);
                let ctx = RowCtx {
                    table,
                    rowid,
                    row: &row,
                };
                let lit_l = Expr::Literal(lv);
                let lit_r = Expr::Literal(rv);
                return eval_binary(db, op, &lit_l, &lit_r, &ctx, args);
            }
            let (rowid, row) = first_row(table, rows);
            let ctx = RowCtx {
                table,
                rowid,
                row: &row,
            };
            eval(db, e, &ctx, args)
        }
        Expr::Unary(op, inner) => {
            if is_aggregate(inner) {
                let v = eval_group_expr(db, inner, table, rows, args)?;
                let (rowid, row) = first_row(table, rows);
                let ctx = RowCtx {
                    table,
                    rowid,
                    row: &row,
                };
                return eval(db, &Expr::Unary(op, Box::new(Expr::Literal(v))), &ctx, args);
            }
            let (rowid, row) = first_row(table, rows);
            let ctx = RowCtx {
                table,
                rowid,
                row: &row,
            };
            eval(db, e, &ctx, args)
        }
        _ => {
            let (rowid, row) = first_row(table, rows);
            let ctx = RowCtx {
                table,
                rowid,
                row: &row,
            };
            eval(db, e, &ctx, args)
        }
    }
}

/// The group's representative row for bare-column reads: the
/// first row, or an all-NULL row of the right width for an empty
/// group (an aggregate over no rows still reads its columns).
fn first_row(table: &Table, rows: &[(i64, Vec<DbValue>)]) -> (i64, Vec<DbValue>) {
    match rows.first() {
        Some((rowid, row)) => (*rowid, row.clone()),
        None => (0, vec![DbValue::Null; table.columns.len()]),
    }
}

fn eval_aggregate(
    db: &Database,
    name: &str,
    fargs: &[Expr],
    distinct: bool,
    table: &Table,
    rows: &[(i64, Vec<DbValue>)],
    args: &mut std::collections::VecDeque<DbValue>,
) -> SqlResult<DbValue> {
    let arg = fargs.first().cloned().unwrap_or(Expr::Star);
    let mut values: Vec<DbValue> = Vec::new();
    for (rowid, row) in rows {
        let ctx = RowCtx { table, rowid: *rowid, row };
        let mut a = args.clone();
        let v = if matches!(arg, Expr::Star) {
            DbValue::Int(1) // marker; COUNT(*) counts rows
        } else {
            eval(db, &arg, &ctx, &mut a)?
        };
        values.push(v);
    }
    // The per-row evaluations above ran on clones; advance the
    // caller's queue past this aggregate's own parameters so a
    // following projection binds the right arguments.
    for fa in fargs {
        let n = count_params(fa);
        for _ in 0..n {
            args.pop_front();
        }
    }
    if distinct {
        let mut seen: Vec<DbValue> = Vec::new();
        values.retain(|v| {
            if seen.iter().any(|s| values_equal(s, v)) {
                false
            } else {
                seen.push(v.clone());
                true
            }
        });
    }
    Ok(match name {
        "COUNT" => {
            if matches!(arg, Expr::Star) {
                DbValue::Int(rows.len() as i64)
            } else {
                DbValue::Int(values.iter().filter(|v| !v.is_null()).count() as i64)
            }
        }
        "SUM" | "TOTAL" => {
            let mut isum: i64 = 0;
            let mut fsum: f64 = 0.0;
            let mut any = false;
            let mut all_int = true;
            for v in &values {
                match v {
                    DbValue::Int(i) => {
                        isum = isum.wrapping_add(*i);
                        fsum += *i as f64;
                        any = true;
                    }
                    DbValue::Real(f) => {
                        fsum += f;
                        all_int = false;
                        any = true;
                    }
                    DbValue::Text(s) => {
                        if let Some(f) = parse_real_prefix(s) {
                            fsum += f;
                            all_int = false;
                            any = true;
                        }
                    }
                    _ => {}
                }
            }
            if !any {
                if name == "TOTAL" {
                    DbValue::Real(0.0)
                } else {
                    DbValue::Null
                }
            } else if all_int && name == "SUM" {
                DbValue::Int(isum)
            } else {
                DbValue::Real(fsum)
            }
        }
        "AVG" => {
            let mut sum = 0.0f64;
            let mut n = 0i64;
            for v in &values {
                if let Some(f) = v.as_real() {
                    sum += f;
                    n += 1;
                }
            }
            if n == 0 {
                DbValue::Null
            } else {
                DbValue::Real(sum / n as f64)
            }
        }
        "MIN" => values
            .iter()
            .filter(|v| !v.is_null())
            .min_by(|a, b| cmp_values(a, b))
            .cloned()
            .unwrap_or(DbValue::Null),
        "MAX" => values
            .iter()
            .filter(|v| !v.is_null())
            .max_by(|a, b| cmp_values(a, b))
            .cloned()
            .unwrap_or(DbValue::Null),
        "GROUP_CONCAT" => {
            // The separator is a constant expression; evaluate it
            // over the group's first row.
            let sep = match fargs.get(1) {
                Some(sep_expr) => {
                    let (rowid, row) = first_row(table, rows);
                    let ctx = RowCtx {
                        table,
                        rowid,
                        row: &row,
                    };
                    let mut a = args.clone();
                    eval(db, sep_expr, &ctx, &mut a)?
                        .as_text()
                        .unwrap_or_else(|| ",".to_string())
                }
                None => ",".to_string(),
            };
            let parts: Vec<String> = values
                .iter()
                .filter_map(|v| v.as_text())
                .collect();
            if parts.is_empty() {
                DbValue::Null
            } else {
                DbValue::Text(parts.join(&sep))
            }
        }
        _ => return Err(format!("unsupported aggregate {name}")),
    })
}

fn exec_update(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    // UPDATE [OR conflict] table SET col = expr, ... [WHERE ...]
    if p.eat_kw("OR") {
        // OR REPLACE on UPDATE replaces conflicting rows; the
        // common app form is plain UPDATE. Accept the clause and
        // treat conflicts as errors (documented).
        let _ = p.eat_kw("REPLACE") || p.eat_kw("IGNORE") || p.eat_kw("ABORT") || p.eat_kw("FAIL") || p.eat_kw("ROLLBACK");
    }
    let table_name = p.name()?;
    p.expect_kw("SET")?;
    let mut assignments: Vec<(String, Expr)> = Vec::new();
    loop {
        let col = p.name()?;
        match p.next() {
            Tok::Op("=") => {}
            t => return Err(format!("expected = in SET, found {t:?} in: {}", p.sql)),
        }
        let e = parse_expr(p)?;
        assignments.push((col, e));
        if p.eat_sym(',') {
            continue;
        }
        break;
    }
    let where_expr = if p.eat_kw("WHERE") {
        Some(parse_expr(p)?)
    } else {
        None
    };
    if p.is_kw("ORDER") || p.is_kw("LIMIT") {
        return Err(format!("UPDATE with ORDER BY/LIMIT is not supported in: {}", p.sql));
    }
    let tpos = db
        .tables
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(&table_name))
        .ok_or_else(|| format!("no such table: {table_name}"))?;
    let table = db.tables[tpos].clone();
    let mut changed = 0usize;
    let mut new_rows: Vec<(i64, Vec<DbValue>)> = Vec::with_capacity(table.rows.len());
    for (rowid, row) in &table.rows {
        let ctx = RowCtx { table: &table, rowid: *rowid, row };
        // Bind parameters are consumed in textual order: the
        // SET expressions first, then the WHERE clause. Evaluate
        // the assignments first so the queue lines up (assignment
        // evaluation is side-effect free, so computing it for
        // rows the WHERE clause then rejects is harmless).
        let mut args = p.args.clone();
        let mut updated = row.clone();
        for (col_name, expr) in &assignments {
            let idx = table
                .column_index(col_name)
                .ok_or_else(|| format!("no such column: {col_name}"))?;
            let v = eval(db, expr, &ctx, &mut args)?;
            updated[idx] = apply_affinity(table.columns[idx].affinity(), &v);
        }
        let keep = match &where_expr {
            Some(w) => eval(db, w, &ctx, &mut args)?.truthy(),
            None => true,
        };
        if !keep {
            new_rows.push((*rowid, row.clone()));
            continue;
        }
        // NOT NULL enforcement on update.
        for (i, col) in table.columns.iter().enumerate() {
            if col.not_null && updated[i].is_null() {
                return Err(format!(
                    "NOT NULL constraint failed: {}.{} (code 1299)",
                    table.name, col.name
                ));
            }
        }
        changed += 1;
        new_rows.push((*rowid, updated));
    }
    db.tables[tpos].rows = new_rows;
    Ok(SqlOutcome::Affected(changed))
}

fn exec_delete(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    p.expect_kw("FROM")?;
    let table_name = p.name()?;
    let where_expr = if p.eat_kw("WHERE") {
        Some(parse_expr(p)?)
    } else {
        None
    };
    if p.is_kw("ORDER") || p.is_kw("LIMIT") {
        return Err(format!("DELETE with ORDER BY/LIMIT is not supported in: {}", p.sql));
    }
    let tpos = db
        .tables
        .iter()
        .position(|t| t.name.eq_ignore_ascii_case(&table_name))
        .ok_or_else(|| format!("no such table: {table_name}"))?;
    let table = db.tables[tpos].clone();
    let mut kept: Vec<(i64, Vec<DbValue>)> = Vec::new();
    let mut deleted = 0usize;
    for (rowid, row) in &table.rows {
        let ctx = RowCtx { table: &table, rowid: *rowid, row };
        let mut args = p.args.clone();
        let hit = match &where_expr {
            Some(w) => eval(db, w, &ctx, &mut args)?.truthy(),
            None => true,
        };
        if hit {
            deleted += 1;
        } else {
            kept.push((*rowid, row.clone()));
        }
    }
    db.tables[tpos].rows = kept;
    Ok(SqlOutcome::Affected(deleted))
}

fn exec_pragma(db: &mut Database, p: &mut Parser) -> SqlResult<SqlOutcome> {
    let name = p.name()?;
    if name.eq_ignore_ascii_case("user_version") {
        if matches!(p.peek(), Tok::Op("=")) {
            p.pos += 1;
            match p.next() {
                Tok::Int(i) => {
                    db.version = i as i32;
                    return Ok(SqlOutcome::None);
                }
                t => return Err(format!("bad user_version value {t:?} in: {}", p.sql)),
            }
        }
        return Ok(SqlOutcome::Query {
            columns: vec!["user_version".to_string()],
            rows: vec![vec![DbValue::Int(db.version as i64)]],
        });
    }
    if name.eq_ignore_ascii_case("table_info") {
        p.expect_sym('(')?;
        let tname = match p.next() {
            Tok::Ident(s) | Tok::Str(s) => s,
            t => return Err(format!("bad table_info argument {t:?} in: {}", p.sql)),
        };
        p.expect_sym(')')?;
        let rows = match db.table(&tname) {
            Some(t) => t
                .columns
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    vec![
                        DbValue::Int(i as i64),
                        DbValue::Text(c.name.clone()),
                        DbValue::Text(c.decl_type.clone()),
                        DbValue::Int(if c.not_null { 1 } else { 0 }),
                        c.default.clone().unwrap_or(DbValue::Null),
                        DbValue::Int(if c.primary_key { 1 } else { 0 }),
                    ]
                })
                .collect(),
            None => Vec::new(),
        };
        return Ok(SqlOutcome::Query {
            columns: ["cid", "name", "type", "notnull", "dflt_value", "pk"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            rows,
        });
    }
    // Other pragmas (journal_mode, foreign_keys, synchronous, …)
    // configure machinery this engine does not have; reading one
    // yields no rows and writing one is a no-op, which is the
    // observable behaviour apps branch on (documented).
    if matches!(p.peek(), Tok::Op("=")) {
        p.pos += 1;
        let _ = p.next();
    }
    Ok(SqlOutcome::Query {
        columns: vec![name],
        rows: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(db: &mut Database, sql: &str) -> SqlOutcome {
        execute(db, sql, &[]).unwrap_or_else(|e| panic!("{sql} -> {e}"))
    }
    fn run_args(db: &mut Database, sql: &str, args: &[DbValue]) -> SqlOutcome {
        execute(db, sql, args).unwrap_or_else(|e| panic!("{sql} -> {e}"))
    }
    fn query(db: &mut Database, sql: &str) -> Vec<Vec<DbValue>> {
        match run(db, sql) {
            SqlOutcome::Query { rows, .. } => rows,
            other => panic!("{sql} -> {other:?}"),
        }
    }
    fn text(v: &DbValue) -> String {
        v.as_text().unwrap_or_else(|| format!("{v:?}"))
    }

    fn notes_db() -> Database {
        let mut db = Database::new();
        run(
            &mut db,
            "CREATE TABLE notes (_id INTEGER PRIMARY KEY AUTOINCREMENT, \
             title TEXT NOT NULL, body TEXT, prio INTEGER DEFAULT 1, \
             created INTEGER)",
        );
        run(
            &mut db,
            "INSERT INTO notes (title, body, prio, created) VALUES \
             ('shopping', 'milk and eggs', 2, 100), \
             ('todo', 'write tests', 1, 200), \
             ('idea', NULL, 3, 300)",
        );
        db
    }

    #[test]
    fn create_insert_select_star() {
        let mut db = notes_db();
        let rows = query(&mut db, "SELECT * FROM notes ORDER BY _id");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][0], DbValue::Int(1)); // autoincrement rowid
        assert_eq!(rows[0][1], DbValue::Text("shopping".into()));
        assert_eq!(rows[2][2], DbValue::Null);
        // Column names come back in declaration order.
        match run(&mut db, "SELECT * FROM notes") {
            SqlOutcome::Query { columns, .. } => {
                assert_eq!(columns, vec!["_id", "title", "body", "prio", "created"]);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn where_params_and_operators() {
        let mut db = notes_db();
        let rows = match run_args(
            &mut db,
            "SELECT title FROM notes WHERE prio >= ? AND title != ? ORDER BY prio DESC",
            &[DbValue::Int(2), DbValue::Text("todo".into())],
        ) {
            SqlOutcome::Query { rows, .. } => rows,
            other => panic!("{other:?}"),
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(text(&rows[0][0]), "idea");
        assert_eq!(text(&rows[1][0]), "shopping");
        // IS NULL / LIKE / IN / BETWEEN
        assert_eq!(query(&mut db, "SELECT title FROM notes WHERE body IS NULL").len(), 1);
        assert_eq!(query(&mut db, "SELECT title FROM notes WHERE title LIKE 'shop%'").len(), 1);
        assert_eq!(query(&mut db, "SELECT title FROM notes WHERE title LIKE 'SHOP%'").len(), 1);
        assert_eq!(
            query(&mut db, "SELECT title FROM notes WHERE prio IN (1, 3)").len(),
            2
        );
        assert_eq!(
            query(&mut db, "SELECT title FROM notes WHERE created BETWEEN 150 AND 350").len(),
            2
        );
    }

    #[test]
    fn update_delete_counts() {
        let mut db = notes_db();
        assert_eq!(
            run(&mut db, "UPDATE notes SET prio = prio + 10 WHERE title = 'todo'"),
            SqlOutcome::Affected(1)
        );
        assert_eq!(
            query(&mut db, "SELECT prio FROM notes WHERE title = 'todo'")[0][0],
            DbValue::Int(11)
        );
        assert_eq!(
            run(&mut db, "DELETE FROM notes WHERE prio > 5"),
            SqlOutcome::Affected(1)
        );
        assert_eq!(query(&mut db, "SELECT COUNT(*) FROM notes")[0][0], DbValue::Int(2));
        // Bind parameters bind in textual order — SET before
        // WHERE (the Android `SQLiteDatabase.update` shape). A
        // swapped queue silently matched zero rows before the
        // milestone-19 fix.
        let mut db = notes_db();
        let out = execute(
            &mut db,
            "UPDATE notes SET prio = ? WHERE title = ?",
            &[DbValue::Int(42), DbValue::Text("todo".to_string())],
        )
        .unwrap();
        assert_eq!(out, SqlOutcome::Affected(1));
        assert_eq!(
            query(&mut db, "SELECT prio FROM notes WHERE title = 'todo'")[0][0],
            DbValue::Int(42)
        );
    }

    #[test]
    fn aggregates_and_group_by() {
        let mut db = notes_db();
        let rows = query(&mut db, "SELECT COUNT(*), SUM(prio), MAX(created) FROM notes");
        assert_eq!(rows[0], vec![DbValue::Int(3), DbValue::Int(6), DbValue::Int(300)]);
        run(
            &mut db,
            "INSERT INTO notes (title, prio, created) VALUES ('todo', 5, 400)",
        );
        let rows = query(
            &mut db,
            "SELECT title, COUNT(*) AS n FROM notes GROUP BY title HAVING COUNT(*) > 1 ORDER BY title",
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0], vec![DbValue::Text("todo".into()), DbValue::Int(2)]);
        // COUNT via projection on an empty match is 0, not NULL.
        let rows = query(&mut db, "SELECT COUNT(*) FROM notes WHERE prio > 99");
        assert_eq!(rows[0][0], DbValue::Int(0));
    }

    #[test]
    fn constraints_enforced() {
        let mut db = Database::new();
        run(
            &mut db,
            "CREATE TABLE t (id INTEGER PRIMARY KEY, email TEXT UNIQUE, req TEXT NOT NULL)",
        );
        run(&mut db, "INSERT INTO t VALUES (1, 'a@x', 'r')");
        let err = execute(&mut db, "INSERT INTO t VALUES (1, 'b@x', 'r')", &[]).unwrap_err();
        assert!(err.contains("UNIQUE constraint failed"), "{err}");
        let err = execute(&mut db, "INSERT INTO t VALUES (2, 'a@x', 'r')", &[]).unwrap_err();
        assert!(err.contains("UNIQUE constraint failed"), "{err}");
        let err = execute(&mut db, "INSERT INTO t VALUES (3, 'c@x', NULL)", &[]).unwrap_err();
        assert!(err.contains("NOT NULL constraint failed"), "{err}");
        // OR IGNORE skips; OR REPLACE replaces.
        assert_eq!(
            run(&mut db, "INSERT OR IGNORE INTO t VALUES (1, 'z@x', 'r')"),
            SqlOutcome::Affected(0)
        );
        assert_eq!(
            run(&mut db, "INSERT OR REPLACE INTO t VALUES (1, 'z@x', 'r2')"),
            SqlOutcome::Affected(1)
        );
        assert_eq!(
            query(&mut db, "SELECT email FROM t WHERE id = 1")[0][0],
            DbValue::Text("z@x".into())
        );
    }

    #[test]
    fn affinity_and_types() {
        let mut db = Database::new();
        run(&mut db, "CREATE TABLE t (n INTEGER, s TEXT, r REAL)");
        run(&mut db, "INSERT INTO t VALUES ('42', 7, 3)");
        let rows = query(&mut db, "SELECT n, s, r FROM t");
        assert_eq!(rows[0][0], DbValue::Int(42)); // text '42' -> int affinity
        assert_eq!(rows[0][1], DbValue::Text("7".into())); // int 7 -> text affinity
        assert_eq!(rows[0][2], DbValue::Real(3.0));
        // Comparison against the column coerces the literal.
        assert_eq!(query(&mut db, "SELECT n FROM t WHERE n = '42'").len(), 1);
    }

    #[test]
    fn transactions_roll_back() {
        let mut db = notes_db();
        db.begin_transaction();
        run(&mut db, "DELETE FROM notes");
        assert_eq!(query(&mut db, "SELECT COUNT(*) FROM notes")[0][0], DbValue::Int(0));
        db.end_transaction(); // not marked successful -> rollback
        assert_eq!(query(&mut db, "SELECT COUNT(*) FROM notes")[0][0], DbValue::Int(3));
        db.begin_transaction();
        run(&mut db, "DELETE FROM notes WHERE _id = 1");
        db.set_transaction_successful();
        db.end_transaction();
        assert_eq!(query(&mut db, "SELECT COUNT(*) FROM notes")[0][0], DbValue::Int(2));
    }

    #[test]
    fn limit_offset_and_functions() {
        let mut db = notes_db();
        let rows = query(&mut db, "SELECT title FROM notes ORDER BY created LIMIT 1 OFFSET 1");
        assert_eq!(rows.len(), 1);
        assert_eq!(text(&rows[0][0]), "todo");
        let rows = query(
            &mut db,
            "SELECT upper(title), length(title), substr(title, 1, 4) FROM notes WHERE _id = 1",
        );
        assert_eq!(
            rows[0],
            vec![
                DbValue::Text("SHOPPING".into()),
                DbValue::Int(8),
                DbValue::Text("shop".into())
            ]
        );
        let rows = query(&mut db, "SELECT title || '!' FROM notes WHERE _id = 2");
        assert_eq!(rows[0][0], DbValue::Text("todo!".into()));
        let rows = query(&mut db, "SELECT DISTINCT prio FROM notes ORDER BY prio");
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn pragma_user_version_roundtrip() {
        let mut db = Database::new();
        assert_eq!(query(&mut db, "PRAGMA user_version")[0][0], DbValue::Int(0));
        run(&mut db, "PRAGMA user_version = 7");
        assert_eq!(db.version, 7);
        assert_eq!(query(&mut db, "PRAGMA user_version")[0][0], DbValue::Int(7));
    }

    #[test]
    fn unsupported_constructs_fail_loudly() {
        let mut db = notes_db();
        for sql in [
            "SELECT * FROM notes JOIN other ON 1 = 1",
            "SELECT CASE WHEN 1 THEN 2 END FROM notes",
            "SELECT CAST(prio AS TEXT) FROM notes",
            "CREATE VIEW v AS SELECT * FROM notes",
            "WITH x AS (SELECT 1) SELECT * FROM x",
        ] {
            let err = execute(&mut db, sql, &[]).unwrap_err();
            assert!(err.contains("not supported"), "{sql} -> {err}");
        }
        let err = execute(&mut db, "SELECT * FROM missing", &[]).unwrap_err();
        assert!(err.contains("no such table"), "{err}");
        let err = execute(&mut db, "SELECT nope FROM notes", &[]).unwrap_err();
        assert!(err.contains("no such column"), "{err}");
    }

    /// The milestone-19 extension set, driven by uhabits' real
    /// migration chain: ALTER ADD COLUMN / RENAME, subqueries,
    /// INSERT INTO ... SELECT, index bookkeeping, hex/randomblob
    /// and double-quoted string literals.
    #[test]
    fn migration_chain_constructs() {
        let mut db = Database::new();
        run(
            &mut db,
            "CREATE TABLE Habits (id INTEGER PRIMARY KEY AUTOINCREMENT, \
             description TEXT, color INTEGER)",
        );
        run(&mut db, "INSERT INTO Habits (description, color) VALUES ('run', -1), ('read', 3)");
        // ALTER TABLE ADD COLUMN with a NOT NULL default.
        run(&mut db, "ALTER TABLE Habits ADD COLUMN reminder_days INTEGER NOT NULL DEFAULT 127");
        run(&mut db, "ALTER TABLE Habits ADD COLUMN question TEXT");
        let rows = query(&mut db, "SELECT reminder_days, question FROM Habits ORDER BY id");
        assert_eq!(rows[0][0], DbValue::Int(127));
        assert_eq!(rows[0][1], DbValue::Null);
        // Double-quoted string literal (DQS fallback).
        run(&mut db, "UPDATE Habits SET question = description");
        run(&mut db, "UPDATE Habits SET description = \"\"");
        assert_eq!(
            query(&mut db, "SELECT description, question FROM Habits WHERE id = 1")[0],
            vec![DbValue::Text(String::new()), DbValue::Text("run".into())]
        );
        // Index namespace: create, duplicate error, drop.
        run(&mut db, "CREATE INDEX idx_habits_color ON Habits(color)");
        run(&mut db, "CREATE UNIQUE INDEX IF NOT EXISTS idx_habits_color ON Habits(color)");
        assert!(execute(&mut db, "CREATE INDEX idx_habits_color ON Habits(color)", &[]).is_err());
        run(&mut db, "DROP INDEX idx_habits_color");
        assert!(execute(&mut db, "DROP INDEX idx_habits_color", &[]).is_err());
        run(&mut db, "DROP INDEX IF EXISTS idx_habits_color");
        // Table rebuild shuffle: rename, recreate, copy, drop.
        run(&mut db, "ALTER TABLE Habits RENAME TO HabitsBak");
        run(
            &mut db,
            "CREATE TABLE Habits (id INTEGER PRIMARY KEY AUTOINCREMENT, \
             description TEXT, color INTEGER, reminder_days INTEGER NOT NULL DEFAULT 127, \
             question TEXT)",
        );
        run(&mut db, "INSERT INTO Habits SELECT * FROM HabitsBak");
        run(&mut db, "DROP TABLE HabitsBak");
        assert_eq!(query(&mut db, "SELECT COUNT(*) FROM Habits")[0][0], DbValue::Int(2));
        // Subqueries: IN, NOT IN with an aggregate inside,
        // scalar, EXISTS.
        assert_eq!(
            query(&mut db, "SELECT id FROM Habits WHERE id IN (SELECT id FROM Habits WHERE color = 3)")[0][0],
            DbValue::Int(2)
        );
        assert_eq!(
            query(&mut db, "SELECT COUNT(*) FROM Habits WHERE id NOT IN (SELECT MIN(id) FROM Habits)")[0][0],
            DbValue::Int(1)
        );
        assert_eq!(
            query(&mut db, "SELECT (SELECT MAX(color) FROM Habits) FROM Habits LIMIT 1")[0][0],
            DbValue::Int(3)
        );
        assert_eq!(
            query(&mut db, "SELECT COUNT(*) FROM Habits WHERE EXISTS (SELECT 1 FROM Habits WHERE color = -1)")[0][0],
            DbValue::Int(2)
        );
        // hex / randomblob / zeroblob (migration 24's UUID seed).
        run(&mut db, "ALTER TABLE Habits ADD COLUMN uuid TEXT");
        run(&mut db, "UPDATE Habits SET uuid = lower(hex(randomblob(4) || id))");
        let rows = query(&mut db, "SELECT uuid FROM Habits ORDER BY id");
        assert!(rows.iter().all(|r| matches!(&r[0], DbValue::Text(s) if s.len() > 8)));
        assert_ne!(rows[0][0], rows[1][0]);
        assert_eq!(
            query(&mut db, "SELECT hex('AB'), length(zeroblob(3)) FROM Habits LIMIT 1")[0],
            vec![DbValue::Text("4142".into()), DbValue::Int(3)]
        );
    }

    #[test]
    fn drop_and_recreate() {
        let mut db = notes_db();
        run(&mut db, "DROP TABLE notes");
        let err = execute(&mut db, "SELECT * FROM notes", &[]).unwrap_err();
        assert!(err.contains("no such table"));
        run(&mut db, "DROP TABLE IF EXISTS notes");
        run(&mut db, "CREATE TABLE notes (x TEXT)");
        run(&mut db, "INSERT INTO notes VALUES ('back')");
        assert_eq!(query(&mut db, "SELECT x FROM notes")[0][0], DbValue::Text("back".into()));
    }
}
