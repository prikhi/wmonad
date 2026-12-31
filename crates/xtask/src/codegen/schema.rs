//! The protocol schema as the codec generator sees it (ADR 0007).
//!
//! [`load`] compiles the `.proto` files under `protocol/` with protox and
//! turns them into [`Schema`]: one [`Family`] per file, with its messages
//! and enums in the order the file defines them. It refuses every construct
//! the generator does not write, naming the construct and its line.

use std::fmt;
use std::path::Path;

use prost_reflect::{
    DescriptorPool, DynamicMessage, EnumDescriptor, ExtensionDescriptor, FieldDescriptor,
    FileDescriptor, Kind, MessageDescriptor, Syntax,
};
use thiserror::Error;

use super::check::{self, BadName, Element, Fault, Language};
use crate::files::{self, ReadError};

/// The file that defines wmonad's options, from the schema root.
pub(crate) const OPTIONS_FILE: &str = "wmonad/options.proto";
/// The option on a field that records the minor version it arrived in.
const FIELD_SINCE: &str = "wmonad.since";
/// The same, on a message.
const MESSAGE_SINCE: &str = "wmonad.message_since";
/// The same, on an enum.
const ENUM_SINCE: &str = "wmonad.enum_since";
/// The same, on an enum value.
const VALUE_SINCE: &str = "wmonad.value_since";
/// The option on a file that sets the most bytes a frame's body may hold.
const FRAME_CAP: &str = "wmonad.frame_cap";
/// The option on a file that sets the most bytes the WM's saved state may
/// hold.
const STATE_CAP: &str = "wmonad.state_cap";
/// The option on a message that sets the type number of its frame.
const FRAME_TYPE: &str = "wmonad.frame_type";
/// The option on a oneof variant that the Rust codec holds behind a box.
const BOXED: &str = "wmonad.boxed";

/// Every family in the schema, and the protocol version it defines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Schema {
    /// The families, sorted by name.
    pub(crate) families: Vec<Family>,
    /// The protocol version, derived from the families.
    pub(crate) version: Version,
}

/// The protocol version a schema defines. Nobody writes it down: the major
/// is the `N` that ends every family's package, `wmonad.<family>.vN`, and
/// the minor is the highest `since` of any element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Version {
    /// The major version.
    pub(crate) major: u32,
    /// The minor version.
    pub(crate) minor: u32,
}

/// One family: the messages and enums of one `.proto` file, in the package
/// `wmonad.<name>.v<major>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Family {
    /// The family's name, such as `windows`.
    pub(crate) name: String,
    /// The major version its package ends with, such as 1 for
    /// `wmonad.windows.v1`.
    pub(crate) major: u32,
    /// The file, from the schema root.
    pub(crate) file: String,
    /// The messages, nested ones after their parent, in file order.
    pub(crate) messages: Vec<Message>,
    /// The enums, nested ones after the messages' own, in file order.
    pub(crate) enums: Vec<Enum>,
    /// The most bytes a frame's body may hold, when this file sets the
    /// schema's frame cap.
    pub(crate) frame_cap: Option<u32>,
    /// The most bytes the WM's saved state may hold, when this file sets
    /// the schema's state cap.
    pub(crate) state_cap: Option<u32>,
}

/// A message: a CBOR map with integer keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    /// Its name within the family; a nested message joins its parents'
    /// names with `.`, such as `Batch.Entry`.
    pub(crate) name: String,
    /// The minor version it arrived in.
    pub(crate) since: u32,
    /// The type number of the frame that carries it, when it travels alone
    /// in a frame.
    pub(crate) frame_type: Option<u32>,
    /// Its comment in the schema: the generated code's doc comment.
    pub(crate) doc: String,
    /// What the map holds.
    pub(crate) body: Body,
}

/// What a message's map holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    /// Fields, each under its own key, sorted by key.
    Record(Vec<Field>),
    /// Exactly one of a oneof's variants, under its key. A message with a
    /// oneof holds nothing else, so a key the reader does not know is a
    /// variant it does not know.
    Union(Oneof),
}

/// A field: its key, its type and whether it must be present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// The field's name.
    pub(crate) name: String,
    /// Its number, which is its CBOR key.
    pub(crate) key: u32,
    /// What it holds.
    pub(crate) shape: Shape,
    /// The minor version it arrived in.
    pub(crate) since: u32,
    /// Its comment in the schema: the generated code's doc comment.
    pub(crate) doc: String,
}

/// How many values a field holds, and of what type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Exactly one value, always present.
    Required(Type),
    /// One value or none.
    Optional(Type),
    /// A list of values; an empty list may be left out.
    Repeated(Type),
    /// A map from keys to values; an empty map may be left out.
    Map(Type, Type),
}

impl Type {
    /// Whether this is a message or an enum, which has a name.
    pub(crate) const fn is_named(&self) -> bool {
        matches!(self, Self::Message(_) | Self::Enum(_))
    }
}

impl Shape {
    /// Whether the field holds a message or an enum. A map counts by its
    /// values: a map key is a scalar, since protobuf allows no other.
    pub(crate) const fn holds_named(&self) -> bool {
        match self {
            Self::Required(ty) | Self::Optional(ty) | Self::Repeated(ty) => ty.is_named(),
            Self::Map(_, v) => v.is_named(),
        }
    }
}

/// How many of `fields` are always present.
pub(crate) fn required(fields: &[Field]) -> usize {
    fields
        .iter()
        .filter(|f| matches!(f.shape, Shape::Required(_)))
        .count()
}

/// A oneof: the message holds exactly one of these variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Oneof {
    /// The oneof's name.
    pub(crate) name: String,
    /// The variants, by key.
    pub(crate) variants: Vec<Variant>,
}

/// One variant of a oneof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Variant {
    /// The variant's name.
    pub(crate) name: String,
    /// Its number, which is its CBOR key.
    pub(crate) key: u32,
    /// What it holds.
    pub(crate) ty: Type,
    /// The minor version it arrived in.
    pub(crate) since: u32,
    /// Its comment in the schema: the generated code's doc comment.
    pub(crate) doc: String,
    /// Whether the Rust codec holds its value behind a box, so a large,
    /// rare variant does not grow every value of its union. Nothing on the
    /// wire depends on it.
    pub(crate) boxed: bool,
}

/// The type of one value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Type {
    /// `bool`.
    Bool,
    /// `uint32`.
    U32,
    /// `uint64`.
    U64,
    /// `int32`.
    I32,
    /// `int64`.
    I64,
    /// `float`.
    F32,
    /// `double`.
    F64,
    /// `string`: UTF-8 text.
    String,
    /// `bytes`.
    Bytes,
    /// A message, by its family and name.
    Message(Name),
    /// An enum, by its family and name.
    Enum(Name),
}

/// A message's or an enum's family and name within it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Name {
    /// The family.
    pub(crate) family: String,
    /// The name within the family, nested names joined with `.`.
    pub(crate) name: String,
}

/// An enum: an unsigned integer on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Enum {
    /// Its name within the family, as for messages.
    pub(crate) name: String,
    /// The minor version it arrived in.
    pub(crate) since: u32,
    /// Its comment in the schema: the generated code's doc comment.
    pub(crate) doc: String,
    /// Its values, by number.
    pub(crate) values: Vec<Value>,
}

/// One value of an enum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Value {
    /// The value's name.
    pub(crate) name: String,
    /// Its number on the wire.
    pub(crate) number: u32,
    /// The minor version it arrived in.
    pub(crate) since: u32,
    /// Its comment in the schema: the generated code's doc comment.
    pub(crate) doc: String,
}

/// A construct the generator does not write, or a rule of ADR 0007 a file
/// breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The file, from the schema root.
    pub(crate) file: String,
    /// The line, from 1, or 0 when protox gave no place.
    pub(crate) line: usize,
    /// What is wrong.
    pub(crate) what: Wrong,
}

/// What a [`Refusal`] refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wrong {
    /// The file is not proto3.
    NotProto3,
    /// A family's package is not `wmonad.<family>.v<major>`.
    Package {
        /// The package the file declares.
        found: String,
    },
    /// The file is not `<family>/v<major>/<family>.proto` for its package.
    Path {
        /// Where the file should be.
        expected: String,
    },
    /// A message with a oneof that also holds fields or a second oneof.
    OneofNotAlone {
        /// The message's full name.
        message: String,
    },
    /// A construct the generator does not write.
    Unsupported {
        /// The construct, such as `service` or `sint32`.
        construct: String,
    },
    /// A message, field, enum or enum value without its `since` option.
    NoSince {
        /// The element's full name.
        element: String,
        /// The option it lacks.
        option: &'static str,
    },
    /// A message, field, enum or enum value without a comment above it.
    NoDoc {
        /// The element's full name.
        element: String,
    },
    /// A field newer than its message that is not optional, so an older
    /// writer cannot send it.
    NewRequired {
        /// The field's full name.
        field: String,
    },
    /// An enum value below zero, which an unsigned integer cannot carry.
    NegativeValue {
        /// The value's full name.
        value: String,
    },
    /// An element whose generated Rust or Haskell name cannot be used.
    Name(BadName),
    /// A message that holds itself, directly or through other messages,
    /// outside a list or a map.
    HoldsItself {
        /// The message's full name.
        message: String,
    },
    /// A frame cap of zero, which no frame could meet.
    ZeroFrameCap,
    /// A second file that sets the frame cap.
    CapTwice {
        /// The file that set it first.
        first: String,
    },
    /// A frame type of zero, or one on a nested message.
    BadFrameType {
        /// The message's full name.
        message: String,
    },
    /// A frame type another message already has.
    FrameTypeTwice {
        /// The message's full name.
        message: String,
        /// The number.
        number: u32,
        /// The full name of the message that has it first.
        first: String,
    },
    /// A state cap that the schema cannot hold.
    StateCap(StateCapWrong),
    /// A message with a frame type in a schema that sets no frame cap.
    NoFrameCap {
        /// The message's full name.
        message: String,
    },
    /// A family whose package ends with another major version than the
    /// first family's: the protocol has one version.
    OtherMajor {
        /// This family's major version.
        major: u32,
        /// The first family's file.
        first: String,
        /// The first family's major version.
        first_major: u32,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: ", self.file, self.line)?;
        match &self.what {
            Wrong::NotProto3 => write!(f, "the file is not proto3; write `syntax = \"proto3\";`"),
            Wrong::Package { found } => write!(
                f,
                "the package is {found:?}; a family's package is wmonad.<family>.v<major>, such as wmonad.windows.v1"
            ),
            Wrong::Path { expected } => {
                write!(f, "the file must be {expected} for its package")
            }
            Wrong::OneofNotAlone { message } => write!(
                f,
                "{message} holds a oneof beside other members; put the oneof in a message of its own"
            ),
            Wrong::Unsupported { construct } => {
                write!(f, "the generator does not write {construct} (ADR 0007)")
            }
            Wrong::NoSince { element, option } => {
                write!(
                    f,
                    "{element} lacks ({option}), the minor version it arrived in"
                )
            }
            Wrong::NoDoc { element } => write!(
                f,
                "{element} has no comment above it; it becomes the generated code's documentation"
            ),
            Wrong::NewRequired { field } => write!(
                f,
                "{field} is newer than its message, so it must be `optional`"
            ),
            Wrong::NegativeValue { value } => {
                write!(
                    f,
                    "{value} is below zero; enum values are unsigned on the wire"
                )
            }
            Wrong::Name(bad) => {
                let language = match bad.language {
                    Language::Rust => "Rust",
                    Language::Haskell => "Haskell",
                };
                let element = bad.element.describe();
                let name = &bad.name;
                match &bad.fault {
                    Fault::Clash(first) => write!(
                        f,
                        "{element} becomes the {language} name {name}, as {} does; rename one",
                        first.describe()
                    ),
                    Fault::Reserved => write!(
                        f,
                        "{element} becomes the {language} name {name}, which the generated code uses for something else; rename it"
                    ),
                    Fault::Digit => write!(
                        f,
                        "{element} becomes the {language} name {name}, which starts with a digit; rename it"
                    ),
                }
            }
            Wrong::HoldsItself { message } => write!(
                f,
                "{message} holds itself outside a list or a map, which the Rust codecs cannot store; hold it in a repeated field"
            ),
            Wrong::ZeroFrameCap => write!(
                f,
                "({FRAME_CAP}) is zero, so no frame could hold a message; set the most bytes a frame's body may hold"
            ),
            Wrong::CapTwice { first } => write!(
                f,
                "({FRAME_CAP}) is set here and in {first}; one file of the schema sets it"
            ),
            Wrong::StateCap(why) => write!(f, "{why}"),
            Wrong::BadFrameType { message } => write!(
                f,
                "{message} has a ({FRAME_TYPE}) that is zero or on a nested message; only a top-level message gets one, from 1"
            ),
            Wrong::FrameTypeTwice {
                message,
                number,
                first,
            } => write!(
                f,
                "{message} has the ({FRAME_TYPE}) {number}, as {first} does; give each framed message its own"
            ),
            Wrong::NoFrameCap { message } => write!(
                f,
                "{message} has a ({FRAME_TYPE}), but no file sets ({FRAME_CAP}); set it in the file of the hello"
            ),
            Wrong::OtherMajor {
                major,
                first,
                first_major,
            } => write!(
                f,
                "the package ends with major version {major}, but {first} ends with {first_major}; the protocol has one version, so every family shares its major"
            ),
        }
    }
}

/// What is wrong with a state cap.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum StateCapWrong {
    /// A state cap of zero, which no saved state could meet.
    #[error(
        "({STATE_CAP}) is zero, so the WM could save no state; set the most bytes its saved state may hold"
    )]
    Zero,
    /// A state cap in a file that does not set the frame cap.
    #[error(
        "({STATE_CAP}) is set in a file that does not set ({FRAME_CAP}); set both in the file of the hello"
    )]
    WithoutFrameCap,
    /// A state cap that is not below the frame cap, so the saved state and
    /// the window snapshot could not share the next WM's first frame.
    #[error(
        "({STATE_CAP}) is not below ({FRAME_CAP}) {frame_cap}, so the saved state and the window snapshot could not share a frame; set it lower"
    )]
    NotBelowFrameCap {
        /// The frame cap.
        frame_cap: u32,
    },
}

/// Why the schema could not be loaded.
#[derive(Debug, Error)]
pub(crate) enum LoadError {
    /// The schema folder could not be read.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// protox could not compile the files.
    #[error("the schema does not compile: {0}")]
    Compile(String),
    /// The options file is missing an option the generator reads.
    #[error("{OPTIONS_FILE} does not define ({0})")]
    NoOption(&'static str),
    /// The schema breaks the generator's rules.
    #[error("the schema breaks {} rule(s):\n{}", .0.len(), list(.0))]
    Refused(Vec<Refusal>),
}

fn list(refusals: &[Refusal]) -> String {
    refusals
        .iter()
        .map(|r| format!("  {r}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The options the generator reads, from the options file.
struct Options {
    field: ExtensionDescriptor,
    message: ExtensionDescriptor,
    enumeration: ExtensionDescriptor,
    value: ExtensionDescriptor,
    frame_cap: ExtensionDescriptor,
    state_cap: ExtensionDescriptor,
    frame_type: ExtensionDescriptor,
    boxed: ExtensionDescriptor,
}

/// Load the schema whose files lie under `root`, importing from `root` and
/// then from `includes`. The real schema is `protocol/`, which holds the
/// options file; a fixture schema includes `protocol/` for it.
///
/// # Errors
///
/// Fails when the files cannot be listed or compiled, when the options file
/// lacks a `since` option, or with every refusal at once when the schema
/// breaks the generator's rules.
pub(crate) fn load(root: &Path, includes: &[&Path]) -> Result<Schema, LoadError> {
    let mut paths: Vec<String> = files::under(root, Path::new(""), "proto")?
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    paths.sort();
    let mut compiler = protox::Compiler::new(std::iter::once(root).chain(includes.iter().copied()))
        .map_err(|e| LoadError::Compile(e.to_string()))?;
    compiler.include_source_info(true);
    compiler
        .open_files(&paths)
        .map_err(|e| LoadError::Compile(e.to_string()))?;
    let pool = compiler.descriptor_pool();
    let options = Options {
        field: option(&pool, FIELD_SINCE)?,
        message: option(&pool, MESSAGE_SINCE)?,
        enumeration: option(&pool, ENUM_SINCE)?,
        value: option(&pool, VALUE_SINCE)?,
        frame_cap: option(&pool, FRAME_CAP)?,
        state_cap: option(&pool, STATE_CAP)?,
        frame_type: option(&pool, FRAME_TYPE)?,
        boxed: option(&pool, BOXED)?,
    };
    let mut refusals = Vec::new();
    let mut families = Vec::new();
    for path in &paths {
        if path == OPTIONS_FILE {
            continue;
        }
        let Some(file) = pool.get_file_by_name(path) else {
            continue;
        };
        if let Some(family) = family(&file, &options, &mut refusals) {
            for bad in check::names(&family) {
                refusals.push(Refusal {
                    file: file.name().to_owned(),
                    line: line_of(&file, &element_path(&file, &bad.element)),
                    what: Wrong::Name(bad),
                });
            }
            families.push(family);
        }
    }
    families.sort_by(|a, b| a.name.cmp(&b.name));
    let version = version(&families, &pool, &mut refusals);
    let schema = Schema { families, version };
    for (family, bad) in check::generator_names(&schema) {
        let file = schema
            .families
            .iter()
            .find(|f| f.name == family)
            .map_or_else(String::new, |f| f.file.clone());
        let line = pool
            .get_file_by_name(&file)
            .map_or(0, |f| line_of(&f, &element_path(&f, &bad.element)));
        refusals.push(Refusal {
            file,
            line,
            what: Wrong::Name(bad),
        });
    }
    for name in check::cycles(&schema) {
        let major = schema
            .families
            .iter()
            .find(|f| f.name == name.family)
            .map_or(version.major, |f| f.major);
        let full = full_name(&name, major);
        refusals.push(refusal_at(
            &pool,
            &full,
            Wrong::HoldsItself {
                message: full.clone(),
            },
        ));
    }
    frames(&schema, &pool, &mut refusals);
    if !refusals.is_empty() {
        return Err(LoadError::Refused(refusals));
    }
    Ok(schema)
}

/// The protocol version `families` define, with a refusal for each family
/// whose major version is not the first family's. A schema of no family is
/// version 1.0, the first.
fn version(families: &[Family], pool: &DescriptorPool, refusals: &mut Vec<Refusal>) -> Version {
    let Some(first) = families.first() else {
        return Version { major: 1, minor: 0 };
    };
    for family in &families[1..] {
        if family.major != first.major {
            refusals.push(Refusal {
                file: family.file.clone(),
                line: pool
                    .get_file_by_name(&family.file)
                    .map_or(0, |file| line_of(&file, &PACKAGE_PATH)),
                what: Wrong::OtherMajor {
                    major: family.major,
                    first: first.file.clone(),
                    first_major: first.major,
                },
            });
        }
    }
    let minor = families
        .iter()
        .flat_map(|family| {
            let messages = family.messages.iter().flat_map(|m| {
                let members: Vec<u32> = match &m.body {
                    Body::Record(fields) => fields.iter().map(|f| f.since).collect(),
                    Body::Union(oneof) => oneof.variants.iter().map(|v| v.since).collect(),
                };
                std::iter::once(m.since).chain(members)
            });
            let enums = family
                .enums
                .iter()
                .flat_map(|e| std::iter::once(e.since).chain(e.values.iter().map(|v| v.since)));
            messages.chain(enums).collect::<Vec<u32>>()
        })
        .max()
        .unwrap_or(0);
    Version {
        major: first.major,
        minor,
    }
}

/// The family and the major version of a package `wmonad.<family>.v<major>`,
/// where the family is one word and the major a number from 1 written
/// without a leading zero.
fn split_package(package: &str) -> Option<(&str, u32)> {
    let (family, suffix) = package.strip_prefix("wmonad.")?.split_once('.')?;
    let digits = suffix.strip_prefix('v')?;
    let valid = !family.is_empty()
        && !digits.starts_with('0')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit());
    valid
        .then(|| digits.parse().ok())
        .flatten()
        .map(|major| (family, major))
}

/// A message's or enum's full name in a schema of major version `major`,
/// such as `wmonad.windows.v1.Window`.
fn full_name(name: &Name, major: u32) -> String {
    format!("wmonad.{}.v{major}.{}", name.family, name.name)
}

/// A refusal of the message `full`, at its file and line.
fn refusal_at(pool: &DescriptorPool, full: &str, what: Wrong) -> Refusal {
    let (file, line) = pool.get_message_by_name(full).map_or_else(
        || (String::new(), 0),
        |m| {
            (
                m.parent_file().name().to_owned(),
                line_of(&m.parent_file(), m.path()),
            )
        },
    );
    Refusal { file, line, what }
}

/// The source path of the package statement in a file: field 2 of a file
/// descriptor.
const PACKAGE_PATH: [i32; 1] = [2];

/// The source path of the frame cap in a file: its options (field 8 of a
/// file descriptor), then the extension's number.
const CAP_PATH: [i32; 2] = [8, 50000];

/// The source path of the state cap in a file, as for the frame cap.
const STATE_CAP_PATH: [i32; 2] = [8, 50001];

/// Refuse a zero or second frame cap, a frame type two messages share, a
/// frame type in a schema without a cap, and a state cap that is zero, is
/// not beside the frame cap, or is not below it.
fn frames(schema: &Schema, pool: &DescriptorPool, refusals: &mut Vec<Refusal>) {
    for family in &schema.families {
        let Some(bytes) = family.state_cap else {
            continue;
        };
        let line = pool
            .get_file_by_name(&family.file)
            .map_or(0, |file| line_of(&file, &STATE_CAP_PATH));
        let at = |what| Refusal {
            file: family.file.clone(),
            line,
            what,
        };
        if bytes == 0 {
            refusals.push(at(Wrong::StateCap(StateCapWrong::Zero)));
        }
        match family.frame_cap {
            None => refusals.push(at(Wrong::StateCap(StateCapWrong::WithoutFrameCap))),
            Some(frame_cap) if bytes >= frame_cap => {
                refusals.push(at(Wrong::StateCap(StateCapWrong::NotBelowFrameCap {
                    frame_cap,
                })));
            }
            Some(_) => {}
        }
    }
    let mut cap: Option<&str> = None;
    for family in &schema.families {
        let Some(bytes) = family.frame_cap else {
            continue;
        };
        let line = pool
            .get_file_by_name(&family.file)
            .map_or(0, |file| line_of(&file, &CAP_PATH));
        let at = |what| Refusal {
            file: family.file.clone(),
            line,
            what,
        };
        if bytes == 0 {
            refusals.push(at(Wrong::ZeroFrameCap));
        }
        match cap {
            Some(first) => refusals.push(at(Wrong::CapTwice {
                first: first.to_owned(),
            })),
            None => cap = Some(&family.file),
        }
    }
    let mut seen: std::collections::BTreeMap<u32, String> = std::collections::BTreeMap::new();
    for family in &schema.families {
        for m in &family.messages {
            // A type of zero is refused where it is read.
            let Some(number) = m.frame_type.filter(|&n| n != 0) else {
                continue;
            };
            let full = full_name(
                &Name {
                    family: family.name.clone(),
                    name: m.name.clone(),
                },
                family.major,
            );
            if cap.is_none() {
                refusals.push(refusal_at(
                    pool,
                    &full,
                    Wrong::NoFrameCap {
                        message: full.clone(),
                    },
                ));
            }
            if let Some(first) = seen.get(&number) {
                refusals.push(refusal_at(
                    pool,
                    &full,
                    Wrong::FrameTypeTwice {
                        message: full.clone(),
                        number,
                        first: first.clone(),
                    },
                ));
            } else {
                seen.insert(number, full);
            }
        }
    }
}

/// Where in `file` the element is declared, as a source path, or the file
/// itself when the element is the family.
fn element_path(file: &FileDescriptor, element: &Element) -> Vec<i32> {
    let pool = file.parent_pool();
    let full = |local: &str| format!("{}.{local}", file.package_name());
    let path = match element {
        Element::Family(_) => None,
        Element::Message(m) => pool
            .get_message_by_name(&full(m))
            .map(|d| d.path().to_vec()),
        Element::Enum(e) => pool.get_enum_by_name(&full(e)).map(|d| d.path().to_vec()),
        Element::Field(m, member) | Element::Variant(m, member) => pool
            .get_message_by_name(&full(m))
            .and_then(|d| d.get_field_by_name(member))
            .map(|f| f.path().to_vec()),
        Element::Value(e, member) => pool
            .get_enum_by_name(&full(e))
            .and_then(|d| d.get_value_by_name(member))
            .map(|v| v.path().to_vec()),
    };
    path.unwrap_or_default()
}

fn option(pool: &DescriptorPool, name: &'static str) -> Result<ExtensionDescriptor, LoadError> {
    pool.get_extension_by_name(name)
        .ok_or(LoadError::NoOption(name))
}

/// The line of the element at `path` in `file`, from 1, or 0 when unknown.
fn line_of(file: &FileDescriptor, path: &[i32]) -> usize {
    file.file_descriptor_proto()
        .source_code_info
        .as_ref()
        .and_then(|info| info.location.iter().find(|l| l.path == path))
        .and_then(|l| l.span.first())
        .and_then(|line| usize::try_from(*line).ok())
        .map_or(0, |line| line + 1)
}

/// The comment above the element at `path` in `file`, each line without
/// its leading space, or a refusal when there is none.
fn doc_of(
    file: &FileDescriptor,
    path: &[i32],
    refuse: &mut dyn FnMut(Wrong),
    element: &str,
) -> String {
    let comment = file
        .file_descriptor_proto()
        .source_code_info
        .as_ref()
        .and_then(|info| info.location.iter().find(|l| l.path == path))
        .and_then(|l| l.leading_comments.as_deref())
        .map_or_else(String::new, |text| {
            text.lines()
                .map(|line| line.strip_prefix(' ').unwrap_or(line).trim_end())
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned()
        });
    if comment.is_empty() {
        refuse(Wrong::NoDoc {
            element: element.to_owned(),
        });
    }
    comment
}

/// The `since` option on an element, or a refusal when it is missing.
fn since(
    opts: &DynamicMessage,
    ext: &ExtensionDescriptor,
    refuse: &mut dyn FnMut(Wrong),
    element: &str,
    option: &'static str,
) -> u32 {
    if opts.has_extension(ext) {
        opts.get_extension(ext).as_u32().unwrap_or_default()
    } else {
        refuse(Wrong::NoSince {
            element: element.to_owned(),
            option,
        });
        0
    }
}

/// Read one family file, pushing what it breaks onto `refusals`.
fn family(file: &FileDescriptor, options: &Options, refusals: &mut Vec<Refusal>) -> Option<Family> {
    let name = file.name().to_owned();
    let mut refuse_at = |path: &[i32], what: Wrong| {
        refusals.push(Refusal {
            file: name.clone(),
            line: line_of(file, path),
            what,
        });
    };
    if file.syntax() != Syntax::Proto3 {
        refuse_at(&[], Wrong::NotProto3);
        return None;
    }
    let package = file.package_name();
    let Some((family_name, major)) = split_package(package) else {
        refuse_at(
            &PACKAGE_PATH,
            Wrong::Package {
                found: package.to_owned(),
            },
        );
        return None;
    };
    let expected = format!("wmonad/{family_name}/v{major}/{family_name}.proto");
    if name != expected {
        refuse_at(&[], Wrong::Path { expected });
    }
    for service in file.services() {
        refuse_at(
            service.path(),
            Wrong::Unsupported {
                construct: format!("the service {}", service.name()),
            },
        );
    }
    for extension in file.extensions() {
        refuse_at(
            extension.path(),
            Wrong::Unsupported {
                construct: format!("the extension {}", extension.name()),
            },
        );
    }
    let mut messages = Vec::new();
    let mut nested_enums = Vec::new();
    let mut queue: std::collections::VecDeque<MessageDescriptor> = file.messages().collect();
    while let Some(m) = queue.pop_front() {
        if m.is_map_entry() {
            continue;
        }
        messages.push(message(&m, family_name, options, &mut refuse_at));
        for child in m.child_messages() {
            queue.push_back(child);
        }
        nested_enums.extend(m.child_enums());
    }
    let enums = file
        .enums()
        .chain(nested_enums)
        .map(|e| enumeration(&e, options, &mut refuse_at))
        .collect();
    let file_options = file.options();
    let file_cap = |extension: &ExtensionDescriptor| {
        file_options.has_extension(extension).then(|| {
            file_options
                .get_extension(extension)
                .as_u32()
                .unwrap_or_default()
        })
    };
    let frame_cap = file_cap(&options.frame_cap);
    let state_cap = file_cap(&options.state_cap);
    Some(Family {
        name: family_name.to_owned(),
        major,
        file: name.clone(),
        messages,
        enums,
        frame_cap,
        state_cap,
    })
}

/// A message's or enum's name within its family: its full name without the
/// package.
fn local_name(full: &str, package: &str) -> String {
    full.strip_prefix(package)
        .and_then(|rest| rest.strip_prefix('.'))
        .unwrap_or(full)
        .to_owned()
}

fn message(
    m: &MessageDescriptor,
    family: &str,
    options: &Options,
    refuse_at: &mut dyn FnMut(&[i32], Wrong),
) -> Message {
    let path = m.path().to_vec();
    let mut refuse = |what| refuse_at(&path, what);
    let message_since = since(
        &m.options(),
        &options.message,
        &mut refuse,
        m.full_name(),
        MESSAGE_SINCE,
    );
    let message_options = m.options();
    let frame_type = message_options.has_extension(&options.frame_type).then(|| {
        message_options
            .get_extension(&options.frame_type)
            .as_u32()
            .unwrap_or_default()
    });
    if frame_type.is_some_and(|n| n == 0 || m.parent_message().is_some()) {
        refuse(Wrong::BadFrameType {
            message: m.full_name().to_owned(),
        });
    }
    let message_doc = doc_of(&m.parent_file(), &path, &mut refuse, m.full_name());
    for e in m.extensions() {
        refuse_at(
            e.path(),
            Wrong::Unsupported {
                construct: format!("the extension {}", e.name()),
            },
        );
    }
    let (mut fields, mut oneofs) = members(m, family, message_since, options, refuse_at);
    fields.sort_by_key(|f| f.key);
    let body = match (oneofs.len(), fields.is_empty()) {
        (0, _) => Body::Record(fields),
        (1, true) => {
            let (name, mut variants) = oneofs.remove(0);
            variants.sort_by_key(|v| v.key);
            Body::Union(Oneof { name, variants })
        }
        _ => {
            refuse_at(
                &path,
                Wrong::OneofNotAlone {
                    message: m.full_name().to_owned(),
                },
            );
            Body::Record(fields)
        }
    };
    Message {
        name: local_name(m.full_name(), m.package_name()),
        since: message_since,
        frame_type,
        doc: message_doc,
        body,
    }
}

/// A message's plain fields and its oneofs' variants, each oneof by name.
fn members(
    m: &MessageDescriptor,
    family: &str,
    message_since: u32,
    options: &Options,
    refuse_at: &mut dyn FnMut(&[i32], Wrong),
) -> (Vec<Field>, Vec<(String, Vec<Variant>)>) {
    let mut fields: Vec<Field> = Vec::new();
    let mut oneofs: Vec<(String, Vec<Variant>)> = Vec::new();
    for f in m.fields() {
        let fpath = f.path().to_vec();
        let mut refuse_field = |what| refuse_at(&fpath, what);
        let field_since = since(
            &f.options(),
            &options.field,
            &mut refuse_field,
            f.full_name(),
            FIELD_SINCE,
        );
        let field_doc = doc_of(&f.parent_file(), &fpath, &mut refuse_field, f.full_name());
        let Some(ty) = field_type(&f, family, &mut refuse_field) else {
            continue;
        };
        let field_options = f.options();
        let boxed = field_options.has_extension(&options.boxed)
            && field_options.get_extension(&options.boxed).as_bool() == Some(true);
        if let Some(oneof) = f.containing_oneof().filter(|o| !o.is_synthetic()) {
            let variant = Variant {
                name: f.name().to_owned(),
                key: f.number(),
                ty,
                since: field_since,
                doc: field_doc,
                boxed,
            };
            match oneofs.iter_mut().find(|(n, _)| n == oneof.name()) {
                Some((_, variants)) => variants.push(variant),
                None => oneofs.push((oneof.name().to_owned(), vec![variant])),
            }
            continue;
        }
        if boxed {
            refuse_field(Wrong::Unsupported {
                construct: format!(
                    "the boxed option on {}, which is no oneof variant",
                    f.full_name()
                ),
            });
        }
        let Some(shape) = shape(&f, ty, family, &mut refuse_field) else {
            continue;
        };
        if matches!(shape, Shape::Required(_)) && field_since > message_since {
            refuse_field(Wrong::NewRequired {
                field: f.full_name().to_owned(),
            });
        }
        fields.push(Field {
            name: f.name().to_owned(),
            key: f.number(),
            shape,
            since: field_since,
            doc: field_doc,
        });
    }
    (fields, oneofs)
}

/// How many values of `ty` the field `f` holds, or `None` after a refusal.
fn shape(
    f: &FieldDescriptor,
    ty: Type,
    family: &str,
    refuse: &mut dyn FnMut(Wrong),
) -> Option<Shape> {
    if f.is_map() {
        let Kind::Message(entry) = f.kind() else {
            return None;
        };
        let k = field_type(&entry.get_field(1)?, family, refuse)?;
        let v = field_type(&entry.get_field(2)?, family, refuse)?;
        Some(Shape::Map(k, v))
    } else if f.is_list() {
        Some(Shape::Repeated(ty))
    } else if f.field_descriptor_proto().proto3_optional() {
        Some(Shape::Optional(ty))
    } else {
        Some(Shape::Required(ty))
    }
}

/// The type of one value of `f`, or `None` after a refusal.
fn field_type(f: &FieldDescriptor, family: &str, refuse: &mut dyn FnMut(Wrong)) -> Option<Type> {
    let named = |full: &str, package: &str| Name {
        family: split_package(package)
            .map_or(family, |(name, _)| name)
            .to_owned(),
        name: local_name(full, package),
    };
    let unsupported = |construct: &str| Wrong::Unsupported {
        construct: construct.to_owned(),
    };
    if f.is_group() {
        refuse(unsupported("groups"));
        return None;
    }
    Some(match f.kind() {
        Kind::Bool => Type::Bool,
        Kind::Uint32 => Type::U32,
        Kind::Uint64 => Type::U64,
        Kind::Int32 => Type::I32,
        Kind::Int64 => Type::I64,
        Kind::Float => Type::F32,
        Kind::Double => Type::F64,
        Kind::String => Type::String,
        Kind::Bytes => Type::Bytes,
        Kind::Message(m) => Type::Message(named(m.full_name(), m.package_name())),
        Kind::Enum(e) => Type::Enum(named(e.full_name(), e.package_name())),
        other => {
            refuse(unsupported(&format!("{other:?}").to_lowercase()));
            return None;
        }
    })
}

fn enumeration(
    e: &EnumDescriptor,
    options: &Options,
    refuse_at: &mut dyn FnMut(&[i32], Wrong),
) -> Enum {
    let path = e.path().to_vec();
    let mut refuse = |what| refuse_at(&path, what);
    let enum_since = since(
        &e.options(),
        &options.enumeration,
        &mut refuse,
        e.full_name(),
        ENUM_SINCE,
    );
    let file = e.parent_file();
    let enum_doc = doc_of(&file, &path, &mut refuse, e.full_name());
    if e.enum_descriptor_proto()
        .options
        .as_ref()
        .and_then(|o| o.allow_alias)
        .unwrap_or(false)
    {
        refuse(Wrong::Unsupported {
            construct: format!("allow_alias on {}", e.full_name()),
        });
    }
    let mut values = Vec::new();
    for v in e.values() {
        let vpath = v.path().to_vec();
        let mut refuse_value = |what| refuse_at(&vpath, what);
        let value_since = since(
            &v.options(),
            &options.value,
            &mut refuse_value,
            v.full_name(),
            VALUE_SINCE,
        );
        let value_doc = doc_of(&file, &vpath, &mut refuse_value, v.full_name());
        match u32::try_from(v.number()) {
            Ok(number) => values.push(Value {
                name: v.name().to_owned(),
                number,
                since: value_since,
                doc: value_doc,
            }),
            Err(_) => refuse_value(Wrong::NegativeValue {
                value: v.full_name().to_owned(),
            }),
        }
    }
    values.sort_by_key(|v| v.number);
    Enum {
        name: local_name(e.full_name(), e.package_name()),
        since: enum_since,
        doc: enum_doc,
        values,
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use test_assert::{
        assert_contains, assert_err, assert_matches, assert_ok, assert_one, assert_some,
        assert_starts_with,
    };

    use super::*;
    use crate::support::tree;

    const OPTIONS: &str = include_str!("../../../../protocol/wmonad/options.proto");
    const WINDOWS: &str = "wmonad/windows/v1/windows.proto";

    /// A schema root holding the options file and `files`.
    #[track_caller]
    fn root(files: &[(&str, &str)]) -> tempfile::TempDir {
        let mut all = vec![(OPTIONS_FILE, OPTIONS)];
        all.extend_from_slice(files);
        tree(&all)
    }

    /// `body` with the comment `// D` above each declaration, so each
    /// element has its documentation.
    fn documented(body: &str) -> String {
        let mut out = String::new();
        for line in body.lines() {
            let text = line.trim_start();
            let skip = [
                "option ", "option(", "}", "syntax", "package", "import", "//",
            ];
            if !text.is_empty() && !skip.iter().any(|s| text.starts_with(s)) {
                let indent = line.strip_suffix(text).unwrap_or_default();
                writeln!(out, "{indent}// D").unwrap_or_default();
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// The family file `body`, with the header every family file has.
    fn windows(body: &str) -> String {
        format!(
            "syntax = \"proto3\";\npackage wmonad.windows.v1;\nimport \"wmonad/options.proto\";\n{body}"
        )
    }

    /// The schema loaded from the `windows` family `body`, documented.
    #[track_caller]
    fn load_windows(body: &str) -> Result<Schema, LoadError> {
        load(root(&[(WINDOWS, &windows(&documented(body)))]).path(), &[])
    }

    /// The refusals of a load that was refused.
    #[track_caller]
    fn refused(result: Result<Schema, LoadError>) -> Vec<Refusal> {
        assert_matches!(
            "the result of the load",
            result,
            Err(LoadError::Refused(found)) => found
        )
    }

    /// What each refusal of the `windows` family `body` says is wrong.
    #[track_caller]
    fn wrongs(body: &str) -> Vec<Wrong> {
        refused(load_windows(body))
            .into_iter()
            .map(|r| r.what)
            .collect()
    }

    fn name(name: &str) -> Name {
        Name {
            family: "windows".to_owned(),
            name: name.to_owned(),
        }
    }

    fn d() -> String {
        "D".to_owned()
    }

    #[test]
    fn a_family_becomes_its_messages_and_enums() {
        let schema = load_windows(
            "enum Kind {\n  option (wmonad.enum_since) = 0;\n  KIND_NORMAL = 0 [(wmonad.value_since) = 0];\n  KIND_DIALOG = 2 [(wmonad.value_since) = 1];\n}\nmessage Window {\n  option (wmonad.message_since) = 0;\n  uint64 id = 1 [(wmonad.since) = 0];\n  optional string title = 3 [(wmonad.since) = 1];\n  repeated string tags = 4 [(wmonad.since) = 0];\n  map<string, uint32> marks = 5 [(wmonad.since) = 0];\n  Kind kind = 2 [(wmonad.since) = 0];\n  Place place = 6 [(wmonad.since) = 0];\n  message Rect {\n    option (wmonad.message_since) = 0;\n    int32 x = 1 [(wmonad.since) = 0];\n  }\n}\nmessage Place {\n  option (wmonad.message_since) = 0;\n  oneof place {\n    Window.Rect rect = 7 [(wmonad.since) = 0];\n    bool hidden = 6 [(wmonad.since) = 0];\n  }\n}\n",
        )
        .unwrap();
        let family = assert_one!("the families of the schema", &schema.families);
        assert_eq!(
            (family.name.as_str(), family.file.as_str()),
            ("windows", WINDOWS)
        );
        let field = |name: &str, key: u32, shape: Shape, since: u32| Field {
            name: name.to_owned(),
            key,
            shape,
            since,
            doc: d(),
        };
        let variant = |name: &str, key: u32, ty: Type| Variant {
            name: name.to_owned(),
            key,
            ty,
            since: 0,
            doc: d(),
            boxed: false,
        };
        assert_eq!(
            family.messages,
            [
                Message {
                    name: "Window".to_owned(),
                    since: 0,
                    frame_type: None,
                    doc: d(),
                    body: Body::Record(vec![
                        field("id", 1, Shape::Required(Type::U64), 0),
                        field("kind", 2, Shape::Required(Type::Enum(name("Kind"))), 0),
                        field("title", 3, Shape::Optional(Type::String), 1),
                        field("tags", 4, Shape::Repeated(Type::String), 0),
                        field("marks", 5, Shape::Map(Type::String, Type::U32), 0),
                        field("place", 6, Shape::Required(Type::Message(name("Place"))), 0),
                    ]),
                },
                Message {
                    name: "Place".to_owned(),
                    since: 0,
                    frame_type: None,
                    doc: d(),
                    body: Body::Union(Oneof {
                        name: "place".to_owned(),
                        variants: vec![
                            variant("hidden", 6, Type::Bool),
                            variant("rect", 7, Type::Message(name("Window.Rect"))),
                        ],
                    }),
                },
                Message {
                    name: "Window.Rect".to_owned(),
                    since: 0,
                    frame_type: None,
                    doc: d(),
                    body: Body::Record(vec![field("x", 1, Shape::Required(Type::I32), 0)]),
                },
            ]
        );
        let value = |name: &str, number: u32, since: u32| Value {
            name: name.to_owned(),
            number,
            since,
            doc: d(),
        };
        assert_eq!(
            family.enums,
            [Enum {
                name: "Kind".to_owned(),
                since: 0,
                doc: d(),
                values: vec![value("KIND_NORMAL", 0, 0), value("KIND_DIALOG", 2, 1)],
            }]
        );
    }

    /// The message `name`, with `option` among its options, in a family
    /// file that sets the frame cap when `cap` holds one.
    fn framed(cap: Option<u32>, messages: &[(&str, &str)]) -> String {
        let mut body = String::new();
        if let Some(cap) = cap {
            writeln!(body, "option (wmonad.frame_cap) = {cap};").unwrap_or_default();
        }
        for (name, option) in messages {
            writeln!(
                body,
                "message {name} {{\n  option (wmonad.message_since) = 0;\n  {option}\n}}"
            )
            .unwrap_or_default();
        }
        body
    }

    #[test]
    fn the_frame_cap_and_frame_types_are_read() {
        let schema = load_windows(&framed(
            Some(16_777_216),
            &[("Hello", "option (wmonad.frame_type) = 1;"), ("Window", "")],
        ))
        .unwrap();
        let family = &schema.families[0];
        assert_eq!(family.frame_cap, Some(16_777_216));
        let types: Vec<(&str, Option<u32>)> = family
            .messages
            .iter()
            .map(|m| (m.name.as_str(), m.frame_type))
            .collect();
        assert_eq!(types, [("Hello", Some(1)), ("Window", None)]);
    }

    #[test]
    fn a_zero_or_nested_frame_type_is_refused_with_its_line() {
        // Two zeros are two refusals of a zero, never one of a type shared.
        assert_eq!(
            placed(load_windows(&framed(
                Some(1024),
                &[
                    ("Hello", "option (wmonad.frame_type) = 0;"),
                    ("Ack", "option (wmonad.frame_type) = 0;"),
                ]
            ))),
            [
                (
                    6,
                    Wrong::BadFrameType {
                        message: "wmonad.windows.v1.Hello".to_owned()
                    }
                ),
                (
                    11,
                    Wrong::BadFrameType {
                        message: "wmonad.windows.v1.Ack".to_owned()
                    }
                ),
            ]
        );
        assert_eq!(
            wrongs(&framed(
                Some(1024),
                &[(
                    "Outer",
                    "message Inner {\n    option (wmonad.message_since) = 0;\n    option (wmonad.frame_type) = 4;\n  }"
                )]
            )),
            [Wrong::BadFrameType {
                message: "wmonad.windows.v1.Outer.Inner".to_owned()
            }]
        );
    }

    #[test]
    fn a_frame_type_two_messages_share_is_refused_with_its_line() {
        let found = refused(load_windows(&framed(
            Some(1024),
            &[
                ("Hello", "option (wmonad.frame_type) = 1;"),
                ("Ack", "option (wmonad.frame_type) = 1;"),
            ],
        )));
        let got: Vec<(usize, Wrong)> = found.into_iter().map(|r| (r.line, r.what)).collect();
        assert_eq!(
            got,
            [(
                11,
                Wrong::FrameTypeTwice {
                    message: "wmonad.windows.v1.Ack".to_owned(),
                    number: 1,
                    first: "wmonad.windows.v1.Hello".to_owned(),
                }
            )]
        );
    }

    /// The line and what of each refusal.
    #[track_caller]
    fn placed(result: Result<Schema, LoadError>) -> Vec<(usize, Wrong)> {
        refused(result)
            .into_iter()
            .map(|r| (r.line, r.what))
            .collect()
    }

    #[test]
    fn a_zero_frame_cap_is_refused_with_its_line() {
        assert_eq!(
            placed(load_windows(&framed(Some(0), &[]))),
            [(4, Wrong::ZeroFrameCap)]
        );
    }

    /// A family file that sets the frame cap `frame` and the state cap
    /// `state`, each when it holds one, with no message.
    fn capped(frame: Option<u32>, state: Option<u32>) -> String {
        let mut body = framed(frame, &[]);
        if let Some(state) = state {
            writeln!(body, "option (wmonad.state_cap) = {state};").unwrap_or_default();
        }
        body
    }

    #[test]
    fn the_state_cap_is_read_beside_the_frame_cap() {
        let caps = |schema: &Schema| (schema.families[0].frame_cap, schema.families[0].state_cap);
        assert_eq!(
            caps(&load_windows(&capped(Some(1024), Some(256))).unwrap()),
            (Some(1024), Some(256))
        );
        // Positive control: a file that sets neither has neither.
        assert_eq!(
            caps(&load_windows(&capped(None, None)).unwrap()),
            (None, None)
        );
    }

    #[test]
    fn a_state_cap_that_is_zero_alone_or_not_below_the_frame_cap_is_refused_with_its_line() {
        assert_eq!(
            placed(load_windows(&capped(Some(1024), Some(0)))),
            [(5, Wrong::StateCap(StateCapWrong::Zero))]
        );
        assert_eq!(
            placed(load_windows(&capped(None, Some(256)))),
            [(4, Wrong::StateCap(StateCapWrong::WithoutFrameCap))]
        );
        for state in [1024, 2048] {
            assert_eq!(
                placed(load_windows(&capped(Some(1024), Some(state)))),
                [(
                    5,
                    Wrong::StateCap(StateCapWrong::NotBelowFrameCap { frame_cap: 1024 })
                )],
                "a state cap of {state}"
            );
        }
        // Positive control: one byte below the frame cap is taken.
        assert_ok!(
            "a state cap just below the frame cap",
            load_windows(&capped(Some(1024), Some(1023)))
        );
    }

    #[test]
    fn a_frame_type_needs_a_frame_cap_and_one_file_sets_it() {
        assert_eq!(
            placed(load_windows(&framed(
                None,
                &[("Hello", "option (wmonad.frame_type) = 1;")]
            ))),
            [(
                5,
                Wrong::NoFrameCap {
                    message: "wmonad.windows.v1.Hello".to_owned()
                }
            )]
        );
        let outputs = format!(
            "syntax = \"proto3\";\npackage wmonad.outputs.v1;\nimport \"wmonad/options.proto\";\n{}",
            documented(&framed(Some(2048), &[("Output", "")]))
        );
        let found = refused(load(
            root(&[
                ("wmonad/outputs/v1/outputs.proto", &outputs),
                (WINDOWS, &windows(&documented(&framed(Some(1024), &[])))),
            ])
            .path(),
            &[],
        ));
        let got: Vec<(String, usize, Wrong)> = found
            .into_iter()
            .map(|r| (r.file, r.line, r.what))
            .collect();
        assert_eq!(
            got,
            [(
                WINDOWS.to_owned(),
                4,
                Wrong::CapTwice {
                    first: "wmonad/outputs/v1/outputs.proto".to_owned()
                }
            )]
        );
    }

    #[test]
    fn a_comment_of_several_lines_is_the_doc() {
        let file = windows(
            "// A window.\n//\n// It has an id.\nmessage Window {\n  option (wmonad.message_since) = 0;\n}\n",
        );
        let schema = load(root(&[(WINDOWS, &file)]).path(), &[]).unwrap();
        assert_eq!(
            schema.families[0].messages[0].doc,
            "A window.\n\nIt has an id."
        );
    }

    #[test]
    fn a_missing_comment_is_refused_with_its_line() {
        let file = windows(
            "message Window {\n  option (wmonad.message_since) = 0;\n  // An id.\n  uint64 id = 1 [(wmonad.since) = 0];\n  uint64 parent = 2 [(wmonad.since) = 0];\n}\n",
        );
        let found = refused(load(root(&[(WINDOWS, &file)]).path(), &[]));
        let got: Vec<(usize, Wrong)> = found.into_iter().map(|r| (r.line, r.what)).collect();
        let no = |element: &str| Wrong::NoDoc {
            element: element.to_owned(),
        };
        assert_eq!(
            got,
            [
                (4, no("wmonad.windows.v1.Window")),
                (8, no("wmonad.windows.v1.Window.parent")),
            ]
        );
    }

    #[test]
    fn families_come_sorted_and_name_each_others_types() {
        let outputs = format!(
            "syntax = \"proto3\";\npackage wmonad.outputs.v1;\nimport \"wmonad/options.proto\";\n{}",
            documented(
                "message Output {\n  option (wmonad.message_since) = 0;\n  uint32 id = 1 [(wmonad.since) = 0];\n}\n"
            )
        );
        let windows = windows(&documented(
            "message Window {\n  option (wmonad.message_since) = 0;\n  wmonad.outputs.v1.Output on = 1 [(wmonad.since) = 0];\n}\n",
        ))
        .replace(
            "import \"wmonad/options.proto\";",
            "import \"wmonad/options.proto\";\nimport \"wmonad/outputs/v1/outputs.proto\";",
        );
        let dir = root(&[
            (WINDOWS, &windows),
            ("wmonad/outputs/v1/outputs.proto", &outputs),
        ]);
        let schema = load(dir.path(), &[]).unwrap();
        let names: Vec<&str> = schema.families.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["outputs", "windows"]);
        let fields = assert_matches!(
            "the body of the second family's first message",
            &schema.families[1].messages[0].body,
            Body::Record(fields) => fields
        );
        let on = assert_one!("the fields of the second family's first message", fields);
        assert_eq!(
            on.shape,
            Shape::Required(Type::Message(Name {
                family: "outputs".to_owned(),
                name: "Output".to_owned()
            }))
        );
    }

    #[test]
    fn a_missing_since_is_refused_with_its_line() {
        let found = refused(load_windows(
            "message Window {\n  uint64 id = 1;\n}\nenum Kind {\n  KIND_NORMAL = 0;\n}\n",
        ));
        let got: Vec<(usize, Wrong)> = found.into_iter().map(|r| (r.line, r.what)).collect();
        let no = |element: &str, option| Wrong::NoSince {
            element: element.to_owned(),
            option,
        };
        // The fixture puts a comment line above each declaration.
        assert_eq!(
            got,
            [
                (5, no("wmonad.windows.v1.Window", MESSAGE_SINCE)),
                (7, no("wmonad.windows.v1.Window.id", FIELD_SINCE)),
                (10, no("wmonad.windows.v1.Kind", ENUM_SINCE)),
                (12, no("wmonad.windows.v1.KIND_NORMAL", VALUE_SINCE)),
            ]
        );
    }

    #[test]
    fn a_required_field_newer_than_its_message_is_refused() {
        let body = |optional: &str| {
            format!(
                "message Window {{\n  option (wmonad.message_since) = 1;\n  {optional}uint64 id = 1 [(wmonad.since) = 2];\n}}\n"
            )
        };
        assert_eq!(
            wrongs(&body("")),
            [Wrong::NewRequired {
                field: "wmonad.windows.v1.Window.id".to_owned()
            }]
        );
        // Positive control: the same field, optional, loads.
        load_windows(&body("optional ")).unwrap();
    }

    #[test]
    fn a_oneof_beside_other_members_is_refused() {
        let body = |extra: &str| {
            format!(
                "message Event {{\n  option (wmonad.message_since) = 0;\n  {extra}oneof kind {{\n    bool a = 1 [(wmonad.since) = 0];\n  }}\n}}\n"
            )
        };
        let not_alone = [Wrong::OneofNotAlone {
            message: "wmonad.windows.v1.Event".to_owned(),
        }];
        assert_eq!(
            wrongs(&body("uint32 n = 2 [(wmonad.since) = 0];\n  ")),
            not_alone
        );
        assert_eq!(
            wrongs(&body(
                "oneof other {\n    bool b = 2 [(wmonad.since) = 0];\n  }\n  "
            )),
            not_alone
        );
        // Positive control: the oneof alone loads.
        load_windows(&body("")).unwrap();
    }

    #[test]
    fn types_the_wire_does_not_need_are_refused() {
        for ty in [
            "sint32", "sint64", "fixed32", "fixed64", "sfixed32", "sfixed64",
        ] {
            assert_eq!(
                wrongs(&format!(
                    "message M {{\n  option (wmonad.message_since) = 0;\n  {ty} n = 1 [(wmonad.since) = 0];\n}}\n"
                )),
                [Wrong::Unsupported {
                    construct: ty.to_owned()
                }],
                "{ty}"
            );
        }
    }

    #[test]
    fn services_extensions_and_negative_values_are_refused() {
        assert_eq!(
            wrongs(
                "message M {\n  option (wmonad.message_since) = 0;\n}\nservice S {\n  rpc Get (M) returns (M);\n}\nenum E {\n  option (wmonad.enum_since) = 0;\n  E_ZERO = 0 [(wmonad.value_since) = 0];\n  E_DOWN = -1 [(wmonad.value_since) = 0];\n}\n",
            ),
            [
                Wrong::Unsupported {
                    construct: "the service S".to_owned()
                },
                Wrong::NegativeValue {
                    value: "wmonad.windows.v1.E_DOWN".to_owned()
                },
            ]
        );
        assert_eq!(
            wrongs(
                "import \"google/protobuf/descriptor.proto\";\nmessage M {\n  option (wmonad.message_since) = 0;\n}\nextend google.protobuf.FieldOptions {\n  uint32 mine = 50009;\n}\n",
            ),
            [Wrong::Unsupported {
                construct: "the extension mine".to_owned()
            }]
        );
    }

    #[test]
    fn a_boxed_variant_is_read_and_a_boxed_plain_field_is_refused() {
        let schema = load_windows(
            "message Place {\n  option (wmonad.message_since) = 0;\n  oneof place {\n    bool hidden = 1 [(wmonad.since) = 0];\n    string name = 2 [(wmonad.since) = 0, (wmonad.boxed) = true];\n    string word = 3 [(wmonad.since) = 0, (wmonad.boxed) = false];\n  }\n}\n",
        )
        .unwrap();
        let family = assert_one!("the families of the schema", &schema.families);
        let message = assert_one!("the messages of the family", &family.messages);
        let oneof = assert_matches!("the place's body", &message.body, Body::Union(oneof) => oneof);
        let boxed: Vec<(&str, bool)> = oneof
            .variants
            .iter()
            .map(|v| (v.name.as_str(), v.boxed))
            .collect();
        // An option set to false boxes nothing, as one left out does.
        assert_eq!(boxed, [("hidden", false), ("name", true), ("word", false)]);
        assert_eq!(
            wrongs(
                "message M {\n  option (wmonad.message_since) = 0;\n  string name = 1 [(wmonad.since) = 0, (wmonad.boxed) = true];\n}\n",
            ),
            [Wrong::Unsupported {
                construct:
                    "the boxed option on wmonad.windows.v1.M.name, which is no oneof variant"
                        .to_owned()
            }]
        );
    }

    #[test]
    fn the_package_and_the_path_must_match_the_family() {
        /// A family file of `package` with no element.
        fn file(package: &str) -> String {
            format!("syntax = \"proto3\";\npackage {package};\nimport \"wmonad/options.proto\";\n")
        }
        /// What is wrong with that file at `path`.
        #[track_caller]
        fn wrong(path: &str, package: &str) -> Vec<Wrong> {
            refused(load(root(&[(path, &file(package))]).path(), &[]))
                .into_iter()
                .map(|r| r.what)
                .collect()
        }
        for package in ["wmonad.windows", "windows.v1", "wmonad.a.b.v1"] {
            assert_eq!(
                wrong(WINDOWS, package),
                [Wrong::Package {
                    found: package.to_owned()
                }],
                "{package}"
            );
        }
        assert_eq!(
            wrong("wmonad/windows.proto", "wmonad.windows.v1"),
            [Wrong::Path {
                expected: WINDOWS.to_owned()
            }]
        );
        // Positive control: the right path and package load.
        load(root(&[(WINDOWS, &file("wmonad.windows.v1"))]).path(), &[]).unwrap();
    }

    #[test]
    fn the_major_version_is_the_number_that_ends_the_package() {
        let file = |package: &str| {
            format!("syntax = \"proto3\";\npackage {package};\nimport \"wmonad/options.proto\";\n")
        };
        for package in [
            "wmonad.windows.v0",
            "wmonad.windows.v01",
            "wmonad.windows.v",
            "wmonad.windows.v1x",
            "wmonad.windows.V1",
        ] {
            assert_eq!(
                refused(load(root(&[(WINDOWS, &file(package))]).path(), &[]))
                    .into_iter()
                    .map(|r| r.what)
                    .collect::<Vec<_>>(),
                [Wrong::Package {
                    found: package.to_owned()
                }],
                "{package}"
            );
        }
        let v2 = "wmonad/windows/v2/windows.proto";
        assert_eq!(
            refused(load(
                root(&[(WINDOWS, &file("wmonad.windows.v2"))]).path(),
                &[]
            ))
            .into_iter()
            .map(|r| r.what)
            .collect::<Vec<_>>(),
            [Wrong::Path {
                expected: v2.to_owned()
            }]
        );
        let loaded = load(root(&[(v2, &file("wmonad.windows.v2"))]).path(), &[]).unwrap();
        assert_eq!(loaded.version, Version { major: 2, minor: 0 });
        assert_eq!(loaded.families[0].major, 2);
    }

    #[test]
    fn every_family_shares_the_major_version() {
        let file = |family: &str, major: u32| {
            (
                format!("wmonad/{family}/v{major}/{family}.proto"),
                format!(
                    "syntax = \"proto3\";\npackage wmonad.{family}.v{major};\nimport \"wmonad/options.proto\";\n"
                ),
            )
        };
        let (outputs, outputs_text) = file("outputs", 2);
        let (windows, windows_text) = file("windows", 1);
        let found = refused(load(
            root(&[(&outputs, &outputs_text), (&windows, &windows_text)]).path(),
            &[],
        ));
        assert_eq!(
            found,
            [Refusal {
                file: windows.clone(),
                line: 2,
                what: Wrong::OtherMajor {
                    major: 1,
                    first: outputs.clone(),
                    first_major: 2,
                },
            }]
        );
        assert_eq!(
            found[0].to_string(),
            format!(
                "{windows}:2: the package ends with major version 1, but {outputs} ends with 2; the protocol has one version, so every family shares its major"
            )
        );
        // Positive control: the same major in both loads.
        let (same, same_text) = file("windows", 2);
        load(
            root(&[(&outputs, &outputs_text), (&same, &same_text)]).path(),
            &[],
        )
        .unwrap();
    }

    #[test]
    fn the_minor_version_is_the_highest_since_of_any_element() {
        // The sinces of a message, its field, a oneof's variant, an enum and
        // its value, in that order.
        /// The version of a schema whose elements have these sinces.
        #[track_caller]
        fn minor([message, field, variant, enumeration, value]: [u32; 5]) -> Version {
            let body = format!(
                "message Window {{\n  option (wmonad.message_since) = {message};\n  optional uint64 id = 1 [(wmonad.since) = {field}];\n}}\nmessage Place {{\n  option (wmonad.message_since) = 0;\n  oneof place {{\n    bool hidden = 1 [(wmonad.since) = {variant}];\n  }}\n}}\nenum Kind {{\n  option (wmonad.enum_since) = {enumeration};\n  KIND_NORMAL = 0 [(wmonad.value_since) = {value}];\n}}\n"
            );
            load_windows(&body).unwrap().version
        }
        assert_eq!(minor([0; 5]), Version { major: 1, minor: 0 });
        for at in 0..5 {
            let mut sinces = [1; 5];
            sinces[at] = 3;
            assert_eq!(minor(sinces).minor, 3, "the highest at {at}");
        }
    }

    #[test]
    fn the_minor_version_spans_every_family() {
        let family = |name: &str, since: u32| {
            (
                format!("wmonad/{name}/v1/{name}.proto"),
                format!(
                    "syntax = \"proto3\";\npackage wmonad.{name}.v1;\nimport \"wmonad/options.proto\";\n{}",
                    documented(&format!(
                        "message Thing {{\n  option (wmonad.message_since) = {since};\n}}\n"
                    ))
                ),
            )
        };
        // The newest element is in the second family by name, then the first.
        for (outputs, windows) in [(1, 4), (4, 1)] {
            let (a, a_text) = family("outputs", outputs);
            let (b, b_text) = family("windows", windows);
            let loaded = load(root(&[(&a, &a_text), (&b, &b_text)]).path(), &[]).unwrap();
            assert_eq!(loaded.version, Version { major: 1, minor: 4 });
        }
    }

    #[test]
    fn a_cycle_beside_another_major_is_named_in_its_own_family() {
        let outputs = "wmonad/outputs/v2/outputs.proto";
        let outputs_text =
            "syntax = \"proto3\";\npackage wmonad.outputs.v2;\nimport \"wmonad/options.proto\";\n";
        let direct = "message Node {\n  option (wmonad.message_since) = 0;\n  optional Node next = 1 [(wmonad.since) = 0];\n}\n";
        let found = refused(load(
            root(&[
                (outputs, outputs_text),
                (WINDOWS, &windows(&documented(direct))),
            ])
            .path(),
            &[],
        ));
        let held = assert_some!(
            "the refusal of the message that holds itself",
            found
                .iter()
                .find(|r| matches!(r.what, Wrong::HoldsItself { .. }))
        );
        assert_eq!(
            (held.file.as_str(), &held.what),
            (
                WINDOWS,
                &Wrong::HoldsItself {
                    message: "wmonad.windows.v1.Node".to_owned()
                }
            )
        );
        assert_ne!(held.line, 0);
    }

    #[test]
    fn a_schema_of_no_family_is_the_first_version() {
        assert_eq!(
            load(root(&[]).path(), &[]).unwrap().version,
            Version { major: 1, minor: 0 }
        );
    }

    #[test]
    fn proto2_is_refused() {
        let file = "syntax = \"proto2\";\npackage wmonad.windows.v1;\n";
        let found = refused(load(root(&[(WINDOWS, file)]).path(), &[]));
        assert_eq!(
            found.into_iter().map(|r| r.what).collect::<Vec<_>>(),
            [Wrong::NotProto3]
        );
    }

    #[test]
    fn a_broken_file_or_options_file_is_an_error() {
        assert_matches!(
            "the load of a file that does not compile",
            load_windows("message {"),
            Err(LoadError::Compile(_))
        );
        let no_value_since = OPTIONS.replace("uint32 value_since = 50000;", "");
        let dir = tree(&[(OPTIONS_FILE, no_value_since.as_str())]);
        assert_matches!(
            "the load with an options file that lacks an option",
            load(dir.path(), &[]),
            Err(LoadError::NoOption(VALUE_SINCE))
        );
    }

    /// A message `name` with one `uint32` field `field`, both documented.
    fn plain(name: &str, field: &str) -> String {
        format!(
            "message {name} {{\n  option (wmonad.message_since) = 0;\n  uint32 {field} = 1 [(wmonad.since) = 0];\n}}\n"
        )
    }

    fn bad(element: Element, language: Language, name: &str, fault: Fault) -> Wrong {
        Wrong::Name(BadName {
            element,
            language,
            name: name.to_owned(),
            fault,
        })
    }

    /// `WindowKind.name` and `Window.kind_name` both becoming the Haskell
    /// name `windowKindName`.
    fn kind_name_clash() -> Wrong {
        bad(
            Element::Field("WindowKind".to_owned(), "name".to_owned()),
            Language::Haskell,
            "windowKindName",
            Fault::Clash(Element::Field("Window".to_owned(), "kind_name".to_owned())),
        )
    }

    #[test]
    fn a_nested_message_that_becomes_another_ones_name_is_refused_with_its_line() {
        let body = "message Everything {\n  option (wmonad.message_since) = 0;\n  message Inner {\n    option (wmonad.message_since) = 0;\n    uint32 n = 1 [(wmonad.since) = 0];\n  }\n}\nmessage EverythingInner {\n  option (wmonad.message_since) = 0;\n  uint32 m = 1 [(wmonad.since) = 0];\n}\n";
        let found = refused(load_windows(body));
        let got: Vec<(usize, Wrong)> = found.into_iter().map(|r| (r.line, r.what)).collect();
        let first = || Element::Message("EverythingInner".to_owned());
        let nested = || Element::Message("Everything.Inner".to_owned());
        assert_eq!(
            got,
            [
                (
                    8,
                    bad(
                        nested(),
                        Language::Rust,
                        "EverythingInner",
                        Fault::Clash(first())
                    )
                ),
                (
                    8,
                    bad(
                        nested(),
                        Language::Haskell,
                        "EverythingInner",
                        Fault::Clash(first())
                    )
                ),
                (
                    8,
                    bad(
                        nested(),
                        Language::Haskell,
                        "EverythingInnerSlots",
                        Fault::Clash(first())
                    )
                ),
            ]
        );
    }

    #[test]
    fn two_fields_that_become_one_haskell_name_are_refused() {
        // Positive control: distinct names load.
        load_windows(&format!(
            "{}{}",
            plain("Window", "kind_name"),
            plain("WindowKind", "label")
        ))
        .unwrap();
        assert_eq!(
            wrongs(&format!(
                "{}{}",
                plain("Window", "kind_name"),
                plain("WindowKind", "name")
            )),
            [kind_name_clash()]
        );
    }

    /// The refusals of the `windows` family `body`, each with its line.
    #[track_caller]
    fn at(body: &str) -> Vec<(usize, Wrong)> {
        refused(load_windows(body))
            .into_iter()
            .map(|r| (r.line, r.what))
            .collect()
    }

    /// The line, from 1, of the first line of the `windows` family file
    /// built from `body` that holds `needle`.
    fn line_with(body: &str, needle: &str) -> usize {
        windows(&documented(body))
            .lines()
            .position(|line| line.contains(needle))
            .map_or(0, |i| i + 1)
    }

    #[test]
    fn a_name_the_generated_code_uses_is_refused_with_its_line() {
        let message = |name: &str| Element::Message(name.to_owned());
        for (name, language) in [
            ("Reader", Language::Rust),
            ("Writer", Language::Rust),
            ("Wire", Language::Rust),
            ("DecodeError", Language::Rust),
            ("EncodeError", Language::Rust),
            ("Slots", Language::Rust),
            ("Option", Language::Rust),
            ("Type", Language::Haskell),
            ("Text", Language::Haskell),
            ("Maybe", Language::Haskell),
        ] {
            let body = format!("{}{}", plain("Window", "n"), plain(name, "n"));
            let mut expected = vec![(
                line_with(&body, &format!("message {name} ")),
                bad(message(name), language, name, Fault::Reserved),
            )];
            if name == "Wire" {
                // `Wire` is the Haskell runtime module's name too.
                expected.push((
                    expected[0].0,
                    bad(message(name), Language::Haskell, name, Fault::Reserved),
                ));
            }
            assert_eq!(at(&body), expected, "{name}");
        }
    }

    #[test]
    fn a_family_named_like_a_module_the_code_uses_is_refused() {
        /// What is wrong with a family `name` of one plain message.
        #[track_caller]
        fn family(name: &str) -> Vec<Wrong> {
            let header = format!(
                "syntax = \"proto3\";\npackage wmonad.{name}.v1;\nimport \"wmonad/options.proto\";\n"
            );
            let file = format!("wmonad/{name}/v1/{name}.proto");
            refused(load(
                root(&[(
                    &file,
                    &format!("{header}{}", documented(&plain("Frame", "n"))),
                )])
                .path(),
                &[],
            ))
            .into_iter()
            .map(|r| r.what)
            .collect()
        }
        let family_bad = |name: &str, language| {
            bad(
                Element::Family(name.to_owned()),
                language,
                name,
                Fault::Reserved,
            )
        };
        let wire_name = |name: &str| {
            bad(
                Element::Family(name.to_owned()),
                Language::Haskell,
                "Wire",
                Fault::Reserved,
            )
        };
        assert_eq!(family("wire"), [wire_name("wire")]);
        assert_eq!(family("match"), [family_bad("match", Language::Rust)]);
        assert_eq!(family("self"), [family_bad("self", Language::Rust)]);
        // The strategies' module sits beside the families' in Rust.
        assert_eq!(
            family("arbitrary"),
            [family_bad("arbitrary", Language::Rust)]
        );
        // The protocol version's module sits beside the families' in both
        // languages.
        assert_eq!(
            family("version"),
            [
                family_bad("version", Language::Rust),
                bad(
                    Element::Family("version".to_owned()),
                    Language::Haskell,
                    "Version",
                    Fault::Reserved
                ),
            ]
        );
    }

    #[test]
    fn two_families_whose_generators_share_a_name_are_refused() {
        let family = |name: &str, message: &str| {
            (
                format!("wmonad/{name}/v1/{name}.proto"),
                format!(
                    "syntax = \"proto3\";\npackage wmonad.{name}.v1;\nimport \"wmonad/options.proto\";\n{}",
                    documented(&format!(
                        "message {message} {{\n  option (wmonad.message_since) = 0;\n}}\n"
                    ))
                ),
            )
        };
        let (window, window_text) = family("window", "RectKind");
        let (rect, rect_text) = family("window_rect", "Kind");
        let found = refused(load(
            root(&[(&window, &window_text), (&rect, &rect_text)]).path(),
            &[],
        ));
        assert_eq!(
            found
                .iter()
                .map(|r| (r.file.as_str(), r.what.clone()))
                .collect::<Vec<_>>(),
            [(
                rect.as_str(),
                bad(
                    Element::Message("Kind".to_owned()),
                    Language::Haskell,
                    "genWindowRectKind",
                    Fault::Clash(Element::Message("wmonad.window.v1.RectKind".to_owned()))
                )
            )]
        );
        assert_ne!(found[0].line, 0);
        // Positive control: another name in the second family loads.
        let (other, other_text) = family("window_rect", "Shape");
        load(
            root(&[(&window, &window_text), (&other, &other_text)]).path(),
            &[],
        )
        .unwrap();
    }

    #[test]
    fn a_haskell_field_that_becomes_a_prelude_name_is_refused() {
        // Positive control: another field of the same message loads.
        load_windows(&plain("User", "name")).unwrap();
        let body = plain("User", "error");
        assert_eq!(
            at(&body),
            [(
                line_with(&body, "uint32 error"),
                bad(
                    Element::Field("User".to_owned(), "error".to_owned()),
                    Language::Haskell,
                    "userError",
                    Fault::Reserved
                )
            )]
        );
    }

    #[test]
    fn a_variant_or_value_that_becomes_self_is_refused() {
        let value = "enum Kind {\n  option (wmonad.enum_since) = 0;\n  KIND_NONE = 0 [(wmonad.value_since) = 0];\n  KIND_SELF = 1 [(wmonad.value_since) = 0];\n}\n";
        assert_eq!(
            at(value),
            [(
                line_with(value, "KIND_SELF"),
                bad(
                    Element::Value("Kind".to_owned(), "KIND_SELF".to_owned()),
                    Language::Rust,
                    "Self",
                    Fault::Reserved
                )
            )]
        );
        let variant = "message Event {\n  option (wmonad.message_since) = 0;\n  oneof kind {\n    bool self = 1 [(wmonad.since) = 0];\n  }\n}\n";
        assert_eq!(
            at(variant),
            [(
                line_with(variant, "bool self"),
                bad(
                    Element::Variant("Event".to_owned(), "self".to_owned()),
                    Language::Rust,
                    "Self",
                    Fault::Reserved
                )
            )]
        );
    }

    #[test]
    fn an_enum_value_that_starts_with_a_digit_is_refused_with_its_line() {
        let body = |value: &str| {
            format!(
                "enum Kind {{\n  option (wmonad.enum_since) = 0;\n  KIND_NONE = 0 [(wmonad.value_since) = 0];\n  {value} = 1 [(wmonad.value_since) = 0];\n}}\n"
            )
        };
        // Positive control: a value whose own name starts with a letter.
        load_windows(&body("KIND_FLAT")).unwrap();
        let digit = body("KIND_2D");
        assert_eq!(
            at(&digit),
            [(
                line_with(&digit, "KIND_2D"),
                bad(
                    Element::Value("Kind".to_owned(), "KIND_2D".to_owned()),
                    Language::Rust,
                    "2d",
                    Fault::Digit
                )
            )]
        );
    }

    #[test]
    fn a_message_that_holds_itself_is_refused_with_its_line() {
        let held = |name: &str| Wrong::HoldsItself {
            message: format!("wmonad.windows.v1.{name}"),
        };
        // Positive control: holding itself in a list needs no box.
        load_windows("message Node {\n  option (wmonad.message_since) = 0;\n  repeated Node children = 1 [(wmonad.since) = 0];\n}\n").unwrap();
        let direct = "message Node {\n  option (wmonad.message_since) = 0;\n  optional Node next = 1 [(wmonad.since) = 0];\n}\n";
        let refusals = refused(load_windows(direct));
        assert_eq!(
            refusals
                .iter()
                .map(|r| (r.file.as_str(), r.line, r.what.clone()))
                .collect::<Vec<_>>(),
            [(WINDOWS, line_with(direct, "message Node"), held("Node"))]
        );
        let through = "message A {\n  option (wmonad.message_since) = 0;\n  B b = 1 [(wmonad.since) = 0];\n}\nmessage B {\n  option (wmonad.message_since) = 0;\n  oneof pick {\n    A a = 1 [(wmonad.since) = 0];\n  }\n}\n";
        assert_eq!(
            at(through),
            [
                (line_with(through, "message A"), held("A")),
                (line_with(through, "message B"), held("B")),
            ]
        );
    }

    #[test]
    fn an_enum_with_aliases_is_refused_with_its_line() {
        let body = "enum Kind {\n  option (wmonad.enum_since) = 0;\n  option allow_alias = true;\n  KIND_NONE = 0 [(wmonad.value_since) = 0];\n  KIND_ZERO = 0 [(wmonad.value_since) = 0];\n}\n";
        assert_eq!(
            at(body),
            [(
                line_with(body, "enum Kind"),
                Wrong::Unsupported {
                    construct: "allow_alias on wmonad.windows.v1.Kind".to_owned()
                }
            )]
        );
    }

    #[test]
    fn a_variant_named_unrecognized_is_an_ordinary_variant() {
        // The Rust codecs once wrote a catch-all variant of this name; ADR
        // 0007's amendment made an unknown variant a decode error instead.
        load_windows("message Event {\n  option (wmonad.message_since) = 0;\n  oneof kind {\n    bool unrecognized = 1 [(wmonad.since) = 0];\n  }\n}\n").unwrap();
    }

    #[test]
    fn a_refused_schema_lists_each_refusal() {
        let err = assert_err!(
            "the load of two messages without their options",
            load_windows("message A {\n}\nmessage B {\n}\n")
        );
        let text = err.to_string();
        assert_starts_with!(
            "the error's text",
            "the schema breaks 2 rule(s):\n  ",
            &text
        );
        assert_eq!(text.lines().count(), 3, "{text}");
        assert_contains!(
            "the error's text",
            "wmonad.windows.v1.B lacks (wmonad.message_since)",
            &text
        );
    }

    #[test]
    fn a_refusal_reads_as_file_line_and_what() {
        let refusal = Refusal {
            file: WINDOWS.to_owned(),
            line: 4,
            what: Wrong::NewRequired {
                field: "wmonad.windows.v1.Window.id".to_owned(),
            },
        };
        let text = refusal.to_string();
        assert_starts_with!(
            "the refusal's text",
            "wmonad/windows/v1/windows.proto:4: ",
            &text
        );
        assert_contains!("the refusal's text", "must be `optional`", &text);
    }

    #[test]
    fn a_name_refusal_names_both_elements_and_the_language() {
        let at = |what| {
            Refusal {
                file: WINDOWS.to_owned(),
                line: 9,
                what,
            }
            .to_string()
        };
        assert_eq!(
            at(kind_name_clash()),
            "wmonad/windows/v1/windows.proto:9: WindowKind.name becomes the Haskell name windowKindName, as Window.kind_name does; rename one"
        );
        assert_eq!(
            at(bad(
                Element::Message("Reader".to_owned()),
                Language::Rust,
                "Reader",
                Fault::Reserved
            )),
            "wmonad/windows/v1/windows.proto:9: Reader becomes the Rust name Reader, which the generated code uses for something else; rename it"
        );
        assert_eq!(
            at(bad(
                Element::Value("Kind".to_owned(), "KIND_2D".to_owned()),
                Language::Rust,
                "2d",
                Fault::Digit
            )),
            "wmonad/windows/v1/windows.proto:9: Kind.KIND_2D becomes the Rust name 2d, which starts with a digit; rename it"
        );
        assert_eq!(
            at(bad(
                Element::Family("wire".to_owned()),
                Language::Haskell,
                "Wire",
                Fault::Reserved
            )),
            "wmonad/windows/v1/windows.proto:9: wire becomes the Haskell name Wire, which the generated code uses for something else; rename it"
        );
        assert_contains!(
            "the text of the refusal of a message that holds itself",
            "wmonad.windows.v1.Node holds itself",
            &at(Wrong::HoldsItself {
                message: "wmonad.windows.v1.Node".to_owned()
            })
        );
    }
}
