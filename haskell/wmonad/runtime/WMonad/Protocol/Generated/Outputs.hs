{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The outputs family, generated from protocol\/wmonad\/outputs\/v1\/outputs.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Outputs (
    Rect (..),
    Connected (..),
) where

import Data.Int (Int32)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word32)
import WMonad.Protocol.Wire qualified as Wire

-- | A rectangle in physical pixels.
type Rect :: Type
data Rect = Rect
    { rectX :: !Int32
    -- ^ The left edge.
    , rectY :: !Int32
    -- ^ The top edge.
    , rectWidth :: !Word32
    -- ^ The width.
    , rectHeight :: !Word32
    -- ^ The height.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Rect where
    encodeWire value =
        Wire.mapHeader 4
            <> Wire.field 1 (rectX value)
            <> Wire.field 2 (rectY value)
            <> Wire.field 3 (rectWidth value)
            <> Wire.field 4 (rectHeight value)
    decodeWire = do
        RectSlots s1 s2 s3 s4 <- Wire.entries (RectSlots Nothing Nothing Nothing Nothing) $ \slots@(RectSlots a1 a2 a3 a4) key -> case key of
            1 -> (\value -> RectSlots value a2 a3 a4) <$> Wire.set "Rect" 1 a1 Wire.decodeWire
            2 -> (\value -> RectSlots a1 value a3 a4) <$> Wire.set "Rect" 2 a2 Wire.decodeWire
            3 -> (\value -> RectSlots a1 a2 value a4) <$> Wire.set "Rect" 3 a3 Wire.decodeWire
            4 -> RectSlots a1 a2 a3 <$> Wire.set "Rect" 4 a4 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Rect" "x" 1 s1
        v2 <- Wire.required "Rect" "y" 2 s2
        v3 <- Wire.required "Rect" "width" 3 s3
        v4 <- Wire.required "Rect" "height" 4 s4
        pure Rect{rectX = v1, rectY = v2, rectWidth = v3, rectHeight = v4}

-- | The fields of 'Rect' read so far, while its map is read.
type RectSlots :: Type
data RectSlots
    = RectSlots
        !(Maybe Int32)
        !(Maybe Int32)
        !(Maybe Word32)
        !(Maybe Word32)

-- | An output was connected, or a connected output changed its rectangle.
type Connected :: Type
data Connected = Connected
    { connectedOutput :: !Text
    -- ^ The output\'s connector name, such as \`DP-1\`.
    , connectedRect :: !Rect
    -- ^ Where the output sits in the layout of all outputs.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Connected where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (connectedOutput value)
            <> Wire.field 2 (connectedRect value)
    decodeWire = do
        ConnectedSlots s1 s2 <- Wire.entries (ConnectedSlots Nothing Nothing) $ \slots@(ConnectedSlots a1 a2) key -> case key of
            1 -> (\value -> ConnectedSlots value a2) <$> Wire.set "Connected" 1 a1 Wire.decodeWire
            2 -> ConnectedSlots a1 <$> Wire.set "Connected" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Connected" "output" 1 s1
        v2 <- Wire.required "Connected" "rect" 2 s2
        pure Connected{connectedOutput = v1, connectedRect = v2}

-- | The fields of 'Connected' read so far, while its map is read.
type ConnectedSlots :: Type
data ConnectedSlots
    = ConnectedSlots
        !(Maybe Text)
        !(Maybe Rect)
