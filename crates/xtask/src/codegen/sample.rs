//! Schemas built by hand for the emitters' tests, so a test names only the
//! elements it is about.

use std::path::Path;

use test_assert::assert_ok;

use super::schema::{Body, Enum, Family, Field, Message, Schema, Shape, Value, Version, load};

/// A schema of `families`, at version 1.0.
pub(crate) fn schema(families: Vec<Family>) -> Schema {
    Schema {
        families,
        version: Version { major: 1, minor: 0 },
    }
}

/// The family `name`, of major version 1, with `messages` and `enums`.
pub(crate) fn family(name: &str, messages: Vec<Message>, enums: Vec<Enum>) -> Family {
    Family {
        name: name.to_owned(),
        major: 1,
        file: format!("wmonad/{name}/v1/{name}.proto"),
        messages,
        enums,
        frame_cap: None,
        state_cap: None,
    }
}

/// A message of `fields`, each a name and a shape, keyed from 1.
pub(crate) fn record(name: &str, fields: &[(&str, Shape)]) -> Message {
    Message {
        name: name.to_owned(),
        since: 0,
        frame_type: None,
        doc: "D.".to_owned(),
        body: Body::Record(
            fields
                .iter()
                .zip(1..)
                .map(|((field, shape), key)| Field {
                    name: (*field).to_owned(),
                    key,
                    shape: shape.clone(),
                    since: 0,
                    doc: "D.".to_owned(),
                })
                .collect(),
        ),
    }
}

/// An enum of `values`, numbered from 0.
pub(crate) fn enumeration(name: &str, values: &[&str]) -> Enum {
    Enum {
        name: name.to_owned(),
        since: 0,
        doc: "D.".to_owned(),
        values: values
            .iter()
            .zip(0..)
            .map(|(value, number)| Value {
                name: (*value).to_owned(),
                number,
                since: 0,
                doc: "D.".to_owned(),
            })
            .collect(),
    }
}

/// The fixture schema of `crates/wmonad-proto/fixture`, read from this
/// repository.
///
/// # Panics
///
/// If the schema cannot be loaded.
#[track_caller]
pub(crate) fn fixture() -> Schema {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_ok!(
        "the fixture schema",
        load(
            &repo.join("crates/wmonad-proto/fixture"),
            &[&repo.join("protocol")],
        )
    )
}
