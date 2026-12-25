{- | Hedgehog generators for every message and enum of the schema in
crates\/wmonad-proto\/fixture, and a round trip of every message, for the tests.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Gen.Fixture (
    depth,
    genOtherSparseShade,
    genOtherPoint,
    genOtherEmpty,
    genOtherSparse,
    genSampleKind,
    genSampleEverything,
    genSampleChoice,
    genSampleExact,
    genSampleCorners,
    genSampleScores,
    genSampleShaded,
    genSampleTree,
    genSampleEverythingInner,
    roundTrips,
    roundTrip,
) where

import Data.Map.Strict qualified as Map
import Hedgehog (Gen, Property, forAll, property, tripping)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import WMonad.Protocol.Fixture.Other qualified as Other
import WMonad.Protocol.Fixture.Sample qualified as Sample
import WMonad.Protocol.Wire (Wire, fromBytes, toBytes)

{- | How many lists or maps of messages deep a value goes before they are
empty.
-}
depth :: Int
depth = 3

-- | Any @Sparse.Shade@.
genOtherSparseShade :: Int -> Gen Other.SparseShade
genOtherSparseShade _ = Gen.element [Other.SparseShadeUnspecified, Other.SparseShadeDark]

-- | Any @Point@, with lists and maps of messages @d@ deep.
genOtherPoint :: Int -> Gen Other.Point
genOtherPoint _ =
    Other.Point
        <$> Gen.int32 Range.linearBounded
        <*> Gen.int32 Range.linearBounded

-- | Any @Empty@, with lists and maps of messages @d@ deep.
genOtherEmpty :: Int -> Gen Other.Empty
genOtherEmpty _ = pure Other.Empty

-- | Any @Sparse@, with lists and maps of messages @d@ deep.
genOtherSparse :: Int -> Gen Other.Sparse
genOtherSparse d =
    Other.Sparse
        <$> Gen.maybe (genOtherSparseShade d)
        <*> Gen.maybe (Gen.bytes (Range.linear 0 32))
        <*> Gen.list (Range.linear 0 32) (Gen.text (Range.linear 0 32) Gen.unicode)
        <*> Gen.maybe (Gen.word32 Range.linearBounded)

-- | Any @Kind@.
genSampleKind :: Int -> Gen Sample.Kind
genSampleKind _ = Gen.element [Sample.KindUnspecified, Sample.KindNormal, Sample.KindDialog]

-- | Any @Everything@, with lists and maps of messages @d@ deep.
genSampleEverything :: Int -> Gen Sample.Everything
genSampleEverything d =
    Sample.Everything
        <$> Gen.bool
        <*> Gen.word32 Range.linearBounded
        <*> Gen.word64 Range.linearBounded
        <*> Gen.int32 Range.linearBounded
        <*> Gen.int64 Range.linearBounded
        <*> Gen.frequency [(9, Gen.float (Range.exponentialFloatFrom 0 (-3.0e38) 3.0e38)), (1, Gen.element [1 / 0, -(1 / 0), 0, -0, 1.0e-40, -1.0e-40])]
        <*> Gen.frequency [(9, Gen.double (Range.exponentialFloatFrom 0 (-1.0e308) 1.0e308)), (1, Gen.element [1 / 0, -(1 / 0), 0, -0, 5.0e-324, -5.0e-324])]
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.bytes (Range.linear 0 32)
        <*> genSampleKind d
        <*> genSampleEverythingInner d
        <*> genOtherPoint d
        <*> Gen.maybe (Gen.text (Range.linear 0 32) Gen.unicode)
        <*> Gen.list (Range.linear 0 32) (Gen.word32 Range.linearBounded)
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genSampleEverythingInner (d - 1)))
        <*> Gen.map (Range.linear 0 32) ((,) <$> Gen.text (Range.linear 0 32) Gen.unicode <*> Gen.word64 Range.linearBounded)
        <*> genSampleChoice d
        <*> Gen.word32 Range.linearBounded

-- | Any @Choice@, with lists and maps of messages @d@ deep.
genSampleChoice :: Int -> Gen Sample.Choice
genSampleChoice d =
    Gen.choice
        [ Sample.ChoiceNumber <$> Gen.word32 Range.linearBounded
        , Sample.ChoiceInner <$> genSampleEverythingInner d
        , Sample.ChoicePoint <$> genOtherPoint d
        , Sample.ChoiceWord <$> Gen.text (Range.linear 0 32) Gen.unicode
        ]

-- | Any @Exact@, with lists and maps of messages @d@ deep.
genSampleExact :: Int -> Gen Sample.Exact
genSampleExact _ =
    Sample.Exact
        <$> Gen.word32 Range.linearBounded

-- | Any @Corners@, with lists and maps of messages @d@ deep.
genSampleCorners :: Int -> Gen Sample.Corners
genSampleCorners d =
    Sample.Corners
        <$> genSampleExact d
        <*> Gen.maybe (genSampleExact d)

-- | Any @Scores@, with lists and maps of messages @d@ deep.
genSampleScores :: Int -> Gen Sample.Scores
genSampleScores _ =
    Sample.Scores
        <$> Gen.map (Range.linear 0 32) ((,) <$> Gen.text (Range.linear 0 32) Gen.unicode <*> Gen.frequency [(9, Gen.double (Range.exponentialFloatFrom 0 (-1.0e308) 1.0e308)), (1, Gen.element [1 / 0, -(1 / 0), 0, -0, 5.0e-324, -5.0e-324])])

-- | Any @Shaded@, with lists and maps of messages @d@ deep.
genSampleShaded :: Int -> Gen Sample.Shaded
genSampleShaded d =
    Sample.Shaded
        <$> genOtherSparseShade d

-- | Any @Tree@, with lists and maps of messages @d@ deep.
genSampleTree :: Int -> Gen Sample.Tree
genSampleTree d =
    Sample.Tree
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genSampleTree (d - 1)))
        <*> (if d == 0 then pure Map.empty else Gen.map (Range.linear 0 4) ((,) <$> Gen.text (Range.linear 0 32) Gen.unicode <*> genSampleTree (d - 1)))

-- | Any @Everything.Inner@, with lists and maps of messages @d@ deep.
genSampleEverythingInner :: Int -> Gen Sample.EverythingInner
genSampleEverythingInner _ =
    Sample.EverythingInner
        <$> Gen.text (Range.linear 0 32) Gen.unicode

{- | A round trip through the bytes of every message and enum, by its family
and name.
-}
roundTrips :: [(String, Property)]
roundTrips =
    [ ("other Sparse.Shade", roundTrip (genOtherSparseShade depth))
    , ("other Point", roundTrip (genOtherPoint depth))
    , ("other Empty", roundTrip (genOtherEmpty depth))
    , ("other Sparse", roundTrip (genOtherSparse depth))
    , ("sample Kind", roundTrip (genSampleKind depth))
    , ("sample Everything", roundTrip (genSampleEverything depth))
    , ("sample Choice", roundTrip (genSampleChoice depth))
    , ("sample Exact", roundTrip (genSampleExact depth))
    , ("sample Corners", roundTrip (genSampleCorners depth))
    , ("sample Scores", roundTrip (genSampleScores depth))
    , ("sample Shaded", roundTrip (genSampleShaded depth))
    , ("sample Tree", roundTrip (genSampleTree depth))
    , ("sample Everything.Inner", roundTrip (genSampleEverythingInner depth))
    ]

-- | The value reads back from its bytes.
roundTrip :: (Wire a, Eq a, Show a) => Gen a -> Property
roundTrip gen = property $ do
    value <- forAll gen
    tripping value toBytes fromBytes
