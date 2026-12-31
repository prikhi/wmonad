//! The versions lock, `protocol/versions.lock`: each protocol version with
//! a fingerprint of the schema it names, one line per version, written by
//! `just gen` and never changed (ADR 0012).
//!
//! The protocol version follows every schema change. So the schema's own
//! version must have no line yet, or a line with the schema's fingerprint:
//! a schema that changed while its version did not is refused.
//!
//! A fingerprint names the format of the text it hashes, so a later change
//! to that text adds a line beside the old ones and never edits them: a
//! line of another format is not compared.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::schema::{Body, Schema, Shape, Type, Version};

/// The lock, from the repository root.
pub(crate) const LOCK: &str = "protocol/versions.lock";

/// The lock's opening comment, which `gen` writes when it makes the file.
const HEADER: &str = "# Each protocol version with a fingerprint of its schema (ADR 0012).\n# Written by `just gen`. Never edit or remove a line.\n";

/// Why the lock could not be brought up to date.
#[derive(Debug, Error)]
pub(crate) enum LockError {
    /// The schema changed, but its version did not.
    #[error(
        "the schema changed, but its version {version} did not: {LOCK} holds {locked} for it and the schema is {found}. An addition gives each new element the next minor in its `since`; when another branch already took that minor, take the one after. A break (a removal, or a changed key, type, frame type, frame cap or state cap) takes the next major: ask the owner first. A renamed message or enum changes the fingerprint too: ask the owner (docs/agents/protocol.md)"
    )]
    Stale {
        /// The schema's version, such as `1.0`.
        version: String,
        /// The fingerprint the lock holds for it.
        locked: String,
        /// The schema's fingerprint.
        found: String,
    },
    /// A version below the newest one the lock holds in its major: the
    /// schema took back what a version added, which is a break.
    #[error(
        "the schema is version {version}, below {newest}, which {LOCK} already holds: taking back what a version added is a break, which takes the next major: ask the owner first"
    )]
    Behind {
        /// The schema's version.
        version: String,
        /// The newest version of the same major in the lock.
        newest: String,
    },
    /// Two lines of one version and one fingerprint format.
    #[error(
        "{LOCK} holds version {version} twice; one line of each version is kept, so remove the line a branch added by hand"
    )]
    Twice {
        /// The version.
        version: String,
    },
    /// A line that is no version and fingerprint.
    #[error("{LOCK}:{line}: not a version and a fingerprint: {text:?}")]
    Malformed {
        /// The line, from 1.
        line: usize,
        /// Its text.
        text: String,
    },
    /// The lock could not be read or written.
    #[error("could not update {path}: {source}")]
    Io {
        /// The lock.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
}

/// One line of the lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The protocol version, such as `1.0`.
    pub(crate) version: String,
    /// The schema's fingerprint, such as `fnv1a64:...`.
    pub(crate) fingerprint: String,
}

/// The entries of a lock's `text`, skipping comments and blank lines.
///
/// # Errors
///
/// Fails on a line that is no version and fingerprint.
pub(crate) fn entries(text: &str) -> Result<Vec<Entry>, LockError> {
    let mut found = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some(version), Some(fingerprint), None) => found.push(Entry {
                version: version.to_owned(),
                fingerprint: fingerprint.to_owned(),
            }),
            _ => {
                return Err(LockError::Malformed {
                    line: i + 1,
                    text: raw.to_owned(),
                });
            }
        }
    }
    Ok(found)
}

/// Bring the lock under `root` up to date with `schema`: add a line for the
/// schema's version when it has none, and change nothing else.
///
/// # Errors
///
/// Fails when the lock holds another fingerprint for the schema's version,
/// holds a line it cannot read, or cannot be read or written.
pub(crate) fn update(root: &Path, schema: &Schema) -> Result<(), LockError> {
    let path = root.join(LOCK);
    let failed = |source| LockError::Io {
        path: path.clone(),
        source,
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => HEADER.to_owned(),
        Err(err) => return Err(failed(err)),
    };
    let version = version_text(schema.version);
    let found = fingerprint(schema);
    // Only lines of this fingerprint format can be compared.
    let current: Vec<Entry> = entries(&text)?
        .into_iter()
        .filter(|e| e.fingerprint.starts_with(FORMAT))
        .collect();
    for (i, entry) in current.iter().enumerate() {
        if current[..i].iter().any(|e| e.version == entry.version) {
            return Err(LockError::Twice {
                version: entry.version.clone(),
            });
        }
    }
    let newest = current
        .iter()
        .filter_map(|e| parse_version(&e.version))
        .filter(|v| v.major == schema.version.major)
        .max_by_key(|v| v.minor);
    if let Some(newest) = newest.filter(|v| v.minor > schema.version.minor) {
        return Err(LockError::Behind {
            version,
            newest: version_text(newest),
        });
    }
    if let Some(entry) = current.into_iter().find(|e| e.version == version) {
        if entry.fingerprint == found {
            return Ok(());
        }
        return Err(LockError::Stale {
            version,
            locked: entry.fingerprint,
            found,
        });
    }
    let mut out = text;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    writeln!(out, "{version} {found}").unwrap_or_default();
    fs::write(&path, out).map_err(failed)
}

/// A version as the lock writes it: `1.0`.
fn version_text(version: Version) -> String {
    format!("{}.{}", version.major, version.minor)
}

/// A version the lock wrote, or `None` for one it did not.
fn parse_version(text: &str) -> Option<Version> {
    let (major, minor) = text.split_once('.')?;
    Some(Version {
        major: major.parse().ok()?,
        minor: minor.parse().ok()?,
    })
}

/// The start of a fingerprint of this format: the hash, and the version
/// of [`canonical`]'s text, raised whenever that text changes.
const FORMAT: &str = "fnv1a64-c1:";

/// The fingerprint of `schema`: FNV-1a, 64 bits, of [`canonical`]. It
/// detects a change, so a schema that differs gets another fingerprint; no
/// adversary is in the loop, so a cryptographic hash would add nothing.
pub(crate) fn fingerprint(schema: &Schema) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let hash = canonical(schema).bytes().fold(OFFSET, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(PRIME)
    });
    format!("{FORMAT}{hash:016x}")
}

/// What the schema says on the wire, one fact per line: each family with
/// its major and frame cap, and its state cap when it sets one; each enum
/// by name, with each value's number; each message by name, with its frame type and each field's or variant's
/// key and type; and every `since`. Messages and enums come sorted by name,
/// and members by number, so the order of a file changes nothing. Comments
/// and the names of fields, variants, values and oneofs change nothing
/// either: none of them goes on the wire. Messages and enums keep their
/// names, as fields name their types by them.
pub(crate) fn canonical(schema: &Schema) -> String {
    let mut out = String::new();
    for family in &schema.families {
        let cap = family
            .frame_cap
            .map_or_else(|| "-".to_owned(), |cap| cap.to_string());
        writeln!(out, "family {} v{} cap {cap}", family.name, family.major).unwrap_or_default();
        // Only a schema that sets the state cap has its line, so the
        // fingerprints of the versions before it stay as they are.
        if let Some(state) = family.state_cap {
            writeln!(out, "state cap {state}").unwrap_or_default();
        }
        let mut enums: Vec<_> = family.enums.iter().collect();
        enums.sort_by(|a, b| a.name.cmp(&b.name));
        for e in enums {
            writeln!(out, "enum {} since {}", e.name, e.since).unwrap_or_default();
            let mut values: Vec<_> = e.values.iter().collect();
            values.sort_by_key(|v| v.number);
            for v in values {
                writeln!(out, "value {} since {}", v.number, v.since).unwrap_or_default();
            }
        }
        let mut messages: Vec<_> = family.messages.iter().collect();
        messages.sort_by(|a, b| a.name.cmp(&b.name));
        for m in messages {
            let frame = m
                .frame_type
                .map_or_else(|| "-".to_owned(), |frame| frame.to_string());
            writeln!(out, "message {} since {} frame {frame}", m.name, m.since).unwrap_or_default();
            match &m.body {
                Body::Record(fields) => {
                    let mut fields: Vec<_> = fields.iter().collect();
                    fields.sort_by_key(|f| f.key);
                    for f in fields {
                        writeln!(out, "field {} {} since {}", f.key, shape(&f.shape), f.since)
                            .unwrap_or_default();
                    }
                }
                Body::Union(oneof) => {
                    let mut variants: Vec<_> = oneof.variants.iter().collect();
                    variants.sort_by_key(|v| v.key);
                    for v in variants {
                        writeln!(out, "variant {} {} since {}", v.key, ty(&v.ty), v.since)
                            .unwrap_or_default();
                    }
                }
            }
        }
    }
    out
}

fn shape(shape: &Shape) -> String {
    match shape {
        Shape::Required(t) => format!("required {}", ty(t)),
        Shape::Optional(t) => format!("optional {}", ty(t)),
        Shape::Repeated(t) => format!("repeated {}", ty(t)),
        Shape::Map(k, v) => format!("map {} {}", ty(k), ty(v)),
    }
}

fn ty(ty: &Type) -> String {
    match ty {
        Type::Bool => "bool".to_owned(),
        Type::U32 => "uint32".to_owned(),
        Type::U64 => "uint64".to_owned(),
        Type::I32 => "int32".to_owned(),
        Type::I64 => "int64".to_owned(),
        Type::F32 => "float".to_owned(),
        Type::F64 => "double".to_owned(),
        Type::String => "string".to_owned(),
        Type::Bytes => "bytes".to_owned(),
        Type::Message(name) => format!("message {}.{}", name.family, name.name),
        Type::Enum(name) => format!("enum {}.{}", name.family, name.name),
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_err, assert_matches, assert_not_contains, hint};

    use super::*;
    use crate::codegen::sample::{enumeration, family, record, schema};
    use crate::codegen::schema::{Family, Field, Name, Oneof, Variant};
    use crate::support::tree;

    fn named(name: &str) -> Name {
        Name {
            family: "windows".to_owned(),
            name: name.to_owned(),
        }
    }

    /// A family of a record of a `u32` under key 1 and a list of `Kind`s
    /// under key 2, a union of a `Raise` under key 1, and an enum.
    fn windows() -> Family {
        let mut choice = record("Choice", &[]);
        choice.body = Body::Union(Oneof {
            name: "choice".to_owned(),
            variants: vec![Variant {
                name: "raise".to_owned(),
                key: 1,
                ty: Type::Message(named("Raise")),
                since: 0,
                doc: "D.".to_owned(),
                boxed: false,
            }],
        });
        family(
            "windows",
            vec![
                record(
                    "Raise",
                    &[
                        ("window", Shape::Required(Type::U32)),
                        ("kinds", Shape::Repeated(Type::Enum(named("Kind")))),
                    ],
                ),
                choice,
            ],
            vec![enumeration("Kind", &["KIND_A", "KIND_B"])],
        )
    }

    /// One change to the family of [`windows`], named.
    type Edit = (&'static str, fn(&mut Family));

    /// The record's fields.
    #[track_caller]
    fn fields(family: &mut Family) -> &mut Vec<Field> {
        assert_matches!(
            "the body of the family's first message",
            &mut family.messages[0].body,
            Body::Record(fields) => fields
        )
    }

    /// The union's variants.
    #[track_caller]
    fn variants(family: &mut Family) -> &mut Vec<Variant> {
        assert_matches!(
            "the body of the family's second message",
            &mut family.messages[1].body,
            Body::Union(oneof) => &mut oneof.variants
        )
    }

    fn edited(edit: fn(&mut Family)) -> String {
        let mut family = windows();
        edit(&mut family);
        fingerprint(&schema(vec![family]))
    }

    #[test]
    fn only_a_set_state_cap_adds_a_line() {
        // The versions the lock holds were fingerprinted before the state
        // cap existed, so a schema without one must give the same text.
        let without = canonical(&schema(vec![windows()]));
        assert_not_contains!(
            "the canonical text without a state cap",
            "state cap",
            &without
        );
        let mut family = windows();
        family.state_cap = Some(32);
        let with = canonical(&schema(vec![family]));
        assert_contains!(
            "the canonical text with a state cap",
            "state cap 32\n",
            &with
        );
        assert_eq!(with.replace("state cap 32\n", ""), without);
    }

    #[test]
    fn every_fact_on_the_wire_changes_the_fingerprint() {
        let base = fingerprint(&schema(vec![windows()]));
        let edits: [Edit; 17] = [
            ("the family", |f| f.name = "outputs".to_owned()),
            ("the major", |f| f.major = 2),
            ("the frame cap", |f| f.frame_cap = Some(64)),
            ("the state cap", |f| f.state_cap = Some(32)),
            ("a frame type", |f| f.messages[0].frame_type = Some(4)),
            ("a message's name", |f| {
                f.messages[0].name = "Lower".to_owned();
            }),
            ("a message's since", |f| f.messages[0].since = 1),
            ("an enum's name", |f| f.enums[0].name = "Sort".to_owned()),
            ("an enum's since", |f| f.enums[0].since = 1),
            ("an enum value's number", |f| {
                f.enums[0].values[1].number = 5;
            }),
            ("an enum value's since", |f| f.enums[0].values[1].since = 1),
            ("a field's key", |f| fields(f)[0].key = 3),
            ("a field's since", |f| fields(f)[0].since = 1),
            ("a field's shape", |f| {
                fields(f)[0].shape = Shape::Optional(Type::U32);
            }),
            ("a field's type", |f| {
                fields(f)[1].shape = Shape::Repeated(Type::Message(named("Kind")));
            }),
            ("a variant's key", |f| variants(f)[0].key = 2),
            ("a variant's since", |f| variants(f)[0].since = 1),
        ];
        for (what, edit) in edits {
            assert_ne!(edited(edit), base, "{what}");
        }
        let map = |key: Type| edited_with(Shape::Map(key, Type::U32));
        assert_ne!(map(Type::String), map(Type::U32), "a map's key type");
    }

    /// The fingerprint of [`windows`] with its record's first field of `shape`.
    #[track_caller]
    fn edited_with(shape: Shape) -> String {
        let mut family = windows();
        fields(&mut family)[0].shape = shape;
        fingerprint(&schema(vec![family]))
    }

    #[test]
    fn names_off_the_wire_comments_and_order_change_nothing() {
        let base = fingerprint(&schema(vec![windows()]));
        let edits: [Edit; 7] = [
            ("a comment", |f| f.messages[0].doc = "Another.".to_owned()),
            ("a field's name", |f| fields(f)[0].name = "id".to_owned()),
            ("a variant's name", |f| {
                variants(f)[0].name = "lift".to_owned();
            }),
            ("a value's name", |f| {
                f.enums[0].values[0].name = "KIND_Z".to_owned();
            }),
            ("the order of messages", |f| f.messages.reverse()),
            ("the order of fields", |f| fields(f).reverse()),
            ("the order of values", |f| f.enums[0].values.reverse()),
        ];
        for (what, edit) in edits {
            assert_eq!(edited(edit), base, "{what}");
        }
    }

    #[test]
    fn gen_adds_a_line_for_a_new_version_and_keeps_the_rest() {
        let dir = tree(&[("protocol/wmonad/options.proto", "")]);
        let v1 = schema(vec![windows()]);
        update(dir.path(), &v1).unwrap();
        let first = fs::read_to_string(dir.path().join(LOCK)).unwrap();
        assert_eq!(first, format!("{HEADER}1.0 {}\n", fingerprint(&v1)));
        // Running again changes nothing.
        update(dir.path(), &v1).unwrap();
        assert_eq!(fs::read_to_string(dir.path().join(LOCK)).unwrap(), first);
        let mut next = windows();
        next.messages[0].since = 1;
        let mut v1_1 = schema(vec![next]);
        v1_1.version.minor = 1;
        update(dir.path(), &v1_1).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(LOCK)).unwrap(),
            format!("{first}1.1 {}\n", fingerprint(&v1_1))
        );
    }

    #[test]
    fn a_schema_that_changed_without_its_version_is_refused() {
        let dir = tree(&[("protocol/wmonad/options.proto", "")]);
        update(dir.path(), &schema(vec![windows()])).unwrap();
        let before = fs::read_to_string(dir.path().join(LOCK)).unwrap();
        let mut changed = windows();
        changed.messages.push(record("Close", &[]));
        let err = assert_err!(
            "the update with a schema that changed under its version",
            update(dir.path(), &schema(vec![changed]))
        );
        assert_matches!(
            "the error of a schema that changed under its version",
            &err,
            LockError::Stale { version, .. } if version == "1.0"
        );
        assert_contains!(
            "the error's text",
            "the next minor in its `since`",
            &err.to_string()
        );
        // A refused schema leaves the lock as it was.
        assert_eq!(fs::read_to_string(dir.path().join(LOCK)).unwrap(), before);
    }

    /// A repository root whose lock holds `lines` under its header.
    #[track_caller]
    fn locked(lines: &str) -> tempfile::TempDir {
        tree(&[(LOCK, &format!("{HEADER}{lines}"))])
    }

    #[test]
    fn a_version_below_the_newest_of_its_major_is_refused() {
        let v1 = schema(vec![windows()]);
        let dir = locked(&format!(
            "1.0 {}\n1.1 {FORMAT}0000000000000001\n",
            fingerprint(&v1)
        ));
        assert_matches!(
            "the update with a version below the newest of its major",
            update(dir.path(), &v1),
            Err(LockError::Behind { version, newest }) if version == "1.0" && newest == "1.1"
        );
        // Positive control: a newer version of another major is no bar.
        let other = locked(&format!(
            "1.0 {}\n2.3 {FORMAT}0000000000000001\n",
            fingerprint(&v1)
        ));
        update(other.path(), &v1).unwrap();
    }

    #[test]
    fn a_version_locked_twice_is_refused() {
        let dir = locked(&format!(
            "1.0 {FORMAT}0000000000000001\n1.0 {FORMAT}0000000000000002\n"
        ));
        assert_matches!(
            "the update with a lock that holds a version twice",
            update(dir.path(), &schema(vec![windows()])),
            Err(LockError::Twice { version }) if version == "1.0"
        );
    }

    #[test]
    fn a_line_of_an_older_format_is_kept_and_not_compared() {
        let v1 = schema(vec![windows()]);
        let old = "1.0 fnv1a64-c0:0000000000000001\n";
        let dir = locked(old);
        update(dir.path(), &v1).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(LOCK)).unwrap(),
            format!("{HEADER}{old}1.0 {}\n", fingerprint(&v1))
        );
    }

    #[test]
    fn a_lock_that_cannot_be_read_is_an_error_and_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = locked("1.0 fnv1a64-c1:0000000000000001\n");
        let path = dir.path().join(LOCK);
        // Write-only: a lock that is there but unreadable is not a new one.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
        let err = assert_err!(
            "the update with a lock that cannot be read",
            update(dir.path(), &schema(vec![windows()]))
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert_matches!(
            "the error of a lock that cannot be read",
            &err,
            LockError::Io { .. }
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{HEADER}1.0 fnv1a64-c1:0000000000000001\n")
        );
    }

    #[test]
    fn a_line_that_is_no_version_and_fingerprint_is_refused() {
        assert_eq!(
            entries("# c\n\n1.0 fnv1a64:01\n").unwrap(),
            [Entry {
                version: "1.0".to_owned(),
                fingerprint: "fnv1a64:01".to_owned()
            }]
        );
        for line in ["1.0", "1.0 a b"] {
            assert_matches!(
                hint: hint!("the entries of a lock whose second line is").with(line),
                entries(&format!("# c\n{line}\n")),
                Err(LockError::Malformed { line: 2, .. })
            );
        }
    }
}
