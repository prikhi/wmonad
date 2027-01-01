{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The sample family, generated from crates\/wmonad-proto\/fixture\/wmonad\/sample\/v1\/sample.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Fixture.Sample (
    Kind (..),
    Everything (..),
    Choice (..),
    Exact (..),
    Corners (..),
    Scores (..),
    Shaded (..),
    Tree (..),
    EverythingInner (..),
    frameCap,
    stateCap,
) where

import Data.ByteString (ByteString)
import Data.Int (Int32, Int64)
import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Text (Text)
import Data.Word (Word32, Word64)
import WMonad.Protocol.Fixture.Other qualified as Other
import WMonad.Protocol.Wire qualified as Wire

-- | What kind of window a record is.
type Kind :: Type
data Kind
    = -- | The kind is not known.
      KindUnspecified
    | -- | An ordinary window.
      KindNormal
    | -- | A dialog, which arrived in minor 1.
      KindDialog
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Kind where
    number KindUnspecified = 0
    number KindNormal = 1
    number KindDialog = 3

instance Wire.Since Kind where
    since KindUnspecified = 0
    since KindNormal = 0
    since KindDialog = 1

instance Wire.Wire Kind where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Kind" $ \case
        0 -> Just KindUnspecified
        1 -> Just KindNormal
        3 -> Just KindDialog
        _ -> Nothing

-- | A record with every scalar and every shape.
type Everything :: Type
data Everything = Everything
    { everythingFlag :: !Bool
    -- ^ A flag.
    , everythingSmall :: !Word32
    -- ^ A small count.
    , everythingLarge :: !Word64
    -- ^ A large count.
    , everythingSignedSmall :: !Int32
    -- ^ A small signed number.
    , everythingSignedLarge :: !Int64
    -- ^ A large signed number.
    , everythingSingle :: !Float
    -- ^ A single-precision number.
    , everythingDouble :: !Double
    -- ^ A double-precision number.
    , everythingText :: !Text
    -- ^ Some text.
    , everythingBlob :: !ByteString
    -- ^ Some bytes.
    , everythingKind :: !Kind
    -- ^ A kind.
    , everythingInner :: !EverythingInner
    -- ^ A nested record.
    , everythingPoint :: !Other.Point
    -- ^ A record from another family.
    , everythingNote :: !(Maybe Text)
    -- ^ Text that may be missing, which arrived in minor 1.
    , everythingNumbers :: ![Word32]
    -- ^ A list of numbers.
    , everythingInners :: ![EverythingInner]
    -- ^ A list of records.
    , everythingMarks :: !(Map Text Word64)
    -- ^ Marks by name.
    , everythingChoice :: !Choice
    -- ^ A choice.
    , everythingType :: !Word32
    -- ^ A field named with a Rust keyword.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Everything where
    encodeWire value =
        Wire.mapHeader (14 + Wire.present (everythingNote value) + Wire.present (everythingNumbers value) + Wire.present (everythingInners value) + Wire.present (everythingMarks value))
            <> Wire.field 1 (everythingFlag value)
            <> Wire.field 2 (everythingSmall value)
            <> Wire.field 3 (everythingLarge value)
            <> Wire.field 4 (everythingSignedSmall value)
            <> Wire.field 5 (everythingSignedLarge value)
            <> Wire.field 6 (everythingSingle value)
            <> Wire.field 7 (everythingDouble value)
            <> Wire.field 8 (everythingText value)
            <> Wire.field 9 (everythingBlob value)
            <> Wire.field 10 (everythingKind value)
            <> Wire.field 11 (everythingInner value)
            <> Wire.field 12 (everythingPoint value)
            <> Wire.optionalField 13 (everythingNote value)
            <> Wire.nonEmptyField 14 (everythingNumbers value)
            <> Wire.nonEmptyField 15 (everythingInners value)
            <> Wire.nonEmptyField 16 (everythingMarks value)
            <> Wire.field 17 (everythingChoice value)
            <> Wire.field 18 (everythingType value)
    decodeWire = do
        EverythingSlots s1 s2 s3 s4 s5 s6 s7 s8 s9 s10 s11 s12 s13 s14 s15 s16 s17 s18 <- Wire.entries (EverythingSlots Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing) $ \slots@(EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) key -> case key of
            1 -> (\value -> EverythingSlots value a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 1 a1 Wire.decodeWire
            2 -> (\value -> EverythingSlots a1 value a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 2 a2 Wire.decodeWire
            3 -> (\value -> EverythingSlots a1 a2 value a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 3 a3 Wire.decodeWire
            4 -> (\value -> EverythingSlots a1 a2 a3 value a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 4 a4 Wire.decodeWire
            5 -> (\value -> EverythingSlots a1 a2 a3 a4 value a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 5 a5 Wire.decodeWire
            6 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 value a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 6 a6 Wire.decodeWire
            7 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 value a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 7 a7 Wire.decodeWire
            8 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 value a9 a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 8 a8 Wire.decodeWire
            9 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 value a10 a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 9 a9 Wire.decodeWire
            10 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 value a11 a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 10 a10 Wire.decodeWire
            11 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 value a12 a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 11 a11 Wire.decodeWire
            12 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 value a13 a14 a15 a16 a17 a18) <$> Wire.set "Everything" 12 a12 Wire.decodeWire
            13 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 value a14 a15 a16 a17 a18) <$> Wire.set "Everything" 13 a13 Wire.decodeWire
            14 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 value a15 a16 a17 a18) <$> Wire.set "Everything" 14 a14 Wire.decodeWire
            15 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 value a16 a17 a18) <$> Wire.set "Everything" 15 a15 Wire.decodeWire
            16 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 value a17 a18) <$> Wire.set "Everything" 16 a16 Wire.decodeWire
            17 -> (\value -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 value a18) <$> Wire.set "Everything" 17 a17 Wire.decodeWire
            18 -> EverythingSlots a1 a2 a3 a4 a5 a6 a7 a8 a9 a10 a11 a12 a13 a14 a15 a16 a17 <$> Wire.set "Everything" 18 a18 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Everything" "flag" 1 s1
        v2 <- Wire.required "Everything" "small" 2 s2
        v3 <- Wire.required "Everything" "large" 3 s3
        v4 <- Wire.required "Everything" "signed_small" 4 s4
        v5 <- Wire.required "Everything" "signed_large" 5 s5
        v6 <- Wire.required "Everything" "single" 6 s6
        v7 <- Wire.required "Everything" "double" 7 s7
        v8 <- Wire.required "Everything" "text" 8 s8
        v9 <- Wire.required "Everything" "blob" 9 s9
        v10 <- Wire.required "Everything" "kind" 10 s10
        v11 <- Wire.required "Everything" "inner" 11 s11
        v12 <- Wire.required "Everything" "point" 12 s12
        v17 <- Wire.required "Everything" "choice" 17 s17
        v18 <- Wire.required "Everything" "type" 18 s18
        pure Everything{everythingFlag = v1, everythingSmall = v2, everythingLarge = v3, everythingSignedSmall = v4, everythingSignedLarge = v5, everythingSingle = v6, everythingDouble = v7, everythingText = v8, everythingBlob = v9, everythingKind = v10, everythingInner = v11, everythingPoint = v12, everythingNote = s13, everythingNumbers = Wire.orEmpty s14, everythingInners = Wire.orEmpty s15, everythingMarks = Wire.orEmpty s16, everythingChoice = v17, everythingType = v18}

-- | The fields of 'Everything' read so far, while its map is read.
type EverythingSlots :: Type
data EverythingSlots
    = EverythingSlots
        !(Maybe Bool)
        !(Maybe Word32)
        !(Maybe Word64)
        !(Maybe Int32)
        !(Maybe Int64)
        !(Maybe Float)
        !(Maybe Double)
        !(Maybe Text)
        !(Maybe ByteString)
        !(Maybe Kind)
        !(Maybe EverythingInner)
        !(Maybe Other.Point)
        !(Maybe Text)
        !(Maybe [Word32])
        !(Maybe [EverythingInner])
        !(Maybe (Map Text Word64))
        !(Maybe Choice)
        !(Maybe Word32)

instance Wire.Framed Everything where
    frameType _ = 4

-- | One of several things, a oneof alone in its message.
type Choice :: Type
data Choice
    = -- | A number.
      ChoiceNumber !Word32
    | -- | A nested record, which the Rust codec holds in a box.
      ChoiceInner !EverythingInner
    | -- | A point from another family.
      ChoicePoint !Other.Point
    | -- | A word, from the newer minor.
      ChoiceWord !Text
    deriving stock (Eq, Show)

instance Wire.Wire Choice where
    encodeWire (ChoiceNumber value) = Wire.variant 1 value
    encodeWire (ChoiceInner value) = Wire.variant 2 value
    encodeWire (ChoicePoint value) = Wire.variant 3 value
    encodeWire (ChoiceWord value) = Wire.variant 4 value
    decodeWire = Wire.union "Choice" $ \case
        1 -> Just (ChoiceNumber <$> Wire.decodeWire)
        2 -> Just (ChoiceInner <$> Wire.decodeWire)
        3 -> Just (ChoicePoint <$> Wire.decodeWire)
        4 -> Just (ChoiceWord <$> Wire.decodeWire)
        _ -> Nothing

instance Wire.Since Choice where
    since (ChoiceNumber _) = 0
    since (ChoiceInner _) = 0
    since (ChoicePoint _) = 0
    since (ChoiceWord _) = 1

-- | A record without floats, so it derives \`Eq\`.
type Exact :: Type
newtype Exact = Exact
    { exactCount :: Word32
    -- ^ A count.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Exact where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (exactCount value)
    decodeWire = do
        ExactSlots s1 <- Wire.entries (ExactSlots Nothing) $ \slots@(ExactSlots a1) key -> case key of
            1 -> ExactSlots <$> Wire.set "Exact" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Exact" "count" 1 s1
        pure Exact{exactCount = v1}

-- | The fields of 'Exact' read so far, while its map is read.
type ExactSlots :: Type
newtype ExactSlots
    = ExactSlots
        (Maybe Word32)

{- | A record that holds another record twice, once optional, so it derives
\`Copy\` as that record does.
-}
type Corners :: Type
data Corners = Corners
    { cornersFirst :: !Exact
    -- ^ The first corner.
    , cornersSecond :: !(Maybe Exact)
    -- ^ The second corner, when there is one.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Corners where
    encodeWire value =
        Wire.mapHeader (1 + Wire.present (cornersSecond value))
            <> Wire.field 1 (cornersFirst value)
            <> Wire.optionalField 2 (cornersSecond value)
    decodeWire = do
        CornersSlots s1 s2 <- Wire.entries (CornersSlots Nothing Nothing) $ \slots@(CornersSlots a1 a2) key -> case key of
            1 -> (\value -> CornersSlots value a2) <$> Wire.set "Corners" 1 a1 Wire.decodeWire
            2 -> CornersSlots a1 <$> Wire.set "Corners" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Corners" "first" 1 s1
        pure Corners{cornersFirst = v1, cornersSecond = s2}

-- | The fields of 'Corners' read so far, while its map is read.
type CornersSlots :: Type
data CornersSlots
    = CornersSlots
        !(Maybe Exact)
        !(Maybe Exact)

-- | A map of floats, so it cannot derive \`Eq\`.
type Scores :: Type
newtype Scores = Scores
    { scoresScores :: Map Text Double
    -- ^ Scores by name.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Scores where
    encodeWire value =
        Wire.mapHeader (Wire.present (scoresScores value))
            <> Wire.nonEmptyField 1 (scoresScores value)
    decodeWire = do
        ScoresSlots s1 <- Wire.entries (ScoresSlots Nothing) $ \slots@(ScoresSlots a1) key -> case key of
            1 -> ScoresSlots <$> Wire.set "Scores" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        pure Scores{scoresScores = Wire.orEmpty s1}

-- | The fields of 'Scores' read so far, while its map is read.
type ScoresSlots :: Type
newtype ScoresSlots
    = ScoresSlots
        (Maybe (Map Text Double))

-- | A record that holds an enum of another family.
type Shaded :: Type
newtype Shaded = Shaded
    { shadedShade :: Other.SparseShade
    -- ^ The shade.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Shaded where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (shadedShade value)
    decodeWire = do
        ShadedSlots s1 <- Wire.entries (ShadedSlots Nothing) $ \slots@(ShadedSlots a1) key -> case key of
            1 -> ShadedSlots <$> Wire.set "Shaded" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Shaded" "shade" 1 s1
        pure Shaded{shadedShade = v1}

-- | The fields of 'Shaded' read so far, while its map is read.
type ShadedSlots :: Type
newtype ShadedSlots
    = ShadedSlots
        (Maybe Other.SparseShade)

{- | A record that holds itself through a list and a map, so its strategy and
generator must stop at a depth.
-}
type Tree :: Type
data Tree = Tree
    { treeLabel :: !Text
    -- ^ The node\'s label.
    , treeChildren :: ![Tree]
    -- ^ The nodes below it.
    , treeNamed :: !(Map Text Tree)
    -- ^ Nodes below it, by name.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Tree where
    encodeWire value =
        Wire.mapHeader (1 + Wire.present (treeChildren value) + Wire.present (treeNamed value))
            <> Wire.field 1 (treeLabel value)
            <> Wire.nonEmptyField 2 (treeChildren value)
            <> Wire.nonEmptyField 3 (treeNamed value)
    decodeWire = do
        TreeSlots s1 s2 s3 <- Wire.entries (TreeSlots Nothing Nothing Nothing) $ \slots@(TreeSlots a1 a2 a3) key -> case key of
            1 -> (\value -> TreeSlots value a2 a3) <$> Wire.set "Tree" 1 a1 Wire.decodeWire
            2 -> (\value -> TreeSlots a1 value a3) <$> Wire.set "Tree" 2 a2 Wire.decodeWire
            3 -> TreeSlots a1 a2 <$> Wire.set "Tree" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Tree" "label" 1 s1
        pure Tree{treeLabel = v1, treeChildren = Wire.orEmpty s2, treeNamed = Wire.orEmpty s3}

-- | The fields of 'Tree' read so far, while its map is read.
type TreeSlots :: Type
data TreeSlots
    = TreeSlots
        !(Maybe Text)
        !(Maybe [Tree])
        !(Maybe (Map Text Tree))

-- | A record inside another.
type EverythingInner :: Type
newtype EverythingInner = EverythingInner
    { everythingInnerName :: Text
    -- ^ Its name.
    }
    deriving stock (Eq, Show)

instance Wire.Wire EverythingInner where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (everythingInnerName value)
    decodeWire = do
        EverythingInnerSlots s1 <- Wire.entries (EverythingInnerSlots Nothing) $ \slots@(EverythingInnerSlots a1) key -> case key of
            1 -> EverythingInnerSlots <$> Wire.set "Everything.Inner" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Everything.Inner" "name" 1 s1
        pure EverythingInner{everythingInnerName = v1}

-- | The fields of 'EverythingInner' read so far, while its map is read.
type EverythingInnerSlots :: Type
newtype EverythingInnerSlots
    = EverythingInnerSlots
        (Maybe Text)

{- | The most bytes a frame's body may hold under this protocol major, in
both directions (ADR 0034).
-}
frameCap :: Word32
frameCap = 1048576

{- | The most bytes the WM's saved state may hold under this protocol
major (docs/architecture.md section 4.4).
-}
stateCap :: Word32
stateCap = 262144
