{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The input family, generated from protocol\/wmonad\/input\/v1\/input.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Input (
    Point (..),
    Entered (..),
    Clicked (..),
    OutputEntered (..),
    OutputClicked (..),
    Focus (..),
    WarpPointer (..),
) where

import Data.Int (Int32)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word64)
import WMonad.Protocol.Wire qualified as Wire

{- | A point in the layout of all outputs, in the pixels of an output\'s
rectangle.
-}
type Point :: Type
data Point = Point
    { pointX :: !Int32
    -- ^ The distance from the left edge of the layout.
    , pointY :: !Int32
    -- ^ The distance from the top edge of the layout.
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

{- | The user moved the pointer into a window. A warp that puts the pointer in
a window, or a window that moves under a still pointer, is not an enter.
-}
type Entered :: Type
newtype Entered = Entered
    { enteredWindow :: Word64
    -- ^ The window\'s id.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Entered where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (enteredWindow value)
    decodeWire = do
        EnteredSlots s1 <- Wire.entries (EnteredSlots Nothing) $ \slots@(EnteredSlots a1) key -> case key of
            1 -> EnteredSlots <$> Wire.set "Entered" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Entered" "window" 1 s1
        pure Entered{enteredWindow = v1}

-- | The fields of 'Entered' read so far, while its map is read.
type EnteredSlots :: Type
newtype EnteredSlots
    = EnteredSlots
        (Maybe Word64)

-- | The user pressed a pointer button on a window.
type Clicked :: Type
newtype Clicked = Clicked
    { clickedWindow :: Word64
    -- ^ The window\'s id.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Clicked where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (clickedWindow value)
    decodeWire = do
        ClickedSlots s1 <- Wire.entries (ClickedSlots Nothing) $ \slots@(ClickedSlots a1) key -> case key of
            1 -> ClickedSlots <$> Wire.set "Clicked" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Clicked" "window" 1 s1
        pure Clicked{clickedWindow = v1}

-- | The fields of 'Clicked' read so far, while its map is read.
type ClickedSlots :: Type
newtype ClickedSlots
    = ClickedSlots
        (Maybe Word64)

{- | The user moved the pointer onto a part of an output where no window is.

A warp that puts the pointer there, a window that closes or moves away
from under a still pointer, and a move with a button held are not an
enter, and neither is a move within that part of the same output.
-}
type OutputEntered :: Type
newtype OutputEntered = OutputEntered
    { outputEnteredOutput :: Text
    -- ^ The output\'s connector name, as \`Connected\` gives it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire OutputEntered where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (outputEnteredOutput value)
    decodeWire = do
        OutputEnteredSlots s1 <- Wire.entries (OutputEnteredSlots Nothing) $ \slots@(OutputEnteredSlots a1) key -> case key of
            1 -> OutputEnteredSlots <$> Wire.set "OutputEntered" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "OutputEntered" "output" 1 s1
        pure OutputEntered{outputEnteredOutput = v1}

-- | The fields of 'OutputEntered' read so far, while its map is read.
type OutputEnteredSlots :: Type
newtype OutputEnteredSlots
    = OutputEnteredSlots
        (Maybe Text)

{- | The user pressed a pointer button on a part of an output where no window
is.
-}
type OutputClicked :: Type
newtype OutputClicked = OutputClicked
    { outputClickedOutput :: Text
    -- ^ The output\'s connector name, as \`Connected\` gives it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire OutputClicked where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (outputClickedOutput value)
    decodeWire = do
        OutputClickedSlots s1 <- Wire.entries (OutputClickedSlots Nothing) $ \slots@(OutputClickedSlots a1) key -> case key of
            1 -> OutputClickedSlots <$> Wire.set "OutputClicked" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "OutputClicked" "output" 1 s1
        pure OutputClicked{outputClickedOutput = v1}

-- | The fields of 'OutputClicked' read so far, while its map is read.
type OutputClickedSlots :: Type
newtype OutputClickedSlots
    = OutputClickedSlots
        (Maybe Text)

{- | Give the keyboard to a window, or to no window, and say what a click on
another window does.
-}
type Focus :: Type
data Focus = Focus
    { focusWindow :: !(Maybe Word64)
    -- ^ The window that gets the keyboard. When it is absent, no window gets it.
    , focusClickJustFocuses :: !Bool
    {- ^ Whether a button press on a window other than \`window\` stays from that
    window\'s program, and the release of that button too, so the click only
    reaches the WM.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire Focus where
    encodeWire value =
        Wire.mapHeader (1 + Wire.present (focusWindow value))
            <> Wire.optionalField 1 (focusWindow value)
            <> Wire.field 2 (focusClickJustFocuses value)
    decodeWire = do
        FocusSlots s1 s2 <- Wire.entries (FocusSlots Nothing Nothing) $ \slots@(FocusSlots a1 a2) key -> case key of
            1 -> (\value -> FocusSlots value a2) <$> Wire.set "Focus" 1 a1 Wire.decodeWire
            2 -> FocusSlots a1 <$> Wire.set "Focus" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v2 <- Wire.required "Focus" "click_just_focuses" 2 s2
        pure Focus{focusWindow = s1, focusClickJustFocuses = v2}

-- | The fields of 'Focus' read so far, while its map is read.
type FocusSlots :: Type
data FocusSlots
    = FocusSlots
        !(Maybe Word64)
        !(Maybe Bool)

-- | Move the pointer to a point.
type WarpPointer :: Type
newtype WarpPointer = WarpPointer
    { warpPointerTo :: Point
    -- ^ Where the pointer goes.
    }
    deriving stock (Eq, Show)

instance Wire.Wire WarpPointer where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (warpPointerTo value)
    decodeWire = do
        WarpPointerSlots s1 <- Wire.entries (WarpPointerSlots Nothing) $ \slots@(WarpPointerSlots a1) key -> case key of
            1 -> WarpPointerSlots <$> Wire.set "WarpPointer" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "WarpPointer" "to" 1 s1
        pure WarpPointer{warpPointerTo = v1}

-- | The fields of 'WarpPointer' read so far, while its map is read.
type WarpPointerSlots :: Type
newtype WarpPointerSlots
    = WarpPointerSlots
        (Maybe Point)
