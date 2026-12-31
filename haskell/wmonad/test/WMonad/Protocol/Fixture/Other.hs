{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The other family, generated from crates\/wmonad-proto\/fixture\/wmonad\/other\/v1\/other.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Fixture.Other (
    SparseShade (..),
    Point (..),
    Empty (..),
    Sparse (..),
) where

import Data.ByteString (ByteString)
import Data.Int (Int32)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word32)
import WMonad.Protocol.Wire qualified as Wire

-- | A shade of a record, an enum inside a message.
type SparseShade :: Type
data SparseShade
    = -- | No shade is known.
      SparseShadeUnspecified
    | -- | A dark shade.
      SparseShadeDark
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered SparseShade where
    number SparseShadeUnspecified = 0
    number SparseShadeDark = 1

instance Wire.Since SparseShade where
    since SparseShadeUnspecified = 0
    since SparseShadeDark = 0

instance Wire.Wire SparseShade where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Sparse.Shade" $ \case
        0 -> Just SparseShadeUnspecified
        1 -> Just SparseShadeDark
        _ -> Nothing

-- | A point, from another family.
type Point :: Type
data Point = Point
    { pointX :: !Int32
    -- ^ Across.
    , pointY :: !Int32
    -- ^ Down.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Point where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (pointX value)
            <> Wire.field 2 (pointY value)
    decodeWire = do
        PointSlots s1 s2 <- Wire.entries (PointSlots Nothing Nothing) $ \slots@(PointSlots a1 a2) key -> case key of
            1 -> (\value -> PointSlots value a2) <$> Wire.set "Point" 1 a1 Wire.decodeWire
            2 -> PointSlots a1 <$> Wire.set "Point" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Point" "x" 1 s1
        v2 <- Wire.required "Point" "y" 2 s2
        pure Point{pointX = v1, pointY = v2}

-- | The fields of 'Point' read so far, while its map is read.
type PointSlots :: Type
data PointSlots
    = PointSlots
        !(Maybe Int32)
        !(Maybe Int32)

-- | A record with no fields.
type Empty :: Type
data Empty = Empty
    deriving stock (Eq, Show)

instance Wire.Wire Empty where
    encodeWire _ =
        Wire.mapHeader 0
    decodeWire = Empty <$ Wire.entries () (\() _ -> Wire.skip)

-- | A record whose fields may all be left out.
type Sparse :: Type
data Sparse = Sparse
    { sparseShade :: !(Maybe SparseShade)
    -- ^ A shade, which may be missing.
    , sparseData :: !(Maybe ByteString)
    -- ^ Some bytes, which may be missing; named with a Haskell keyword.
    , sparseTags :: ![Text]
    -- ^ Some tags.
    , sparseFar :: !(Maybe Word32)
    -- ^ A count under a key of two bytes.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Sparse where
    encodeWire value =
        Wire.mapHeader (Wire.present (sparseShade value) + Wire.present (sparseData value) + Wire.present (sparseTags value) + Wire.present (sparseFar value))
            <> Wire.optionalField 1 (sparseShade value)
            <> Wire.optionalField 2 (sparseData value)
            <> Wire.nonEmptyField 3 (sparseTags value)
            <> Wire.optionalField 24 (sparseFar value)
    decodeWire = do
        SparseSlots s1 s2 s3 s4 <- Wire.entries (SparseSlots Nothing Nothing Nothing Nothing) $ \slots@(SparseSlots a1 a2 a3 a4) key -> case key of
            1 -> (\value -> SparseSlots value a2 a3 a4) <$> Wire.set "Sparse" 1 a1 Wire.decodeWire
            2 -> (\value -> SparseSlots a1 value a3 a4) <$> Wire.set "Sparse" 2 a2 Wire.decodeWire
            3 -> (\value -> SparseSlots a1 a2 value a4) <$> Wire.set "Sparse" 3 a3 Wire.decodeWire
            24 -> SparseSlots a1 a2 a3 <$> Wire.set "Sparse" 24 a4 Wire.decodeWire
            _ -> slots <$ Wire.skip
        pure Sparse{sparseShade = s1, sparseData = s2, sparseTags = Wire.orEmpty s3, sparseFar = s4}

-- | The fields of 'Sparse' read so far, while its map is read.
type SparseSlots :: Type
data SparseSlots
    = SparseSlots
        !(Maybe SparseShade)
        !(Maybe ByteString)
        !(Maybe [Text])
        !(Maybe Word32)
