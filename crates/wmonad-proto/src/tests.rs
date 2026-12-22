//! The generated codecs, through the fixture schema: every construct the
//! generator writes, against hand-written CBOR bytes.

use std::collections::BTreeMap;

use proptest::prelude::*;

use crate::fixture::other::Point;
use crate::fixture::sample::{Choice, Everything, EverythingInner, Exact, Kind, Scores};
use crate::wire::{DecodeError, Message};

fn everything() -> Everything {
    Everything {
        flag: true,
        small: 7,
        large: u64::MAX,
        signed_small: -3,
        signed_large: i64::MIN,
        single: 1.5,
        double: -0.25,
        text: "héllo".to_owned(),
        blob: vec![0, 1, 255],
        kind: Kind::Dialog,
        inner: EverythingInner {
            name: "in".to_owned(),
        },
        point: Point { x: -1, y: 2 },
        note: Some("n".to_owned()),
        numbers: vec![1, 2, 3],
        inners: vec![EverythingInner {
            name: "a".to_owned(),
        }],
        marks: BTreeMap::from([("m".to_owned(), 9)]),
        choice: Choice::Point(Point { x: 3, y: 4 }),
        r#type: 5,
    }
}

#[test]
fn a_record_with_every_shape_round_trips() {
    let value = everything();
    let bytes = value.to_bytes().unwrap();
    assert_eq!(Everything::from_bytes(&bytes).unwrap(), value);
}

#[test]
fn a_record_is_a_map_with_integer_keys() {
    // {1: 5}
    assert_eq!(Exact { count: 5 }.to_bytes().unwrap(), [0xa1, 0x01, 0x05]);
    // {1: -1, 2: 2}
    assert_eq!(
        Point { x: -1, y: 2 }.to_bytes().unwrap(),
        [0xa2, 0x01, 0x20, 0x02, 0x02]
    );
}

#[test]
fn absent_optional_and_empty_lists_are_left_out() {
    let full = everything().to_bytes().unwrap();
    let sparse = Everything {
        note: None,
        numbers: Vec::new(),
        inners: Vec::new(),
        marks: BTreeMap::new(),
        ..everything()
    };
    let bytes = sparse.to_bytes().unwrap();
    // 18 fields when all are present, 14 without the four.
    assert_eq!(full.first(), Some(&(0xa0 | 0x12)));
    assert_eq!(bytes.first(), Some(&(0xa0 | 0x0e)));
    assert_eq!(Everything::from_bytes(&bytes).unwrap(), sparse);
}

#[test]
fn a_reader_skips_keys_it_does_not_know() {
    // {1: 5, 99: "x"}
    let bytes = [0xa2, 0x01, 0x05, 0x18, 0x63, 0x61, 0x78];
    assert_eq!(Exact::from_bytes(&bytes).unwrap(), Exact { count: 5 });
}

#[test]
fn a_map_without_a_length_reads_the_same() {
    // {_ 1: 5}
    let bytes = [0xbf, 0x01, 0x05, 0xff];
    assert_eq!(Exact::from_bytes(&bytes).unwrap(), Exact { count: 5 });
}

#[test]
fn a_missing_or_doubled_key_is_refused() {
    assert_eq!(
        Exact::from_bytes(&[0xa0]),
        Err(DecodeError::Missing {
            message: "Exact",
            field: "count",
            key: 1
        })
    );
    assert_eq!(
        Exact::from_bytes(&[0xa2, 0x01, 0x05, 0x01, 0x06]),
        Err(DecodeError::Duplicate {
            message: "Exact",
            key: 1
        })
    );
}

#[test]
fn a_value_of_the_wrong_type_is_refused() {
    // {1: "x"}
    let found = Exact::from_bytes(&[0xa1, 0x01, 0x61, 0x78]);
    assert!(matches!(found, Err(DecodeError::Cbor { .. })), "{found:?}");
}

#[test]
fn bytes_after_the_message_are_refused() {
    assert_eq!(
        Exact::from_bytes(&[0xa1, 0x01, 0x05, 0x00, 0x00]),
        Err(DecodeError::Trailing { count: 2 })
    );
}

#[test]
fn an_enum_value_the_schema_does_not_name_is_refused() {
    let mut value = everything();
    value.kind = Kind::Normal;
    let mut bytes = value.to_bytes().unwrap();
    // Positive control: the bytes as written decode.
    assert_eq!(Everything::from_bytes(&bytes).unwrap(), value);
    // Kind is key 10 and Normal is 1; 7 is a value Kind does not have.
    let at = bytes.windows(2).position(|w| w == [0x0a, 0x01]).unwrap();
    bytes[at + 1] = 0x07;
    assert_eq!(
        Everything::from_bytes(&bytes),
        Err(DecodeError::UnknownValue {
            enumeration: "Kind",
            value: 7
        })
    );
}

#[test]
fn a_oneof_is_a_map_of_one_key() {
    // {1: 4}
    assert_eq!(Choice::Number(4).to_bytes().unwrap(), [0xa1, 0x01, 0x04]);
    assert_eq!(
        Choice::from_bytes(&[0xa1, 0x01, 0x04]).unwrap(),
        Choice::Number(4)
    );
    // {_ 1: 4}
    assert_eq!(
        Choice::from_bytes(&[0xbf, 0x01, 0x04, 0xff]).unwrap(),
        Choice::Number(4)
    );
}

#[test]
fn a_variant_the_schema_does_not_name_is_refused() {
    // {9: [1, 2]}
    assert_eq!(
        Choice::from_bytes(&[0xa1, 0x09, 0x82, 0x01, 0x02]),
        Err(DecodeError::UnknownVariant {
            message: "Choice",
            key: 9
        })
    );
}

#[test]
fn a_oneof_without_exactly_one_key_is_refused() {
    let not_one = |found| DecodeError::NotOneVariant {
        message: "Choice",
        found,
    };
    assert_eq!(Choice::from_bytes(&[0xa0]), Err(not_one(0)));
    assert_eq!(
        Choice::from_bytes(&[0xa2, 0x01, 0x04, 0x01, 0x05]),
        Err(not_one(2))
    );
    assert_eq!(Choice::from_bytes(&[0xbf, 0xff]), Err(not_one(0)));
    assert_eq!(
        Choice::from_bytes(&[0xbf, 0x01, 0x04, 0x01, 0x05, 0xff]),
        Err(not_one(2))
    );
}

fn inner() -> impl Strategy<Value = EverythingInner> {
    ".*".prop_map(|name| EverythingInner { name })
}

fn point() -> impl Strategy<Value = Point> {
    (any::<i32>(), any::<i32>()).prop_map(|(x, y)| Point { x, y })
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Unspecified),
        Just(Kind::Normal),
        Just(Kind::Dialog),
    ]
}

fn choice() -> impl Strategy<Value = Choice> {
    prop_oneof![
        any::<u32>().prop_map(Choice::Number),
        inner().prop_map(Choice::Inner),
        point().prop_map(Choice::Point),
    ]
}

prop_compose! {
    fn any_everything()(
        scalars in (any::<bool>(), any::<u32>(), any::<u64>(), any::<i32>(), any::<i64>()),
        floats in (-1.0e6_f32..1.0e6, -1.0e12_f64..1.0e12),
        text in ".*",
        blob in prop::collection::vec(any::<u8>(), 0..64),
        kind in kind(),
        inner in inner(),
        point in point(),
        note in prop::option::of(".*"),
        numbers in prop::collection::vec(any::<u32>(), 0..8),
        inners in prop::collection::vec(inner(), 0..4),
        marks in prop::collection::btree_map(".*", any::<u64>(), 0..4),
        choice in choice(),
        r#type in any::<u32>(),
    ) -> Everything {
        let (flag, small, large, signed_small, signed_large) = scalars;
        Everything {
            flag, small, large, signed_small, signed_large,
            single: floats.0, double: floats.1,
            text, blob, kind, inner, point, note, numbers, inners, marks, choice, r#type,
        }
    }
}

proptest! {
    #[test]
    fn every_record_round_trips(value in any_everything()) {
        let bytes = value.to_bytes().unwrap();
        prop_assert_eq!(Everything::from_bytes(&bytes).unwrap(), value);
    }
}

#[test]
fn a_map_of_floats_round_trips() {
    let value = Scores {
        scores: BTreeMap::from([("a".to_owned(), 0.5), ("b".to_owned(), -2.0)]),
    };
    let bytes = value.to_bytes().unwrap();
    assert_eq!(Scores::from_bytes(&bytes).unwrap(), value);
}
