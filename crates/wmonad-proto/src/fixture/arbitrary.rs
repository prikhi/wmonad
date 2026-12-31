//! A strategy and a round trip for every message and enum of the schema
//! in `crates/wmonad-proto/fixture`, for the crate's tests.
//!
//! Written by `just gen`. Do not edit: change the schema and run it again.

/// How many lists or maps of messages deep a value goes before they are
/// empty.
pub(crate) const DEPTH: u32 = 3;

/// The `other` family's strategies and round trips.
pub(crate) mod other {
    use proptest::prelude::*;

    /// Any `Sparse.Shade`.
    pub(crate) fn any_sparse_shade(
        _depth: u32,
    ) -> BoxedStrategy<crate::fixture::other::SparseShade> {
        prop::sample::select(vec![
            crate::fixture::other::SparseShade::Unspecified,
            crate::fixture::other::SparseShade::Dark,
        ])
        .boxed()
    }

    /// Any `Point`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_point(_depth: u32) -> BoxedStrategy<crate::fixture::other::Point> {
        (any::<i32>(), any::<i32>())
            .prop_map(|(x, y)| crate::fixture::other::Point { x, y })
            .boxed()
    }

    /// Any `Empty`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_empty(_depth: u32) -> BoxedStrategy<crate::fixture::other::Empty> {
        Just(crate::fixture::other::Empty).boxed()
    }

    /// Any `Sparse`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_sparse(depth: u32) -> BoxedStrategy<crate::fixture::other::Sparse> {
        (
            prop::option::of(any_sparse_shade(depth)),
            prop::option::of(prop::collection::vec(any::<u8>(), 0..32)),
            prop::collection::vec("(?s).{0,32}", 0..32),
            prop::option::of(any::<u32>()),
        )
            .prop_map(|(shade, data, tags, far)| crate::fixture::other::Sparse {
                shade,
                data,
                tags,
                far,
            })
            .boxed()
    }

    proptest! {
        #[test]
        fn sparse_shade_round_trips(value in any_sparse_shade(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::other::SparseShade>(&bytes).unwrap(), value);
        }

        #[test]
        fn point_round_trips(value in any_point(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::other::Point>(&bytes).unwrap(), value);
        }

        #[test]
        fn empty_round_trips(value in any_empty(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::other::Empty>(&bytes).unwrap(), value);
        }

        #[test]
        fn sparse_round_trips(value in any_sparse(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::other::Sparse>(&bytes).unwrap(), value);
        }

    }
}

/// The `sample` family's strategies and round trips.
pub(crate) mod sample {
    use proptest::prelude::*;

    /// Any `Kind`.
    pub(crate) fn any_kind(_depth: u32) -> BoxedStrategy<crate::fixture::sample::Kind> {
        prop::sample::select(vec![
            crate::fixture::sample::Kind::Unspecified,
            crate::fixture::sample::Kind::Normal,
            crate::fixture::sample::Kind::Dialog,
        ])
        .boxed()
    }

    /// Any `Everything`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_everything(depth: u32) -> BoxedStrategy<crate::fixture::sample::Everything> {
        (
            (
                any::<bool>(),
                any::<u32>(),
                any::<u64>(),
                any::<i32>(),
                any::<i64>(),
                prop::num::f32::POSITIVE
                    | prop::num::f32::NEGATIVE
                    | prop::num::f32::NORMAL
                    | prop::num::f32::SUBNORMAL
                    | prop::num::f32::ZERO
                    | prop::num::f32::INFINITE,
                prop::num::f64::POSITIVE
                    | prop::num::f64::NEGATIVE
                    | prop::num::f64::NORMAL
                    | prop::num::f64::SUBNORMAL
                    | prop::num::f64::ZERO
                    | prop::num::f64::INFINITE,
                "(?s).{0,32}",
                prop::collection::vec(any::<u8>(), 0..32),
                any_kind(depth),
            ),
            (
                any_everything_inner(depth),
                super::other::any_point(depth),
                prop::option::of("(?s).{0,32}"),
                prop::collection::vec(any::<u32>(), 0..32),
                (if depth == 0 {
                    Just(Vec::new()).boxed()
                } else {
                    prop::collection::vec(any_everything_inner(depth - 1), 0..4).boxed()
                }),
                prop::collection::btree_map("(?s).{0,32}", any::<u64>(), 0..32),
                any_choice(depth),
                any::<u32>(),
            ),
        )
            .prop_map(
                |(
                    (
                        flag,
                        small,
                        large,
                        signed_small,
                        signed_large,
                        single,
                        double,
                        text,
                        blob,
                        kind,
                    ),
                    (inner, point, note, numbers, inners, marks, choice, r#type),
                )| crate::fixture::sample::Everything {
                    flag,
                    small,
                    large,
                    signed_small,
                    signed_large,
                    single,
                    double,
                    text,
                    blob,
                    kind,
                    inner,
                    point,
                    note,
                    numbers,
                    inners,
                    marks,
                    choice,
                    r#type,
                },
            )
            .boxed()
    }

    /// Any `Choice`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_choice(depth: u32) -> BoxedStrategy<crate::fixture::sample::Choice> {
        prop_oneof![
            Strategy::prop_map(any::<u32>(), crate::fixture::sample::Choice::Number),
            Strategy::prop_map(any_everything_inner(depth), |value| {
                crate::fixture::sample::Choice::Inner(Box::new(value))
            }),
            Strategy::prop_map(
                super::other::any_point(depth),
                crate::fixture::sample::Choice::Point
            ),
            Strategy::prop_map("(?s).{0,32}", crate::fixture::sample::Choice::Word),
        ]
        .boxed()
    }

    /// Any `Exact`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_exact(_depth: u32) -> BoxedStrategy<crate::fixture::sample::Exact> {
        (any::<u32>(),)
            .prop_map(|(count,)| crate::fixture::sample::Exact { count })
            .boxed()
    }

    /// Any `Corners`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_corners(depth: u32) -> BoxedStrategy<crate::fixture::sample::Corners> {
        (any_exact(depth), prop::option::of(any_exact(depth)))
            .prop_map(|(first, second)| crate::fixture::sample::Corners { first, second })
            .boxed()
    }

    /// Any `Scores`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_scores(_depth: u32) -> BoxedStrategy<crate::fixture::sample::Scores> {
        (prop::collection::btree_map(
            "(?s).{0,32}",
            prop::num::f64::POSITIVE
                | prop::num::f64::NEGATIVE
                | prop::num::f64::NORMAL
                | prop::num::f64::SUBNORMAL
                | prop::num::f64::ZERO
                | prop::num::f64::INFINITE,
            0..32,
        ),)
            .prop_map(|(scores,)| crate::fixture::sample::Scores { scores })
            .boxed()
    }

    /// Any `Shaded`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_shaded(depth: u32) -> BoxedStrategy<crate::fixture::sample::Shaded> {
        (super::other::any_sparse_shade(depth),)
            .prop_map(|(shade,)| crate::fixture::sample::Shaded { shade })
            .boxed()
    }

    /// Any `Tree`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_tree(depth: u32) -> BoxedStrategy<crate::fixture::sample::Tree> {
        (
            "(?s).{0,32}",
            (if depth == 0 {
                Just(Vec::new()).boxed()
            } else {
                prop::collection::vec(any_tree(depth - 1), 0..4).boxed()
            }),
            (if depth == 0 {
                Just(std::collections::BTreeMap::new()).boxed()
            } else {
                prop::collection::btree_map("(?s).{0,32}", any_tree(depth - 1), 0..4).boxed()
            }),
        )
            .prop_map(|(label, children, named)| crate::fixture::sample::Tree {
                label,
                children,
                named,
            })
            .boxed()
    }

    /// Any `Everything.Inner`, with lists and maps of messages `depth` deep.
    pub(crate) fn any_everything_inner(
        _depth: u32,
    ) -> BoxedStrategy<crate::fixture::sample::EverythingInner> {
        ("(?s).{0,32}",)
            .prop_map(|(name,)| crate::fixture::sample::EverythingInner { name })
            .boxed()
    }

    proptest! {
        #[test]
        fn kind_round_trips(value in any_kind(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Kind>(&bytes).unwrap(), value);
        }

        #[test]
        fn everything_round_trips(value in any_everything(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Everything>(&bytes).unwrap(), value);
        }

        #[test]
        fn choice_round_trips(value in any_choice(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Choice>(&bytes).unwrap(), value);
        }

        #[test]
        fn exact_round_trips(value in any_exact(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Exact>(&bytes).unwrap(), value);
        }

        #[test]
        fn corners_round_trips(value in any_corners(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Corners>(&bytes).unwrap(), value);
        }

        #[test]
        fn scores_round_trips(value in any_scores(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Scores>(&bytes).unwrap(), value);
        }

        #[test]
        fn shaded_round_trips(value in any_shaded(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Shaded>(&bytes).unwrap(), value);
        }

        #[test]
        fn tree_round_trips(value in any_tree(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::Tree>(&bytes).unwrap(), value);
        }

        #[test]
        fn everything_inner_round_trips(value in any_everything_inner(super::DEPTH)) {
            let bytes = crate::wire::to_bytes(&value).unwrap();
            prop_assert_eq!(crate::wire::from_bytes::<crate::fixture::sample::EverythingInner>(&bytes).unwrap(), value);
        }

    }
}
