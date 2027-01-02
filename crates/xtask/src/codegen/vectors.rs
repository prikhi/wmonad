//! The shared test vectors (ADR 0007): byte files under
//! `protocol/vectors/` that both languages' tests decode.
//!
//! Each message that travels in a frame has a vector under its protocol
//! version: `<major>.<minor>/<family>/<Message>.cbor`, the bytes a reader
//! is given, and `<Message>.expected.cbor`, the canonical bytes of the
//! value it must decode them to. They come from one fixed sample of the
//! message: every field present, each list and map with one entry, each
//! oneof as its first variant, each enum as its last value, and each
//! number past a one-byte head. The given bytes also carry keys no schema
//! can name, of every CBOR type and every indefinite length, some nested,
//! in each of the message's maps but a oneof's, for the reader to skip
//! (ADR 0034).
//!
//! Only the vectors of the schema's major version are read: a new major is
//! a new wire, which an older major's vectors do not speak. They stay as
//! they are.
//!
//! `invalid/` holds frames for a frame reader: one cut short, which it
//! waits on, one of a type no message has, which it reads for the session
//! to refuse, and one whose length is over the cap, which it refuses.
//!
//! `just gen` writes a vector that is missing, and never rewrites one, so
//! a vector on `master` stays as it is (ADR 0007). It then
//! writes the tables that the tests in both languages read the vectors
//! from.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use super::File;
use super::names::{pascal, type_name};
use super::schema::{Body, Message, Name, Schema, Shape, Type};
use crate::files;

/// The vectors' folder, from the repository root.
pub(crate) const VECTORS: &str = "protocol/vectors";
/// The invalid frames' folder, inside [`VECTORS`].
const INVALID: &str = "invalid";
/// The first key the unknown entries take. Protobuf's field numbers stop
/// below it, so no schema can ever name one.
const UNKNOWN_KEY: u64 = 1 << 29;
/// The type number of the invalid frame of an unknown type, one no message
/// has.
pub(crate) const UNKNOWN_TYPE: u32 = 999;

/// One CBOR value, as the vectors need them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cbor {
    /// An unsigned integer.
    Uint(u64),
    /// The negative integer `-1 - n`.
    Nint(u64),
    /// A byte string.
    Bytes(Vec<u8>),
    /// A text string.
    Text(String),
    /// An array of a definite length.
    Array(Vec<Self>),
    /// An array of an indefinite length, ended by a break.
    IndefiniteArray(Vec<Self>),
    /// A map of a definite length, its entries in the order given.
    Map(Vec<(Self, Self)>),
    /// A map of an indefinite length, ended by a break.
    IndefiniteMap(Vec<(Self, Self)>),
    /// A byte string of an indefinite length, in chunks.
    IndefiniteBytes(Vec<Vec<u8>>),
    /// A text string of an indefinite length, in chunks.
    IndefiniteText(Vec<String>),
    /// A simple value of one byte, 32 or more.
    Simple(u8),
    /// `true` or `false`.
    Bool(bool),
    /// `null`.
    Null,
    /// `undefined`.
    Undefined,
    /// A half-precision float, by its bits.
    F16(u16),
    /// A single-precision float.
    F32(f32),
    /// A double-precision float.
    F64(f64),
    /// A tagged value.
    Tag(u64, Box<Self>),
}

impl Cbor {
    /// The value's bytes: definite lengths unless asked otherwise, and the
    /// shortest head for each number.
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Self::Uint(n) => head(0, *n, out),
            Self::Nint(n) => head(1, *n, out),
            Self::Bytes(bytes) => {
                head(2, len(bytes.len()), out);
                out.extend_from_slice(bytes);
            }
            Self::Text(text) => {
                head(3, len(text.len()), out);
                out.extend_from_slice(text.as_bytes());
            }
            Self::Array(items) => {
                head(4, len(items.len()), out);
                for item in items {
                    item.encode(out);
                }
            }
            Self::IndefiniteArray(items) => {
                out.push(0x9f);
                for item in items {
                    item.encode(out);
                }
                out.push(0xff);
            }
            Self::Map(entries) => {
                head(5, len(entries.len()), out);
                for (key, value) in entries {
                    key.encode(out);
                    value.encode(out);
                }
            }
            Self::IndefiniteMap(entries) => {
                out.push(0xbf);
                for (key, value) in entries {
                    key.encode(out);
                    value.encode(out);
                }
                out.push(0xff);
            }
            Self::IndefiniteBytes(chunks) => {
                out.push(0x5f);
                for chunk in chunks {
                    Self::Bytes(chunk.clone()).encode(out);
                }
                out.push(0xff);
            }
            Self::IndefiniteText(chunks) => {
                out.push(0x7f);
                for chunk in chunks {
                    Self::Text(chunk.clone()).encode(out);
                }
                out.push(0xff);
            }
            Self::Simple(value) => out.extend([0xf8, *value]),
            Self::Tag(tag, value) => {
                head(6, *tag, out);
                value.encode(out);
            }
            Self::Bool(false) => out.push(0xf4),
            Self::Bool(true) => out.push(0xf5),
            Self::Null => out.push(0xf6),
            Self::Undefined => out.push(0xf7),
            Self::F16(bits) => {
                out.push(0xf9);
                out.extend_from_slice(&bits.to_be_bytes());
            }
            Self::F32(value) => {
                out.push(0xfa);
                out.extend_from_slice(&value.to_be_bytes());
            }
            Self::F64(value) => {
                out.push(0xfb);
                out.extend_from_slice(&value.to_be_bytes());
            }
        }
    }

    /// The value's bytes.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode(&mut out);
        out
    }
}

/// A length as a CBOR argument.
fn len(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The head of a value of `major` type with argument `n`, in its shortest
/// form: the major type in the top three bits, plus the argument or the
/// size of the bytes that follow it.
fn head(major: u8, n: u64, out: &mut Vec<u8>) {
    let kind = major << 5;
    if let Ok(small) = u8::try_from(n)
        && small < 24
    {
        out.push(kind + small);
    } else if let Ok(byte) = u8::try_from(n) {
        out.extend([kind + 0x18, byte]);
    } else if let Ok(short) = u16::try_from(n) {
        out.push(kind + 0x19);
        out.extend_from_slice(&short.to_be_bytes());
    } else if let Ok(word) = u32::try_from(n) {
        out.push(kind + 0x1a);
        out.extend_from_slice(&word.to_be_bytes());
    } else {
        out.push(kind + 0x1b);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

/// The entries a reader must skip, one of each CBOR type and of each
/// indefinite length, some nested inside others, under keys no schema can
/// name.
fn unknown_entries() -> Vec<(Cbor, Cbor)> {
    let values = [
        Cbor::Uint(u64::MAX),
        Cbor::Nint(u64::MAX),
        Cbor::Bytes(vec![0, 255]),
        Cbor::Text("unknown".to_owned()),
        Cbor::Array(vec![Cbor::Uint(1), Cbor::Text("a".to_owned())]),
        Cbor::IndefiniteArray(vec![Cbor::Uint(1)]),
        Cbor::Map(vec![(Cbor::Uint(1), Cbor::Bool(false))]),
        Cbor::IndefiniteMap(vec![(
            Cbor::Text("deep".to_owned()),
            Cbor::IndefiniteArray(vec![Cbor::Map(vec![(
                Cbor::Uint(2),
                Cbor::IndefiniteBytes(vec![vec![1], vec![2, 3]]),
            )])]),
        )]),
        Cbor::IndefiniteBytes(vec![vec![0], vec![1, 2]]),
        Cbor::IndefiniteText(vec!["un".to_owned(), "known".to_owned()]),
        Cbor::Tag(1, Box::new(Cbor::Uint(0))),
        Cbor::Tag(1 << 40, Box::new(Cbor::Text("t".to_owned()))),
        Cbor::Bool(true),
        Cbor::Null,
        Cbor::Undefined,
        Cbor::Simple(255),
        Cbor::F16(0x3e00),
        Cbor::F32(1.5),
        Cbor::F64(-0.25),
    ];
    values
        .into_iter()
        .zip(UNKNOWN_KEY..)
        .map(|(value, key)| (Cbor::Uint(key), value))
        .collect()
}

/// The fixed sample of the message `name` of `schema`, with unknown
/// entries in each of its maps when `unknown` holds. `None` when `name`, a
/// type it holds, an enum without values or a oneof without variants is
/// not in the schema, which the loader rules out.
pub(crate) fn sample(schema: &Schema, name: &Name, unknown: bool) -> Option<Cbor> {
    let message = find_message(schema, name)?;
    Some(match &message.body {
        Body::Record(fields) => {
            let mut entries: Vec<(Cbor, Cbor)> = fields
                .iter()
                .map(|field| {
                    let value = match &field.shape {
                        Shape::Required(ty) | Shape::Optional(ty) => {
                            value(schema, &field.name, field.key, ty, unknown)?
                        }
                        Shape::Repeated(ty) => {
                            Cbor::Array(vec![value(schema, &field.name, field.key, ty, unknown)?])
                        }
                        Shape::Map(key, ty) => Cbor::Map(vec![(
                            value(schema, "key", field.key, key, unknown)?,
                            value(schema, &field.name, field.key, ty, unknown)?,
                        )]),
                    };
                    Some((Cbor::Uint(u64::from(field.key)), value))
                })
                .collect::<Option<_>>()?;
            if unknown {
                entries.extend(unknown_entries());
            }
            Cbor::Map(entries)
        }
        // A oneof's map holds nothing but its variant: a key the reader does
        // not know there is a variant it does not know.
        Body::Union(oneof) => {
            let first = oneof.variants.first()?;
            Cbor::Map(vec![(
                Cbor::Uint(u64::from(first.key)),
                value(schema, &first.name, first.key, &first.ty, unknown)?,
            )])
        }
    })
}

/// The sample value of a field `name` of `key` and type `ty`.
fn value(schema: &Schema, name: &str, key: u32, ty: &Type, unknown: bool) -> Option<Cbor> {
    let key = u64::from(key);
    Some(match ty {
        Type::Bool => Cbor::Bool(true),
        // Each number takes a head wider than one byte, so a writer's
        // shortest head is pinned: two bytes for 32 bits, eight for 64.
        Type::U32 => Cbor::Uint(1000 + key),
        Type::U64 => Cbor::Uint((1 << 32) + key),
        Type::I32 => Cbor::Nint(300 + key),
        Type::I64 => Cbor::Nint((1 << 33) + key),
        Type::F32 => Cbor::F32(1.5),
        Type::F64 => Cbor::F64(-0.25),
        Type::String => Cbor::Text(name.to_owned()),
        Type::Bytes => Cbor::Bytes(vec![u8::try_from(key).unwrap_or(u8::MAX)]),
        Type::Enum(enumeration) => {
            let found = find_family(schema, &enumeration.family)?
                .enums
                .iter()
                .find(|e| e.name == enumeration.name)?;
            Cbor::Uint(u64::from(found.values.last()?.number))
        }
        Type::Message(message) => sample(schema, message, unknown)?,
    })
}

fn find_family<'a>(schema: &'a Schema, family: &str) -> Option<&'a super::schema::Family> {
    schema.families.iter().find(|f| f.name == family)
}

fn find_message<'a>(schema: &'a Schema, name: &Name) -> Option<&'a Message> {
    find_family(schema, &name.family)?
        .messages
        .iter()
        .find(|m| m.name == name.name)
}

/// One message's vector, as the tests read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Vector {
    /// Its protocol version folder, such as `1.0`.
    pub(crate) version: String,
    /// The message.
    pub(crate) name: Name,
    /// The bytes a reader is given.
    pub(crate) given: Vec<u8>,
    /// The canonical bytes of what they must decode to.
    pub(crate) expected: Vec<u8>,
}

/// An invalid frame, as the tests read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    /// Its name, which says how a reader must refuse it: `truncated`,
    /// `unknown-type` or `over-cap`.
    pub(crate) name: String,
    /// The bytes after the magic.
    pub(crate) bytes: Vec<u8>,
}

/// Why the vectors could not be written or read.
#[derive(Debug, Error)]
pub(crate) enum VectorError {
    /// A file or folder could not be read or written.
    #[error("{path}: {source}")]
    Io {
        /// The file or folder.
        path: PathBuf,
        /// What failed.
        source: io::Error,
    },
    /// A folder listing failed.
    #[error(transparent)]
    Read(#[from] files::ReadError),
    /// A vector names a message the schema lacks.
    #[error(
        "{path} names a message the schema lacks; a vector on master is never removed (docs/adr/0007-proto-schema-and-generated-cbor-codecs.md)"
    )]
    Unknown {
        /// The vector's given file.
        path: PathBuf,
    },
    /// A vector's given file or its expected file is there without the
    /// other.
    #[error("{path} has no pair beside it; write the missing file back from master")]
    Unpaired {
        /// The file that is there.
        path: PathBuf,
    },
    /// A message's sample could not be made from the schema.
    #[error("{family}.{message}: a type it holds is not in the schema")]
    Unresolved {
        /// The family.
        family: String,
        /// The message.
        message: String,
    },
}

/// The invalid frames, by name.
fn invalid_frames(cap: u32) -> Vec<(&'static str, Vec<u8>)> {
    let mut unknown = Vec::new();
    Cbor::Array(vec![
        Cbor::Uint(u64::from(UNKNOWN_TYPE)),
        Cbor::Map(Vec::new()),
    ])
    .encode(&mut unknown);
    let mut unknown_frame = u32::try_from(unknown.len())
        .unwrap_or(u32::MAX)
        .to_be_bytes()
        .to_vec();
    unknown_frame.extend(unknown);
    // A length of ten, and two bytes of body: the frame never comes whole.
    let truncated = vec![0, 0, 0, 10, 0x82, 0x04];
    let over_cap = cap.saturating_add(1).to_be_bytes().to_vec();
    vec![
        ("truncated", truncated),
        ("unknown-type", unknown_frame),
        ("over-cap", over_cap),
    ]
}

/// Write every vector the schema's version lacks under `root`, then read
/// every vector and invalid frame there.
///
/// # Errors
///
/// Fails when a file cannot be read or written, a vector names a message
/// the schema lacks, or a given file has no expected file.
pub(crate) fn update(
    root: &Path,
    schema: &Schema,
) -> Result<(Vec<Vector>, Vec<Invalid>), VectorError> {
    let base = root.join(VECTORS);
    let version = format!("{}.{}", schema.version.major, schema.version.minor);
    for family in &schema.families {
        for message in &family.messages {
            if message.frame_type.is_none() {
                continue;
            }
            let name = Name {
                family: family.name.clone(),
                name: message.name.clone(),
            };
            let dir = base.join(&version).join(&family.name);
            let given = dir.join(format!("{}.cbor", message.name));
            let expected = dir.join(format!("{}.expected.cbor", message.name));
            match (given.exists(), expected.exists()) {
                (true, true) => continue,
                (false, false) => {}
                _ => {
                    return Err(VectorError::Unpaired {
                        path: if given.exists() { given } else { expected },
                    });
                }
            }
            create_dir(&dir)?;
            let made = |with_unknown| {
                sample(schema, &name, with_unknown).ok_or_else(|| VectorError::Unresolved {
                    family: name.family.clone(),
                    message: name.name.clone(),
                })
            };
            write(&given, &made(true)?.bytes())?;
            write(&expected, &made(false)?.bytes())?;
        }
    }
    // A schema without frames has no cap, and no invalid frame to write.
    let invalid_dir = base.join(INVALID);
    if let Some(cap) = schema.families.iter().find_map(|f| f.frame_cap) {
        create_dir(&invalid_dir)?;
        for (name, bytes) in invalid_frames(cap) {
            let path = invalid_dir.join(format!("{name}.bin"));
            if !path.exists() {
                write(&path, &bytes)?;
            }
        }
    }
    let invalid = if invalid_dir.exists() {
        read_invalid(&invalid_dir)?
    } else {
        Vec::new()
    };
    let valid = if base.exists() {
        read_vectors(&base, schema)?
    } else {
        Vec::new()
    };
    Ok((valid, invalid))
}

/// Every vector under `base`, by version, family and message.
fn read_vectors(base: &Path, schema: &Schema) -> Result<Vec<Vector>, VectorError> {
    let mut out = Vec::new();
    let major = format!("{}.", schema.version.major);
    for version in sorted_entries(base)? {
        let version_name = file_name(&version);
        // Another major's vectors speak another wire.
        if !version.is_dir() || !version_name.starts_with(&major) {
            continue;
        }
        for family in sorted_entries(&version)? {
            if !family.is_dir() {
                continue;
            }
            let family_name = file_name(&family);
            for file in sorted_entries(&family)? {
                let file_name = file_name(&file);
                let Some(message) = file_name.strip_suffix(".cbor") else {
                    continue;
                };
                if message.ends_with(".expected") {
                    continue;
                }
                let name = Name {
                    family: family_name.clone(),
                    name: message.to_owned(),
                };
                let known = schema.families.iter().any(|f| {
                    f.name == name.family
                        && f.messages
                            .iter()
                            .any(|m| m.name == name.name && m.frame_type.is_some())
                });
                if !known {
                    return Err(VectorError::Unknown { path: file });
                }
                let expected_path = family.join(format!("{message}.expected.cbor"));
                if !expected_path.exists() {
                    return Err(VectorError::Unpaired { path: file });
                }
                out.push(Vector {
                    version: version_name.clone(),
                    name,
                    given: read(&file)?,
                    expected: read(&expected_path)?,
                });
            }
        }
    }
    Ok(out)
}

/// Every invalid frame under `dir`, by name.
fn read_invalid(dir: &Path) -> Result<Vec<Invalid>, VectorError> {
    let mut out = Vec::new();
    for file in sorted_entries(dir)? {
        let file_name = file_name(&file);
        if let Some(name) = file_name.strip_suffix(".bin") {
            out.push(Invalid {
                name: name.to_owned(),
                bytes: read(&file)?,
            });
        }
    }
    Ok(out)
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>, VectorError> {
    let mut paths: Vec<PathBuf> = files::entries(dir)?
        .iter()
        .map(fs::DirEntry::path)
        .collect();
    paths.sort();
    Ok(paths)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn create_dir(dir: &Path) -> Result<(), VectorError> {
    fs::create_dir_all(dir).map_err(|source| VectorError::Io {
        path: dir.to_path_buf(),
        source,
    })
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), VectorError> {
    fs::write(path, bytes).map_err(|source| VectorError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn read(path: &Path) -> Result<Vec<u8>, VectorError> {
    fs::read(path).map_err(|source| VectorError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Bytes as lower-case hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").unwrap_or_default();
        out
    })
}

/// The Rust table of the vectors, `vectors/mod.rs` in `wmonad-proto`.
pub(crate) fn emit_rust(vectors: &[Vector], invalid: &[Invalid], schema: &Schema) -> File {
    let mut text = String::from(
        "//! The shared test vectors under `protocol/vectors/`, as the tests read them.\n//!\n//! Written by `just gen`. Do not edit: the vectors are frozen, and the\n//! table follows them.\n\nuse crate::vector::{Invalid, Valid, check};\n\n/// Each message's vector.\npub(crate) const VALID: &[Valid] = &[\n",
    );
    for vector in vectors {
        write!(
            text,
            "    Valid {{\n        path: \"{}/{}/{}\",\n        given: \"{}\",\n        expected: \"{}\",\n        check: check::<crate::generated::{}::{}>,\n    }},\n",
            vector.version,
            vector.name.family,
            vector.name.name,
            hex(&vector.given),
            hex(&vector.expected),
            vector.name.family,
            type_name(&vector.name.name),
        )
        .unwrap_or_default();
    }
    text.push_str("];\n\n/// Each invalid frame, by the name of how a reader refuses it.\npub(crate) const INVALID: &[Invalid] = &[\n");
    for frame in invalid {
        write!(
            text,
            "    Invalid {{\n        name: \"{}\",\n        bytes: \"{}\",\n    }},\n",
            frame.name,
            hex(&frame.bytes)
        )
        .unwrap_or_default();
    }
    text.push_str("];\n\n/// The type number of every message that travels in a frame.\npub(crate) const FRAME_TYPES: &[u32] = &[");
    text.push_str(
        &frame_types(schema)
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    );
    write!(
        text,
        "];\n\n/// The type of the invalid frame of an unknown type.\npub(crate) const UNKNOWN_TYPE: u32 = {UNKNOWN_TYPE};\n"
    )
    .unwrap_or_default();
    File {
        name: "mod.rs".to_owned(),
        text,
    }
}

/// The Haskell table of the vectors, `WMonad.Protocol.Vector.Generated`.
pub(crate) fn emit_haskell(vectors: &[Vector], invalid: &[Invalid], schema: &Schema) -> File {
    let mut families: Vec<&str> = vectors.iter().map(|v| v.name.family.as_str()).collect();
    families.sort_unstable();
    families.dedup();
    let imports = families.iter().fold(String::new(), |mut out, family| {
        writeln!(
            out,
            "import WMonad.Protocol.Generated.{} qualified as {}",
            pascal(family),
            pascal(family)
        )
        .unwrap_or_default();
        out
    });
    let valid: Vec<String> = vectors
        .iter()
        .map(|v| {
            format!(
                "Valid \"{}/{}/{}\" (check (Proxy @{}.{}) \"{}\" \"{}\")",
                v.version,
                v.name.family,
                v.name.name,
                pascal(&v.name.family),
                type_name(&v.name.name),
                hex(&v.given),
                hex(&v.expected)
            )
        })
        .collect();
    let invalid_items: Vec<String> = invalid
        .iter()
        .map(|i| format!("Invalid \"{}\" \"{}\"", i.name, hex(&i.bytes)))
        .collect();
    let types: Vec<String> = frame_types(schema).iter().map(u32::to_string).collect();
    let text = format!(
        "{{- | The shared test vectors under @protocol/vectors/@, as the tests read them.\n\nWritten by just gen. Do not edit: the vectors are frozen, and the table\nfollows them.\n-}}\nmodule WMonad.Protocol.Vector.Generated (\n    valid,\n    invalid,\n    frameTypes,\n    unknownType,\n) where\n\nimport Data.Proxy (Proxy (Proxy))\nimport Data.Word (Word32)\n{imports}import WMonad.Protocol.Vector (Invalid (Invalid), Valid (Valid), check)\n\n-- | Each message's vector.\nvalid :: [Valid]\nvalid =\n    [ {}\n    ]\n\n-- | Each invalid frame, by the name of how a reader refuses it.\ninvalid :: [Invalid]\ninvalid =\n    [ {}\n    ]\n\n-- | The type number of every message that travels in a frame.\nframeTypes :: [Word32]\nframeTypes = [{}]\n\n-- | The type of the invalid frame of an unknown type.\nunknownType :: Word32\nunknownType = {UNKNOWN_TYPE}\n",
        valid.join("\n    , "),
        invalid_items.join("\n    , "),
        types.join(", "),
    );
    File {
        name: "Generated.hs".to_owned(),
        text,
    }
}

/// The frame type of every message that has one, in order.
fn frame_types(schema: &Schema) -> Vec<u32> {
    let mut types: Vec<u32> = schema
        .families
        .iter()
        .flat_map(|f| f.messages.iter().filter_map(|m| m.frame_type))
        .collect();
    types.sort_unstable();
    types
}

#[cfg(test)]
mod tests {
    use super::super::sample::{enumeration, family, record, schema};
    use test_assert::{
        assert_all, assert_contains, assert_elem, assert_len, assert_matches, assert_ok,
        assert_some, hint,
    };

    use super::super::schema::{Oneof, Variant};
    use super::*;

    fn name(message: &str) -> Name {
        Name {
            family: "f".to_owned(),
            name: message.to_owned(),
        }
    }

    #[test]
    fn heads_are_the_shortest() {
        for (value, bytes) in [
            (Cbor::Uint(0), vec![0x00]),
            (Cbor::Uint(23), vec![0x17]),
            (Cbor::Uint(24), vec![0x18, 24]),
            (Cbor::Uint(255), vec![0x18, 0xff]),
            (Cbor::Uint(256), vec![0x19, 0x01, 0x00]),
            (Cbor::Uint(65_536), vec![0x1a, 0, 1, 0, 0]),
            (Cbor::Uint(1 << 32), vec![0x1b, 0, 0, 0, 1, 0, 0, 0, 0]),
            (Cbor::Nint(0), vec![0x20]),
            (Cbor::Text("a".to_owned()), vec![0x61, b'a']),
            (Cbor::Bytes(vec![7]), vec![0x41, 7]),
            (Cbor::Array(vec![Cbor::Bool(true)]), vec![0x81, 0xf5]),
            (
                Cbor::IndefiniteArray(vec![Cbor::Null]),
                vec![0x9f, 0xf6, 0xff],
            ),
            (
                Cbor::Map(vec![(Cbor::Uint(1), Cbor::Bool(false))]),
                vec![0xa1, 0x01, 0xf4],
            ),
            (Cbor::Tag(1, Box::new(Cbor::Uint(0))), vec![0xc1, 0x00]),
            (Cbor::Undefined, vec![0xf7]),
            (Cbor::F16(0x3e00), vec![0xf9, 0x3e, 0x00]),
            (Cbor::F32(1.5), vec![0xfa, 0x3f, 0xc0, 0, 0]),
            (Cbor::F64(-0.25), vec![0xfb, 0xbf, 0xd0, 0, 0, 0, 0, 0, 0]),
        ] {
            assert_eq!(value.bytes(), bytes, "{value:?}");
        }
    }

    #[test]
    fn a_sample_fills_every_field_and_the_unknown_keys_come_last() {
        let point = record("Point", &[("x", Shape::Required(Type::I32))]);
        let message = record(
            "M",
            &[
                ("on", Shape::Required(Type::Bool)),
                ("count", Shape::Optional(Type::U32)),
                ("names", Shape::Repeated(Type::String)),
                ("where", Shape::Required(Type::Message(name("Point")))),
                ("kinds", Shape::Map(Type::String, Type::Enum(name("Kind")))),
            ],
        );
        let s = schema(vec![family(
            "f",
            vec![message, point],
            vec![enumeration("Kind", &["KIND_A", "KIND_B"])],
        )]);
        let plain = assert_some!("the sample of M", sample(&s, &name("M"), false));
        assert_eq!(
            plain,
            Cbor::Map(vec![
                (Cbor::Uint(1), Cbor::Bool(true)),
                (Cbor::Uint(2), Cbor::Uint(1002)),
                (
                    Cbor::Uint(3),
                    Cbor::Array(vec![Cbor::Text("names".to_owned())])
                ),
                (
                    Cbor::Uint(4),
                    Cbor::Map(vec![(Cbor::Uint(1), Cbor::Nint(301))])
                ),
                (
                    Cbor::Uint(5),
                    Cbor::Map(vec![(Cbor::Text("key".to_owned()), Cbor::Uint(1))])
                ),
            ])
        );
        let with_unknown = assert_matches!(
            "the sample of M with unknown keys",
            sample(&s, &name("M"), true),
            Some(Cbor::Map(entries)) => entries
        );
        let unknown = unknown_entries();
        assert_len!("the sample's entries", 5 + unknown.len(), &with_unknown);
        assert_eq!(with_unknown[5..], unknown[..]);
        // The nested message carries them too.
        let nested = assert_matches!(
            "the nested sample",
            &with_unknown[3].1,
            Cbor::Map(entries) => entries
        );
        assert_len!("the nested sample's entries", 1 + unknown.len(), nested);
    }

    #[test]
    fn a_oneof_is_its_first_variant_with_no_unknown_key() {
        let mut choice = record("Choice", &[]);
        choice.body = Body::Union(Oneof {
            name: "choice".to_owned(),
            variants: vec![
                Variant {
                    name: "first".to_owned(),
                    key: 1,
                    ty: Type::U64,
                    since: 0,
                    doc: "D.".to_owned(),
                    boxed: false,
                },
                Variant {
                    name: "second".to_owned(),
                    key: 2,
                    ty: Type::String,
                    since: 0,
                    doc: "D.".to_owned(),
                    boxed: false,
                },
            ],
        });
        let s = schema(vec![family("f", vec![choice], Vec::new())]);
        assert_eq!(
            sample(&s, &name("Choice"), true),
            Some(Cbor::Map(vec![(Cbor::Uint(1), Cbor::Uint((1 << 32) + 1))]))
        );
    }

    #[test]
    fn unknown_keys_are_past_every_field_number_and_of_every_type() {
        let unknown = unknown_entries();
        // Protobuf's highest field number is 2^29 - 1.
        assert_all!(
            "the unknown entries",
            "a key past the highest field number",
            &unknown,
            |(key, _)| matches!(key, Cbor::Uint(k) if *k > 536_870_911)
        );
        let majors: Vec<u8> = unknown.iter().map(|(_, v)| v.bytes()[0] >> 5).collect();
        for major in 0..=7 {
            assert_elem!("the major types of the unknown values", &major, &majors);
        }
    }

    #[test]
    fn the_invalid_frames_are_cut_short_of_an_unknown_type_and_over_the_cap() {
        let frames = invalid_frames(100);
        assert_eq!(
            frames,
            vec![
                ("truncated", vec![0, 0, 0, 10, 0x82, 0x04]),
                (
                    "unknown-type",
                    vec![0, 0, 0, 5, 0x82, 0x19, 0x03, 0xe7, 0xa0]
                ),
                ("over-cap", vec![0, 0, 0, 101]),
            ]
        );
    }

    /// A schema with a hello of frame type 1, a framed `Ping` and a
    /// message `Inner` that travels in no frame, under a cap of 100.
    fn framed_schema() -> Schema {
        let mut hello = record("Hello", &[("name", Shape::Required(Type::String))]);
        hello.frame_type = Some(1);
        let mut ping = record(
            "Ping",
            &[
                ("count", Shape::Required(Type::U64)),
                ("inner", Shape::Required(Type::Message(name("Inner")))),
                ("ratio", Shape::Required(Type::F64)),
            ],
        );
        ping.frame_type = Some(9);
        let inner = record("Inner", &[("delta", Shape::Required(Type::I64))]);
        let mut fam = family("f", vec![hello, ping, inner], Vec::new());
        fam.frame_cap = Some(100);
        schema(vec![fam])
    }

    #[test]
    fn gen_writes_each_framed_message_once_and_reads_back_every_vector() {
        let dir = crate::support::tree(&[]);
        let s = framed_schema();
        let (valid, invalid) = assert_ok!("the first update", update(dir.path(), &s));
        let base = dir.path().join(VECTORS);
        // `Inner` travels in no frame, so it has no vector.
        assert!(!base.join("1.0/f/Inner.cbor").exists());
        let paths: Vec<String> = valid
            .iter()
            .map(|v| format!("{}/{}/{}", v.version, v.name.family, v.name.name))
            .collect();
        assert_eq!(paths, ["1.0/f/Hello", "1.0/f/Ping"]);
        // Every message carries unknown keys, the hello too, in its nested
        // maps as well.
        let hello = &valid[0];
        assert_eq!(
            hello.given,
            sample(&s, &name("Hello"), true).unwrap().bytes()
        );
        assert_eq!(
            hello.expected,
            sample(&s, &name("Hello"), false).unwrap().bytes()
        );
        assert_ne!(hello.given, hello.expected);
        let ping = &valid[1];
        assert_eq!(ping.given, sample(&s, &name("Ping"), true).unwrap().bytes());
        assert_eq!(
            ping.expected,
            sample(&s, &name("Ping"), false).unwrap().bytes()
        );
        assert_eq!(fs::read(base.join("1.0/f/Ping.cbor")).unwrap(), ping.given);
        assert_eq!(
            fs::read(base.join("1.0/f/Ping.expected.cbor")).unwrap(),
            ping.expected
        );
        let names: Vec<&str> = invalid.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["over-cap", "truncated", "unknown-type"]);
        assert_eq!(invalid[0].bytes, vec![0, 0, 0, 101]);
        assert_eq!(
            fs::read(base.join("invalid/truncated.bin")).unwrap(),
            invalid[1].bytes
        );
    }

    #[test]
    fn gen_never_rewrites_a_vector() {
        let dir = crate::support::tree(&[]);
        let s = framed_schema();
        assert_ok!("the first update", update(dir.path(), &s));
        let base = dir.path().join(VECTORS);
        for file in [
            "1.0/f/Ping.cbor",
            "1.0/f/Ping.expected.cbor",
            "invalid/over-cap.bin",
        ] {
            fs::write(base.join(file), [0xf6]).unwrap();
        }
        // Positive control: a missing one is written again.
        fs::remove_file(base.join("1.0/f/Hello.cbor")).unwrap();
        fs::remove_file(base.join("1.0/f/Hello.expected.cbor")).unwrap();
        let (valid, invalid) = assert_ok!("the second update", update(dir.path(), &s));
        assert_eq!(valid[1].given, vec![0xf6]);
        assert_eq!(valid[1].expected, vec![0xf6]);
        assert_eq!(invalid[0].bytes, vec![0xf6]);
        assert_eq!(
            valid[0].expected,
            sample(&s, &name("Hello"), false).unwrap().bytes()
        );
        // A newer minor writes its own vectors and reads the older
        // minor's too; another major's vectors are left alone.
        let other_major = base.join("0.9/f");
        fs::create_dir_all(&other_major).unwrap();
        fs::write(other_major.join("Gone.cbor"), [1]).unwrap();
        fs::write(base.join("stray.txt"), "x").unwrap();
        let mut newer = s;
        newer.version.minor = 1;
        let (both, _) = assert_ok!("the update of a newer minor", update(dir.path(), &newer));
        let paths: Vec<String> = both
            .iter()
            .map(|v| format!("{}/{}", v.version, v.name.name))
            .collect();
        assert_eq!(paths, ["1.0/Hello", "1.0/Ping", "1.1/Hello", "1.1/Ping"]);
        assert_eq!(both[1].given, vec![0xf6]);
    }

    #[test]
    fn a_vector_of_no_framed_message_or_without_its_pair_is_refused() {
        let dir = crate::support::tree(&[]);
        let s = framed_schema();
        assert_ok!("the first update", update(dir.path(), &s));
        let family_dir = dir.path().join(VECTORS).join("1.0/f");
        // Neither a message the schema lacks nor one that travels in no
        // frame may have a vector.
        for stray in ["Gone", "Inner"] {
            let path = family_dir.join(format!("{stray}.cbor"));
            fs::write(&path, [0xa0]).unwrap();
            fs::write(family_dir.join(format!("{stray}.expected.cbor")), [0xa0]).unwrap();
            let refused = assert_matches!(
                hint: hint!("the update with a stray vector").with(stray),
                update(dir.path(), &s),
                Err(VectorError::Unknown { path: refused }) => refused
            );
            assert_eq!(refused, path);
            fs::remove_file(&path).unwrap();
            fs::remove_file(family_dir.join(format!("{stray}.expected.cbor"))).unwrap();
        }
        // A given file without its expected file, and the other way round,
        // is refused: neither comes back alone.
        let given = family_dir.join("Ping.cbor");
        let expected = family_dir.join("Ping.expected.cbor");
        let kept = fs::read(&expected).unwrap();
        fs::remove_file(&expected).unwrap();
        let refused = assert_matches!(
            "the update without an expected file",
            update(dir.path(), &s),
            Err(VectorError::Unpaired { path }) => path
        );
        assert_eq!(refused, given);
        fs::write(&expected, kept).unwrap();
        fs::remove_file(&given).unwrap();
        let refused_alone = assert_matches!(
            "the update without a given file",
            update(dir.path(), &s),
            Err(VectorError::Unpaired { path }) => path
        );
        assert_eq!(refused_alone, expected);
    }

    #[test]
    fn a_schema_without_frames_has_no_vector_and_no_invalid_frame() {
        let dir = crate::support::tree(&[]);
        let s = schema(vec![family("f", vec![record("Inner", &[])], Vec::new())]);
        assert_eq!(
            assert_ok!("the update", update(dir.path(), &s)),
            (Vec::new(), Vec::new())
        );
        assert!(!dir.path().join(VECTORS).join(INVALID).exists());
    }

    #[test]
    fn hex_is_lower_case_and_two_digits_a_byte() {
        assert_eq!(hex(&[0, 0x0a, 0xff]), "000aff");
        assert_eq!(hex(&[]), "");
    }

    #[test]
    fn the_tables_hold_each_vector_its_type_and_the_frame_types() {
        let s = framed_schema();
        let valid = vec![Vector {
            version: "1.0".to_owned(),
            name: name("Ping"),
            given: vec![0xa1, 0x01],
            expected: vec![0xa0],
        }];
        let invalid = vec![Invalid {
            name: "truncated".to_owned(),
            bytes: vec![0, 1],
        }];
        let rust = emit_rust(&valid, &invalid, &s);
        assert_eq!(rust.name, "mod.rs");
        for part in [
            "path: \"1.0/f/Ping\"",
            "given: \"a101\"",
            "expected: \"a0\"",
            "check: check::<crate::generated::f::Ping>",
            "name: \"truncated\"",
            "bytes: \"0001\"",
            "FRAME_TYPES: &[u32] = &[1, 9];",
            "UNKNOWN_TYPE: u32 = 999;",
        ] {
            assert_contains!("the Rust table", part, &rust.text);
        }
        let haskell = emit_haskell(&valid, &invalid, &s);
        assert_eq!(haskell.name, "Generated.hs");
        for part in [
            "import WMonad.Protocol.Generated.F qualified as F",
            "Valid \"1.0/f/Ping\" (check (Proxy @F.Ping) \"a101\" \"a0\")",
            "Invalid \"truncated\" \"0001\"",
            "frameTypes = [1, 9]",
            "unknownType = 999",
        ] {
            assert_contains!("the Haskell table", part, &haskell.text);
        }
    }

    #[test]
    fn the_unknown_entries_are_exactly_these_bytes() {
        let bytes: Vec<String> = unknown_entries()
            .iter()
            .map(|(key, value)| format!("{}{}", hex(&key.bytes()), hex(&value.bytes())))
            .collect();
        assert_eq!(
            bytes,
            [
                "1a200000001bffffffffffffffff",
                "1a200000013bffffffffffffffff",
                "1a200000024200ff",
                "1a2000000367756e6b6e6f776e",
                "1a2000000482016161",
                "1a200000059f01ff",
                "1a20000006a101f4",
                "1a20000007bf64646565709fa1025f4101420203ffffff",
                "1a200000085f4100420102ff",
                "1a200000097f62756e656b6e6f776eff",
                "1a2000000ac100",
                "1a2000000bdb00000100000000006174",
                "1a2000000cf5",
                "1a2000000df6",
                "1a2000000ef7",
                "1a2000000ff8ff",
                "1a20000010f93e00",
                "1a20000011fa3fc00000",
                "1a20000012fbbfd0000000000000",
            ]
        );
    }

    #[test]
    fn a_sample_number_takes_a_wide_head_and_keeps_its_key() {
        let s = framed_schema();
        assert_eq!(
            sample(&s, &name("Ping"), false),
            Some(Cbor::Map(vec![
                (Cbor::Uint(1), Cbor::Uint((1 << 32) + 1)),
                (
                    Cbor::Uint(2),
                    Cbor::Map(vec![(Cbor::Uint(1), Cbor::Nint((1 << 33) + 1))])
                ),
                (Cbor::Uint(3), Cbor::F64(-0.25)),
            ]))
        );
        assert_eq!(sample(&s, &name("Missing"), false), None);
    }
}
