//! The schema's rules that depend on what the emitters write: the Rust and
//! Haskell names each element becomes, and messages that hold themselves.
//! The front end (`schema.rs`) turns each finding into a refusal with its
//! file and line, so both emitters share these refusals (#315).

use std::collections::{BTreeMap, BTreeSet};

use super::generators;
use super::names::{ARBITRARY_MODULE, VERSION_MODULE, lower_first, pascal, type_name, value_case};
use super::rust::{KEYWORDS, NOT_RAW};
use super::schema::{Body, Family, Message, Name, Schema, Shape, Type};

/// Rust names a generated family module brings into scope or uses itself,
/// which no schema type may become.
const RUST_RESERVED: [&str; 21] = [
    "Reader",
    "Writer",
    "Wire",
    "DecodeError",
    "EncodeError",
    "BTreeMap",
    "Slots",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "String",
    "Box",
    "Self",
    "Default",
    "Clone",
    "Debug",
    "PartialEq",
];

/// Haskell names a generated family module imports or derives, which no
/// schema type or constructor may become.
const HASKELL_RESERVED: [&str; 22] = [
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

/// The Prelude's names with a capital letter, from GHC 9.12's
/// `:browse Prelude`. A Haskell field selector is a type's name with a
/// lower-case first letter and the field's name after it, so it can become
/// one of these, as a field `error` of `User` becomes `userError`.
const HASKELL_PRELUDE: [&str; 64] = [
    "appendFile",
    "asTypeOf",
    "concatMap",
    "decodeFloat",
    "divMod",
    "dropWhile",
    "encodeFloat",
    "enumFrom",
    "enumFromThen",
    "enumFromThenTo",
    "enumFromTo",
    "errorWithoutStackTrace",
    "floatDigits",
    "floatRadix",
    "floatRange",
    "foldMap",
    "fromEnum",
    "fromInteger",
    "fromIntegral",
    "fromRational",
    "getChar",
    "getContents",
    "getLine",
    "ioError",
    "isDenormalized",
    "isIEEE",
    "isInfinite",
    "isNaN",
    "isNegativeZero",
    "liftA2",
    "logBase",
    "mapM",
    "mapM_",
    "maxBound",
    "minBound",
    "notElem",
    "properFraction",
    "putChar",
    "putStr",
    "putStrLn",
    "quotRem",
    "readFile",
    "readIO",
    "readList",
    "readLn",
    "readParen",
    "readsPrec",
    "realToFrac",
    "scaleFloat",
    "sequenceA",
    "showChar",
    "showList",
    "showParen",
    "showsPrec",
    "showString",
    "splitAt",
    "takeWhile",
    "toEnum",
    "toInteger",
    "toRational",
    "userError",
    "writeFile",
    "zipWith",
    "zipWith3",
];

/// The one Rust keyword that a variant or enum value, written in
/// `PascalCase`, can become.
const RUST_VARIANT_RESERVED: [&str; 1] = ["Self"];

/// An element of a family's schema, by its name within the family.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Element {
    /// The family itself, by its name.
    Family(String),
    /// A message.
    Message(String),
    /// An enum.
    Enum(String),
    /// A field of a message.
    Field(String, String),
    /// A variant of a message's oneof.
    Variant(String, String),
    /// A value of an enum.
    Value(String, String),
}

impl Element {
    /// The element's name as the schema writes it, such as
    /// `Window.Rect.width`.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Family(name) | Self::Message(name) | Self::Enum(name) => name.clone(),
            Self::Field(owner, member)
            | Self::Variant(owner, member)
            | Self::Value(owner, member) => {
                format!("{owner}.{member}")
            }
        }
    }
}

/// The language whose generated name is at fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Language {
    /// The Rust codecs.
    Rust,
    /// The Haskell codecs.
    Haskell,
}

/// Why an element's generated name cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fault {
    /// Another element of the family becomes the same name.
    Clash(Element),
    /// The generated code names something else so.
    Reserved,
    /// It starts with a digit, which no identifier may.
    Digit,
}

/// One element whose generated name cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct BadName {
    /// The element.
    pub(crate) element: Element,
    /// The language.
    pub(crate) language: Language,
    /// The name it would become.
    pub(crate) name: String,
    /// What is wrong with it.
    pub(crate) fault: Fault,
}

/// Generated names in one scope, with the element each came from.
struct Scope {
    language: Language,
    taken: BTreeMap<String, Element>,
    reserved: &'static [&'static str],
    bad: Vec<BadName>,
}

impl Scope {
    const fn new(language: Language, reserved: &'static [&'static str]) -> Self {
        Self {
            language,
            taken: BTreeMap::new(),
            reserved,
            bad: Vec::new(),
        }
    }

    fn add(&mut self, name: String, element: &Element) {
        let fault = if name.starts_with(|c: char| c.is_ascii_digit()) {
            Some(Fault::Digit)
        } else if self.reserved.contains(&name.as_str()) {
            Some(Fault::Reserved)
        } else {
            self.taken
                .get(&name)
                .map(|first| Fault::Clash(first.clone()))
        };
        match fault {
            Some(fault) => self.bad.push(BadName {
                element: element.clone(),
                language: self.language,
                name,
                fault,
            }),
            None => {
                self.taken.insert(name, element.clone());
            }
        }
    }
}

/// Each message or enum whose Haskell generator would take the name of
/// another family's (`generators.rs` names one `gen<Family><Type>` in one
/// module for the whole schema), with its family. The element it clashes
/// with is named by its full name. A clash within one family is a clash
/// of type names, which [`names`] refuses.
pub(crate) fn generator_names(schema: &Schema) -> Vec<(String, BadName)> {
    let mut taken: BTreeMap<String, (&str, String)> = BTreeMap::new();
    let mut bad = Vec::new();
    for family in &schema.families {
        let names = family
            .enums
            .iter()
            .map(|e| (&e.name, Element::Enum(e.name.clone())))
            .chain(
                family
                    .messages
                    .iter()
                    .map(|m| (&m.name, Element::Message(m.name.clone()))),
            );
        for (name, element) in names {
            let generator = generators::function(&family.name, name);
            let full = format!("wmonad.{}.v{}.{name}", family.name, family.major);
            match taken.get(&generator) {
                Some((owner, _)) if *owner == family.name => {}
                Some((_, first)) => bad.push((
                    family.name.clone(),
                    BadName {
                        element,
                        language: Language::Haskell,
                        name: generator,
                        fault: Fault::Clash(Element::Message(first.clone())),
                    },
                )),
                None => {
                    taken.insert(generator, (&family.name, full));
                }
            }
        }
    }
    bad
}

/// Every element of `family` whose Rust or Haskell name cannot be used.
pub(crate) fn names(family: &Family) -> Vec<BadName> {
    let mut bad = rust_names(family);
    bad.extend(haskell_names(family));
    bad.sort();
    bad
}

fn rust_names(family: &Family) -> Vec<BadName> {
    let mut types = Scope::new(Language::Rust, &RUST_RESERVED);
    let mut bad = Vec::new();
    // A family is a Rust module, named as the family is.
    if KEYWORDS.contains(&family.name.as_str())
        || NOT_RAW.contains(&family.name.as_str())
        || family.name == VERSION_MODULE
        || family.name == ARBITRARY_MODULE
    {
        bad.push(BadName {
            element: Element::Family(family.name.clone()),
            language: Language::Rust,
            name: family.name.clone(),
            fault: Fault::Reserved,
        });
    }
    for m in &family.messages {
        types.add(type_name(&m.name), &Element::Message(m.name.clone()));
        if let Body::Union(oneof) = &m.body {
            let mut variants = Scope::new(Language::Rust, &RUST_VARIANT_RESERVED);
            for v in &oneof.variants {
                variants.add(
                    pascal(&v.name),
                    &Element::Variant(m.name.clone(), v.name.clone()),
                );
            }
            bad.extend(variants.bad);
        }
    }
    for e in &family.enums {
        types.add(type_name(&e.name), &Element::Enum(e.name.clone()));
        let mut values = Scope::new(Language::Rust, &RUST_VARIANT_RESERVED);
        for v in &e.values {
            values.add(
                value_case(&e.name, &v.name),
                &Element::Value(e.name.clone(), v.name.clone()),
            );
        }
        bad.extend(values.bad);
    }
    bad.extend(types.bad);
    bad
}

fn haskell_names(family: &Family) -> Vec<BadName> {
    // Types and constructors share one scope here, which is stricter than
    // Haskell's two namespaces: a record's constructor is its type's name.
    let mut upper = Scope::new(Language::Haskell, &HASKELL_RESERVED);
    let mut selectors = Scope::new(Language::Haskell, &HASKELL_PRELUDE);
    if pascal(&family.name) == "Wire" {
        upper.add("Wire".to_owned(), &Element::Family(family.name.clone()));
    }
    for e in &family.enums {
        let name = type_name(&e.name);
        upper.add(name.clone(), &Element::Enum(e.name.clone()));
        for v in &e.values {
            upper.add(
                format!("{name}{}", value_case(&e.name, &v.name)),
                &Element::Value(e.name.clone(), v.name.clone()),
            );
        }
    }
    for m in &family.messages {
        haskell_message(m, &mut upper, &mut selectors);
    }
    let mut bad = upper.bad;
    bad.extend(selectors.bad);
    // A family is a Haskell module, named as the family is in Pascal case.
    let module = pascal(&family.name);
    if module == pascal(VERSION_MODULE) {
        bad.push(BadName {
            element: Element::Family(family.name.clone()),
            language: Language::Haskell,
            name: module,
            fault: Fault::Reserved,
        });
    }
    bad
}

fn haskell_message(m: &Message, upper: &mut Scope, selectors: &mut Scope) {
    let name = type_name(&m.name);
    let element = Element::Message(m.name.clone());
    upper.add(name.clone(), &element);
    match &m.body {
        Body::Record(fields) => {
            if !fields.is_empty() {
                upper.add(format!("{name}Slots"), &element);
            }
            for f in fields {
                selectors.add(
                    format!("{}{}", lower_first(&name), pascal(&f.name)),
                    &Element::Field(m.name.clone(), f.name.clone()),
                );
            }
        }
        Body::Union(oneof) => {
            for v in &oneof.variants {
                upper.add(
                    format!("{name}{}", pascal(&v.name)),
                    &Element::Variant(m.name.clone(), v.name.clone()),
                );
            }
        }
    }
}

/// The messages of `schema` that hold themselves through fields that are
/// not lists or maps, directly or through other messages, sorted. The Rust
/// codecs store such a field inline, which needs a `Box` they do not write.
pub(crate) fn cycles(schema: &Schema) -> Vec<Name> {
    holding_itself(schema, Through::Inline)
}

/// The messages of `schema` that hold themselves through any field, a list
/// or a map too, directly or through other messages, sorted.
pub(crate) fn self_holding(schema: &Schema) -> Vec<Name> {
    holding_itself(schema, Through::Any)
}

/// Which fields a message holds another through, for [`holding_itself`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Through {
    /// Only a required or optional field, or a oneof's variant.
    Inline,
    /// Any field: a list or a map too.
    Any,
}

fn holding_itself(schema: &Schema, through: Through) -> Vec<Name> {
    let mut edges: BTreeMap<Name, Vec<Name>> = BTreeMap::new();
    for family in &schema.families {
        for m in &family.messages {
            let own = Name {
                family: family.name.clone(),
                name: m.name.clone(),
            };
            let held: Vec<Name> = match &m.body {
                Body::Record(fields) => fields
                    .iter()
                    .filter_map(|f| match &f.shape {
                        Shape::Required(Type::Message(name))
                        | Shape::Optional(Type::Message(name)) => Some(name.clone()),
                        Shape::Repeated(Type::Message(name))
                        | Shape::Map(_, Type::Message(name))
                            if through == Through::Any =>
                        {
                            Some(name.clone())
                        }
                        _ => None,
                    })
                    .collect(),
                Body::Union(oneof) => oneof
                    .variants
                    .iter()
                    .filter_map(|v| match &v.ty {
                        Type::Message(name) => Some(name.clone()),
                        _ => None,
                    })
                    .collect(),
            };
            edges.insert(own, held);
        }
    }
    edges
        .keys()
        .filter(|start| reaches(&edges, start, start))
        .cloned()
        .collect()
}

/// Whether `target` can be reached from the messages `from` holds.
fn reaches(edges: &BTreeMap<Name, Vec<Name>>, from: &Name, target: &Name) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&Name> = edges.get(from).into_iter().flatten().collect();
    while let Some(next) = stack.pop() {
        if next == target {
            return true;
        }
        if seen.insert(next) {
            stack.extend(edges.get(next).into_iter().flatten());
        }
    }
    false
}
