//! The Rust strategies: a proptest strategy and a round-trip property for
//! every message and enum of a schema, in one module the crate's tests
//! build (`arbitrary` beside the codecs' modules).
//!
//! Each strategy takes a depth: a list or map of messages is empty at depth
//! 0 and holds values of one less depth otherwise. A message holds itself
//! only through a list or a map (`check.rs`), so every strategy ends.

use std::fmt::Write as _;

use super::File;
use super::names::{ARBITRARY_MODULE, pascal, snake, type_name, value_case};
use super::rust::ident;
use super::schema::{Body, Enum, Family, Field, Message, Name, Oneof, Schema, Shape, Type};

/// The most strategies one tuple combines; proptest's tuples stop at 12.
const TUPLE: usize = 10;

/// The strategies module for `schema`, whose codecs sit at `module` (such
/// as `crate::generated`), with `source` naming the schema folder.
pub(crate) fn emit(schema: &Schema, module: &str, source: &str) -> File {
    let mut out = format!(
        "//! A strategy and a round trip for every message and enum of the schema\n//! in `{source}`, for the crate's tests.\n//!\n//! Written by `just gen`. Do not edit: change the schema and run it again.\n\n"
    );
    let any = schema
        .families
        .iter()
        .any(|f| !f.messages.is_empty() || !f.enums.is_empty());
    if any {
        out.push_str(
            "/// How many lists or maps of messages deep a value goes before they are\n/// empty.\npub(crate) const DEPTH: u32 = 3;\n",
        );
    }
    let ctx = Ctx { module };
    for family in &schema.families {
        ctx.family(&mut out, family);
    }
    File {
        name: format!("{ARBITRARY_MODULE}.rs"),
        text: out,
    }
}

struct Ctx<'a> {
    module: &'a str,
}

/// A type's name in a function name: `window_rect` for `Window.Rect`.
fn snake_name(name: &str) -> String {
    snake(&type_name(name))
}

/// A strategy's function name within its family's module. The prefix keeps
/// it apart from Rust's keywords, from proptest's `any` and from the round
/// trips' names.
fn function(name: &str) -> String {
    format!("any_{}", snake_name(name))
}

impl Ctx<'_> {
    fn family(&self, out: &mut String, family: &Family) {
        if family.messages.is_empty() && family.enums.is_empty() {
            return;
        }
        writeln!(
            out,
            "\n/// The `{}` family's strategies and round trips.\npub(crate) mod {} {{",
            family.name, family.name
        )
        .unwrap_or_default();
        out.push_str("    use proptest::prelude::*;\n\n");
        for e in &family.enums {
            self.enumeration(out, family, e);
        }
        for m in &family.messages {
            self.message(out, family, m);
        }
        out.push_str("    proptest! {\n");
        let names = family
            .enums
            .iter()
            .map(|e| &e.name)
            .chain(family.messages.iter().map(|m| &m.name));
        for name in names {
            let ty = self.path(&family.name, name);
            writeln!(
                out,
                "        #[test]\n        fn {}_round_trips(value in {}(super::DEPTH)) {{\n            let bytes = crate::wire::to_bytes(&value).unwrap();\n            prop_assert_eq!(crate::wire::from_bytes::<{ty}>(&bytes).unwrap(), value);\n        }}\n",
                snake_name(name),
                function(name)
            )
            .unwrap_or_default();
        }
        out.push_str("    }\n");
        out.push_str("}\n");
    }

    /// A type's full Rust path.
    fn path(&self, family: &str, name: &str) -> String {
        format!("{}::{family}::{}", self.module, type_name(name))
    }

    /// A call of the strategy of a message or enum, at `depth`.
    fn call(here: &str, name: &Name, depth: &str) -> String {
        let f = function(&name.name);
        if name.family == here {
            format!("{f}({depth})")
        } else {
            format!("super::{}::{f}({depth})", name.family)
        }
    }

    fn enumeration(&self, out: &mut String, family: &Family, e: &Enum) {
        let ty = self.path(&family.name, &e.name);
        let values: Vec<String> = e
            .values
            .iter()
            .map(|v| format!("{ty}::{}", value_case(&e.name, &v.name)))
            .collect();
        writeln!(
            out,
            "    /// Any `{}`.\n    pub(crate) fn {}(_depth: u32) -> BoxedStrategy<{ty}> {{\n        prop::sample::select(vec![{}]).boxed()\n    }}\n",
            e.name,
            function(&e.name),
            values.join(", ")
        )
        .unwrap_or_default();
    }

    fn message(&self, out: &mut String, family: &Family, m: &Message) {
        let ty = self.path(&family.name, &m.name);
        let (body, used) = match &m.body {
            Body::Record(fields) => (
                Self::record(&family.name, &ty, fields),
                fields.iter().any(|f| uses_depth(&f.shape)),
            ),
            Body::Union(oneof) => (
                Self::union(&family.name, &ty, oneof),
                oneof.variants.iter().any(|v| is_named(&v.ty)),
            ),
        };
        let depth = if used { "depth" } else { "_depth" };
        writeln!(
            out,
            "    /// Any `{}`, with lists and maps of messages `depth` deep.\n    pub(crate) fn {}({depth}: u32) -> BoxedStrategy<{ty}> {{\n        {body}\n    }}\n",
            m.name,
            function(&m.name)
        )
        .unwrap_or_default();
    }

    fn record(here: &str, ty: &str, fields: &[Field]) -> String {
        if fields.is_empty() {
            return format!("Just({ty}).boxed()");
        }
        let strategies: Vec<String> = fields.iter().map(|f| Self::shape(here, &f.shape)).collect();
        let names: Vec<String> = fields.iter().map(|f| ident(&f.name)).collect();
        let (strategy, pattern) = nest(&strategies, &names);
        format!(
            "{strategy}\n            .prop_map(|{pattern}| {ty} {{ {} }})\n            .boxed()",
            names.join(", ")
        )
    }

    fn union(here: &str, ty: &str, oneof: &Oneof) -> String {
        let arms: Vec<String> = oneof
            .variants
            .iter()
            .map(|v| {
                // The function form, as a float range takes no method call.
                format!(
                    "Strategy::prop_map({}, {ty}::{})",
                    Self::scalar(here, &v.ty, "depth"),
                    pascal(&v.name)
                )
            })
            .collect();
        format!(
            "prop_oneof![\n            {},\n        ]\n        .boxed()",
            arms.join(",\n            ")
        )
    }

    /// The strategy of one field.
    fn shape(here: &str, shape: &Shape) -> String {
        match shape {
            Shape::Required(ty) => Self::scalar(here, ty, "depth"),
            Shape::Optional(ty) => format!("prop::option::of({})", Self::scalar(here, ty, "depth")),
            Shape::Repeated(ty) => {
                let list = |depth: &str| {
                    format!(
                        "prop::collection::vec({}, {})",
                        Self::scalar(here, ty, depth),
                        length(ty)
                    )
                };
                if matches!(ty, Type::Message(_)) {
                    format!(
                        "(if depth == 0 {{ Just(Vec::new()).boxed() }} else {{ {}.boxed() }})",
                        list("depth - 1")
                    )
                } else {
                    list("depth")
                }
            }
            Shape::Map(k, v) => {
                let map = |depth: &str| {
                    format!(
                        "prop::collection::btree_map({}, {}, {})",
                        Self::scalar(here, k, depth),
                        Self::scalar(here, v, depth),
                        length(v)
                    )
                };
                if matches!(v, Type::Message(_)) {
                    format!(
                        "(if depth == 0 {{ Just(std::collections::BTreeMap::new()).boxed() }} else {{ {}.boxed() }})",
                        map("depth - 1")
                    )
                } else {
                    map("depth")
                }
            }
        }
    }

    /// The strategy of one value of `ty`, at `depth`.
    fn scalar(here: &str, ty: &Type, depth: &str) -> String {
        match ty {
            Type::Bool => "any::<bool>()".to_owned(),
            Type::U32 => "any::<u32>()".to_owned(),
            Type::U64 => "any::<u64>()".to_owned(),
            Type::I32 => "any::<i32>()".to_owned(),
            Type::I64 => "any::<i64>()".to_owned(),
            // Every float but NaN, which is not equal to itself.
            Type::F32 => floats("f32"),
            Type::F64 => floats("f64"),
            // Any character, control characters too, past the length at
            // which CBOR writes a longer header.
            Type::String => "\"(?s).{0,32}\"".to_owned(),
            Type::Bytes => "prop::collection::vec(any::<u8>(), 0..32)".to_owned(),
            Type::Message(name) | Type::Enum(name) => Self::call(here, name, depth),
        }
    }
}

/// Every `width` float but NaN, of both signs.
fn floats(width: &str) -> String {
    [
        "POSITIVE",
        "NEGATIVE",
        "NORMAL",
        "SUBNORMAL",
        "ZERO",
        "INFINITE",
    ]
    .map(|class| format!("prop::num::{width}::{class}"))
    .join(" | ")
}

/// The lengths of a list or map of `ty`: past the 24 at which CBOR writes
/// a longer header, but short for messages, which nest.
const fn length(ty: &Type) -> &'static str {
    if matches!(ty, Type::Message(_)) {
        "0..4"
    } else {
        "0..32"
    }
}

/// Whether `ty` is a message or an enum, whose strategy takes the depth.
const fn is_named(ty: &Type) -> bool {
    matches!(ty, Type::Message(_) | Type::Enum(_))
}

/// Whether a field's strategy reads `depth`.
const fn uses_depth(shape: &Shape) -> bool {
    match shape {
        Shape::Required(ty) | Shape::Optional(ty) | Shape::Repeated(ty) => is_named(ty),
        // A map key is a scalar: protobuf allows no other.
        Shape::Map(_, v) => is_named(v),
    }
}

/// The strategies as nested tuples of at most [`TUPLE`] each, and the
/// pattern that binds `names` from their value.
fn nest(strategies: &[String], names: &[String]) -> (String, String) {
    if strategies.len() <= TUPLE {
        return (
            format!("({},)", strategies.join(", ")),
            format!("({},)", names.join(", ")),
        );
    }
    let (mut tuple, mut pattern) = (Vec::new(), Vec::new());
    for (s, n) in strategies.chunks(TUPLE).zip(names.chunks(TUPLE)) {
        let (inner, bound) = nest(s, n);
        tuple.push(inner);
        pattern.push(bound);
    }
    nest(&tuple, &pattern)
}

#[cfg(test)]
mod tests {
    use test_assert::{assert_contains, assert_not_contains};

    use super::*;
    use crate::codegen::sample::{enumeration, family, record, schema};

    fn module(families: Vec<Family>) -> String {
        emit(&schema(families), "crate::generated", "protocol").text
    }

    #[test]
    fn a_family_of_no_element_has_no_module_and_a_schema_of_none_no_depth() {
        let empty = module(vec![family("windows", Vec::new(), Vec::new())]);
        assert_not_contains!(
            "the strategies of a family of no element",
            "mod windows",
            &empty
        );
        assert_not_contains!("the strategies of a family of no element", "DEPTH", &empty);
        // Positive controls: an enum alone, or a message alone, brings both.
        let enums = module(vec![family(
            "windows",
            Vec::new(),
            vec![enumeration("Kind", &["KIND_A"])],
        )]);
        let messages = module(vec![family(
            "windows",
            vec![record("Bye", &[])],
            Vec::new(),
        )]);
        for text in [enums, messages] {
            assert_contains!(
                "the strategies of the family",
                "pub(crate) mod windows {",
                &text
            );
            assert_contains!(
                "the strategies of the family",
                "pub(crate) const DEPTH: u32 = 3;",
                &text
            );
        }
    }

    #[test]
    fn only_a_field_of_messages_or_enums_reads_the_depth() {
        let named = |name: &str| Name {
            family: "windows".to_owned(),
            name: name.to_owned(),
        };
        let text = module(vec![family(
            "windows",
            vec![
                record("Plain", &[("marks", Shape::Map(Type::String, Type::U32))]),
                record(
                    "Held",
                    &[(
                        "marks",
                        Shape::Map(Type::String, Type::Message(named("Plain"))),
                    )],
                ),
            ],
            Vec::new(),
        )]);
        assert_contains!(
            "the strategies of the family",
            "fn any_plain(_depth: u32)",
            &text
        );
        assert_contains!(
            "the strategies of the family",
            "fn any_held(depth: u32)",
            &text
        );
    }
}
