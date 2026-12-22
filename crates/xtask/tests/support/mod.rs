//! Test helpers shared by xtask's unit tests, which include this file
//! from `src/main.rs`, and by `tests/cli.rs`.
//!
//! Both test builds must use every public helper here, or the build fails
//! on dead code. A helper that only one side needs lives beside that side.
//! The helpers fail loudly with `expect`, which clippy allows in the unit
//! tests and `tests/cli.rs` allows for its whole crate.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

/// Write `text` to `path`, making its folders first.
pub(crate) fn write_file(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("make the file's folders");
    }
    fs::write(path, text).expect("write the file");
}

/// A fresh scratch folder holding `files`, each a path under the folder
/// and its text.
pub(crate) fn tree(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().expect("make a scratch folder");
    for (path, text) in files {
        write_file(&dir.path().join(path), text);
    }
    dir
}

/// `text` with each `{key}` replaced by its word. A check's tests write
/// the words the check refuses this way, spelled with an escape such as
/// `"sle\u{65}p"`, so the test file itself never holds one.
pub(crate) fn hide(text: &str, words: &[(&str, &str)]) -> String {
    words.iter().fold(text.to_owned(), |text, (key, word)| {
        text.replace(&format!("{{{key}}}"), word)
    })
}
