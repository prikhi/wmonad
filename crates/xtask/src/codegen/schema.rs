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

/// Every family in the schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Schema {
    /// The families, sorted by name.
    pub(crate) families: Vec<Family>,
}

/// One family: the messages and enums of one `.proto` file, in the package
/// `wmonad.<name>.v1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Family {
    /// The family's name, such as `windows`.
    pub(crate) name: String,
    /// The file, from the schema root.
    pub(crate) file: String,
    /// The messages, nested ones after their parent, in file order.
    pub(crate) messages: Vec<Message>,
    /// The enums, nested ones after the messages' own, in file order.
    pub(crate) enums: Vec<Enum>,
}

/// A message: a CBOR map with integer keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    /// Its name within the family; a nested message joins its parents'
    /// names with `.`, such as `Batch.Entry`.
    pub(crate) name: String,
    /// The minor version it arrived in.
    pub(crate) since: u32,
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
    /// A family's package is not `wmonad.<family>.v1`.
    Package {
        /// The package the file declares.
        found: String,
    },
    /// The file is not `<family>/v1/<family>.proto` for its package.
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
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: ", self.file, self.line)?;
        match &self.what {
            Wrong::NotProto3 => write!(f, "the file is not proto3; write `syntax = \"proto3\";`"),
            Wrong::Package { found } => write!(
                f,
                "the package is {found:?}; a family's package is wmonad.<family>.v1"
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
        }
    }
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

/// The four `since` options, read from the options file.
struct Options {
    field: ExtensionDescriptor,
    message: ExtensionDescriptor,
    enumeration: ExtensionDescriptor,
    value: ExtensionDescriptor,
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
            families.push(family);
        }
    }
    if !refusals.is_empty() {
        return Err(LoadError::Refused(refusals));
    }
    families.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Schema { families })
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
    let Some(family_name) = package
        .strip_prefix("wmonad.")
        .and_then(|rest| rest.strip_suffix(".v1"))
        .filter(|f| !f.is_empty() && !f.contains('.'))
    else {
        refuse_at(
            &[2],
            Wrong::Package {
                found: package.to_owned(),
            },
        );
        return None;
    };
    let expected = format!("wmonad/{family_name}/v1/{family_name}.proto");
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
    Some(Family {
        name: family_name.to_owned(),
        file: name.clone(),
        messages,
        enums,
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
        if let Some(oneof) = f.containing_oneof().filter(|o| !o.is_synthetic()) {
            let variant = Variant {
                name: f.name().to_owned(),
                key: f.number(),
                ty,
                since: field_since,
                doc: field_doc,
            };
            match oneofs.iter_mut().find(|(n, _)| n == oneof.name()) {
                Some((_, variants)) => variants.push(variant),
                None => oneofs.push((oneof.name().to_owned(), vec![variant])),
            }
            continue;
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
        family: package
            .strip_prefix("wmonad.")
            .and_then(|rest| rest.strip_suffix(".v1"))
            .unwrap_or(family)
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

    use super::*;
    use crate::support::tree;

    const OPTIONS: &str = include_str!("../../../../protocol/wmonad/options.proto");
    const WINDOWS: &str = "wmonad/windows/v1/windows.proto";

    /// A schema root holding the options file and `files`.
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

    fn load_windows(body: &str) -> Result<Schema, LoadError> {
        load(root(&[(WINDOWS, &windows(&documented(body)))]).path(), &[])
    }

    fn refused(result: Result<Schema, LoadError>) -> Vec<Refusal> {
        match result {
            Err(LoadError::Refused(found)) => found,
            other => panic!("expected refusals, got {other:?}"),
        }
    }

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
        let [family] = schema.families.as_slice() else {
            panic!("{schema:?}");
        };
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
        };
        assert_eq!(
            family.messages,
            [
                Message {
                    name: "Window".to_owned(),
                    since: 0,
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
        let Body::Record(fields) = &schema.families[1].messages[0].body else {
            panic!("{schema:?}");
        };
        let [on] = fields.as_slice() else {
            panic!("{schema:?}");
        };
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
                "import \"google/protobuf/descriptor.proto\";\nmessage M {\n  option (wmonad.message_since) = 0;\n}\nextend google.protobuf.FieldOptions {\n  uint32 mine = 50001;\n}\n",
            ),
            [Wrong::Unsupported {
                construct: "the extension mine".to_owned()
            }]
        );
    }

    #[test]
    fn the_package_and_the_path_must_match_the_family() {
        let file = |package: &str| {
            format!("syntax = \"proto3\";\npackage {package};\nimport \"wmonad/options.proto\";\n")
        };
        let wrong = |path: &str, package: &str| {
            refused(load(root(&[(path, &file(package))]).path(), &[]))
                .into_iter()
                .map(|r| r.what)
                .collect::<Vec<_>>()
        };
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
        assert!(matches!(
            load_windows("message {"),
            Err(LoadError::Compile(_))
        ));
        let no_value_since = OPTIONS.replace("uint32 value_since = 50000;", "");
        let dir = tree(&[(OPTIONS_FILE, no_value_since.as_str())]);
        assert!(matches!(
            load(dir.path(), &[]),
            Err(LoadError::NoOption(VALUE_SINCE))
        ));
    }

    #[test]
    fn a_refused_schema_lists_each_refusal() {
        let err = load_windows("message A {\n}\nmessage B {\n}\n").unwrap_err();
        let text = err.to_string();
        assert!(
            text.starts_with("the schema breaks 2 rule(s):\n  "),
            "{text}"
        );
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(
            text.contains("wmonad.windows.v1.B lacks (wmonad.message_since)"),
            "{text}"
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
        assert!(
            text.starts_with("wmonad/windows/v1/windows.proto:4: "),
            "{text}"
        );
        assert!(text.contains("must be `optional`"), "{text}");
    }
}
