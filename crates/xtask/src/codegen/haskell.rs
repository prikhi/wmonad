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

use super::File;
use super::names::{VERSION_MODULE, lower_first, pascal, type_name, value_case};
use super::schema::{
    Body, Enum, Family, Field, Message, Name, Oneof, Schema, Shape, Type, Version, required,
};

/// The Haskell modules for `schema`, one per family under the module
/// prefix `prefix` (such as `WMonad.Protocol.Generated`), with `source`
/// naming the schema folder in each header. The schema front end has
/// refused every name that would not compile (`check.rs`).
pub(crate) fn emit(schema: &Schema, prefix: &str, source: &str) -> Vec<File> {
    let mut files = schema
        .families
        .iter()
        .map(|family| {
            let ctx = Ctx {
                family: &family.name,
                prefix,
            };
            File {
                name: format!("{}.hs", pascal(&family.name)),
                text: ctx.module(family, source),
            }
        })
        .collect::<Vec<_>>();
    files.push(File {
        name: format!("{}.hs", pascal(VERSION_MODULE)),
        text: version_module(schema, prefix, source),
    });
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// The module of the protocol version `schema` defines.
fn version_module(schema: &Schema, prefix: &str, source: &str) -> String {
    let Version { major, minor } = schema.version;
    format!(
        "{{- | The protocol version the schema in {} defines.\n\nWritten by just gen. Do not edit: change the schema and run it again.\n-}}\nmodule {prefix}.{} (\n    major,\n    minor,\n) where\n\nimport Data.Word (Word32)\n\n-- | The major version: every family's package ends with v{major}.\nmajor :: Word32\nmajor = {major}\n\n-- | The minor version: the highest since of any element.\nminor :: Word32\nminor = {minor}\n",
        escape(source),
        pascal(VERSION_MODULE)
    )
}

struct Ctx<'a> {
    family: &'a str,
    prefix: &'a str,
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

/// The head of the sum type `name` under its doc comment, then each
/// constructor under its own: a constructor is its doc and its text.
fn sum_type<'a>(
    out: &mut String,
    name: &str,
    about: &str,
    constructors: impl Iterator<Item = (&'a str, String)>,
) {
    doc(out, about, "|", "");
    writeln!(out, "type {name} :: Type\ndata {name}").unwrap_or_default();
    for (i, (text, constructor)) in constructors.enumerate() {
        let lead = if i == 0 { "=" } else { "|" };
        let mut comment = String::new();
        doc(&mut comment, text, "|", "");
        writeln!(
            out,
            "    {lead} {}\n      {constructor}",
            comment.trim_end().replace('\n', "\n      ")
        )
        .unwrap_or_default();
    }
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

    fn module(&self, family: &Family, source: &str) -> String {
        let module = self.module_name(&family.name);
        let mut body = String::new();
        let mut exports = Vec::new();
        for e in &family.enums {
            exports.push(format!("{} (..)", type_name(&e.name)));
            Self::enumeration(&mut body, e);
        }
        for m in &family.messages {
            exports.push(format!("{} (..)", type_name(&m.name)));
            match &m.body {
                Body::Record(fields) => self.record(&mut body, m, fields),
                Body::Union(oneof) => self.union(&mut body, m, oneof),
            }
            if let Some(number) = m.frame_type {
                writeln!(
                    body,
                    "instance Wire.Framed {} where\n    frameType _ = {number}\n",
                    type_name(&m.name)
                )
                .unwrap_or_default();
            }
        }
        for (cap, name, doc) in [
            (
                family.frame_cap,
                "frameCap",
                "The most bytes a frame's body may hold under this protocol major, in\nboth directions (ADR 0034).",
            ),
            (
                family.state_cap,
                "stateCap",
                "The most bytes the WM's saved state may hold under this protocol\nmajor (docs/architecture.md section 4.4).",
            ),
        ] {
            if let Some(cap) = cap {
                exports.push(name.to_owned());
                writeln!(body, "{{- | {doc}\n-}}\n{name} :: Word32\n{name} = {cap}\n")
                    .unwrap_or_default();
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
            return out;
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
        out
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
        let mut words = words;
        if family.frame_cap.is_some() || family.state_cap.is_some() {
            words.insert("Word32");
        }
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

    fn enumeration(out: &mut String, e: &Enum) {
        let name = type_name(&e.name);
        let case = |value: &str| format!("{name}{}", value_case(&e.name, value));
        let constructors = e.values.iter().map(|v| (v.doc.as_str(), case(&v.name)));
        sum_type(out, &name, &e.doc, constructors);
        writeln!(out, "    deriving stock (Eq, Ord, Show, Bounded, Enum)\n").unwrap_or_default();
        // The number lives once, in `number`, which the encoder and a
        // caller that shows the value, such as a diagnostic's code, share.
        writeln!(out, "instance Wire.Numbered {name} where").unwrap_or_default();
        for v in &e.values {
            writeln!(out, "    number {} = {}", case(&v.name), v.number).unwrap_or_default();
        }
        writeln!(out).unwrap_or_default();
        // A value's minor, so a sender can withhold one its peer lacks.
        writeln!(out, "instance Wire.Since {name} where").unwrap_or_default();
        for v in &e.values {
            writeln!(out, "    since {} = {}", case(&v.name), v.since).unwrap_or_default();
        }
        writeln!(out).unwrap_or_default();
        writeln!(out, "instance Wire.Wire {name} where").unwrap_or_default();
        writeln!(out, "    encodeWire = Wire.enumValue . Wire.number").unwrap_or_default();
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
    }

    fn record(&self, out: &mut String, m: &Message, fields: &[Field]) {
        let name = type_name(&m.name);
        let prefix = lower_first(&name);
        let selector = |f: &Field| format!("{prefix}{}", pascal(&f.name));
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
            return;
        }
        let slots = format!("{name}Slots");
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
    }

    fn encode_record(out: &mut String, fields: &[Field], selector: &impl Fn(&Field) -> String) {
        let always = required(fields);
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

    fn union(&self, out: &mut String, m: &Message, oneof: &Oneof) {
        let name = type_name(&m.name);
        let case = |variant: &str| format!("{name}{}", pascal(variant));
        let constructors = oneof.variants.iter().map(|v| {
            let field = atom(&self.haskell_type(&v.ty));
            (v.doc.as_str(), format!("{} !{field}", case(&v.name)))
        });
        sum_type(out, &name, &m.doc, constructors);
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
        writeln!(out, "instance Wire.Since {name} where").unwrap_or_default();
        for v in &oneof.variants {
            writeln!(out, "    since ({} _) = {}", case(&v.name), v.since).unwrap_or_default();
        }
        out.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_not_contains};

    use super::*;
    use crate::codegen::sample;
    use crate::codegen::schema::Variant;

    /// The fixture schema's Haskell, before fourmolu lays it out.
    #[track_caller]
    fn fixture() -> Vec<File> {
        emit(&sample::fixture(), "WMonad.Protocol.Fixture", "fixture")
    }

    #[test]
    fn the_fixture_schema_emits_one_module_per_family() {
        let names: Vec<String> = fixture().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["Other.hs", "Sample.hs", "Version.hs"]);
    }

    #[test]
    fn the_fixture_schema_emits_this_haskell() {
        for file in fixture() {
            insta::assert_snapshot!(file.name.clone(), file.text);
        }
    }

    /// The module of a family with one empty message, and the frame cap
    /// `frame` and the state cap `state`, each when it holds one.
    #[track_caller]
    fn capped(frame: Option<u32>, state: Option<u32>) -> String {
        let mut family = sample::family("session", vec![sample::record("Bye", &[])], Vec::new());
        family.frame_cap = frame;
        family.state_cap = state;
        emit(
            &sample::schema(vec![family]),
            "WMonad.Protocol.Generated",
            "protocol",
        )
        .remove(0)
        .text
    }

    #[test]
    fn a_family_with_the_state_cap_exports_it_beside_the_frame_cap() {
        let with = capped(Some(64), Some(32));
        assert_contains!(
            "the module of a family with both caps",
            "    frameCap,\n    stateCap,\n",
            &with
        );
        assert_contains!(
            "the module of a family with both caps",
            "stateCap :: Word32\nstateCap = 32\n",
            &with
        );
        // Positive control: with the frame cap alone, no state cap appears.
        assert_not_contains!(
            "the module of a family with the frame cap alone",
            "stateCap",
            &capped(Some(64), None)
        );
    }

    #[test]
    fn a_family_with_the_frame_cap_exports_it_and_imports_its_type() {
        let with = capped(Some(64), None);
        assert_contains!(
            "the module of a family with the frame cap",
            "    frameCap,\n",
            &with
        );
        assert_contains!(
            "the module of a family with the frame cap",
            "import Data.Word (Word32)\n",
            &with
        );
        assert_contains!(
            "the module of a family with the frame cap",
            "frameCap :: Word32\nframeCap = 64\n",
            &with
        );
        // Positive control: without the cap, neither appears.
        let without = capped(None, None);
        assert_not_contains!(
            "the module of a family without the frame cap",
            "frameCap",
            &without
        );
        assert_not_contains!(
            "the module of a family without the frame cap",
            "Data.Word",
            &without
        );
    }

    #[test]
    fn a_union_with_only_string_and_message_variants_imports_no_word32_and_gives_each_since() {
        let mut choice = sample::record("Choice", &[]);
        choice.body = Body::Union(Oneof {
            name: "choice".to_owned(),
            variants: vec![
                Variant {
                    name: "word".to_owned(),
                    key: 1,
                    ty: Type::String,
                    since: 1,
                    doc: "D.".to_owned(),
                    boxed: false,
                },
                Variant {
                    name: "thing".to_owned(),
                    key: 2,
                    ty: Type::Message(Name {
                        family: "sample".to_owned(),
                        name: "Thing".to_owned(),
                    }),
                    since: 0,
                    doc: "D.".to_owned(),
                    boxed: false,
                },
            ],
        });
        let text = emit(
            &sample::schema(vec![sample::family(
                "sample",
                vec![choice.clone()],
                Vec::new(),
            )]),
            "WMonad.Protocol.Generated",
            "protocol",
        )
        .remove(0)
        .text;
        assert_not_contains!(
            "the module of a family whose one union has only string and message variants",
            "Data.Word",
            &text
        );
        assert_contains!(
            "the module of a family whose one union has only string and message variants",
            "instance Wire.Since Choice where\n    since (ChoiceWord _) = 1\n    since (ChoiceThing _) = 0\n",
            &text
        );
        // Positive control: the same union with a `Word32` variant imports
        // `Data.Word`, so the import follows a variant that needs it.
        let mut with_word = choice;
        if let Body::Union(oneof) = &mut with_word.body {
            oneof.variants[0].ty = Type::U32;
        }
        let with_word = emit(
            &sample::schema(vec![sample::family("sample", vec![with_word], Vec::new())]),
            "WMonad.Protocol.Generated",
            "protocol",
        )
        .remove(0)
        .text;
        assert_contains!(
            "the module of a family whose one union has a Word32 variant",
            "import Data.Word (Word32)\n",
            &with_word
        );
        assert_contains!(
            "the module of a family whose one union has a Word32 variant",
            "instance Wire.Since Choice where\n    since (ChoiceWord _) = 1\n    since (ChoiceThing _) = 0\n",
            &with_word
        );
    }

    #[test]
    fn haddock_markup_in_a_comment_is_escaped() {
        assert_eq!(escape("derives `Eq`, a/b"), "derives \\`Eq\\`, a\\/b");
        assert_eq!(escape("plain text."), "plain text.");
    }
}
