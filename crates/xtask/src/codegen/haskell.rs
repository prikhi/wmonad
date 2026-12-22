//! The Haskell codecs: one module per family, built on cborg through the
//! hand-written `WMonad.Protocol.Wire` (ADR 0007).
//!
//! A message becomes a record, or a sum type when it holds a oneof; an enum
//! becomes a sum type of plain constructors. Each gets a `Wire` instance. A
//! value or variant the schema does not name is a decode error, as in the
//! Rust codecs. A type of another family is named through that family's
//! module, imported qualified. The text is valid Haskell that fourmolu lays
//! out.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use thiserror::Error;

use super::File;
use super::names::{pascal, type_name, value_case};
use super::schema::{Body, Enum, Family, Field, Message, Name, Oneof, Schema, Shape, Type};

/// Two names in one family's schema that become the same Haskell name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{module}: two names in the schema both become the Haskell name {name}; rename one")]
pub(crate) struct Clash {
    /// The generated module.
    pub(crate) module: String,
    /// The Haskell name.
    pub(crate) name: String,
}

/// The Haskell modules for `schema`, one per family under the module
/// prefix `prefix` (such as `WMonad.Protocol.Generated`), with `source`
/// naming the schema folder in each header.
///
/// # Errors
///
/// Fails when two schema names of one family become one Haskell name, such
/// as a field `kind_name` of `Window` and a field `name` of `WindowKind`.
pub(crate) fn emit(schema: &Schema, prefix: &str, source: &str) -> Result<Vec<File>, Clash> {
    let mut files = schema
        .families
        .iter()
        .map(|family| {
            let ctx = Ctx {
                family: &family.name,
                prefix,
            };
            Ok(File {
                name: format!("{}.hs", pascal(&family.name)),
                text: ctx.module(family, source)?,
            })
        })
        .collect::<Result<Vec<_>, Clash>>()?;
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

struct Ctx<'a> {
    family: &'a str,
    prefix: &'a str,
}

/// `EverythingInner` as the prefix of its fields: `everythingInner`.
fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// `text` with Haddock's markup characters escaped, so a schema comment
/// reads as written.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '/' | '\'' | '`' | '"' | '<' | '>' | '@' | '*' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `doc` as a Haddock comment starting with `marker` (`|` or `^`),
/// indented by `indent`.
fn doc(out: &mut String, text: &str, marker: &str, indent: &str) {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    writeln!(out, "{indent}-- {marker} {}", escape(first)).unwrap_or_default();
    for line in lines {
        if line.is_empty() {
            writeln!(out, "{indent}--").unwrap_or_default();
        } else {
            writeln!(out, "{indent}-- {}", escape(line)).unwrap_or_default();
        }
    }
}

/// A type in a field or constructor: in parentheses when it has a space.
fn atom(ty: &str) -> String {
    if ty.contains(' ') {
        format!("({ty})")
    } else {
        ty.to_owned()
    }
}

/// The names a generated module imports or derives, which no schema name
/// may become.
const RESERVED: [&str; 22] = [
    "Type",
    "Text",
    "ByteString",
    "Map",
    "Word32",
    "Word64",
    "Int32",
    "Int64",
    "Bool",
    "Maybe",
    "Float",
    "Double",
    "Just",
    "Nothing",
    "True",
    "False",
    "Eq",
    "Ord",
    "Show",
    "Bounded",
    "Enum",
    "Wire",
];

/// The Haskell names one module defines, refusing one defined twice or one
/// it imports.
struct Names {
    module: String,
    seen: BTreeSet<String>,
}

impl Names {
    fn add(&mut self, name: &str) -> Result<(), Clash> {
        if self.seen.insert(name.to_owned()) {
            Ok(())
        } else {
            Err(Clash {
                module: self.module.clone(),
                name: name.to_owned(),
            })
        }
    }
}

impl Ctx<'_> {
    fn module_name(&self, family: &str) -> String {
        format!("{}.{}", self.prefix, pascal(family))
    }

    /// A type's Haskell name from inside this family's module.
    fn path(&self, name: &Name) -> String {
        if name.family == self.family {
            type_name(&name.name)
        } else {
            format!("{}.{}", pascal(&name.family), type_name(&name.name))
        }
    }

    fn haskell_type(&self, ty: &Type) -> String {
        match ty {
            Type::Bool => "Bool".to_owned(),
            Type::U32 => "Word32".to_owned(),
            Type::U64 => "Word64".to_owned(),
            Type::I32 => "Int32".to_owned(),
            Type::I64 => "Int64".to_owned(),
            Type::F32 => "Float".to_owned(),
            Type::F64 => "Double".to_owned(),
            Type::String => "Text".to_owned(),
            Type::Bytes => "ByteString".to_owned(),
            Type::Message(name) | Type::Enum(name) => self.path(name),
        }
    }

    fn field_type(&self, shape: &Shape) -> String {
        match shape {
            Shape::Required(ty) => self.haskell_type(ty),
            Shape::Optional(ty) => format!("Maybe {}", atom(&self.haskell_type(ty))),
            Shape::Repeated(ty) => format!("[{}]", self.haskell_type(ty)),
            Shape::Map(k, v) => format!(
                "Map {} {}",
                atom(&self.haskell_type(k)),
                atom(&self.haskell_type(v))
            ),
        }
    }

    fn module(&self, family: &Family, source: &str) -> Result<String, Clash> {
        let module = self.module_name(&family.name);
        let mut names = Names {
            module: module.clone(),
            seen: RESERVED.iter().map(|&name| name.to_owned()).collect(),
        };
        // Another family's module is imported under its name, and `Wire`
        // names the runtime module.
        if pascal(&family.name) == "Wire" {
            return Err(Clash {
                module,
                name: "Wire".to_owned(),
            });
        }
        let mut body = String::new();
        let mut exports = Vec::new();
        for e in &family.enums {
            exports.push(format!("{} (..)", type_name(&e.name)));
            Self::enumeration(&mut body, e, &mut names)?;
        }
        for m in &family.messages {
            exports.push(format!("{} (..)", type_name(&m.name)));
            match &m.body {
                Body::Record(fields) => self.record(&mut body, m, fields, &mut names)?,
                Body::Union(oneof) => self.union(&mut body, m, oneof, &mut names)?,
            }
        }
        let mut out = String::new();
        if !exports.is_empty() {
            // A slot set in the first of two places reads as a lambda, which
            // hlint would turn into an infix section.
            out.push_str("{-# LANGUAGE OverloadedStrings #-}\n\n{- HLINT ignore \"Avoid lambda using `infix`\" -}\n\n");
        }
        writeln!(
            out,
            "{{- | The {} family, generated from {}.\n\nWritten by just gen. Do not edit: change the schema and run it again.\n-}}",
            escape(&family.name),
            escape(&format!("{source}/{}", family.file))
        )
        .unwrap_or_default();
        if exports.is_empty() {
            writeln!(out, "module {module} () where").unwrap_or_default();
            return Ok(out);
        }
        writeln!(out, "module {module} (").unwrap_or_default();
        for export in &exports {
            writeln!(out, "    {export},").unwrap_or_default();
        }
        writeln!(out, ") where\n").unwrap_or_default();
        for import in self.imports(family) {
            writeln!(out, "{import}").unwrap_or_default();
        }
        out.push('\n');
        out.push_str(&body);
        Ok(out)
    }

    /// The import lines the module needs, sorted.
    fn imports(&self, family: &Family) -> BTreeSet<String> {
        let mut types = Vec::new();
        for m in &family.messages {
            match &m.body {
                Body::Record(fields) => {
                    for f in fields {
                        match &f.shape {
                            Shape::Required(t) | Shape::Optional(t) | Shape::Repeated(t) => {
                                types.push(t);
                            }
                            Shape::Map(k, v) => {
                                types.push(k);
                                types.push(v);
                            }
                        }
                    }
                }
                Body::Union(oneof) => types.extend(oneof.variants.iter().map(|v| &v.ty)),
            }
        }
        let has_map = family.messages.iter().any(|m| {
            matches!(&m.body, Body::Record(fields) if fields.iter().any(|f| matches!(f.shape, Shape::Map(..))))
        });
        let mut lines = BTreeSet::from([
            "import Data.Kind (Type)".to_owned(),
            format!("import {}.Wire qualified as Wire", self.wire_module()),
        ]);
        if has_map {
            lines.insert("import Data.Map.Strict (Map)".to_owned());
        }
        let words: BTreeSet<&str> = types
            .iter()
            .filter_map(|t| match t {
                Type::U32 => Some("Word32"),
                Type::U64 => Some("Word64"),
                _ => None,
            })
            .collect();
        if !words.is_empty() {
            let list: Vec<&str> = words.into_iter().collect();
            lines.insert(format!("import Data.Word ({})", list.join(", ")));
        }
        let ints: BTreeSet<&str> = types
            .iter()
            .filter_map(|t| match t {
                Type::I32 => Some("Int32"),
                Type::I64 => Some("Int64"),
                _ => None,
            })
            .collect();
        if !ints.is_empty() {
            let list: Vec<&str> = ints.into_iter().collect();
            lines.insert(format!("import Data.Int ({})", list.join(", ")));
        }
        if types.iter().any(|t| matches!(t, Type::String)) {
            lines.insert("import Data.Text (Text)".to_owned());
        }
        if types.iter().any(|t| matches!(t, Type::Bytes)) {
            lines.insert("import Data.ByteString (ByteString)".to_owned());
        }
        for t in &types {
            if let Type::Message(name) | Type::Enum(name) = t
                && name.family != self.family
            {
                lines.insert(format!(
                    "import {} qualified as {}",
                    self.module_name(&name.family),
                    pascal(&name.family)
                ));
            }
        }
        lines
    }

    /// `WMonad.Protocol` for the prefix `WMonad.Protocol.Generated`: the
    /// Wire module sits beside the generated folder.
    fn wire_module(&self) -> &str {
        self.prefix
            .rsplit_once('.')
            .map_or(self.prefix, |(parent, _)| parent)
    }

    fn enumeration(out: &mut String, e: &Enum, names: &mut Names) -> Result<(), Clash> {
        let name = type_name(&e.name);
        names.add(&name)?;
        let case = |value: &str| format!("{name}{}", value_case(&e.name, value));
        doc(out, &e.doc, "|", "");
        writeln!(out, "type {name} :: Type\ndata {name}").unwrap_or_default();
        for (i, v) in e.values.iter().enumerate() {
            let lead = if i == 0 { "=" } else { "|" };
            names.add(&case(&v.name))?;
            let mut comment = String::new();
            doc(&mut comment, &v.doc, "|", "");
            writeln!(
                out,
                "    {lead} {}\n      {}",
                comment.trim_end().replace('\n', "\n      "),
                case(&v.name)
            )
            .unwrap_or_default();
        }
        writeln!(out, "    deriving stock (Eq, Ord, Show, Bounded, Enum)\n").unwrap_or_default();
        writeln!(out, "instance Wire.Wire {name} where").unwrap_or_default();
        for v in &e.values {
            writeln!(
                out,
                "    encodeWire {} = Wire.enumValue {}",
                case(&v.name),
                v.number
            )
            .unwrap_or_default();
        }
        writeln!(
            out,
            "    decodeWire = Wire.enumeration {:?} $ \\case",
            e.name
        )
        .unwrap_or_default();
        for v in &e.values {
            writeln!(out, "        {} -> Just {}", v.number, case(&v.name)).unwrap_or_default();
        }
        writeln!(out, "        _ -> Nothing\n").unwrap_or_default();
        Ok(())
    }

    fn record(
        &self,
        out: &mut String,
        m: &Message,
        fields: &[Field],
        names: &mut Names,
    ) -> Result<(), Clash> {
        let name = type_name(&m.name);
        let prefix = lower_first(&name);
        let selector = |f: &Field| format!("{prefix}{}", pascal(&f.name));
        names.add(&name)?;
        doc(out, &m.doc, "|", "");
        writeln!(out, "type {name} :: Type").unwrap_or_default();
        // A record of one field is a newtype, whose field cannot be strict.
        let (keyword, bang) = if fields.len() == 1 {
            ("newtype", "")
        } else {
            ("data", "!")
        };
        writeln!(out, "{keyword} {name} = {name}").unwrap_or_default();
        if !fields.is_empty() {
            for (i, f) in fields.iter().enumerate() {
                let lead = if i == 0 { "{" } else { "," };
                names.add(&selector(f))?;
                let ty = self.field_type(&f.shape);
                let ty = if bang.is_empty() { ty } else { atom(&ty) };
                writeln!(out, "    {lead} {} :: {bang}{ty}", selector(f)).unwrap_or_default();
                doc(out, &f.doc, "^", "    ");
            }
            writeln!(out, "    }}").unwrap_or_default();
        }
        writeln!(out, "    deriving stock (Eq, Show)\n").unwrap_or_default();
        writeln!(out, "instance Wire.Wire {name} where").unwrap_or_default();
        Self::encode_record(out, fields, &selector);
        if fields.is_empty() {
            writeln!(
                out,
                "    decodeWire = {name} <$ Wire.entries () (\\() _ -> Wire.skip)\n"
            )
            .unwrap_or_default();
            return Ok(());
        }
        let slots = format!("{name}Slots");
        names.add(&slots)?;
        Self::decode_record(out, m, fields, &slots, &selector);
        // The slots type sits after the instance that uses it.
        writeln!(
            out,
            "-- | The fields of '{name}' read so far, while its map is read."
        )
        .unwrap_or_default();
        writeln!(
            out,
            "type {slots} :: Type\n{keyword} {slots}\n    = {slots}"
        )
        .unwrap_or_default();
        for f in fields {
            let ty = match &f.shape {
                Shape::Required(ty) | Shape::Optional(ty) => self.haskell_type(ty),
                Shape::Repeated(_) | Shape::Map(..) => self.field_type(&f.shape),
            };
            // A constructor's positional field is one type, in parentheses.
            writeln!(out, "        {bang}(Maybe {})", atom(&ty)).unwrap_or_default();
        }
        out.push('\n');
        Ok(())
    }

    fn encode_record(out: &mut String, fields: &[Field], selector: &impl Fn(&Field) -> String) {
        let always = fields
            .iter()
            .filter(|f| matches!(f.shape, Shape::Required(_)))
            .count();
        let mut terms: Vec<String> = Vec::new();
        if always > 0 || fields.iter().all(|f| matches!(f.shape, Shape::Required(_))) {
            terms.push(always.to_string());
        }
        for f in fields {
            if !matches!(f.shape, Shape::Required(_)) {
                terms.push(format!("Wire.present ({} value)", selector(f)));
            }
        }
        let value = if fields.is_empty() { "_" } else { "value" };
        writeln!(out, "    encodeWire {value} =").unwrap_or_default();
        writeln!(out, "        Wire.mapHeader {}", atom(&terms.join(" + "))).unwrap_or_default();
        for f in fields {
            let call = match f.shape {
                Shape::Required(_) => "Wire.field",
                Shape::Optional(_) => "Wire.optionalField",
                Shape::Repeated(_) | Shape::Map(..) => "Wire.nonEmptyField",
            };
            writeln!(
                out,
                "            <> {call} {} ({} value)",
                f.key,
                selector(f)
            )
            .unwrap_or_default();
        }
    }

    fn decode_record(
        out: &mut String,
        m: &Message,
        fields: &[Field],
        slots: &str,
        selector: &impl Fn(&Field) -> String,
    ) {
        let name = type_name(&m.name);
        let message = &m.name;
        let n = fields.len();
        let vars =
            |letter: &str| -> Vec<String> { (1..=n).map(|i| format!("{letter}{i}")).collect() };
        let empty = vec!["Nothing"; n].join(" ");
        writeln!(out, "    decodeWire = do").unwrap_or_default();
        writeln!(
            out,
            "        {slots} {} <- Wire.entries ({slots} {empty}) $ \\slots@({slots} {}) key -> case key of",
            vars("s").join(" "),
            vars("a").join(" ")
        )
        .unwrap_or_default();
        for (i, f) in fields.iter().enumerate() {
            // The slots with this field's value in its place. When it is the
            // last, the constructor applied to the others takes it.
            let rebuild = if i + 1 == n {
                format!("{slots} {}", vars("a")[..i].join(" "))
                    .trim_end()
                    .to_owned()
            } else {
                let mut rebuilt = vars("a");
                "value".clone_into(&mut rebuilt[i]);
                format!("(\\value -> {slots} {})", rebuilt.join(" "))
            };
            writeln!(
                out,
                "            {} -> {rebuild} <$> Wire.set {message:?} {} a{} Wire.decodeWire",
                f.key,
                f.key,
                i + 1
            )
            .unwrap_or_default();
        }
        writeln!(out, "            _ -> slots <$ Wire.skip").unwrap_or_default();
        let mut parts = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            let slot = format!("s{}", i + 1);
            let value = match f.shape {
                Shape::Required(_) => {
                    let bound = format!("v{}", i + 1);
                    writeln!(
                        out,
                        "        {bound} <- Wire.required {message:?} {:?} {} {slot}",
                        f.name, f.key
                    )
                    .unwrap_or_default();
                    bound
                }
                Shape::Optional(_) => slot,
                Shape::Repeated(_) | Shape::Map(..) => format!("Wire.orEmpty {slot}"),
            };
            parts.push(format!("{} = {value}", selector(f)));
        }
        writeln!(out, "        pure {name}{{{}}}\n", parts.join(", ")).unwrap_or_default();
    }

    fn union(
        &self,
        out: &mut String,
        m: &Message,
        oneof: &Oneof,
        names: &mut Names,
    ) -> Result<(), Clash> {
        let name = type_name(&m.name);
        let case = |variant: &str| format!("{name}{}", pascal(variant));
        names.add(&name)?;
        doc(out, &m.doc, "|", "");
        writeln!(out, "type {name} :: Type\ndata {name}").unwrap_or_default();
        for (i, v) in oneof.variants.iter().enumerate() {
            let lead = if i == 0 { "=" } else { "|" };
            names.add(&case(&v.name))?;
            let mut comment = String::new();
            doc(&mut comment, &v.doc, "|", "");
            writeln!(
                out,
                "    {lead} {}\n      {} !{}",
                comment.trim_end().replace('\n', "\n      "),
                case(&v.name),
                atom(&self.haskell_type(&v.ty))
            )
            .unwrap_or_default();
        }
        writeln!(out, "    deriving stock (Eq, Show)\n").unwrap_or_default();
        writeln!(out, "instance Wire.Wire {name} where").unwrap_or_default();
        for v in &oneof.variants {
            writeln!(
                out,
                "    encodeWire ({} value) = Wire.variant {} value",
                case(&v.name),
                v.key
            )
            .unwrap_or_default();
        }
        writeln!(out, "    decodeWire = Wire.union {:?} $ \\case", m.name).unwrap_or_default();
        for v in &oneof.variants {
            writeln!(
                out,
                "        {} -> Just ({} <$> Wire.decodeWire)",
                v.key,
                case(&v.name)
            )
            .unwrap_or_default();
        }
        writeln!(out, "        _ -> Nothing\n").unwrap_or_default();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::codegen::schema::load;

    /// The fixture schema's Haskell, before fourmolu lays it out.
    fn fixture() -> Vec<File> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let schema = load(
            &repo.join("crates/wmonad-proto/fixture"),
            &[&repo.join("protocol")],
        )
        .unwrap();
        emit(&schema, "WMonad.Protocol.Fixture", "fixture").unwrap()
    }

    #[test]
    fn the_fixture_schema_emits_one_module_per_family() {
        let names: Vec<String> = fixture().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Other.hs", "Sample.hs"]);
    }

    #[test]
    fn the_fixture_schema_emits_this_haskell() {
        for file in fixture() {
            insta::assert_snapshot!(file.name.clone(), file.text);
        }
    }

    #[test]
    fn two_schema_names_that_become_one_haskell_name_are_refused() {
        let field = |name: &str, key| Field {
            name: name.to_owned(),
            key,
            shape: Shape::Required(Type::U32),
            since: 0,
            doc: "A field.".to_owned(),
        };
        let message = |name: &str, fields| Message {
            name: name.to_owned(),
            since: 0,
            doc: "A message.".to_owned(),
            body: Body::Record(fields),
        };
        let schema = |messages| Schema {
            families: vec![Family {
                name: "windows".to_owned(),
                file: "windows.proto".to_owned(),
                messages,
                enums: Vec::new(),
            }],
        };
        // Positive control: the same messages with distinct names emit.
        let apart = schema(vec![
            message("Window", vec![field("kind_name", 1)]),
            message("WindowKind", vec![field("label", 1)]),
        ]);
        emit(&apart, "P.Generated", "s").unwrap();
        let clash = schema(vec![
            message("Window", vec![field("kind_name", 1)]),
            message("WindowKind", vec![field("name", 1)]),
        ]);
        assert_eq!(
            emit(&clash, "P.Generated", "s"),
            Err(Clash {
                module: "P.Generated.Windows".to_owned(),
                name: "windowKindName".to_owned(),
            })
        );
    }

    #[test]
    fn a_schema_name_that_an_import_holds_is_refused() {
        let family = |name: &str, message: &str| Schema {
            families: vec![Family {
                name: name.to_owned(),
                file: "f.proto".to_owned(),
                messages: vec![Message {
                    name: message.to_owned(),
                    since: 0,
                    doc: "A message.".to_owned(),
                    body: Body::Record(Vec::new()),
                }],
                enums: Vec::new(),
            }],
        };
        let clash = |module: &str, name: &str| {
            Err(Clash {
                module: module.to_owned(),
                name: name.to_owned(),
            })
        };
        // Positive control: an ordinary name emits.
        emit(&family("windows", "Window"), "P.Generated", "s").unwrap();
        assert_eq!(
            emit(&family("windows", "Type"), "P.Generated", "s"),
            clash("P.Generated.Windows", "Type")
        );
        assert_eq!(
            emit(&family("windows", "Text"), "P.Generated", "s"),
            clash("P.Generated.Windows", "Text")
        );
        assert_eq!(
            emit(&family("wire", "Window"), "P.Generated", "s"),
            clash("P.Generated.Wire", "Wire")
        );
    }

    #[test]
    fn haddock_markup_in_a_comment_is_escaped() {
        assert_eq!(escape("derives `Eq`, a/b"), "derives \\`Eq\\`, a\\/b");
        assert_eq!(escape("plain text."), "plain text.");
    }
}
