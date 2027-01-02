//! The Haskell lines of `just coverage`, as an lcov report.
//!
//! `just coverage` sums the test runs' tix files and collects the
//! mix folders. This task reads the summed tix file and each
//! module's mix file, then writes `coverage/haskell.lcov`: one
//! record per source file, with a line hit when any box that
//! starts on it ran. `coverage-diff` reads it beside the Rust
//! report, so both languages list the lines whose coverage
//! differs in the same three lists.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::files::{ReadError, read, read_if_any};

/// The hpc report could not be written.
#[derive(Debug, Error)]
pub(crate) enum HpcLcovError {
    /// A tix or mix file could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// The checkout root or the output file could not be used.
    #[error("could not use {path}: {source}", path = .path.display())]
    Io {
        /// The root or the output file.
        path: PathBuf,
        /// What failed.
        #[source]
        source: io::Error,
    },
    /// A tix or mix file does not parse.
    #[error("{path}: {detail}", path = .path.display())]
    Parse {
        /// The file that does not parse.
        path: PathBuf,
        /// What is wrong with it.
        detail: String,
    },
    /// A tix module has no mix file in any hpcdir folder.
    #[error("module {module} has no mix file in any hpcdir folder")]
    MissingMix {
        /// The module whose mix file is missing.
        module: String,
    },
    /// A module's hash in the tix file differs from its mix file.
    #[error(
        "module {module} has hash {tix_hash} in the tix file but hash {mix_hash} in its mix file"
    )]
    HashMismatch {
        /// The module whose hashes differ.
        module: String,
        /// The hash in the tix file.
        tix_hash: u64,
        /// The hash in the mix file.
        mix_hash: u64,
    },
    /// A module's count in the tix file differs from its tick list.
    #[error("module {module} has count {count} in the tix file but {ticks} ticks")]
    CountMismatch {
        /// The module whose count differs.
        module: String,
        /// The count in the tix file.
        count: usize,
        /// How many ticks the tix file lists for the module.
        ticks: usize,
    },
    /// A module's tick list differs in length from its mix file's boxes.
    #[error("module {module} has {ticks} ticks but its mix file has {boxes} boxes")]
    BoxCountMismatch {
        /// The module whose tick list differs from its mix file.
        module: String,
        /// How many ticks the tix file lists for the module.
        ticks: usize,
        /// How many boxes the mix file lists for the module.
        boxes: usize,
    },
    /// Two copies of one module's mix file differ.
    #[error(
        "the copies of module {module}'s mix file differ: {first} and {second}",
        first = .first.display(),
        second = .second.display()
    )]
    DifferingMix {
        /// The module whose copies differ.
        module: String,
        /// The first copy, in hpcdir order.
        first: PathBuf,
        /// The first copy that differs from it.
        second: PathBuf,
    },
}

/// One module of a tix file: its name, hash and one tick count per box.
#[derive(Debug, PartialEq, Eq)]
struct TixModule {
    /// The module's name, as in its mix file's folder.
    name: String,
    /// The module's hash.
    hash: u64,
    /// How many boxes the module has, as the tix file counts them.
    count: usize,
    /// One tick count per box, in the mix file's box order.
    ticks: Vec<u64>,
}

/// One mix file: the source file its module was compiled from, its
/// hash and its boxes.
#[derive(Debug, PartialEq, Eq)]
struct Mix {
    /// The source file, relative to the package folder.
    path: String,
    /// The module's hash.
    hash: u64,
    /// The tab stop the mix file records, read by no caller.
    tabstop: u64,
    /// The start line of each box, in the tix file's tick order.
    boxes: Vec<usize>,
}

/// Write `output`, the lcov report of the summed tix file `tix`,
/// from the mix files in each of `hpcdirs`. The checkout `root`
/// anchors the report's `SF:` paths under `haskell/wmonad`, and
/// anchors `tix`, `hpcdirs` and `output` when they are relative.
/// Nothing is written when any module or file refuses.
///
/// # Errors
///
/// Fails when the root or a tix or mix file cannot be read, when a
/// tix or mix file does not parse, when a module has no mix file
/// or its copies differ, when a module's hash or counts disagree
/// between the two files, or when the output cannot be written.
pub(crate) fn run(
    root: &Path,
    tix: &Path,
    hpcdirs: &[PathBuf],
    output: &Path,
) -> Result<(), HpcLcovError> {
    let root = fs::canonicalize(root).map_err(|source| HpcLcovError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let tix_path = root.join(tix);
    let text = read(&tix_path)?;
    let modules = parse_tix(&text).map_err(|detail| HpcLcovError::Parse {
        path: tix_path.clone(),
        detail,
    })?;
    let mut found: BTreeMap<PathBuf, BTreeMap<usize, u64>> = BTreeMap::new();
    for module in &modules {
        let mix = mix_for(module, &root, hpcdirs)?;
        if is_generated(&mix.path) {
            continue;
        }
        let lines = found
            .entry(root.join("haskell/wmonad").join(&mix.path))
            .or_default();
        for (box_line, &ticks) in mix.boxes.iter().zip(&module.ticks) {
            let total = lines.entry(*box_line).or_insert(0);
            *total = (*total).max(ticks);
        }
    }
    let mut report = String::new();
    for (path, lines) in &found {
        writeln!(report, "SF:{}", path.display()).unwrap_or_default();
        let mut hit = 0;
        for (line, count) in lines {
            writeln!(report, "DA:{line},{count}").unwrap_or_default();
            if *count > 0 {
                hit += 1;
            }
        }
        writeln!(report, "LF:{}", lines.len()).unwrap_or_default();
        writeln!(report, "LH:{hit}").unwrap_or_default();
        report.push_str("end_of_record\n");
    }
    let output = root.join(output);
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|source| HpcLcovError::Io {
            path: output.clone(),
            source,
        })?;
    }
    fs::write(&output, report).map_err(|source| HpcLcovError::Io {
        path: output,
        source,
    })?;
    Ok(())
}

/// The mix file of `module`, from the first hpcdir folder that
/// holds it, checked against the module's tix entry. Identical
/// copies in several folders are one mix file. Copies are
/// compared as file text, not as the parsed mix, so a copy
/// that differs in a field the report does not count, such as
/// a box's end position, its label or the time, still refuses.
///
/// # Errors
///
/// Fails when no folder holds the module's mix file, when a copy
/// cannot be read or does not parse, when the copies differ, or
/// when the module's hash or counts disagree with the mix file.
fn mix_for(module: &TixModule, root: &Path, hpcdirs: &[PathBuf]) -> Result<Mix, HpcLcovError> {
    let mut copies: Vec<(PathBuf, String, Mix)> = Vec::new();
    for hpcdir in hpcdirs {
        let candidate = root.join(hpcdir).join(format!("{}.mix", module.name));
        let Some(text) = read_if_any(&candidate)? else {
            continue;
        };
        let mix = parse_mix(&text).map_err(|detail| HpcLcovError::Parse {
            path: candidate.clone(),
            detail,
        })?;
        if let Some((first_path, first_text, _first)) = copies.first() {
            if first_text != &text {
                return Err(HpcLcovError::DifferingMix {
                    module: module.name.clone(),
                    first: first_path.clone(),
                    second: candidate,
                });
            }
        } else {
            copies.push((candidate, text, mix));
        }
    }
    let Some((_, _, mix)) = copies.into_iter().next() else {
        return Err(HpcLcovError::MissingMix {
            module: module.name.clone(),
        });
    };
    if mix.hash != module.hash {
        return Err(HpcLcovError::HashMismatch {
            module: module.name.clone(),
            tix_hash: module.hash,
            mix_hash: mix.hash,
        });
    }
    if module.count != module.ticks.len() {
        return Err(HpcLcovError::CountMismatch {
            module: module.name.clone(),
            count: module.count,
            ticks: module.ticks.len(),
        });
    }
    if module.ticks.len() != mix.boxes.len() {
        return Err(HpcLcovError::BoxCountMismatch {
            module: module.name.clone(),
            ticks: module.ticks.len(),
            boxes: mix.boxes.len(),
        });
    }
    Ok(mix)
}

/// Whether `path`, a mix file's source file, is a generated file of
/// the build rather than a source file of the repository: an
/// absolute path, or one with a `dist-newstyle` segment, or one
/// that climbs out of the package folder.
fn is_generated(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        || path.components().any(|part| {
            part.as_os_str() == "dist-newstyle" || matches!(part, std::path::Component::ParentDir)
        })
}

/// One piece of a tix or mix file's text, in GHC's `show` shape.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    /// A constructor or keyword, such as `TixModule`.
    Ident(String),
    /// A run of digits.
    Number(u64),
    /// A string literal, with its escapes read.
    Str(String),
    /// One of `[`, `]`, `(`, `)`, `,`, `:`, `-` or `.`.
    Punct(char),
}

/// The pieces of `text`, in order.
///
/// # Errors
///
/// Fails on a character the format does not use, an
/// unterminated string, a bad escape or a number that does not
/// fit.
fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut chars = text.chars().peekable();
    let mut tokens = Vec::new();
    while let Some(&ch) = chars.peek() {
        match ch {
            ch if ch.is_whitespace() => {
                chars.next();
            }
            '"' => {
                chars.next();
                tokens.push(Token::Str(read_string(&mut chars)?));
            }
            ch if ch.is_ascii_digit() => {
                let mut digits = String::new();
                while let Some(digit) = chars.peek().copied().filter(char::is_ascii_digit) {
                    digits.push(digit);
                    chars.next();
                }
                tokens.push(Token::Number(
                    digits
                        .parse()
                        .map_err(|_err| "a number does not fit".to_owned())?,
                ));
            }
            ch if ch.is_alphabetic() || ch == '_' => {
                let mut name = String::new();
                // The first character is consumed on its own, so
                // the loop below only decides what follows it.
                if let Some(first) = chars.next() {
                    name.push(first);
                }
                while let Some(part) = chars
                    .peek()
                    .copied()
                    .filter(|part| part.is_alphanumeric() || *part == '_' || *part == '\'')
                {
                    name.push(part);
                    chars.next();
                }
                tokens.push(Token::Ident(name));
            }
            '[' | ']' | '(' | ')' | ',' | ':' | '-' | '.' => {
                tokens.push(Token::Punct(ch));
                chars.next();
            }
            _ => return Err(format!("unexpected character `{ch}`")),
        }
    }
    Ok(tokens)
}

/// A string literal from `chars`, past its opening quote, as GHC
/// `show` writes it: the one-letter escapes, the named control
/// escapes, a decimal escape taking every digit that follows it
/// (`\&` is `show`'s separator before a digit that follows such
/// an escape), and a hex escape.
fn read_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String, String> {
    // Characters read ahead while deciding a named escape, held
    // back for the next turn of the loop when the name is
    // shorter than the two letters read.
    let mut pending: std::collections::VecDeque<char> = std::collections::VecDeque::new();
    let mut out = String::new();
    loop {
        let Some(ch) = pending.pop_front().or_else(|| chars.next()) else {
            return Err("an unterminated string".to_owned());
        };
        match ch {
            '"' => return Ok(out),
            '\\' => {
                let Some(esc) = pending.pop_front().or_else(|| chars.next()) else {
                    return Err("an unterminated string".to_owned());
                };
                match esc {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'a' => out.push('\u{7}'),
                    'b' => out.push('\u{8}'),
                    'v' => out.push('\u{b}'),
                    'f' => out.push('\u{c}'),
                    // `show`'s separator: no character of its own.
                    '&' => {}
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    '\'' => out.push('\''),
                    'x' => {
                        let mut digits = String::new();
                        while let Some(digit) =
                            chars.peek().copied().filter(char::is_ascii_hexdigit)
                        {
                            digits.push(digit);
                            chars.next();
                        }
                        if digits.is_empty() {
                            return Err("a hex escape names no digits".to_owned());
                        }
                        let code = u32::from_str_radix(&digits, 16)
                            .map_err(|_err| "a hex escape does not fit".to_owned())?;
                        out.push(
                            char::from_u32(code)
                                .ok_or_else(|| "a hex escape names no character".to_owned())?,
                        );
                    }
                    digit if digit.is_ascii_digit() => {
                        let mut value = digit.to_digit(10).ok_or("not a digit")?;
                        while let Some(next) = chars.peek().copied().filter(char::is_ascii_digit) {
                            value = value
                                .checked_mul(10)
                                .and_then(|value| value.checked_add(next.to_digit(10)?))
                                .ok_or("a decimal escape does not fit")?;
                            chars.next();
                        }
                        out.push(
                            char::from_u32(value)
                                .ok_or_else(|| "a decimal escape names no character".to_owned())?,
                        );
                    }
                    'A'..='Z' => {
                        // The longest name that matches wins, so
                        // `\SOH` is one character and `\SOX` is
                        // the character for `SO` then `X`. A name
                        // is two or three letters, so read at most
                        // the two letters after the first and put
                        // back any that are not part of the name.
                        let mut following = Vec::new();
                        while following.len() < 2 {
                            let Some(next) = pending.pop_front().or_else(|| chars.next()) else {
                                break;
                            };
                            following.push(next);
                        }
                        let code = if following.len() == 2
                            && let Some(code) =
                                named_escape(&format!("{esc}{}{}", following[0], following[1]))
                        {
                            code
                        } else if let [second, rest @ ..] = following.as_slice()
                            && second.is_ascii_uppercase()
                            && let Some(code) = named_escape(&format!("{esc}{second}"))
                        {
                            // Put back the letter after the name,
                            // when a second letter was read.
                            if let [kept] = rest {
                                pending.push_front(*kept);
                            }
                            code
                        } else {
                            return Err(format!("unknown escape `\\{esc}`"));
                        };
                        out.push(
                            char::from_u32(code)
                                .ok_or_else(|| "a named escape names no character".to_owned())?,
                        );
                    }
                    _ => return Err(format!("unknown escape `\\{esc}`")),
                }
            }
            _ => out.push(ch),
        }
    }
}

/// The code point of a named control escape GHC `show` writes,
/// such as `NUL` or `DEL`, or none for a name it does not write.
fn named_escape(name: &str) -> Option<u32> {
    Some(match name {
        "NUL" => 0,
        "SOH" => 1,
        "STX" => 2,
        "ETX" => 3,
        "EOT" => 4,
        "ENQ" => 5,
        "ACK" => 6,
        "SO" => 14,
        "SI" => 15,
        "DLE" => 16,
        "DC1" => 17,
        "DC2" => 18,
        "DC3" => 19,
        "DC4" => 20,
        "NAK" => 21,
        "SYN" => 22,
        "ETB" => 23,
        "CAN" => 24,
        "EM" => 25,
        "SUB" => 26,
        "ESC" => 27,
        "FS" => 28,
        "GS" => 29,
        "RS" => 30,
        "US" => 31,
        "DEL" => 127,
        _ => return None,
    })
}

/// A reader over a tix or mix file's tokens.
struct Parser {
    /// The tokens not yet read.
    tokens: std::vec::IntoIter<Token>,
    /// One token read ahead by `peek`, or none.
    peeked: Option<Token>,
}

impl Parser {
    /// A reader over `text`'s tokens.
    ///
    /// # Errors
    ///
    /// Fails when `text` does not tokenize.
    fn new(text: &str) -> Result<Self, String> {
        Ok(Self {
            tokens: tokenize(text)?.into_iter(),
            peeked: None,
        })
    }

    /// The next token, without taking it.
    fn peek(&mut self) -> Option<&Token> {
        if self.peeked.is_none() {
            self.peeked = self.tokens.next();
        }
        self.peeked.as_ref()
    }

    /// Take the next token.
    fn next(&mut self) -> Option<Token> {
        self.peeked.take().or_else(|| self.tokens.next())
    }

    /// Take a punctuation token that spells `want`.
    fn expect_punct(&mut self, want: char) -> Result<(), String> {
        match self.next() {
            Some(Token::Punct(found)) if found == want => Ok(()),
            Some(found) => Err(format!("expected `{want}` but found {found:?}")),
            None => Err(format!("expected `{want}` at the end of the file")),
        }
    }

    /// Take `want` when it is the next punctuation token.
    fn take_punct(&mut self, want: char) -> bool {
        if matches!(self.peek(), Some(Token::Punct(found)) if *found == want) {
            self.next();
            true
        } else {
            false
        }
    }

    /// Take an identifier that spells `want`.
    fn expect_ident(&mut self, want: &str) -> Result<(), String> {
        match self.next() {
            Some(Token::Ident(found)) if found == want => Ok(()),
            Some(found) => Err(format!("expected `{want}` but found {found:?}")),
            None => Err(format!("expected `{want}` at the end of the file")),
        }
    }

    /// Take a string token.
    fn string(&mut self) -> Option<String> {
        match self.next() {
            Some(Token::Str(found)) => Some(found),
            _ => None,
        }
    }

    /// Take a number token.
    fn number(&mut self) -> Option<u64> {
        match self.next() {
            Some(Token::Number(found)) => Some(found),
            _ => None,
        }
    }

    /// Take a number that is at least one.
    fn positive(&mut self) -> Result<usize, String> {
        let Some(number) = self.number() else {
            return Err("expected a number".to_owned());
        };
        if number == 0 {
            return Err("expected a line or column above zero".to_owned());
        }
        number
            .try_into()
            .map_err(|_err| "a line or column does not fit".to_owned())
    }

    /// Take `True` or `False`.
    fn bool(&mut self) -> Option<bool> {
        match self.next() {
            Some(Token::Ident(found)) if found == "True" => Some(true),
            Some(Token::Ident(found)) if found == "False" => Some(false),
            _ => None,
        }
    }

    /// Take a list of items, each read by `item`.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        self.expect_punct('[').ok()?;
        let mut found = Vec::new();
        if self.take_punct(']') {
            return Some(found);
        }
        loop {
            found.push(item(self)?);
            if self.take_punct(',') {
                continue;
            }
            self.expect_punct(']').ok()?;
            return Some(found);
        }
    }

    /// Take a list of items, each read by `item`, or the first
    /// item's error.
    fn result_list<T>(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        self.expect_punct('[')?;
        let mut found = Vec::new();
        if self.take_punct(']') {
            return Ok(found);
        }
        loop {
            found.push(item(self)?);
            if self.take_punct(',') {
                continue;
            }
            self.expect_punct(']')?;
            return Ok(found);
        }
    }

    /// Take a list of string literals.
    fn string_list(&mut self) -> Option<Vec<String>> {
        self.list(Self::string)
    }

    /// Take a list of numbers.
    fn number_list(&mut self) -> Option<Vec<u64>> {
        self.list(Self::number)
    }

    /// Whether no token is left.
    fn at_end(&mut self) -> bool {
        self.peek().is_none()
    }
}

/// The modules of a tix file's text.
///
/// # Errors
///
/// Fails when the text is not a tix file in GHC's `show` shape.
fn parse_tix(text: &str) -> Result<Vec<TixModule>, String> {
    let mut parser = Parser::new(text)?;
    parser.expect_ident("Tix")?;
    let modules = parser.result_list(parse_tix_module)?;
    if !parser.at_end() {
        return Err("unexpected text at the end of the file".to_owned());
    }
    Ok(modules)
}

/// One `TixModule` entry.
fn parse_tix_module(parser: &mut Parser) -> Result<TixModule, String> {
    parser.expect_ident("TixModule")?;
    let Some(name) = parser.string() else {
        return Err("expected a module name".to_owned());
    };
    if name.is_empty() {
        return Err("a tix module names no module".to_owned());
    }
    let Some(hash) = parser.number() else {
        return Err("expected a hash".to_owned());
    };
    let Some(count) = parser.number() else {
        return Err("expected a count".to_owned());
    };
    let count = count
        .try_into()
        .map_err(|_err| "a count does not fit".to_owned())?;
    let Some(ticks) = parser.number_list() else {
        return Err("expected a tick list".to_owned());
    };
    Ok(TixModule {
        name,
        hash,
        count,
        ticks,
    })
}

/// The mix of a mix file's text.
///
/// # Errors
///
/// Fails when the text is not a mix file in GHC's `show` shape.
fn parse_mix(text: &str) -> Result<Mix, String> {
    let mut parser = Parser::new(text)?;
    parser.expect_ident("Mix")?;
    let Some(path) = parser.string() else {
        return Err("expected a source path".to_owned());
    };
    if path.is_empty() {
        return Err("a mix file names no source file".to_owned());
    }
    // The time the mix file was written: a date, a time and a zone.
    // Its value plays no part in the report, but its shape must be
    // there for the hash and tab stop to land where the format puts
    // them.
    for _ in 0..2 {
        if parser.number().is_none() {
            return Err("expected a date".to_owned());
        }
        parser.expect_punct('-')?;
    }
    if parser.number().is_none() {
        return Err("expected a date".to_owned());
    }
    for _ in 0..2 {
        if parser.number().is_none() {
            return Err("expected a time".to_owned());
        }
        parser.expect_punct(':')?;
    }
    if parser.number().is_none() {
        return Err("expected a time".to_owned());
    }
    if parser.take_punct('.') && parser.number().is_none() {
        return Err("expected a fraction".to_owned());
    }
    if parser.peek().is_none() || !matches!(parser.peek(), Some(Token::Ident(_))) {
        return Err("expected a time zone".to_owned());
    }
    parser.next();
    let Some(hash) = parser.number() else {
        return Err("expected a hash".to_owned());
    };
    let Some(tabstop) = parser.number() else {
        return Err("expected a tab stop".to_owned());
    };
    let boxes = parser.result_list(parse_box)?;
    if !parser.at_end() {
        return Err("unexpected text at the end of the file".to_owned());
    }
    Ok(Mix {
        path,
        hash,
        tabstop,
        boxes,
    })
}

/// One `(start-end,label)` box, as its start line.
fn parse_box(parser: &mut Parser) -> Result<usize, String> {
    parser.expect_punct('(')?;
    let start_line = parser.positive()?;
    parser.expect_punct(':')?;
    parser.positive()?;
    parser.expect_punct('-')?;
    parser.positive()?;
    parser.expect_punct(':')?;
    parser.positive()?;
    parser.expect_punct(',')?;
    parse_label(parser)?;
    parser.expect_punct(')')?;
    Ok(start_line)
}

/// A box label. The label plays no part in the counting, but each
/// form GHC writes must parse: `ExpBox`, `TopLevelBox` and
/// `LocalBox` with their arguments, and `BinBox` with its kind and
/// flag.
fn parse_label(parser: &mut Parser) -> Result<(), String> {
    let Some(Token::Ident(label)) = parser.next() else {
        return Err("expected a box label".to_owned());
    };
    match label.as_str() {
        "ExpBox" => {
            if parser.bool().is_none() {
                return Err("expected a flag".to_owned());
            }
        }
        "TopLevelBox" | "LocalBox" => {
            if parser.string_list().is_none() {
                return Err("expected a name list".to_owned());
            }
        }
        "BinBox" => {
            let Some(Token::Ident(kind)) = parser.next() else {
                return Err("expected a box kind".to_owned());
            };
            if !kind.chars().next().is_some_and(char::is_uppercase) {
                return Err(format!("box kind `{kind}` does not start with a capital"));
            }
            if parser.bool().is_none() {
                return Err("expected a flag".to_owned());
            }
        }
        _ => return Err(format!("unknown box label `{label}`")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_ok};

    use super::*;
    use crate::support::write_file;

    /// The spike's tix file, as the orchestrator's scratch build wrote it.
    const SPIKE_TIX: &str =
        "Tix [TixModule \"spike-0.1-inplace/Spike\" 1591522553 8 [0,0,0,0,1,1,1,1]]";

    /// The spike's mix file, as the scratch build wrote it.
    const SPIKE_MIX: &str = "Mix \"src/Spike.hs\" 2027-01-02 05:08:31.052372045 UTC 1591522553 8 [(8:3-8:3,ExpBox False),(8:7-8:7,ExpBox False),(8:3-8:7,ExpBox False),(7:1-8:7,TopLevelBox [\"unused\"]),(4:10-4:10,ExpBox False),(4:14-4:14,ExpBox False),(4:10-4:14,ExpBox False),(4:1-4:14,TopLevelBox [\"used\"])]";

    /// A scratch tree with `tix` at `tix.tix` and one mix file per
    /// `(hpcdir, name)` entry, each holding `mix`.
    fn tree_with(
        tix: &str,
        mixes: &[(&str, &str, &str)],
    ) -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        let dir = crate::support::tree(&[]);
        write_file(&dir.path().join("tix.tix"), tix);
        let mut hpcdirs = Vec::new();
        for (hpcdir, name, mix) in mixes {
            if !hpcdirs
                .iter()
                .any(|found: &PathBuf| found == Path::new(hpcdir))
            {
                hpcdirs.push(PathBuf::from(hpcdir));
            }
            write_file(&dir.path().join(hpcdir).join(format!("{name}.mix")), mix);
        }
        let tix_path = dir.path().join("tix.tix");
        (dir, tix_path, hpcdirs)
    }

    #[test]
    fn the_spike_report_counts_a_line_by_the_largest_tick_on_it() {
        let (dir, tix_path, hpcdirs) = tree_with(
            SPIKE_TIX,
            &[
                ("mix-a", "spike-0.1-inplace/Spike", SPIKE_MIX),
                ("mix-b", "spike-0.1-inplace/Spike", SPIKE_MIX),
            ],
        );
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the spike report with identical copies",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        let report = fs::read_to_string(&output).expect("the report");
        assert_eq!(
            report,
            format!(
                "SF:{}/haskell/wmonad/src/Spike.hs\nDA:4,1\nDA:7,0\nDA:8,0\nLF:3\nLH:1\nend_of_record\n",
                dir.path().display()
            )
        );
    }

    #[test]
    fn local_and_bin_boxes_count_by_their_start_line() {
        let mix = "Mix \"src/Other.hs\" 2027-01-02 05:08:31.052372045 UTC 222 8 [(3:1-3:5,LocalBox [\"f\",\"x\"]),(3:2-3:2,BinBox CondBinBox True),(3:2-3:2,BinBox CondBinBox False),(5:1-5:1,ExpBox True)]";
        let tix = "Tix [TixModule \"spike-0.1-inplace/Other\" 222 4 [2,0,1,0]]";
        let (dir, tix_path, hpcdirs) = tree_with(tix, &[("mix", "spike-0.1-inplace/Other", mix)]);
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the local and bin box report",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        let report = fs::read_to_string(&output).expect("the report");
        assert_eq!(
            report,
            format!(
                "SF:{}/haskell/wmonad/src/Other.hs\nDA:3,2\nDA:5,0\nLF:2\nLH:1\nend_of_record\n",
                dir.path().display()
            )
        );
    }

    #[test]
    fn generated_modules_are_left_out() {
        let autogen = "Mix \"dist-newstyle/coverage/build/x86_64-linux/ghc-9.12.4.20261102/spike-0.1/build/autogen/Paths_spike.hs\" 2027-01-02 05:08:31.052372045 UTC 333 8 [(1:1-1:1,ExpBox False)]";
        let absolute = "Mix \"/nix/store/x/autogen/Paths_spike.hs\" 2027-01-02 05:08:31.052372045 UTC 444 8 [(1:1-1:1,ExpBox False)]";
        let tix = "Tix [TixModule \"spike-0.1-inplace/Paths_spike\" 333 1 [1], TixModule \"spike-0.1-inplace/Absolute\" 444 1 [1], TixModule \"spike-0.1-inplace/Spike\" 1591522553 8 [0,0,0,0,1,1,1,1]]";
        let (dir, tix_path, hpcdirs) = tree_with(
            tix,
            &[
                ("mix", "spike-0.1-inplace/Paths_spike", autogen),
                ("mix", "spike-0.1-inplace/Absolute", absolute),
                ("mix", "spike-0.1-inplace/Spike", SPIKE_MIX),
            ],
        );
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the report with generated modules",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        let report = fs::read_to_string(&output).expect("the report");
        assert_contains!("the report", "src/Spike.hs", &report);
        assert!(!report.contains("Paths_spike"));
        assert!(!report.contains("Absolute"));
    }

    #[test]
    fn a_missing_mix_is_an_error_naming_the_module_and_writes_nothing() {
        let (dir, tix_path, hpcdirs) = tree_with(SPIKE_TIX, &[]);
        let output = dir.path().join("coverage/haskell.lcov");
        let err = assert_err!(
            "the run with no mix",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
        assert!(!output.exists());
    }

    #[test]
    fn a_hash_that_differs_is_an_error_naming_the_module() {
        let mix = SPIKE_MIX.replace("1591522553", "999");
        let err = assert_err!("the run with a differing hash", run_from(&mix));
        assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
        assert_contains!("the error", "999", &err.to_string());
    }

    /// The error of running the spike tix against `mix`.
    fn run_from(mix: &str) -> Result<(), HpcLcovError> {
        let (dir, tix_path, hpcdirs) =
            tree_with(SPIKE_TIX, &[("mix", "spike-0.1-inplace/Spike", mix)]);
        run(
            dir.path(),
            &tix_path,
            &hpcdirs,
            &dir.path().join("coverage/haskell.lcov"),
        )
    }

    #[test]
    fn a_count_that_differs_from_the_ticks_is_an_error_naming_the_module() {
        let tix = "Tix [TixModule \"spike-0.1-inplace/Spike\" 1591522553 9 [0,0,0,0,1,1,1,1]]";
        let err = assert_err!("the run with a bad count", spike_err(tix, SPIKE_MIX));
        assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
    }

    #[test]
    fn ticks_that_differ_from_the_mix_boxes_are_an_error_naming_the_module() {
        let tix = "Tix [TixModule \"spike-0.1-inplace/Spike\" 1591522553 7 [0,0,0,0,1,1,1]]";
        let err = assert_err!("the run with too few ticks", spike_err(tix, SPIKE_MIX));
        assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
    }

    /// The error of running `tix` against the spike mix.
    fn spike_err(tix: &str, mix: &str) -> Result<(), HpcLcovError> {
        let (dir, tix_path, hpcdirs) = tree_with(tix, &[("mix", "spike-0.1-inplace/Spike", mix)]);
        run(
            dir.path(),
            &tix_path,
            &hpcdirs,
            &dir.path().join("coverage/haskell.lcov"),
        )
    }

    /// The error of running the spike tix with `SPIKE_MIX` in
    /// `mix-a` and `second` in `mix-b`.
    fn differing_copy(second: &str) -> HpcLcovError {
        let (dir, tix_path, hpcdirs) = tree_with(
            SPIKE_TIX,
            &[
                ("mix-a", "spike-0.1-inplace/Spike", SPIKE_MIX),
                ("mix-b", "spike-0.1-inplace/Spike", second),
            ],
        );
        assert_err!(
            "the run with differing copies",
            run(
                dir.path(),
                &tix_path,
                &hpcdirs,
                &dir.path().join("coverage/haskell.lcov")
            )
        )
    }

    #[test]
    fn differing_copies_of_one_mix_are_an_error_naming_both_files() {
        let err = differing_copy(&SPIKE_MIX.replace("(8:3-8:3", "(9:3-9:3"));
        assert_contains!("the error", "mix-a", &err.to_string());
        assert_contains!("the error", "mix-b", &err.to_string());
        assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
    }

    #[test]
    fn copies_that_differ_only_in_an_end_label_or_time_are_errors() {
        // The parsed mix keeps only each box's start line, so
        // these copies agree on everything the report counts
        // yet are not the same mix file.
        let cases = [
            SPIKE_MIX.replace("(8:3-8:3", "(8:3-8:99"),
            SPIKE_MIX.replace("[\"unused\"]", "[\"different\"]"),
            SPIKE_MIX.replace("05:08:31", "05:08:32"),
        ];
        for second in cases {
            let err = differing_copy(&second);
            assert_contains!("the error", "mix-a", &err.to_string());
            assert_contains!("the error", "mix-b", &err.to_string());
            assert_contains!("the error", "spike-0.1-inplace/Spike", &err.to_string());
        }
    }

    #[test]
    fn unparsable_tix_text_is_an_error_naming_the_tix_file() {
        let err = assert_err!("the run with unparsable tix", spike_err("Tix [", SPIKE_MIX));
        assert_contains!("the error", "tix.tix", &err.to_string());
    }

    #[test]
    fn unparsable_mix_text_is_an_error_naming_the_mix_file() {
        let err = assert_err!(
            "the run with unparsable mix",
            run_from("Mix \"src/Spike.hs\"")
        );
        assert_contains!("the error", "Spike.mix", &err.to_string());
    }

    #[test]
    fn an_unknown_box_label_is_an_error_naming_the_mix_file() {
        let mix = SPIKE_MIX.replace("ExpBox False", "FooBox False");
        let err = assert_err!("the run with an unknown label", run_from(&mix));
        assert_contains!("the error", "Spike.mix", &err.to_string());
        assert_contains!("the error", "FooBox", &err.to_string());
    }

    #[test]
    fn string_escapes_read_as_the_characters_they_name() {
        let tokens = assert_ok!("the escapes", tokenize(r#""\n\r\t\\\"\x41\065\65\'""#));
        assert_eq!(tokens, vec![Token::Str("\n\r\t\\\"AAA'".to_owned())]);
        // GHC `show` writes the control characters it names, not
        // decimal escapes for them, and the one-letter escapes
        // for the rest of the controls.
        assert_eq!(
            assert_ok!("named escapes", tokenize(r#""\NUL\SOH\ACK\ESC\DEL""#)),
            vec![Token::Str("\u{0}\u{1}\u{6}\u{1b}\u{7f}".to_owned())]
        );
        assert_eq!(
            assert_ok!("one-letter escapes", tokenize(r#""\a\b\v\f""#)),
            vec![Token::Str("\u{7}\u{8}\u{b}\u{c}".to_owned())]
        );
        // A decimal escape in GHC `show` output takes every
        // digit that follows it, not three: `\0065` is the one
        // character 65, and `\20000` is the one character 20000.
        assert_eq!(
            assert_ok!("a greedy decimal escape", tokenize(r#""\0065""#)),
            vec![Token::Str("A".to_owned())]
        );
        assert_eq!(
            assert_ok!("a five digit decimal escape", tokenize(r#""\20000""#)),
            vec![Token::Str("\u{4e20}".to_owned())]
        );
        // `show` puts `\&` between a decimal escape and a digit
        // that follows it, so the digit is a character of its
        // own instead of joining the escape.
        assert_eq!(
            assert_ok!("a decimal escape before a digit", tokenize(r#""\128\&0""#)),
            vec![Token::Str("\u{80}0".to_owned())]
        );
        assert_eq!(
            assert_ok!("a decimal escape joining a digit", tokenize(r#""\1280""#)),
            vec![Token::Str("\u{500}".to_owned())]
        );
        // A two-letter name is not eaten by a longer one that
        // does not match, and a longer name wins over a shorter
        // one that is its prefix.
        assert_eq!(
            assert_ok!("a short named escape", tokenize(r#""\SOX""#)),
            vec![Token::Str("\u{e}X".to_owned())]
        );
        assert_eq!(
            assert_ok!("a long named escape", tokenize(r#""\SOH1""#)),
            vec![Token::Str("\u{1}1".to_owned())]
        );
        assert_err!("an unknown escape", tokenize(r#""\q""#));
        assert_err!("an unknown named escape", tokenize(r#""\XYZ""#));
        assert_err!(
            "a decimal escape above the last character",
            tokenize(r#""\1114112""#)
        );
        // A decimal escape takes ASCII digits only. A Unicode
        // digit is an unknown escape, not a number, so the
        // error says so rather than naming a digit.
        let unicode_digit = assert_err!("a unicode digit escape", tokenize("\"\\\u{665}\""));
        assert_contains!("the error", "unknown escape", &unicode_digit);
        assert_err!("an unterminated string", tokenize("\"abc"));
        assert_err!("a hex escape with no digits", tokenize(r#""\x""#));
        assert_err!("a character the format does not use", tokenize("@"));
    }

    #[test]
    fn a_mix_with_ghc_escapes_in_its_path_and_labels_parses() {
        // A label written by `show` as `\a`, and a path written
        // as the greedy decimal escape `\20000`, are the
        // characters they name, not an error or a split escape.
        let mix = SPIKE_MIX
            .replacen("\"src/Spike.hs\"", r#""src/\20000.hs""#, 1)
            .replacen("[\"unused\"]", r#"["\a"]"#, 1);
        let (dir, tix_path, hpcdirs) =
            tree_with(SPIKE_TIX, &[("mix", "spike-0.1-inplace/Spike", &mix)]);
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the report with escaped path and label",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        let report = fs::read_to_string(&output).expect("the report");
        assert!(
            report.contains(&format!(
                "SF:{}/haskell/wmonad/src/\u{4e20}.hs\n",
                dir.path().display()
            )),
            "the report: {report}"
        );
    }

    #[test]
    fn every_named_escape_reads_as_its_control_character() {
        let names = [
            ("NUL", '\u{0}'),
            ("SOH", '\u{1}'),
            ("STX", '\u{2}'),
            ("ETX", '\u{3}'),
            ("EOT", '\u{4}'),
            ("ENQ", '\u{5}'),
            ("ACK", '\u{6}'),
            ("SO", '\u{e}'),
            ("SI", '\u{f}'),
            ("DLE", '\u{10}'),
            ("DC1", '\u{11}'),
            ("DC2", '\u{12}'),
            ("DC3", '\u{13}'),
            ("DC4", '\u{14}'),
            ("NAK", '\u{15}'),
            ("SYN", '\u{16}'),
            ("ETB", '\u{17}'),
            ("CAN", '\u{18}'),
            ("EM", '\u{19}'),
            ("SUB", '\u{1a}'),
            ("ESC", '\u{1b}'),
            ("FS", '\u{1c}'),
            ("GS", '\u{1d}'),
            ("RS", '\u{1e}'),
            ("US", '\u{1f}'),
            ("DEL", '\u{7f}'),
        ];
        for (name, want) in names {
            let text = format!(r#""\{name}""#);
            assert_eq!(
                assert_ok!("the named escape {name}", tokenize(&text)),
                vec![Token::Str(want.to_string())],
                "{name}"
            );
        }
    }

    #[test]
    fn a_number_at_the_end_of_the_text_reads() {
        assert_eq!(
            assert_ok!("a trailing number", tokenize("42")),
            vec![Token::Number(42)]
        );
    }

    #[test]
    fn identifiers_keep_underscores_and_primes() {
        assert_eq!(
            assert_ok!(
                "an identifier with an underscore and a prime",
                tokenize("Foo_bar'")
            ),
            vec![Token::Ident("Foo_bar'".to_owned())]
        );
        assert_eq!(
            assert_ok!("an identifier starting with an underscore", tokenize("_x")),
            vec![Token::Ident("_x".to_owned())]
        );
    }

    #[test]
    fn punctuation_stays_punctuation() {
        assert_eq!(
            assert_ok!("punctuation and a number", tokenize("[Tix, 1]")),
            vec![
                Token::Punct('['),
                Token::Ident("Tix".to_owned()),
                Token::Punct(','),
                Token::Number(1),
                Token::Punct(']'),
            ]
        );
    }

    #[test]
    fn a_wrong_punctuation_is_an_error() {
        // Only the outer brackets are wrong, so a reader that
        // takes any punctuation for them would accept the file.
        let mut bad = SPIKE_TIX.replacen('[', "(", 1);
        bad.pop();
        bad.push(')');
        assert_err!("a tix with wrong outer punctuation", parse_tix(&bad));
    }

    #[test]
    fn a_flag_that_is_not_true_or_false_is_an_error() {
        let mix = SPIKE_MIX.replacen("ExpBox False", "ExpBox Maybe", 1);
        let err = assert_err!("the run with a flag that is no bool", run_from(&mix));
        assert_contains!("the error", "Spike.mix", &err.to_string());
    }

    #[test]
    fn a_time_zone_that_is_not_a_name_is_an_error() {
        let mix = SPIKE_MIX.replace(" UTC ", " 99 ");
        let err = assert_err!("the run with a numeric time zone", run_from(&mix));
        assert_contains!("the error", "Spike.mix", &err.to_string());
    }

    #[test]
    fn trailing_text_after_a_file_is_an_error() {
        let err = assert_err!(
            "a tix with trailing text",
            spike_err("Tix [] junk", SPIKE_MIX)
        );
        assert_contains!("the error", "tix.tix", &err.to_string());
        let mix = format!("{SPIKE_MIX} junk");
        let mix_err = assert_err!("a mix with trailing text", run_from(&mix));
        assert_contains!("the error", "Spike.mix", &mix_err.to_string());
    }

    #[test]
    fn a_wrong_keyword_is_an_error() {
        let err = assert_err!(
            "a tix with the wrong keyword",
            spike_err("Tixx []", SPIKE_MIX)
        );
        assert_contains!("the error", "tix.tix", &err.to_string());
        let mix = SPIKE_MIX.replacen("Mix", "Mixx", 1);
        let mix_err = assert_err!("a mix with the wrong keyword", run_from(&mix));
        assert_contains!("the error", "Spike.mix", &mix_err.to_string());
    }

    #[test]
    fn an_empty_tix_writes_an_empty_report() {
        let (dir, tix_path, hpcdirs) = tree_with("Tix []", &[]);
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the empty tix",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        assert_eq!(fs::read_to_string(&output).expect("the report"), "");
    }

    #[test]
    fn two_modules_of_one_source_file_merge_by_the_largest_tick() {
        let first =
            "Mix \"src/Spike.hs\" 2027-01-02 05:08:31.052372045 UTC 111 8 [(4:1-4:1,ExpBox False)]";
        let second =
            "Mix \"src/Spike.hs\" 2027-01-02 05:08:31.052372045 UTC 222 8 [(4:1-4:1,ExpBox False)]";
        let tix = "Tix [TixModule \"a-inplace/Spike\" 111 1 [0], TixModule \"b-inplace/Spike\" 222 1 [3]]";
        let (dir, tix_path, hpcdirs) = tree_with(
            tix,
            &[
                ("mix", "a-inplace/Spike", first),
                ("mix", "b-inplace/Spike", second),
            ],
        );
        let output = dir.path().join("coverage/haskell.lcov");
        assert_ok!(
            "the merged report",
            run(dir.path(), &tix_path, &hpcdirs, &output)
        );
        assert_eq!(
            fs::read_to_string(&output).expect("the report"),
            format!(
                "SF:{}/haskell/wmonad/src/Spike.hs\nDA:4,3\nLF:1\nLH:1\nend_of_record\n",
                dir.path().display()
            )
        );
    }
}
