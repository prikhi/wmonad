//! The generated codecs, through the fixture schema: every construct the
//! generator writes, against hand-written CBOR bytes.

use std::collections::BTreeMap;
use std::fmt::Debug;

use test_assert::bytes::{hex, unhex};
use test_assert::{assert_err, assert_matches, assert_ok, assert_some};

use crate::fixture::other::{Empty, Point, Sparse, SparseShade};
use crate::fixture::sample::{
    Choice, Corners, Everything, EverythingInner, Exact, FRAME_CAP, Kind, STATE_CAP, Scores, Shaded,
};
use crate::wire::{DecodeError, Framed, Message};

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

/// The fixture's families end `v1`, and its newest elements carry
/// `since = 1`; the Haskell side reads the same numbers.
#[test]
fn the_schema_defines_its_version() {
    assert_eq!(
        (
            crate::fixture::version::MAJOR,
            crate::fixture::version::MINOR
        ),
        (1, 1)
    );
}

/// A union names the minor each variant arrived in, so a sender can keep a
/// variant from a peer whose agreed version lacks it.
#[test]
fn a_union_variant_names_the_minor_it_arrived_in() {
    assert_eq!(
        (
            Choice::Number(1).since(),
            Choice::Point(Point { x: 1, y: 2 }).since(),
            Choice::Word("w".to_owned()).since()
        ),
        (0, 0, 1)
    );
}

/// An enum names the minor each value arrived in, so a sender can keep a
/// value from a peer whose agreed version lacks it.
#[test]
fn an_enum_value_names_the_minor_it_arrived_in() {
    assert_eq!(
        (
            Kind::Unspecified.since(),
            Kind::Normal.since(),
            Kind::Dialog.since(),
            SparseShade::Dark.since()
        ),
        (0, 0, 1, 0)
    );
}

#[test]
fn a_framed_message_has_its_type_and_the_schema_its_caps() {
    assert_eq!(<Everything as Framed>::FRAME_TYPE, 4);
    assert_eq!(FRAME_CAP, 1_048_576);
    assert_eq!(STATE_CAP, 262_144);
}

#[test]
fn a_record_of_plain_records_copies_and_round_trips() {
    let corners = Corners {
        first: Exact { count: 1 },
        second: Some(Exact { count: 2 }),
    };
    let copy = corners;
    assert_eq!(Corners::from_bytes(&copy.to_bytes().unwrap()), Ok(corners));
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
    assert_matches!(
        "the record read from a text count",
        found,
        Err(DecodeError::Cbor { .. })
    );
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
    let at = assert_some!(
        "the place of the kind's key and value in the bytes",
        bytes.windows(2).position(|w| w == [0x0a, 0x01])
    );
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

/// The generated strategies nest: a `Tree` reaches a grandchild, through
/// a list or a map, so the round trips see more than empty lists.
#[test]
fn the_generated_tree_strategy_nests() {
    use proptest::strategy::{Strategy, ValueTree};
    use proptest::test_runner::TestRunner;

    use crate::fixture::arbitrary::{DEPTH, sample::any_tree};
    use crate::fixture::sample::Tree;

    fn below(tree: &Tree) -> impl Iterator<Item = &Tree> {
        tree.children.iter().chain(tree.named.values())
    }
    let mut runner = TestRunner::deterministic();
    let strategy = any_tree(DEPTH);
    let nested = (0..64).any(|_| {
        let tree = strategy.new_tree(&mut runner).unwrap().current();
        below(&tree).any(|child| below(child).next().is_some())
    });
    assert!(nested, "no tree of 64 reached a grandchild");
}

#[test]
fn a_map_of_floats_round_trips() {
    let value = Scores {
        scores: BTreeMap::from([("a".to_owned(), 0.5), ("b".to_owned(), -2.0)]),
    };
    let bytes = value.to_bytes().unwrap();
    assert_eq!(Scores::from_bytes(&bytes).unwrap(), value);
}

/// The bytes of [`everything`], each item checked by hand against RFC 8949:
/// a map of 18 keys in key order, the float as single precision (`fa`), the
/// double as double precision (`fb`), and the oneof as a map of one key. The
/// Haskell codecs' tests (`ProtocolTest`) hold the same value to the same
/// bytes, so both sides write every construct the generator emits alike.
const EVERYTHING_HEX: &str = concat!(
    "b2",
    "01f5",
    "0207",
    "031bffffffffffffffff",
    "0422",
    "053b7fffffffffffffff",
    "06fa3fc00000",
    "07fbbfd0000000000000",
    "086668c3a96c6c6f",
    "09430001ff",
    "0a03",
    "0b",
    "a10162696e",
    "0ca201200202",
    "0d616e",
    "0e83010203",
    "0f81a1016161",
    "10a1616d09",
    "11a103a201030204",
    "1205",
);

#[test]
fn a_record_with_every_shape_writes_the_bytes_haskell_writes() {
    assert_eq!(hex(&everything().to_bytes().unwrap()), EVERYTHING_HEX);
}

/// Each width of an integer's head, at its edges, and the other new
/// constructs of the fixture. `ProtocolTest` holds the same values to the
/// same bytes.
#[test]
fn values_at_each_width_write_the_bytes_haskell_writes() {
    for (count, bytes) in [
        (23, "a10117"),
        (24, "a1011818"),
        (255, "a10118ff"),
        (256, "a101190100"),
        (65_535, "a10119ffff"),
        (65_536, "a1011a00010000"),
        (u32::MAX, "a1011affffffff"),
    ] {
        assert_eq!(hex(&Exact { count }.to_bytes().unwrap()), bytes, "{count}");
        assert_eq!(Exact::from_bytes(&unhex(bytes)).unwrap(), Exact { count });
    }
    for (x, bytes) in [
        (-24, "a201370200"),
        (-25, "a20138180200"),
        (i32::MIN, "a2013a7fffffff0200"),
        (i32::MAX, "a2011a7fffffff0200"),
    ] {
        assert_eq!(hex(&Point { x, y: 0 }.to_bytes().unwrap()), bytes, "{x}");
        assert_eq!(Point::from_bytes(&unhex(bytes)).unwrap(), Point { x, y: 0 });
    }
    let long = EverythingInner {
        name: "a".repeat(24),
    };
    let long_hex = format!("a1017818{}", "61".repeat(24));
    let sparse = Sparse {
        shade: Some(SparseShade::Dark),
        data: Some(vec![1]),
        tags: Vec::new(),
        far: Some(24),
    };
    let empty_sparse = Sparse {
        shade: None,
        data: None,
        tags: Vec::new(),
        far: None,
    };
    assert_eq!(hex(&long.to_bytes().unwrap()), long_hex);
    assert_eq!(hex(&Empty.to_bytes().unwrap()), "a0");
    assert_eq!(hex(&empty_sparse.to_bytes().unwrap()), "a0");
    assert_eq!(hex(&sparse.to_bytes().unwrap()), "a3010102410118181818");
    assert_eq!(
        hex(&Shaded {
            shade: SparseShade::Dark
        }
        .to_bytes()
        .unwrap()),
        "a10101"
    );
    assert_eq!(
        Sparse::from_bytes(&unhex("a3010102410118181818")).unwrap(),
        sparse
    );
    assert_eq!(Sparse::from_bytes(&unhex("a0")).unwrap(), empty_sparse);
    assert_eq!(
        Everything::from_bytes(&unhex(EVERYTHING_HEX)).unwrap(),
        everything()
    );
}

/// Text and bytes without a length, as chunks with one. `ProtocolTest`
/// reads the same bytes the same way.
#[test]
fn text_and_bytes_without_a_length_read_as_their_chunks() {
    // {1: (_ "a", "b")}
    assert_eq!(
        EverythingInner::from_bytes(&unhex("a1017f61616162ff")).unwrap(),
        EverythingInner {
            name: "ab".to_owned()
        }
    );
    // {2: (_ h'01', h'02')}
    assert_eq!(
        Sparse::from_bytes(&unhex("a1025f41014102ff")).unwrap().data,
        Some(vec![1, 2])
    );
}

/// `found` is refused as CBOR the message's types do not allow.
#[track_caller]
fn refused<M: Debug>(found: Result<M, DecodeError>) {
    let error = assert_err!("the message read from another width", found);
    assert_matches!(
        "the refusal of another width",
        error,
        DecodeError::Cbor { .. }
    );
}

/// The widths the schema's types do not allow. `ProtocolTest` refuses the
/// same bytes.
#[test]
fn integers_and_floats_of_another_width_are_refused() {
    // Positive control: the bytes as written decode.
    assert_eq!(
        Everything::from_bytes(&unhex(EVERYTHING_HEX)).unwrap(),
        everything()
    );
    // {1: 5}, the count in eight bytes.
    refused(Exact::from_bytes(&unhex("a1011b0000000000000005")));
    // {1: -5, 2: 0}, x in eight bytes.
    refused(Point::from_bytes(&unhex("a2013b00000000000000040200")));
    // The single as a half-precision 1.5.
    refused(Everything::from_bytes(&unhex(
        &EVERYTHING_HEX.replace("06fa3fc00000", "06f93e00"),
    )));
    // The double as a single-precision -0.25.
    refused(Everything::from_bytes(&unhex(
        &EVERYTHING_HEX.replace("07fbbfd0000000000000", "07fabe800000"),
    )));
}

/// A boxed variant goes on the wire as an unboxed one would, and reads
/// back the same.
#[test]
fn a_boxed_variant_has_the_bytes_of_its_value_and_round_trips() {
    let inner = EverythingInner {
        name: "in".to_owned(),
    };
    let choice = Choice::Inner(Box::new(inner.clone()));
    let bytes = assert_ok!("the boxed variant's bytes", choice.to_bytes());
    let mut expected = vec![0xa1, 0x02];
    expected.extend(assert_ok!("its value's bytes", inner.to_bytes()));
    assert_eq!(bytes, expected);
    assert_eq!(Choice::from_bytes(&bytes), Ok(choice));
}

/// A command is no larger than its largest unboxed variant and its tag: a
/// large, rare variant, such as a diagnostic, is boxed, so it grows no
/// other command of a cycle. A new large variant that is not boxed fails
/// this.
#[test]
fn a_command_is_no_larger_than_its_largest_unboxed_variant_and_its_tag() {
    use std::mem::{align_of, size_of};

    use crate::generated::diagnostics::Diagnostic;
    use crate::generated::input::{Focus, WarpPointer};
    use crate::generated::session::Command;
    use crate::generated::windows::{Raise, SetBorder, SetGeometry};

    let largest = [
        size_of::<SetGeometry>(),
        size_of::<SetBorder>(),
        size_of::<Raise>(),
        size_of::<Focus>(),
        size_of::<WarpPointer>(),
        size_of::<Box<Diagnostic>>(),
    ]
    .into_iter()
    .max()
    .unwrap_or_default();
    assert!(
        size_of::<Command>() <= largest + align_of::<Command>(),
        "a command takes {} bytes, its largest unboxed variant {largest}",
        size_of::<Command>()
    );
}
