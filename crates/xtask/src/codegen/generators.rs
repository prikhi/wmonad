//! The Haskell generators: a hedgehog generator and a round-trip property
//! for every message and enum of a schema, in one module of the test suite
//! per schema.
//!
//! Each generator takes a depth: a list or map of messages is empty at
//! depth 0 and holds values of one less depth otherwise. A message holds
//! itself only through a list or a map (`check.rs`), so every generator
//! ends.

use std::fmt::Write as _;

use super::File;
use super::names::{pascal, type_name, value_case};
use super::schema::{Body, Enum, Family, Field, Message, Name, Oneof, Schema, Shape, Type};

/// The module of generators for `schema`, named `module` within the
/// folder's prefix `prefix` (such as `WMonad.Protocol.Gen`), over the
/// codecs under `codecs` (such as `WMonad.Protocol.Generated`), with
/// `source` naming the schema folder.
pub(crate) fn emit(
    schema: &Schema,
    prefix: &str,
    module: &str,
    codecs: &str,
    source: &str,
) -> File {
    let mut body = String::new();
    let mut exports = vec!["depth".to_owned()];
    for family in &schema.families {
        for e in &family.enums {
            exports.push(function(&family.name, &e.name));
            enumeration(&mut body, family, e);
        }
        for m in &family.messages {
            exports.push(function(&family.name, &m.name));
            message(&mut body, family, m);
        }
    }
    exports.push("roundTrips".to_owned());
    exports.push("roundTrip".to_owned());
    let mut out = format!(
        "{{- | Hedgehog generators for every message and enum of the schema in\n{}, and a round trip of every message, for the tests.\n\nWritten by just gen. Do not edit: change the schema and run it again.\n-}}\nmodule {prefix}.{module} (\n",
        source.replace('/', "\\/")
    );
    for export in &exports {
        writeln!(out, "    {export},").unwrap_or_default();
    }
    out.push_str(") where\n\n");
    if uses_map(schema) {
        out.push_str("import Data.Map.Strict qualified as Map\n");
    }
    out.push_str("import Hedgehog (Gen, Property, forAll, property, tripping)\n");
    if exports.len() > 3 {
        // A schema of no element names neither.
        out.push_str(
            "import Hedgehog.Gen qualified as Gen\nimport Hedgehog.Range qualified as Range\n",
        );
    }
    for family in &schema.families {
        writeln!(
            out,
            "import {codecs}.{} qualified as {}",
            pascal(&family.name),
            pascal(&family.name)
        )
        .unwrap_or_default();
    }
    out.push_str("import WMonad.Protocol.Wire (Wire, fromBytes, toBytes)\n\n");
    out.push_str("-- | How many lists or maps of messages deep a value goes before they are\n-- empty.\ndepth :: Int\ndepth = 3\n\n");
    out.push_str(&body);
    round_trips(&mut out, schema);
    File {
        name: format!("{module}.hs"),
        text: out,
    }
}

/// A generator's name: `genWindowsOpened` for `Opened` of `windows`.
pub(crate) fn function(family: &str, name: &str) -> String {
    format!("gen{}{}", pascal(family), type_name(name))
}

/// A type's name from the generators' module.
fn qualified(family: &str, name: &str) -> String {
    format!("{}.{}", pascal(family), type_name(name))
}

/// Whether a map holds messages, whose generator names `Map.empty`.
fn uses_map(schema: &Schema) -> bool {
    schema.families.iter().any(|family| {
        family.messages.iter().any(|m| {
            matches!(&m.body, Body::Record(fields) if fields.iter().any(|f| matches!(&f.shape, Shape::Map(_, Type::Message(_)))))
        })
    })
}

fn enumeration(out: &mut String, family: &Family, e: &Enum) {
    let name = type_name(&e.name);
    let values: Vec<String> = e
        .values
        .iter()
        .map(|v| {
            format!(
                "{}.{name}{}",
                pascal(&family.name),
                value_case(&e.name, &v.name)
            )
        })
        .collect();
    writeln!(
        out,
        "-- | Any @{}@.\n{f} :: Int -> Gen {ty}\n{f} _ = Gen.element [{}]\n",
        e.name,
        values.join(", "),
        f = function(&family.name, &e.name),
        ty = qualified(&family.name, &e.name),
    )
    .unwrap_or_default();
}

fn message(out: &mut String, family: &Family, m: &Message) {
    let ty = qualified(&family.name, &m.name);
    let (body, used) = match &m.body {
        Body::Record(fields) => (
            record(&ty, fields),
            fields.iter().any(|f| uses_depth(&f.shape)),
        ),
        Body::Union(oneof) => (
            union(&family.name, &m.name, oneof),
            oneof.variants.iter().any(|v| is_named(&v.ty)),
        ),
    };
    let depth = if used { "d" } else { "_" };
    writeln!(
        out,
        "-- | Any @{}@, with lists and maps of messages @d@ deep.\n{f} :: Int -> Gen {ty}\n{f} {depth} = {body}\n",
        m.name,
        f = function(&family.name, &m.name),
    )
    .unwrap_or_default();
}

fn record(ty: &str, fields: &[Field]) -> String {
    if fields.is_empty() {
        return format!("pure {ty}");
    }
    let parts: Vec<String> = fields.iter().map(|f| shape(&f.shape)).collect();
    format!("{ty}\n    <$> {}", parts.join("\n    <*> "))
}

fn union(family: &str, name: &str, oneof: &Oneof) -> String {
    let ty = type_name(name);
    let arms: Vec<String> = oneof
        .variants
        .iter()
        .map(|v| {
            format!(
                "{}.{ty}{} <$> {}",
                pascal(family),
                pascal(&v.name),
                scalar(&v.ty, "d")
            )
        })
        .collect();
    format!("Gen.choice\n    [ {}\n    ]", arms.join("\n    , "))
}

/// `expr` in parentheses when it is more than one word, as a function's
/// argument.
fn paren(expr: &str) -> String {
    if expr.contains(' ') {
        format!("({expr})")
    } else {
        expr.to_owned()
    }
}

/// The generator of one field, as an operand of `<$>` or `<*>`.
fn shape(shape: &Shape) -> String {
    match shape {
        Shape::Required(ty) => scalar(ty, "d"),
        Shape::Optional(ty) => format!("Gen.maybe {}", paren(&scalar(ty, "d"))),
        Shape::Repeated(ty) => {
            let list = |depth: &str| {
                format!(
                    "Gen.list (Range.linear 0 {}) {}",
                    length(ty),
                    paren(&scalar(ty, depth))
                )
            };
            if matches!(ty, Type::Message(_)) {
                // In parentheses, or the `else` would take what follows.
                format!("(if d == 0 then pure [] else {})", list("(d - 1)"))
            } else {
                list("d")
            }
        }
        Shape::Map(k, v) => {
            let map = |depth: &str| {
                format!(
                    "Gen.map (Range.linear 0 {}) ((,) <$> {} <*> {})",
                    length(v),
                    scalar(k, depth),
                    scalar(v, depth)
                )
            };
            if matches!(v, Type::Message(_)) {
                format!("(if d == 0 then pure Map.empty else {})", map("(d - 1)"))
            } else {
                map("d")
            }
        }
    }
}

/// The generator of one value of `ty`, at `depth`.
fn scalar(ty: &Type, depth: &str) -> String {
    match ty {
        Type::Bool => "Gen.bool".to_owned(),
        Type::U32 => "Gen.word32 Range.linearBounded".to_owned(),
        Type::U64 => "Gen.word64 Range.linearBounded".to_owned(),
        Type::I32 => "Gen.int32 Range.linearBounded".to_owned(),
        Type::I64 => "Gen.int64 Range.linearBounded".to_owned(),
        // Every float but NaN, which is not equal to itself: the whole
        // range, and now and then an infinity, a zero or a subnormal.
        Type::F32 => floats("Gen.float", "3.0e38", "1.0e-40"),
        Type::F64 => floats("Gen.double", "1.0e308", "5.0e-324"),
        // Past the length at which CBOR writes a longer header.
        Type::String => "Gen.text (Range.linear 0 32) Gen.unicode".to_owned(),
        Type::Bytes => "Gen.bytes (Range.linear 0 32)".to_owned(),
        Type::Message(Name { family, name }) | Type::Enum(Name { family, name }) => {
            format!("{} {depth}", function(family, name))
        }
    }
}

/// The floats of `generator` up to `largest` either way, with the
/// infinities, both zeros and the subnormal `tiny` mixed in.
fn floats(generator: &str, largest: &str, tiny: &str) -> String {
    format!(
        "Gen.frequency [(9, {generator} (Range.exponentialFloatFrom 0 (-{largest}) {largest})), (1, Gen.element [1 / 0, -(1 / 0), 0, -0, {tiny}, -{tiny}])]"
    )
}

/// The longest list or map of `ty`: past the 24 at which CBOR writes a
/// longer header, but short for messages, which nest.
const fn length(ty: &Type) -> u32 {
    if matches!(ty, Type::Message(_)) {
        4
    } else {
        32
    }
}

/// Whether `ty` is a message or an enum, whose generator takes the depth.
const fn is_named(ty: &Type) -> bool {
    matches!(ty, Type::Message(_) | Type::Enum(_))
}

/// Whether a field's generator reads the depth.
const fn uses_depth(shape: &Shape) -> bool {
    match shape {
        Shape::Required(ty) | Shape::Optional(ty) | Shape::Repeated(ty) => is_named(ty),
        // A map key is a scalar: protobuf allows no other.
        Shape::Map(_, v) => is_named(v),
    }
}

fn round_trips(out: &mut String, schema: &Schema) {
    let entries: Vec<String> = schema
        .families
        .iter()
        .flat_map(|family| {
            let names = family
                .enums
                .iter()
                .map(|e| &e.name)
                .chain(family.messages.iter().map(|m| &m.name));
            names.map(|name| {
                format!(
                    "(\"{} {name}\", roundTrip ({} depth))",
                    family.name,
                    function(&family.name, name)
                )
            })
        })
        .collect();
    out.push_str("-- | A round trip through the bytes of every message and enum, by its family\n-- and name.\nroundTrips :: [(String, Property)]\n");
    if entries.is_empty() {
        out.push_str("roundTrips = []\n\n");
    } else {
        writeln!(
            out,
            "roundTrips =\n    [ {}\n    ]\n",
            entries.join("\n    , ")
        )
        .unwrap_or_default();
    }
    out.push_str("-- | The value reads back from its bytes.\nroundTrip :: (Wire a, Eq a, Show a) => Gen a -> Property\nroundTrip gen = property $ do\n    value <- forAll gen\n    tripping value toBytes fromBytes\n");
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use test_assert::{assert_contains, assert_not_contains};

    use super::*;
    use crate::codegen::sample::{enumeration, family, record, schema};
    use crate::codegen::schema::load;

    fn module(families: Vec<Family>) -> String {
        emit(
            &schema(families),
            "WMonad.Protocol.Gen",
            "Generated",
            "WMonad.Protocol.Generated",
            "protocol",
        )
        .text
    }

    #[test]
    fn a_schema_of_no_element_imports_no_generator_module() {
        let empty = module(Vec::new());
        assert_contains!(
            "the generators of a schema of no element",
            "roundTrips = []\n",
            &empty
        );
        assert_not_contains!(
            "the generators of a schema of no element",
            "Hedgehog.Gen",
            &empty
        );
        assert_not_contains!(
            "the generators of a schema of no element",
            "Data.Map",
            &empty
        );
        // Positive control: one enum brings the generator modules.
        let one = module(vec![family(
            "windows",
            Vec::new(),
            vec![enumeration("Kind", &["KIND_A"])],
        )]);
        assert_contains!(
            "the generators of a schema of one enum",
            "import Hedgehog.Gen qualified as Gen\n",
            &one
        );
        assert_contains!(
            "the generators of a schema of one enum",
            "(\"windows Kind\", roundTrip (genWindowsKind depth))",
            &one
        );
    }

    #[test]
    fn only_a_map_of_messages_imports_the_map_module() {
        let scalars = module(vec![family(
            "windows",
            vec![record(
                "Marks",
                &[("marks", Shape::Map(Type::String, Type::U32))],
            )],
            Vec::new(),
        )]);
        assert_not_contains!("the generators of a map of numbers", "Data.Map", &scalars);
        assert_contains!(
            "the generators of a map of numbers",
            "genWindowsMarks _ =",
            &scalars
        );
        let named = |name: &str| Name {
            family: "windows".to_owned(),
            name: name.to_owned(),
        };
        let messages = module(vec![family(
            "windows",
            vec![
                record(
                    "Marks",
                    &[(
                        "marks",
                        Shape::Map(Type::String, Type::Message(named("Mark"))),
                    )],
                ),
                record("Mark", &[]),
            ],
            Vec::new(),
        )]);
        assert_contains!(
            "the generators of a map of messages",
            "import Data.Map.Strict qualified as Map\n",
            &messages
        );
        assert_contains!(
            "the generators of a map of messages",
            "genWindowsMarks d =",
            &messages
        );
    }

    #[test]
    fn the_fixture_schema_emits_these_generators() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let schema = load(
            &repo.join("crates/wmonad-proto/fixture"),
            &[&repo.join("protocol")],
        )
        .unwrap();
        let file = emit(
            &schema,
            "WMonad.Protocol.Gen",
            "Fixture",
            "WMonad.Protocol.Fixture",
            "fixture",
        );
        assert_eq!(file.name, "Fixture.hs");
        insta::assert_snapshot!(file.text);
    }
}
