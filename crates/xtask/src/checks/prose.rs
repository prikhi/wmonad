//! `prose`: hold the Markdown prose to the plain-language rules
//! (`docs/agents/docs-style.md`, "Which standard applies").
//!
//! Agent files (`AGENTS.md`, `docs/agents/`) follow ASD-STE100: at most 25
//! words in a sentence, at most six sentences in a paragraph, no
//! semicolons. Docs for people (`README.md`, the rest of `docs/`) follow
//! ISO 24495-1, which sets no word count: here a sentence over 30 words is
//! a run-on to split, and semicolons are refused as well. Code, tables and
//! headings are skipped. The scope picks the files: `AGENTS.md` and
//! `README.md` in any folder and the Markdown under `docs/`, less
//! `snippets/` folders and `CLAUDE` files.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use check_engine::files::{self, ReadError};
use check_engine::{Detail, Input, Place, Refusal};
use regex::Regex;

use crate::files::splitlines;
use crate::regexes::pattern;

/// The limits a file's prose follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Standard {
    /// The most words in a sentence.
    pub(crate) words: usize,
    /// The most sentences in a paragraph, if the standard sets one.
    pub(crate) sentences: Option<usize>,
    /// The standard's name.
    pub(crate) name: &'static str,
}

const STE: Standard = Standard {
    words: 25,
    sentences: Some(6),
    name: "ASD-STE100",
};
const ISO: Standard = Standard {
    words: 30,
    sentences: None,
    name: "ISO 24495-1",
};

static LIST_ITEM: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*([-*+]|\d+[.)])\s+"));
static CODE_SPAN: LazyLock<Regex> = LazyLock::new(|| pattern("`[^`]*`"));
static INLINE_LINK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\[([^\]]*)\]\([^)]*\)"));
static REFERENCE_LINK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\[([^\]]*)\]\[[^\]]*\]"));
/// A link reference definition, `[label]: destination`, which is no prose.
/// A line that only starts with a link, `[text](url) and more`, is prose.
static REFERENCE_DEFINITION: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\[[^\]]+\]:"));
static LETTER: LazyLock<Regex> = LazyLock::new(|| pattern("[A-Za-z]"));

/// What a block of prose breaks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Broken {
    /// A semicolon joins two sentences.
    Semicolon,
    /// A sentence has too many words.
    LongSentence {
        /// Its word count.
        words: usize,
    },
    /// A paragraph has too many sentences.
    LongParagraph {
        /// Its sentence count.
        sentences: usize,
    },
}

/// A block of prose that breaks its file's standard.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Prose {
    /// The file, from the root.
    pub(crate) path: PathBuf,
    /// The block's first line, from 1.
    pub(crate) line: usize,
    /// The rule it breaks.
    pub(crate) broken: Broken,
    /// The standard it follows.
    pub(crate) standard: Standard,
    /// The text to quote: the block, the sentence or the paragraph's start.
    pub(crate) text: String,
}

impl From<Prose> for Refusal {
    fn from(prose: Prose) -> Self {
        let what = match prose.broken {
            Broken::Semicolon => "a semicolon joins two sentences.".to_owned(),
            Broken::LongSentence { words } => format!(
                "a sentence has {words} words, and the limit is {}.",
                prose.standard.words
            ),
            Broken::LongParagraph { sentences } => format!(
                "a paragraph has {sentences} sentences, and the limit is {}.",
                prose.standard.sentences.unwrap_or_default()
            ),
        };
        let name = prose.standard.name;
        let fix = match prose.broken {
            Broken::Semicolon => format!("Write two sentences instead ({name})."),
            Broken::LongSentence { .. } => format!("Split it into shorter sentences ({name})."),
            Broken::LongParagraph { .. } => {
                format!("Split it into paragraphs, one topic each ({name}).")
            }
        };
        let quoted: String = prose.text.trim().chars().take(200).collect();
        Self::new(Place::Line(prose.path, prose.line), what, fix).with(Detail::Quote(quoted))
    }
}

/// Every broken rule in `paths`, from the root.
///
/// # Errors
///
/// Fails when a file cannot be read.
pub(crate) fn run(input: &Input<'_>, paths: &[PathBuf]) -> Result<Vec<Prose>, ReadError> {
    files::each(input.root, paths, |path, text| {
        check(path, text, standard_for(path))
    })
}

/// The standard a file follows: ASD-STE100 for agent files, ISO 24495-1
/// for the rest of the scope.
fn standard_for(relative: &Path) -> Standard {
    let parts: Vec<_> = relative
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy()),
            _ => None,
        })
        .collect();
    let agents = parts.last().is_some_and(|name| name == "AGENTS.md")
        || parts.get(..2).is_some_and(|p| p == ["docs", "agents"]);
    if agents { STE } else { ISO }
}

/// A block's prose: code spans, links and emphasis reduced to words. It
/// reads the block's lines joined, as Markdown does, so a span or a link
/// may wrap from one line to the next.
fn plain(block: &str) -> String {
    let line = CODE_SPAN.replace_all(block, "code");
    let line = INLINE_LINK.replace_all(&line, "$1");
    let line = REFERENCE_LINK.replace_all(&line, "$1");
    line.replace("**", "").replace('*', "")
}

/// The blocks found so far, and the one being read.
#[derive(Default)]
struct Blocks {
    found: Vec<(usize, String)>,
    lines: Vec<String>,
    start: usize,
}

impl Blocks {
    /// End the block being read, if any.
    fn flush(&mut self) {
        if !self.lines.is_empty() {
            self.found.push((self.start, plain(&self.lines.join(" "))));
        }
        self.lines.clear();
    }
}

/// Each paragraph or list item: its first line number and its prose.
fn blocks(text: &str) -> Vec<(usize, String)> {
    let mut blocks = Blocks::default();
    let mut fence = false;
    for (index, line) in splitlines(text).into_iter().enumerate() {
        let stripped = line.trim();
        if stripped.starts_with("```") {
            fence = !fence;
            blocks.flush();
            continue;
        }
        let skip = fence
            || stripped.is_empty()
            || stripped.starts_with(['#', '|'])
            || stripped.starts_with("<!--")
            || REFERENCE_DEFINITION.is_match(stripped);
        if skip {
            blocks.flush();
            continue;
        }
        if LIST_ITEM.is_match(line) && !blocks.lines.is_empty() {
            blocks.flush();
        }
        if blocks.lines.is_empty() {
            blocks.start = index + 1;
        }
        blocks.lines.push(LIST_ITEM.replace(line, "").into_owned());
    }
    blocks.flush();
    blocks.found
}

/// Split prose into sentences: after `.`, `?`, `!` or `:`, at a run of
/// whitespace followed by more text. Parts with no letter are dropped.
fn sentences(prose: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut previous: Option<char> = None;
    let mut chars = prose.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c.is_whitespace() && previous.is_some_and(|p| matches!(p, '.' | '?' | '!' | ':')) {
            let mut end = at + c.len_utf8();
            while let Some(&(next_at, next)) = chars.peek() {
                if !next.is_whitespace() {
                    break;
                }
                end = next_at + next.len_utf8();
                chars.next();
            }
            if end < prose.len() {
                parts.push(prose.get(start..at).unwrap_or_default());
                start = end;
            }
            previous = None;
            continue;
        }
        previous = Some(c);
    }
    parts.push(prose.get(start..).unwrap_or_default());
    parts.into_iter().filter(|p| LETTER.is_match(p)).collect()
}

/// Every broken rule in one file's text.
fn check(relative: &Path, text: &str, standard: Standard) -> Vec<Prose> {
    let mut found = Vec::new();
    for (line, prose) in blocks(text) {
        let refuse = |broken, quoted: &str| Prose {
            path: relative.to_path_buf(),
            line,
            broken,
            standard,
            text: quoted.to_owned(),
        };
        if prose.contains(';') {
            found.push(refuse(Broken::Semicolon, &prose));
        }
        let parts = sentences(&prose);
        for sentence in &parts {
            let words = sentence.split_whitespace().count();
            if words > standard.words {
                found.push(refuse(Broken::LongSentence { words }, sentence));
            }
        }
        if standard.sentences.is_some_and(|limit| parts.len() > limit) {
            let start: String = prose.chars().take(160).collect();
            found.push(refuse(
                Broken::LongParagraph {
                    sentences: parts.len(),
                },
                &start,
            ));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use check_engine::System;
    use check_engine_test_support::at_line;
    use test_assert::assert_one;

    use super::*;

    fn words(n: usize) -> String {
        "word ".repeat(n)
    }

    /// The rules one file breaks.
    fn broken(path: &str, text: &str) -> Vec<Broken> {
        let path = Path::new(path);
        check(path, text, standard_for(path))
            .into_iter()
            .map(|p| p.broken)
            .collect()
    }

    const SEVEN: &str = "One. Two. Three. Four. Five. Six. Seven.\n";

    #[test]
    fn plain_prose_passes() {
        let cases = [
            (
                "docs/agents/rules.md",
                "- Log through the logger. Never print.\n".to_owned(),
            ),
            (
                "docs/agents/rules.md",
                "Run `a; b` here.\n\n```sh\na; b\n```\n".to_owned(),
            ),
            (
                "docs/agents/rules.md",
                format!("Before you start: {}.\n", words(20)),
            ),
            ("docs/agents/rules.md", format!("{}end.\n", words(24))),
            ("README.md", format!("{}end.\n", words(25))),
            ("README.md", SEVEN.to_owned()),
            (
                "docs/agents/rules.md",
                "| a; b |\n# A; b\n[x]: y; z\n<!-- a; b -->\n".to_owned(),
            ),
        ];
        for (path, text) in cases {
            assert_eq!(broken(path, &text), [], "{path}: {text:?}");
        }
    }

    #[test]
    fn a_long_sentence_in_an_agent_file_is_refused() {
        assert_eq!(
            broken("docs/agents/rules.md", &format!("{}end.\n", words(25))),
            [Broken::LongSentence { words: 26 }]
        );
    }

    #[test]
    fn a_long_sentence_in_a_doc_for_people_is_refused() {
        assert_eq!(
            broken("README.md", &format!("{}end.\n", words(30))),
            [Broken::LongSentence { words: 31 }]
        );
    }

    #[test]
    fn semicolons_are_refused_in_both_kinds_of_file() {
        assert_eq!(
            broken("AGENTS.md", "Do this; do that.\n"),
            [Broken::Semicolon]
        );
        assert_eq!(
            broken("docs/page.md", "Do this; do that.\n"),
            [Broken::Semicolon]
        );
        assert_eq!(
            broken("docs/agents/r.md", "> [!NOTE] a; b\n"),
            [Broken::Semicolon]
        );
    }

    #[test]
    fn six_sentences_in_an_agent_paragraph_pass() {
        assert_eq!(
            broken("AGENTS.md", "One. Two. Three. Four. Five. Six.\n"),
            []
        );
    }

    #[test]
    fn seven_sentences_in_an_agent_paragraph_are_refused() {
        assert_eq!(
            broken("AGENTS.md", SEVEN),
            [Broken::LongParagraph { sentences: 7 }]
        );
    }

    #[test]
    fn a_code_span_may_wrap_across_lines() {
        let text = "- Speed is not the reason. The 16 `xtask` lines of `_check-fast` took\n  \
                    1.72 s warm in all, each run as `cargo run -q --locked -p xtask --\n  \
                    CHECK` with `date` around it, on 2026-12-24. A `cargo run` start costs\n  \
                    about 0.045 s, so one call saves about 0.7 s.\n";
        assert_eq!(broken("docs/a.md", text), []);
    }

    #[test]
    fn a_line_that_starts_with_a_link_stays_in_its_paragraph() {
        let text = format!(
            "{}\n[the guide](https://example.org) {}.\n",
            words(20),
            words(20)
        );
        assert_eq!(
            broken("AGENTS.md", &text),
            [Broken::LongSentence { words: 43 }]
        );
    }

    #[test]
    fn a_link_reference_definition_is_not_prose() {
        assert_eq!(
            broken("AGENTS.md", "[guide]: https://example.org/a;b\n"),
            []
        );
    }

    #[test]
    fn list_items_are_blocks_of_their_own() {
        let text = format!("- {}.\n- {}.\n", words(20), words(20));
        assert_eq!(broken("AGENTS.md", &text), []);
        let seven_items = "- One.\n- Two.\n- Three.\n- Four.\n- Five.\n- Six.\n1. Seven.\n";
        assert_eq!(broken("AGENTS.md", seven_items), []);
        let joined = format!("{}\n{}.\n", words(20), words(20));
        // The trailing "." is a word of its own, as Python's split counts it.
        assert_eq!(
            broken("AGENTS.md", &joined),
            [Broken::LongSentence { words: 41 }]
        );
    }

    #[test]
    fn agent_files_follow_ste_and_the_rest_iso() {
        for path in ["AGENTS.md", "x/AGENTS.md", "docs/agents/r.md"] {
            assert_eq!(standard_for(Path::new(path)), STE, "{path}");
        }
        for path in [
            "README.md",
            "x/README.md",
            "docs/adr/0001-x.md",
            "docs/page.md",
        ] {
            assert_eq!(standard_for(Path::new(path)), ISO, "{path}");
        }
    }

    #[test]
    fn sentences_split_after_punctuation_and_space() {
        // Python: re.split(r"(?<=[.?!:])\s+(?=\S)", ...) gives the same.
        assert_eq!(
            sentences("A b. C d? E! F: g.h i"),
            ["A b.", "C d?", "E!", "F:", "g.h i"]
        );
        assert_eq!(sentences("End.   "), ["End.   "]);
        assert_eq!(sentences("1. 2. Three."), ["Three."]);
    }

    #[test]
    fn plain_reduces_code_links_and_emphasis() {
        assert_eq!(
            plain("Use `x; y` via [the guide](a;b) or [ref][r], **now** *please*."),
            "Use code via the guide or ref, now please."
        );
    }

    #[test]
    fn the_refusal_quotes_the_text_and_names_the_standard() {
        let found = check(Path::new("AGENTS.md"), "Do this; do that.\n", STE);
        let only = assert_one!("the problems of one semicolon", found);
        assert_eq!(
            Refusal::from(only),
            at_line(
                "AGENTS.md",
                1,
                "a semicolon joins two sentences.",
                "Write two sentences instead (ASD-STE100)."
            )
            .with(Detail::Quote("Do this; do that.".to_owned()))
        );
    }

    #[test]
    fn a_long_quote_is_cut_at_200_characters() {
        let text = format!("{}end; more.\n", "x".repeat(300));
        let found = check(Path::new("README.md"), &text, ISO);
        let only = Refusal::from(assert_one!("the problems of one long block", found));
        assert_eq!(only.details(), [Detail::Quote("x".repeat(200))]);
    }

    #[test]
    fn run_reads_the_files_it_is_given_from_the_root() {
        let dir =
            crate::support::tree(&[("AGENTS.md", "A; b.\n"), ("docs/agents/r.md", "Fine.\n")]);
        let input = check_engine_test_support::input(dir.path(), &System);
        let paths = [
            PathBuf::from("AGENTS.md"),
            PathBuf::from("docs/agents/r.md"),
        ];
        let found = run(&input, &paths).unwrap();
        let only = assert_one!("the problems found under the root", &found);
        assert_eq!(only.path, PathBuf::from("AGENTS.md"));
    }
}
