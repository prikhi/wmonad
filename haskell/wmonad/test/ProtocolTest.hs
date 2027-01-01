{-# LANGUAGE OverloadedStrings #-}

{- | The generated codecs, through the fixture schema: every construct the
generator writes, against hand-written CBOR bytes. The Rust codecs' tests
in @crates/wmonad-proto/src/tests.rs@ hold the same values to the same bytes.
-}
module ProtocolTest (tests) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Int (Int32)
import Data.List (findIndex, isPrefixOf, tails)
import Data.Map.Strict qualified as Map
import Data.Proxy (Proxy (Proxy))
import Data.Text qualified as Text
import Data.Word (Word32, Word8)
import GHC.Stack (HasCallStack)
import Hedgehog (Property, cover, forAll, property)
import Test.Assert (assertJust, assertMatch_, assertPredicate, matching, satisfying, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Protocol.Fixture.Other
import WMonad.Protocol.Fixture.Sample
import WMonad.Protocol.Fixture.Version qualified as Version
import WMonad.Protocol.Gen.Fixture qualified as Fixture
import WMonad.Protocol.Gen.Generated qualified as Generated
import WMonad.Protocol.Generated.Log (
    Level (..),
    LogBatch (..),
    LogDirective (..),
    LogField (..),
    LogFilterSet (..),
    LogLocation (..),
    LogRecord (..),
    LogValue (..),
    Threshold (..),
 )
import WMonad.Protocol.Generated.Session (Clock (..), ClockChanged (..), Command (..), Event (..), Hello (..), HelloAck (..), HelloRefused (..), HelloVersion (..), ManageFinish (..), ManageStart (..))
import WMonad.Protocol.Generated.Windows (Closed (..), Raise (..))
import WMonad.Protocol.Wire (DecodeError (..), Framed (frameType), Problem (..), Since (since), Wire, fromBytes, toBytes)
import WMonad.Test (unhex)
import WMonad.Test.Bytes (hex)

tests :: TestTree
tests =
    testGroup
        "Protocol"
        [ testCase "the hello messages write their frozen bytes" frozenHello
        , testCase "the hello messages are frame types 1 to 3" helloTypes
        , testCase "a cycle writes its events and commands as oneofs" cycleBytes
        , testCase "a log filter and a batch write their bytes" logBytes
        , testCase "a framed message has its type and the schema its cap" framed
        , testCase "the schema defines its version, as in the Rust codecs" schemaVersion
        , testCase "a union variant's since is the minor it arrived in" variantSince
        , testCase "an enum value's since is the minor it arrived in" valueSince
        , testCase "a record with every shape round-trips" everyShape
        , testCase "a record with every shape writes the bytes the Rust codecs write" sharedBytes
        , testCase "a record is a map with integer keys" integerKeys
        , testCase "absent optional fields and empty lists are left out" leftOut
        , testCase "a reader skips keys it does not know" skipsUnknown
        , testCase "a map without a length reads the same" indefiniteMap
        , testCase "a missing or doubled key is refused" missingOrDoubled
        , testCase "a value of the wrong type is refused" wrongType
        , testCase "bytes after the message are refused" trailing
        , testCase "an enum value the schema does not name is refused" unknownValue
        , testCase "a oneof is a map of one key" oneKey
        , testCase "a variant the schema does not name is refused" unknownVariant
        , testCase "a oneof without exactly one key is refused" notOneVariant
        , testCase "a map that gives one key twice is refused" mapKeyTwice
        , testGroup "every message round-trips" [testProperty name check | (name, check) <- Generated.roundTrips <> Fixture.roundTrips]
        , testCase "a map of floats round-trips" floatMap
        , testProperty "the generated tree generator nests" treeNests
        , testCase "values at each width write the bytes the Rust codecs write" eachWidth
        , testCase "text and bytes without a length read as their chunks" chunks
        , testCase "integers and floats of another width are refused" otherWidths
        ]

bytes :: [Word8] -> ByteString
bytes = ByteString.pack

everything :: Everything
everything =
    Everything
        { everythingFlag = True
        , everythingSmall = 7
        , everythingLarge = maxBound
        , everythingSignedSmall = -3
        , everythingSignedLarge = minBound
        , everythingSingle = 1.5
        , everythingDouble = -0.25
        , everythingText = "héllo"
        , everythingBlob = bytes [0, 1, 255]
        , everythingKind = KindDialog
        , everythingInner = EverythingInner{everythingInnerName = "in"}
        , everythingPoint = Point{pointX = -1, pointY = 2}
        , everythingNote = Just "n"
        , everythingNumbers = [1, 2, 3]
        , everythingInners = [EverythingInner{everythingInnerName = "a"}]
        , everythingMarks = Map.fromList [("m", 9)]
        , everythingChoice = ChoicePoint Point{pointX = 3, pointY = 4}
        , everythingType = 5
        }

everyShape :: Assertion
everyShape = fromBytes (toBytes everything) @?= Right everything

{- | The bytes the Rust test @a_record_with_every_shape_writes_the_bytes_haskell_writes@
holds the same value to, each item checked by hand against RFC 8949.
-}
sharedBytes :: Assertion
sharedBytes = do
    hex (toBytes everything) @?= everythingHex
    fromBytes (unhex everythingHex) @?= Right everything

-- | The bytes of 'everything', as the Rust test holds them.
everythingHex :: String
everythingHex =
    mconcat
        [ "b2"
        , "01f5"
        , "0207"
        , "031bffffffffffffffff"
        , "0422"
        , "053b7fffffffffffffff"
        , "06fa3fc00000"
        , "07fbbfd0000000000000"
        , "086668c3a96c6c6f"
        , "09430001ff"
        , "0a03"
        , "0b"
        , "a10162696e"
        , "0ca201200202"
        , "0d616e"
        , "0e83010203"
        , "0f81a1016161"
        , "10a1616d09"
        , "11a103a201030204"
        , "1205"
        ]

integerKeys :: Assertion
integerKeys = do
    -- {1: 5}
    toBytes (Exact 5) @?= bytes [0xa1, 0x01, 0x05]
    -- {1: -1, 2: 2}
    toBytes Point{pointX = -1, pointY = 2} @?= bytes [0xa2, 0x01, 0x20, 0x02, 0x02]

leftOut :: Assertion
leftOut = do
    let sparse = everything{everythingNote = Nothing, everythingNumbers = [], everythingInners = [], everythingMarks = Map.empty}
    -- 18 fields when all are present, 14 without the four.
    ByteString.take 1 (toBytes everything) @?= bytes [0xa0 + 18]
    ByteString.take 1 (toBytes sparse) @?= bytes [0xa0 + 14]
    fromBytes (toBytes sparse) @?= Right sparse

{- | The bytes of the frozen hello (ADR 0034), as the Rust test
@bytes.rs@ holds them. They never change.
-}
frozenHello :: Assertion
frozenHello = do
    let version = HelloVersion{helloVersionMajor = 1, helloVersionMaxMinor = 3}
    same (Hello{helloVersions = [version], helloBuild = Just "b"}) "a20181a201010203026162"
    same (Hello{helloVersions = [version], helloBuild = Nothing}) "a10181a201010203"
    same (HelloAck{helloAckMajor = 1, helloAckMinor = 3}) "a201010203"
    same (HelloRefused{helloRefusedReason = "no"}) "a101626e6f"

-- | The message writes these bytes and reads back from them.
same :: (HasCallStack, Wire a, Eq a, Show a) => a -> String -> Assertion
same message expected = do
    hex (toBytes message) @?= expected
    fromBytes (unhex expected) @?= Right message

-- | A cycle's bytes, as the Rust test @bytes.rs@ holds them.
cycleBytes :: Assertion
cycleBytes = do
    same (ManageStart{manageStartSeq = 7, manageStartNow = 1000, manageStartEvents = [EventWindowClosed (Closed 5)], manageStartSavedState = Nothing, manageStartPointer = Nothing}) "a30107021903e80381a103a10105"
    same
        ManageStart
            { manageStartSeq = 8
            , manageStartNow = 2000
            , manageStartEvents = [EventClockChanged ClockChanged{clockChangedClock = Clock{clockMonotonic = 2000, clockUnix = 1766000000000}}]
            , manageStartSavedState = Nothing
            , manageStartPointer = Nothing
            }
        "a30108021907d00381a104a101a2011907d0021b0000019b2dcd7c00"
    same (ManageFinish{manageFinishSeq = 7, manageFinishCommands = [CommandRaise (Raise 5)], manageFinishSavedState = Nothing}) "a201070281a103a10105"

-- | The log family's bytes, as the Rust test @bytes.rs@ holds them.
logBytes :: Assertion
logBytes = do
    same
        LogFilterSet
            { logFilterSetFilterGeneration = 2
            , logFilterSetDefault = ThresholdInfo
            , logFilterSetDirectives = [LogDirective{logDirectiveTarget = "wm.layout", logDirectiveThreshold = ThresholdDebug}]
            }
        "a3010202030381a20169776d2e6c61796f75740204"
    same
        LogBatch
            { logBatchRecords =
                [ LogRecord
                    { logRecordLevel = LevelWarn
                    , logRecordTarget = "wm"
                    , logRecordMessage = "m"
                    , logRecordFields = [LogField{logFieldName = "n", logFieldValue = LogValueUint 5}]
                    , logRecordEvent = Just 7
                    , logRecordWindows = [3]
                    , logRecordLocation = Just LogLocation{logLocationFile = "f", logLocationLine = 9}
                    }
                ]
            , logBatchDropped = 0
            , logBatchFilterGeneration = 2
            }
        "a30181a701010262776d03616d0481a201616e02a10305050706810307a2016166020902000302"

helloTypes :: Assertion
helloTypes =
    [frameType (Proxy @Hello), frameType (Proxy @HelloAck), frameType (Proxy @HelloRefused)] @?= [1, 2, 3]

framed :: Assertion
framed = do
    frameType (Proxy @Everything) @?= 4
    frameCap @?= 1048576
    stateCap @?= 262144

-- | The fixture's families end v1, and its newest elements carry since 1.
schemaVersion :: Assertion
schemaVersion = (Version.major, Version.minor) @?= (1, 1)

-- | The fixture's `Choice.word` arrived in minor 1, and `number` in 0.
variantSince :: Assertion
variantSince = do
    since (ChoiceWord "w") @?= 1
    since (ChoiceNumber 4) @?= 0

-- | The fixture's `KIND_DIALOG` arrived in minor 1, and `KIND_NORMAL` in 0.
valueSince :: Assertion
valueSince = map since [KindUnspecified, KindNormal, KindDialog] @?= [0, 0, 1]

skipsUnknown :: Assertion
skipsUnknown =
    -- {1: 5, 99: "x"}
    fromBytes (bytes [0xa2, 0x01, 0x05, 0x18, 0x63, 0x61, 0x78]) @?= Right (Exact 5)

indefiniteMap :: Assertion
indefiniteMap =
    -- {_ 1: 5}
    fromBytes (bytes [0xbf, 0x01, 0x05, 0xff]) @?= Right (Exact 5)

missingOrDoubled :: Assertion
missingOrDoubled = do
    fromBytes @Exact (bytes [0xa0]) @?= Left (Refused "Exact" (Missing "count" 1))
    fromBytes @Exact (bytes [0xa2, 0x01, 0x05, 0x01, 0x06]) @?= Left (Refused "Exact" (Duplicate 1))

wrongType :: Assertion
wrongType =
    -- {1: "x"}
    notCbor (fromBytes @Exact (bytes [0xa1, 0x01, 0x61, 0x78]))

-- | The bytes are refused as not the CBOR that the schema asks for.
notCbor :: (HasCallStack, Show a) => Either DecodeError a -> Assertion
notCbor =
    assertMatch_ "the decoded bytes" $ matching "a NotCbor refusal" $ \case
        Left (NotCbor _ _) -> Just ()
        _ -> Nothing

trailing :: Assertion
trailing = fromBytes @Exact (bytes [0xa1, 0x01, 0x05, 0x00, 0x00]) @?= Left (Trailing 2)

unknownValue :: Assertion
unknownValue = do
    let normal = everything{everythingKind = KindNormal}
        written = toBytes normal
    -- Positive control: the bytes as written decode.
    fromBytes written @?= Right normal
    -- Kind is key 10 and Normal is 1; 7 is a value Kind does not have.
    let (before, after) = ByteString.breakSubstring (bytes [0x0a, 0x01]) written
        changed = before <> bytes [0x0a, 0x07] <> ByteString.drop 2 after
    assertPredicate "the bytes from the kind's key on" (satisfying "at least one byte" (not . ByteString.null)) after
    fromBytes @Everything changed @?= Left (Refused "Kind" (UnknownValue 7))

oneKey :: Assertion
oneKey = do
    -- {1: 4}
    toBytes (ChoiceNumber 4) @?= bytes [0xa1, 0x01, 0x04]
    fromBytes (bytes [0xa1, 0x01, 0x04]) @?= Right (ChoiceNumber 4)
    -- {_ 1: 4}
    fromBytes (bytes [0xbf, 0x01, 0x04, 0xff]) @?= Right (ChoiceNumber 4)

unknownVariant :: Assertion
unknownVariant =
    -- {9: [1, 2]}
    fromBytes @Choice (bytes [0xa1, 0x09, 0x82, 0x01, 0x02]) @?= Left (Refused "Choice" (UnknownVariant 9))

notOneVariant :: Assertion
notOneVariant = do
    let notOne :: Int -> Either DecodeError Choice
        notOne found = Left (Refused "Choice" (NotOneVariant found))
    fromBytes @Choice (bytes [0xa0]) @?= notOne 0
    fromBytes @Choice (bytes [0xa2, 0x01, 0x04, 0x01, 0x05]) @?= notOne 2
    fromBytes @Choice (bytes [0xbf, 0xff]) @?= notOne 0
    fromBytes @Choice (bytes [0xbf, 0x01, 0x04, 0x01, 0x05, 0xff]) @?= notOne 2

mapKeyTwice :: Assertion
mapKeyTwice = do
    -- Positive control: {1: {"a": 1.0}} reads.
    let one = bytes [0xa1, 0x01, 0xa1, 0x61, 0x61, 0xfb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0]
    fromBytes one @?= Right Scores{scoresScores = Map.fromList [("a", 1)]}
    -- {1: {"a": 1.0, "a": 1.0}}
    let twice = bytes [0xa1, 0x01, 0xa2, 0x61, 0x61, 0xfb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0, 0x61, 0x61, 0xfb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 0]
    fromBytes @Scores twice @?= Left MapKeyTwice

{- | The generated generators nest: a @Tree@ often reaches a grandchild,
through a list or a map, so the round trips see more than empty lists.
-}
treeNests :: Property
treeNests = property $ do
    tree <- forAll (Fixture.genSampleTree Fixture.depth)
    let below t = treeChildren t <> Map.elems (treeNamed t)
    cover 10 "a grandchild" (not (all (null . below) (below tree)))

floatMap :: Assertion
floatMap = do
    let value = Scores{scoresScores = Map.fromList [("a", 0.5), ("b", -2)]}
    fromBytes (toBytes value) @?= Right value

{- | Each width of an integer's head, at its edges, and the other new
constructs of the fixture. The Rust test
@values_at_each_width_write_the_bytes_haskell_writes@ holds the same
values to the same bytes.
-}
eachWidth :: Assertion
eachWidth = do
    let counts :: [(Word32, String)]
        counts =
            [ (23, "a10117")
            , (24, "a1011818")
            , (255, "a10118ff")
            , (256, "a101190100")
            , (65535, "a10119ffff")
            , (65536, "a1011a00010000")
            , (maxBound, "a1011affffffff")
            ]
    for_ counts $ \(count, written) -> do
        hex (toBytes (Exact count)) @?= written
        fromBytes (unhex written) @?= Right (Exact count)
    let xs :: [(Int32, String)]
        xs =
            [ (-24, "a201370200")
            , (-25, "a20138180200")
            , (minBound, "a2013a7fffffff0200")
            , (maxBound, "a2011a7fffffff0200")
            ]
    for_ xs $ \(x, written) -> do
        hex (toBytes Point{pointX = x, pointY = 0}) @?= written
        fromBytes (unhex written) @?= Right Point{pointX = x, pointY = 0}
    let sparse = Sparse{sparseShade = Just SparseShadeDark, sparseData = Just (bytes [1]), sparseTags = [], sparseFar = Just 24}
        emptySparse = Sparse{sparseShade = Nothing, sparseData = Nothing, sparseTags = [], sparseFar = Nothing}
    hex (toBytes EverythingInner{everythingInnerName = Text.replicate 24 "a"}) @?= "a1017818" <> concat (replicate 24 "61")
    hex (toBytes Empty) @?= "a0"
    hex (toBytes emptySparse) @?= "a0"
    hex (toBytes sparse) @?= "a3010102410118181818"
    hex (toBytes Shaded{shadedShade = SparseShadeDark}) @?= "a10101"
    fromBytes (unhex "a3010102410118181818") @?= Right sparse
    fromBytes (unhex "a0") @?= Right emptySparse
    fromBytes (unhex "a0") @?= Right Empty

{- | Text and bytes without a length, as chunks with one. The Rust test
@text_and_bytes_without_a_length_read_as_their_chunks@ reads the same
bytes the same way.
-}
chunks :: Assertion
chunks = do
    -- {1: (_ "a", "b")}
    fromBytes (unhex "a1017f61616162ff") @?= Right EverythingInner{everythingInnerName = "ab"}
    -- {2: (_ h'01', h'02')}
    fmap sparseData (fromBytes (unhex "a1025f41014102ff")) @?= Right (Just (bytes [1, 2]))

{- | The widths the schema's types do not allow. The Rust test
@integers_and_floats_of_another_width_are_refused@ refuses the same bytes.
-}
otherWidths :: Assertion
otherWidths = do
    let replaced :: (HasCallStack) => String -> String -> IO String
        replaced old new = do
            at <- withDetail old (assertJust "the place of the old digits in the bytes" (findIndex (old `isPrefixOf`) (tails everythingHex)))
            pure (take at everythingHex <> new <> drop (at + length old) everythingHex)
    -- Positive control: the bytes as written decode.
    fromBytes (unhex everythingHex) @?= Right everything
    -- {1: 5}, the count in eight bytes.
    notCbor (fromBytes @Exact (unhex "a1011b0000000000000005"))
    -- {1: -5, 2: 0}, x in eight bytes.
    notCbor (fromBytes @Point (unhex "a2013b00000000000000040200"))
    -- The single as a half-precision 1.5.
    halfSingle <- replaced "06fa3fc00000" "06f93e00"
    notCbor (fromBytes @Everything (unhex halfSingle))
    -- The double as a single-precision -0.25.
    singleDouble <- replaced "07fbbfd0000000000000" "07fabe800000"
    notCbor (fromBytes @Everything (unhex singleDouble))
