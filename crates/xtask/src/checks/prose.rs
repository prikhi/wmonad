//! `prose`: hold the Markdown prose to the plain-language rules
//! (`docs/agents/docs-style.md`, "Which standard applies").
//!
//! Agent files (`AGENTS.md`, `docs/agents/`) follow ASD-STE100: at most 25
//! words in a sentence, at most six sentences in a paragraph, no
//! semicolons. Docs for people (`README.md`, the rest of `docs/`) follow
//! ISO 24495-1, which sets no word count: here a sentence over 30 words is
//! a run-on to split, and semicolons are refused as well. Code, tables and
//! headings are skipped.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::files::{self, ReadError};
use crate::refusal::{Refusal, report};

const RULES: &str = "docs/agents/docs-style.md, \"Which standard applies\"";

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
static LETTER: LazyLock<Regex> = LazyLock::new(|| pattern("[A-Za-z]"));

/// A pattern written in this file, which the tests compile.
fn pattern(text: &str) -> Regex {
    Regex::new(text).unwrap_or_else(|err| unreachable!("a fixed pattern compiles: {err}"))
}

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

impl Refusal for Prose {
    const CHECK: &'static str = "prose";

    fn place(&self) -> String {
        format!("{}:{}", self.path.display(), self.line)
    }

    fn what(&self) -> String {
        match self.broken {
            Broken::Semicolon => "a semicolon joins two sentences.".to_owned(),
            Broken::LongSentence { words } => format!(
                "a sentence has {words} words; the limit is {}.",
                self.standard.words
            ),
            Broken::LongParagraph { sentences } => format!(
                "a paragraph has {sentences} sentences; the limit is {}.",
                self.standard.sentences.unwrap_or_default()
            ),
        }
    }

    fn fix(&self) -> String {
        let name = self.standard.name;
        match self.broken {
            Broken::Semicolon => format!("Write two sentences instead ({name})."),
            Broken::LongSentence { .. } => format!("Split it into shorter sentences ({name})."),
            Broken::LongParagraph { .. } => {
                format!("Split it into paragraphs, one topic each ({name}).")
            }
        }
    }

    fn show(&self) -> String {
        let quoted: String = self.text.trim().chars().take(200).collect();
        format!(
            "\n{}: {}: {}\n\n    {quoted}\n\n{}\n",
            Self::CHECK,
            self.place(),
            self.what(),
            self.fix()
        )
    }

    fn stderr(refusals: &[Self]) -> String {
        format!(
            "{}\n{} problem(s). Rules: {RULES}\n\n",
            report(refusals),
            refusals.len()
        )
    }
}

/// Check `paths` (from `root`), or every Markdown file under `root` when
/// there are none, except under `.git` and `.direnv` and `CLAUDE` files.
///
/// # Errors
///
/// Fails when a file or folder cannot be read.
pub(crate) fn run(root: &Path, paths: &[PathBuf]) -> Result<Vec<Prose>, ReadError> {
    let listed;
    let paths = if paths.is_empty() {
        listed = files::under(root, Path::new(""), "md")?
            .into_iter()
            .filter(|p| {
                let hidden = p
                    .components()
                    .any(|c| matches!(c, Component::Normal(n) if n == ".git" || n == ".direnv"));
                let claude = p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().contains("CLAUDE"));
                !hidden && !claude
            })
            .collect::<Vec<_>>();
        &listed
    } else {
        paths
    };
    let mut refusals = Vec::new();
    for relative in paths {
        let Some(standard) = standard_for(relative) else {
            continue;
        };
        let text = files::read(&root.join(relative))?;
        refusals.extend(check(relative, &text, standard));
    }
    Ok(refusals)
}

/// The standard a file follows, or `None` for files no standard covers.
fn standard_for(relative: &Path) -> Option<Standard> {
    let parts: Vec<String> = relative
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let name = parts.last()?;
    if relative.extension().is_none_or(|e| e != "md") || parts.iter().any(|p| p == "snippets") {
        return None;
    }
    if name == "AGENTS.md" || parts.get(..2).is_some_and(|p| p == ["docs", "agents"]) {
        return Some(STE);
    }
    if name == "README.md" || parts.first().is_some_and(|p| p == "docs") {
        return Some(ISO);
    }
    None
}

/// A line's prose: code spans, links and emphasis reduced to words.
fn plain(line: &str) -> String {
    let line = CODE_SPAN.replace_all(line, "code");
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
            self.found.push((self.start, self.lines.join(" ")));
        }
        self.lines.clear();
    }
}

/// Each paragraph or list item: its first line number and its prose.
fn blocks(text: &str) -> Vec<(usize, String)> {
    let mut blocks = Blocks::default();
    let mut fence = false;
    for (index, line) in files::splitlines(text).into_iter().enumerate() {
        let stripped = line.trim();
        if stripped.starts_with("```") {
            fence = !fence;
            blocks.flush();
            continue;
        }
        let skip = fence
            || stripped.is_empty()
            || (stripped.starts_with(['#', '|', '[']) || stripped.starts_with("<!--"))
                && !stripped.starts_with("[!");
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
        blocks.lines.push(plain(&LIST_ITEM.replace(line, "")));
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
    use super::*;

    fn words(n: usize) -> String {
        "word ".repeat(n)
    }

    /// The rules one file breaks.
    fn broken(path: &str, text: &str) -> Vec<Broken> {
        let path = Path::new(path);
        standard_for(path)
            .map_or_else(Vec::new, |standard| check(path, text, standard))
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
    fn files_outside_the_standards_are_left_alone() {
        for path in [
            "notes.md",
            "docs/snippets/x.md",
            "docs/page.txt",
            "CHANGELOG.md",
        ] {
            assert_eq!(standard_for(Path::new(path)), None, "{path}");
        }
        assert_eq!(standard_for(Path::new("x/AGENTS.md")), Some(STE));
        assert_eq!(standard_for(Path::new("x/README.md")), Some(ISO));
        assert_eq!(standard_for(Path::new("docs/adr/0001-x.md")), Some(ISO));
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
    fn the_report_quotes_and_counts() {
        let found = check(Path::new("AGENTS.md"), "Do this; do that.\n", STE);
        assert_eq!(
            Prose::stderr(&found),
            "\nprose: AGENTS.md:1: a semicolon joins two sentences.\n\n    Do this; do that.\n\nWrite two sentences instead (ASD-STE100).\n\n1 problem(s). Rules: docs/agents/docs-style.md, \"Which standard applies\"\n\n"
        );
    }

    #[test]
    fn run_walks_the_root_but_skips_claude_and_git() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("AGENTS.md", "A; b.\n"),
            ("CLAUDE.md", "A; b.\n"),
            (".git/x/AGENTS.md", "A; b.\n"),
            ("docs/agents/r.md", "Fine.\n"),
        ] {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let found = run(dir.path(), &[]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, PathBuf::from("AGENTS.md"));
        assert_eq!(
            run(dir.path(), &[PathBuf::from("docs/agents/r.md")]).unwrap(),
            []
        );
    }
}
