//! The Rust codecs: one module per family, built on `wmonad_proto::wire`.
//!
//! A message becomes a struct, or an enum when it holds a oneof; an enum
//! becomes a Rust enum. A value or variant the schema does not name is a
//! decode error: the agreed protocol version keeps a peer from sending one. Each implements the crate's `Wire` trait and its public `Message`
//! trait. The text is valid Rust that `rustfmt` lays out.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::File;
use super::names::{ARBITRARY_MODULE, VERSION_MODULE, pascal, type_name, value_case};
use super::schema::{
    Body, Enum, Family, Field, Message, Name, Oneof, Schema, Shape, Type, Variant, Version,
    required,
};
use super::strategies;

/// Rust's reserved words that a field name writes as a raw identifier.
pub(crate) const KEYWORDS: [&str; 48] = [
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while",
    "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
    "virtual", "yield", "gen", "try",
];
/// Reserved words that cannot be raw identifiers; a field so named gets a
/// trailing underscore.
pub(crate) const NOT_RAW: [&str; 4] = ["self", "Self", "crate", "super"];

/// The Rust files for `schema`, for a module at `module` (such as
/// `crate::generated`) whose items have the visibility `vis` (`pub`, or
/// `pub(crate)` for a module only the crate's tests use), with `source`
/// naming the schema folder in the header.
pub(crate) fn emit(schema: &Schema, module: &str, vis: &str, source: &str) -> Vec<File> {
    let mut files = Vec::new();
    let mut root = header(&format!(
        "The protocol's families, generated from `{source}`."
    ));
    for family in &schema.families {
        writeln!(root, "{vis} mod {};", family.name).unwrap_or_default();
        files.push(File {
            name: format!("{}.rs", family.name),
            text: family_text(schema, family, module, vis, source),
        });
    }
    writeln!(root, "{vis} mod {VERSION_MODULE};").unwrap_or_default();
    writeln!(
        root,
        "#[cfg(test)]
pub(crate) mod {ARBITRARY_MODULE};"
    )
    .unwrap_or_default();
    files.push(strategies::emit(schema, module, source));
    files.push(File {
        name: format!("{VERSION_MODULE}.rs"),
        text: version_text(schema, vis, source),
    });
    files.push(File {
        name: "mod.rs".to_owned(),
        text: root,
    });
    files.sort_by(|a, b| a.name.cmp(&b.name));
    files
}

/// The module of the protocol version `schema` defines.
fn version_text(schema: &Schema, vis: &str, source: &str) -> String {
    let Version { major, minor } = schema.version;
    let mut out = header(&format!(
        "The protocol version the schema in `{source}` defines."
    ));
    writeln!(
        out,
        "/// The major version: every family's package ends with `v{major}`.\n{vis} const MAJOR: u32 = {major};\n/// The minor version: the highest `since` of any element.\n{vis} const MINOR: u32 = {minor};"
    )
    .unwrap_or_default();
    out
}

fn header(what: &str) -> String {
    format!(
        "//! {what}\n//!\n//! Written by `just gen`. Do not edit: change the schema and run it again.\n\n"
    )
}

fn family_text(schema: &Schema, family: &Family, module: &str, vis: &str, source: &str) -> String {
    let mut out = header(&format!(
        "The `{}` family, generated from `{source}/{}`.",
        family.name, family.file
    ));
    let uses_map = family.messages.iter().any(|m| {
        matches!(&m.body, Body::Record(fields) if fields.iter().any(|f| matches!(f.shape, Shape::Map(..))))
    });
    if uses_map {
        out.push_str("use std::collections::BTreeMap;\n\n");
    }
    out.push_str("use crate::wire::{self, DecodeError, EncodeError, Reader, Wire, Writer};\n\n");
    for (cap, name, doc) in [
        (
            family.frame_cap,
            "FRAME_CAP",
            "/// The most bytes a frame's body may hold under this protocol major, in\n/// both directions (ADR 0034).",
        ),
        (
            family.state_cap,
            "STATE_CAP",
            "/// The most bytes the WM's saved state may hold under this protocol\n/// major (docs/architecture.md section 4.4).",
        ),
    ] {
        if let Some(cap) = cap {
            writeln!(out, "{doc}\n{vis} const {name}: u32 = {};\n", grouped(cap))
                .unwrap_or_default();
        }
    }
    let ctx = Ctx {
        schema,
        family: &family.name,
        module,
        vis,
    };
    for e in &family.enums {
        ctx.enumeration(&mut out, e);
    }
    for m in &family.messages {
        match &m.body {
            Body::Record(fields) => ctx.record(&mut out, m, fields),
            Body::Union(oneof) => ctx.union(&mut out, m, oneof),
        }
        if let Some(number) = m.frame_type {
            writeln!(
                out,
                "impl wire::Framed for {} {{\n    const FRAME_TYPE: u32 = {number};\n}}\n",
                type_name(&m.name)
            )
            .unwrap_or_default();
        }
    }
    out
}

/// `n` with an underscore between each group of three digits, as Rust
/// writes a long number.
fn grouped(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('_');
        }
        out.push(c);
    }
    out
}

struct Ctx<'a> {
    schema: &'a Schema,
    family: &'a str,
    module: &'a str,
    vis: &'a str,
}

/// A field name as a Rust identifier.
pub(crate) fn ident(name: &str) -> String {
    if NOT_RAW.contains(&name) {
        format!("{name}_")
    } else if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

/// `doc` as `///` lines, indented by `indent`.
fn doc(out: &mut String, text: &str, indent: &str) {
    for line in text.lines() {
        if line.is_empty() {
            writeln!(out, "{indent}///").unwrap_or_default();
        } else {
            writeln!(out, "{indent}/// {line}").unwrap_or_default();
        }
    }
}

impl Ctx<'_> {
    /// A type's Rust path from inside its own family's module.
    fn path(&self, name: &Name) -> String {
        if name.family == self.family {
            type_name(&name.name)
        } else {
            format!(
                "{}::{}::{}",
                self.module,
                name.family,
                type_name(&name.name)
            )
        }
    }

    fn rust_type(&self, ty: &Type) -> String {
        match ty {
            Type::Bool => "bool".to_owned(),
            Type::U32 => "u32".to_owned(),
            Type::U64 => "u64".to_owned(),
            Type::I32 => "i32".to_owned(),
            Type::I64 => "i64".to_owned(),
            Type::F32 => "f32".to_owned(),
            Type::F64 => "f64".to_owned(),
            Type::String => "String".to_owned(),
            Type::Bytes => "Vec<u8>".to_owned(),
            Type::Message(name) | Type::Enum(name) => self.path(name),
        }
    }

    fn field_type(&self, shape: &Shape) -> String {
        self.field_type_in(shape, None)
    }

    /// A field's type, in the struct of the message `own` when given: it
    /// names itself `Self` in a list or a map of itself.
    fn field_type_in(&self, shape: &Shape, own: Option<&Name>) -> String {
        let one = |ty: &Type| match ty {
            Type::Message(name) if Some(name) == own => "Self".to_owned(),
            other => self.rust_type(other),
        };
        match shape {
            Shape::Required(ty) => one(ty),
            Shape::Optional(ty) => format!("Option<{}>", one(ty)),
            Shape::Repeated(ty) => format!("Vec<{}>", one(ty)),
            Shape::Map(k, v) => format!("BTreeMap<{}, {}>", one(k), one(v)),
        }
    }

    /// Whether a value of `ty` can hold a float, which rules out `Eq`.
    fn holds_float(&self, ty: &Type, seen: &mut BTreeSet<Name>) -> bool {
        match ty {
            Type::F32 | Type::F64 => true,
            Type::Message(name) => {
                if !seen.insert(name.clone()) {
                    return false;
                }
                let Some(m) = self.message(name) else {
                    return false;
                };
                match &m.body {
                    Body::Record(fields) => fields.iter().any(|f| match &f.shape {
                        Shape::Required(t) | Shape::Optional(t) | Shape::Repeated(t) => {
                            self.holds_float(t, seen)
                        }
                        Shape::Map(k, v) => self.holds_float(k, seen) || self.holds_float(v, seen),
                    }),
                    Body::Union(oneof) => {
                        oneof.variants.iter().any(|v| self.holds_float(&v.ty, seen))
                    }
                }
            }
            _ => false,
        }
    }

    fn message(&self, name: &Name) -> Option<&Message> {
        self.schema
            .families
            .iter()
            .find(|f| f.name == name.family)
            .and_then(|f| f.messages.iter().find(|m| m.name == name.name))
    }

    /// Whether a value of `ty` copies bit for bit: it holds no text, bytes,
    /// list or map. `path` holds the messages being looked into, so a
    /// message reached twice by different fields is looked into twice.
    fn is_copy(&self, ty: &Type, path: &mut BTreeSet<Name>) -> bool {
        let Type::Message(name) = ty else {
            return !matches!(ty, Type::String | Type::Bytes);
        };
        // A message that holds itself outside a list is refused before this
        // runs, so a repeat here is never `Copy`.
        if !path.insert(name.clone()) {
            return false;
        }
        let copy = self.message(name).is_some_and(|m| match &m.body {
            Body::Record(fields) => fields.iter().all(|f| match &f.shape {
                Shape::Required(t) | Shape::Optional(t) => self.is_copy(t, path),
                Shape::Repeated(_) | Shape::Map(..) => false,
            }),
            // A boxed variant's box is never `Copy`.
            Body::Union(oneof) => oneof
                .variants
                .iter()
                .all(|v| !v.boxed && self.is_copy(&v.ty, path)),
        });
        path.remove(name);
        copy
    }

    fn derives(&self, m: &Message) -> String {
        let own = Type::Message(Name {
            family: self.family.to_owned(),
            name: m.name.clone(),
        });
        let copy = if self.is_copy(&own, &mut BTreeSet::new()) {
            " Copy,"
        } else {
            ""
        };
        let eq = if self.holds_float(&own, &mut BTreeSet::new()) {
            ""
        } else {
            ", Eq"
        };
        format!("#[derive(Debug, Clone,{copy} PartialEq{eq})]")
    }

    fn enumeration(&self, out: &mut String, e: &Enum) {
        let name = type_name(&e.name);
        let case = |value: &str| value_case(&e.name, value);
        doc(out, &e.doc, "");
        writeln!(out, "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]").unwrap_or_default();
        writeln!(out, "{} enum {name} {{", self.vis).unwrap_or_default();
        for v in &e.values {
            doc(out, &v.doc, "    ");
            writeln!(out, "    {},", case(&v.name)).unwrap_or_default();
        }
        writeln!(out, "}}\n").unwrap_or_default();
        // The number lives once, in `number`, which the writer and a
        // caller that shows the value, such as a diagnostic's code, share.
        writeln!(
            out,
            "impl {name} {{\n    /// The value's number in the schema, which the wire carries.\n    #[must_use]\n    {} const fn number(self) -> u32 {{\n        match self {{",
            self.vis
        )
        .unwrap_or_default();
        for v in &e.values {
            writeln!(out, "            Self::{} => {},", case(&v.name), v.number)
                .unwrap_or_default();
        }
        writeln!(out, "        }}\n    }}\n").unwrap_or_default();
        value_since(out, self.vis, e);
        writeln!(out, "}}\n").unwrap_or_default();
        writeln!(out, "impl Wire for {name} {{").unwrap_or_default();
        writeln!(
            out,
            "    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {{\n        self.number().write(w)\n    }}\n"
        )
        .unwrap_or_default();
        writeln!(
            out,
            "    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {{\n        match u32::read(r)? {{"
        ).unwrap_or_default();
        for v in &e.values {
            writeln!(
                out,
                "            {} => Ok(Self::{}),",
                v.number,
                case(&v.name)
            )
            .unwrap_or_default();
        }
        writeln!(
            out,
            "            value => Err(DecodeError::UnknownValue {{\n                enumeration: {:?},\n                value,\n            }}),\n        }}\n    }}\n}}\n",
            e.name
        ).unwrap_or_default();
    }

    fn record(&self, out: &mut String, m: &Message, fields: &[Field]) {
        let name = type_name(&m.name);
        doc(out, &m.doc, "");
        writeln!(out, "{}", self.derives(m)).unwrap_or_default();
        if fields.is_empty() {
            // A message with no fields is a unit struct, whose reader skips
            // every key.
            writeln!(out, "{} struct {name};\n", self.vis).unwrap_or_default();
            writeln!(out, "impl Wire for {name} {{").unwrap_or_default();
            write_record(out, fields);
            writeln!(
                out,
                "    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {{\n        wire::entries(r, {:?}, |r, _| wire::skip(r))?;\n        Ok(Self)\n    }}\n}}\n",
                m.name
            )
            .unwrap_or_default();
            message_impl(out, &name);
            return;
        }
        writeln!(out, "{} struct {name} {{", self.vis).unwrap_or_default();
        let own = Name {
            family: self.family.to_owned(),
            name: m.name.clone(),
        };
        for f in fields {
            doc(out, &f.doc, "    ");
            writeln!(
                out,
                "    {} {}: {},",
                self.vis,
                ident(&f.name),
                self.field_type_in(&f.shape, Some(&own))
            )
            .unwrap_or_default();
        }
        writeln!(out, "}}\n").unwrap_or_default();
        writeln!(out, "impl Wire for {name} {{").unwrap_or_default();
        write_record(out, fields);
        self.read_record(out, m, fields);
        message_impl(out, &name);
    }

    /// The record's `read`, which ends the `impl Wire` block.
    fn read_record(&self, out: &mut String, m: &Message, fields: &[Field]) {
        writeln!(
            out,
            "    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {{"
        )
        .unwrap_or_default();
        writeln!(out, "        #[derive(Default)]\n        struct Slots {{").unwrap_or_default();
        for f in fields {
            let ty = match &f.shape {
                Shape::Required(ty) | Shape::Optional(ty) => self.rust_type(ty),
                Shape::Repeated(_) | Shape::Map(..) => self.field_type(&f.shape),
            };
            writeln!(out, "            {}: Option<{ty}>,", ident(&f.name)).unwrap_or_default();
        }
        writeln!(out, "        }}\n        let mut slots = Slots::default();").unwrap_or_default();
        let message = &m.name;
        writeln!(
            out,
            "        wire::entries(r, {message:?}, |r, key| match key {{"
        )
        .unwrap_or_default();
        for f in fields {
            let read = match &f.shape {
                Shape::Required(ty) | Shape::Optional(ty) => {
                    format!("<{}>::read(r)?", self.rust_type(ty))
                }
                Shape::Repeated(_) => "wire::read_list(r)?".to_owned(),
                Shape::Map(..) => "wire::read_map(r)?".to_owned(),
            };
            writeln!(
                out,
                "            {} => wire::set(&mut slots.{}, {read}, {message:?}, {}),",
                f.key,
                ident(&f.name),
                f.key
            )
            .unwrap_or_default();
        }
        writeln!(out, "            _ => wire::skip(r),\n        }})?;").unwrap_or_default();
        writeln!(out, "        Ok(Self {{").unwrap_or_default();
        for f in fields {
            let id = ident(&f.name);
            let s = format!("slots.{id}");
            match f.shape {
                Shape::Required(_) => {
                    writeln!(
                        out,
                        "            {id}: wire::required({s}, {message:?}, {:?}, {})?,",
                        f.name, f.key
                    )
                    .unwrap_or_default();
                }
                Shape::Optional(_) => {
                    writeln!(out, "            {id}: {s},").unwrap_or_default();
                }
                Shape::Repeated(_) | Shape::Map(..) => {
                    writeln!(out, "            {id}: {s}.unwrap_or_default(),").unwrap_or_default();
                }
            }
        }
        writeln!(out, "        }})\n    }}\n}}\n").unwrap_or_default();
    }

    /// The type a variant's value takes: its own, or a box of it for a
    /// boxed variant.
    fn held(&self, v: &Variant) -> String {
        let ty = self.rust_type(&v.ty);
        if v.boxed { format!("Box<{ty}>") } else { ty }
    }

    fn union(&self, out: &mut String, m: &Message, oneof: &Oneof) {
        let name = type_name(&m.name);
        let message = &m.name;
        doc(out, &m.doc, "");
        writeln!(out, "{}", self.derives(m)).unwrap_or_default();
        writeln!(out, "{} enum {name} {{", self.vis).unwrap_or_default();
        for v in &oneof.variants {
            doc(out, &v.doc, "    ");
            writeln!(out, "    {}({}),", pascal(&v.name), self.held(v)).unwrap_or_default();
        }
        writeln!(out, "}}\n").unwrap_or_default();
        since_impl(out, &name, self.vis, oneof);
        writeln!(out, "impl Wire for {name} {{").unwrap_or_default();
        writeln!(
            out,
            "    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {{\n        match self {{"
        ).unwrap_or_default();
        for v in &oneof.variants {
            writeln!(
                out,
                "            Self::{}(value) => {{\n                wire::map_header(1, w)?;\n                wire::key({}, w)?;\n                value.write(w)\n            }}",
                pascal(&v.name),
                v.key
            ).unwrap_or_default();
        }
        writeln!(out, "        }}\n    }}\n").unwrap_or_default();
        writeln!(
            out,
            "    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {{\n        let (key, end) = wire::union_start(r, {message:?})?;\n        let value = match key {{"
        ).unwrap_or_default();
        for v in &oneof.variants {
            let read = format!("<{}>::read(r)?", self.rust_type(&v.ty));
            let held = if v.boxed {
                format!("Box::new({read})")
            } else {
                read
            };
            writeln!(
                out,
                "            {} => Self::{}({held}),",
                v.key,
                pascal(&v.name)
            )
            .unwrap_or_default();
        }
        writeln!(
            out,
            "            key => return Err(DecodeError::UnknownVariant {{ message: {message:?}, key }}),\n        }};\n        wire::union_end(r, end, {message:?})?;\n        Ok(value)\n    }}\n}}\n"
        ).unwrap_or_default();
        message_impl(out, &name);
    }
}

/// `since` on a union: the minor version each variant arrived in, with
/// the variants of one minor in one arm.
fn since_impl(out: &mut String, name: &str, vis: &str, oneof: &Oneof) {
    let mut minors: Vec<u32> = oneof.variants.iter().map(|v| v.since).collect();
    minors.sort_unstable();
    minors.dedup();
    writeln!(
        out,
        "impl {name} {{\n    /// The minor version this variant arrived in. Send it only to a peer\n    /// whose agreed version has it, since a reader refuses a variant its\n    /// schema lacks.\n    #[must_use]\n    {vis} const fn since(&self) -> u32 {{\n        match self {{"
    )
    .unwrap_or_default();
    for minor in minors {
        let arms: Vec<String> = oneof
            .variants
            .iter()
            .filter(|v| v.since == minor)
            .map(|v| format!("Self::{}(_)", pascal(&v.name)))
            .collect();
        writeln!(out, "            {} => {minor},", arms.join(" | ")).unwrap_or_default();
    }
    writeln!(out, "        }}\n    }}\n}}\n").unwrap_or_default();
}

/// `since` on an enum: the minor version each value arrived in, with the
/// values of one minor in one arm.
fn value_since(out: &mut String, vis: &str, e: &Enum) {
    let mut minors: Vec<u32> = e.values.iter().map(|v| v.since).collect();
    minors.sort_unstable();
    minors.dedup();
    writeln!(
        out,
        "    /// The minor version this value arrived in. Send it only to a peer\n    /// whose agreed version has it, since a reader refuses a value its\n    /// schema lacks.\n    #[must_use]\n    {vis} const fn since(self) -> u32 {{\n        match self {{"
    )
    .unwrap_or_default();
    for minor in minors {
        let arms: Vec<String> = e
            .values
            .iter()
            .filter(|v| v.since == minor)
            .map(|v| format!("Self::{}", value_case(&e.name, &v.name)))
            .collect();
        writeln!(out, "            {} => {minor},", arms.join(" | ")).unwrap_or_default();
    }
    writeln!(out, "        }}\n    }}").unwrap_or_default();
}

fn message_impl(out: &mut String, name: &str) {
    writeln!(
        out,
        "impl wire::Message for {name} {{\n    fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {{\n        wire::to_bytes(self)\n    }}\n\n    fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {{\n        wire::from_bytes(bytes)\n    }}\n}}\n"
    ).unwrap_or_default();
}

/// The record's `write`: a map of its present fields.
fn write_record(out: &mut String, fields: &[Field]) {
    writeln!(
        out,
        "    fn write(&self, w: &mut Writer) -> Result<(), EncodeError> {{"
    )
    .unwrap_or_default();
    let always = required(fields);
    let mut terms: Vec<String> = Vec::new();
    if always > 0 {
        terms.push(always.to_string());
    }
    for f in fields {
        let id = ident(&f.name);
        match f.shape {
            Shape::Optional(_) => terms.push(format!("usize::from(self.{id}.is_some())")),
            Shape::Repeated(_) | Shape::Map(..) => {
                terms.push(format!("usize::from(!self.{id}.is_empty())"));
            }
            Shape::Required(_) => {}
        }
    }
    let len = if terms.is_empty() {
        "0".to_owned()
    } else {
        terms.join(" + ")
    };
    writeln!(out, "        wire::map_header({len}, w)?;").unwrap_or_default();
    for f in fields {
        let id = ident(&f.name);
        let key = f.key;
        match &f.shape {
            Shape::Required(_) => {
                writeln!(
                    out,
                    "        wire::key({key}, w)?;\n        self.{id}.write(w)?;"
                )
                .unwrap_or_default();
            }
            Shape::Optional(_) => {
                writeln!(
                    out,
                    "        if let Some(value) = &self.{id} {{\n            wire::key({key}, w)?;\n            value.write(w)?;\n        }}"
                ).unwrap_or_default();
            }
            Shape::Repeated(_) => {
                writeln!(
                    out,
                    "        if !self.{id}.is_empty() {{\n            wire::key({key}, w)?;\n            wire::write_list(&self.{id}, w)?;\n        }}"
                ).unwrap_or_default();
            }
            Shape::Map(..) => {
                writeln!(
                    out,
                    "        if !self.{id}.is_empty() {{\n            wire::key({key}, w)?;\n            wire::write_map(&self.{id}, w)?;\n        }}"
                ).unwrap_or_default();
            }
        }
    }
    writeln!(out, "        Ok(())\n    }}\n").unwrap_or_default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::sample;

    /// The fixture schema's Rust, before rustfmt lays it out.
    #[track_caller]
    fn fixture() -> Vec<File> {
        emit(
            &sample::fixture(),
            "crate::fixture",
            "pub(crate)",
            "fixture",
        )
    }

    #[test]
    fn the_fixture_schema_emits_one_file_per_family_and_a_root() {
        let names: Vec<String> = fixture().into_iter().map(|f| f.name).collect();
        assert_eq!(
            names,
            [
                "arbitrary.rs",
                "mod.rs",
                "other.rs",
                "sample.rs",
                "version.rs"
            ]
        );
    }

    #[test]
    fn the_fixture_schema_emits_this_rust() {
        for file in fixture() {
            insta::assert_snapshot!(file.name.clone(), file.text);
        }
    }

    #[test]
    fn a_long_number_is_grouped_by_threes() {
        assert_eq!(grouped(1_048_576), "1_048_576");
        assert_eq!(grouped(16_777_216), "16_777_216");
        assert_eq!(grouped(100), "100");
        assert_eq!(grouped(1000), "1_000");
        assert_eq!(grouped(0), "0");
    }

    /// The derive line above the fixture type `name` in `file`.
    #[track_caller]
    fn derive_of(file: &str, name: &str) -> String {
        let text = fixture().into_iter().find(|f| f.name == file).unwrap().text;
        let heads = [
            format!(" struct {name} {{"),
            format!(" struct {name};"),
            format!(" enum {name} {{"),
        ];
        let mut derive = None;
        for line in text.lines() {
            if line.starts_with("#[derive(") {
                derive = Some(line);
            } else if heads.iter().any(|h| line.contains(h.as_str())) {
                return derive.unwrap().to_owned();
            }
        }
        panic!("no type {name} in {file}")
    }

    #[test]
    fn a_message_of_plain_values_derives_copy() {
        // A count, an enum, and a message that holds another such message
        // twice copy bit for bit.
        for plain in ["Exact", "Shaded", "Corners"] {
            assert_eq!(
                derive_of("sample.rs", plain),
                "#[derive(Debug, Clone, Copy, PartialEq, Eq)]",
                "{plain}"
            );
        }
        // Positive control: text, a list or a map rules `Copy` out.
        assert_eq!(
            derive_of("sample.rs", "Everything"),
            "#[derive(Debug, Clone, PartialEq)]"
        );
        assert_eq!(
            derive_of("sample.rs", "Scores"),
            "#[derive(Debug, Clone, PartialEq)]"
        );
    }

    /// The derive line of a family of one union, `Pick`, of one `uint32`
    /// variant that is `boxed` or not.
    fn pick_derive(boxed: bool) -> String {
        let mut pick = sample::record("Pick", &[]);
        pick.body = Body::Union(Oneof {
            name: "pick".to_owned(),
            variants: vec![Variant {
                name: "count".to_owned(),
                key: 1,
                ty: Type::U32,
                since: 0,
                doc: "D.".to_owned(),
                boxed,
            }],
        });
        let files = emit(
            &sample::schema(vec![sample::family("sample", vec![pick], Vec::new())]),
            "crate::fixture",
            "pub(crate)",
            "fixture",
        );
        let mut derive = "";
        for line in files.iter().flat_map(|f| f.text.lines()) {
            if line.starts_with("#[derive(") {
                derive = line;
            } else if line.contains("enum Pick") {
                return derive.to_owned();
            }
        }
        String::new()
    }

    #[test]
    fn a_union_with_a_boxed_variant_is_never_copy() {
        assert_eq!(pick_derive(true), "#[derive(Debug, Clone, PartialEq, Eq)]");
        // Positive control: the same variant unboxed copies bit for bit.
        assert_eq!(
            pick_derive(false),
            "#[derive(Debug, Clone, Copy, PartialEq, Eq)]"
        );
    }

    #[test]
    fn names_become_rust_names() {
        assert_eq!(ident("type"), "r#type");
        assert_eq!(ident("try"), "r#try");
        assert_eq!(ident("self"), "self_");
        assert_eq!(ident("title"), "title");
    }
}
