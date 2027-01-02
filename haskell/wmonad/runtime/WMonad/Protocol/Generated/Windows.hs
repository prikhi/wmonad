{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The windows family, generated from protocol\/wmonad\/windows\/v1\/windows.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Windows (
    Props (..),
    Opened (..),
    Changed (..),
    Closed (..),
    SetGeometry (..),
    SetBorder (..),
    Raise (..),
    PropsX11 (..),
) where

import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word64)
import WMonad.Protocol.Generated.Outputs qualified as Outputs
import WMonad.Protocol.Wire qualified as Wire

-- | What a program says about its window.
type Props :: Type
data Props = Props
    { propsTitle :: !Text
    -- ^ The title. It is empty when the program sets none.
    , propsAppId :: !Text
    -- ^ The Wayland app id. For an X11 window it is the class.
    , propsX11 :: !(Maybe PropsX11)
    -- ^ What only an X11 window reports. It is absent for a Wayland window.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Props where
    encodeWire value =
        Wire.mapHeader (2 + Wire.present (propsX11 value))
            <> Wire.field 1 (propsTitle value)
            <> Wire.field 2 (propsAppId value)
            <> Wire.optionalField 3 (propsX11 value)
    decodeWire = do
        PropsSlots s1 s2 s3 <- Wire.entries (PropsSlots Nothing Nothing Nothing) $ \slots@(PropsSlots a1 a2 a3) key -> case key of
            1 -> (\value -> PropsSlots value a2 a3) <$> Wire.set "Props" 1 a1 Wire.decodeWire
            2 -> (\value -> PropsSlots a1 value a3) <$> Wire.set "Props" 2 a2 Wire.decodeWire
            3 -> PropsSlots a1 a2 <$> Wire.set "Props" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Props" "title" 1 s1
        v2 <- Wire.required "Props" "app_id" 2 s2
        pure Props{propsTitle = v1, propsAppId = v2, propsX11 = s3}

-- | The fields of 'Props' read so far, while its map is read.
type PropsSlots :: Type
data PropsSlots
    = PropsSlots
        !(Maybe Text)
        !(Maybe Text)
        !(Maybe PropsX11)

-- | A window opened.
type Opened :: Type
data Opened = Opened
    { openedWindow :: !Word64
    {- ^ The window\'s id, which the compositor never gives another window in
    the session.
    -}
    , openedProps :: !Props
    -- ^ What its program says about it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Opened where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (openedWindow value)
            <> Wire.field 2 (openedProps value)
    decodeWire = do
        OpenedSlots s1 s2 <- Wire.entries (OpenedSlots Nothing Nothing) $ \slots@(OpenedSlots a1 a2) key -> case key of
            1 -> (\value -> OpenedSlots value a2) <$> Wire.set "Opened" 1 a1 Wire.decodeWire
            2 -> OpenedSlots a1 <$> Wire.set "Opened" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Opened" "window" 1 s1
        v2 <- Wire.required "Opened" "props" 2 s2
        pure Opened{openedWindow = v1, openedProps = v2}

-- | The fields of 'Opened' read so far, while its map is read.
type OpenedSlots :: Type
data OpenedSlots
    = OpenedSlots
        !(Maybe Word64)
        !(Maybe Props)

-- | A window\'s title or app id changed after it opened.
type Changed :: Type
data Changed = Changed
    { changedWindow :: !Word64
    -- ^ The window\'s id.
    , changedProps :: !Props
    -- ^ What its program says about it now.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Changed where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (changedWindow value)
            <> Wire.field 2 (changedProps value)
    decodeWire = do
        ChangedSlots s1 s2 <- Wire.entries (ChangedSlots Nothing Nothing) $ \slots@(ChangedSlots a1 a2) key -> case key of
            1 -> (\value -> ChangedSlots value a2) <$> Wire.set "Changed" 1 a1 Wire.decodeWire
            2 -> ChangedSlots a1 <$> Wire.set "Changed" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Changed" "window" 1 s1
        v2 <- Wire.required "Changed" "props" 2 s2
        pure Changed{changedWindow = v1, changedProps = v2}

-- | The fields of 'Changed' read so far, while its map is read.
type ChangedSlots :: Type
data ChangedSlots
    = ChangedSlots
        !(Maybe Word64)
        !(Maybe Props)

-- | A window closed.
type Closed :: Type
newtype Closed = Closed
    { closedWindow :: Word64
    -- ^ The window\'s id.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Closed where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (closedWindow value)
    decodeWire = do
        ClosedSlots s1 <- Wire.entries (ClosedSlots Nothing) $ \slots@(ClosedSlots a1) key -> case key of
            1 -> ClosedSlots <$> Wire.set "Closed" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Closed" "window" 1 s1
        pure Closed{closedWindow = v1}

-- | The fields of 'Closed' read so far, while its map is read.
type ClosedSlots :: Type
newtype ClosedSlots
    = ClosedSlots
        (Maybe Word64)

-- | Place a window in a rectangle.
type SetGeometry :: Type
data SetGeometry = SetGeometry
    { setGeometryWindow :: !Word64
    -- ^ The window\'s id.
    , setGeometryRect :: !Outputs.Rect
    -- ^ Where it goes, in the layout of all outputs.
    }
    deriving stock (Eq, Show)

instance Wire.Wire SetGeometry where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (setGeometryWindow value)
            <> Wire.field 2 (setGeometryRect value)
    decodeWire = do
        SetGeometrySlots s1 s2 <- Wire.entries (SetGeometrySlots Nothing Nothing) $ \slots@(SetGeometrySlots a1 a2) key -> case key of
            1 -> (\value -> SetGeometrySlots value a2) <$> Wire.set "SetGeometry" 1 a1 Wire.decodeWire
            2 -> SetGeometrySlots a1 <$> Wire.set "SetGeometry" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SetGeometry" "window" 1 s1
        v2 <- Wire.required "SetGeometry" "rect" 2 s2
        pure SetGeometry{setGeometryWindow = v1, setGeometryRect = v2}

-- | The fields of 'SetGeometry' read so far, while its map is read.
type SetGeometrySlots :: Type
data SetGeometrySlots
    = SetGeometrySlots
        !(Maybe Word64)
        !(Maybe Outputs.Rect)

-- | Draw a window\'s border, or draw none.
type SetBorder :: Type
data SetBorder = SetBorder
    { setBorderWindow :: !Word64
    -- ^ The window\'s id.
    , setBorderShown :: !Bool
    -- ^ Whether the border shows.
    }
    deriving stock (Eq, Show)

instance Wire.Wire SetBorder where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (setBorderWindow value)
            <> Wire.field 2 (setBorderShown value)
    decodeWire = do
        SetBorderSlots s1 s2 <- Wire.entries (SetBorderSlots Nothing Nothing) $ \slots@(SetBorderSlots a1 a2) key -> case key of
            1 -> (\value -> SetBorderSlots value a2) <$> Wire.set "SetBorder" 1 a1 Wire.decodeWire
            2 -> SetBorderSlots a1 <$> Wire.set "SetBorder" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SetBorder" "window" 1 s1
        v2 <- Wire.required "SetBorder" "shown" 2 s2
        pure SetBorder{setBorderWindow = v1, setBorderShown = v2}

-- | The fields of 'SetBorder' read so far, while its map is read.
type SetBorderSlots :: Type
data SetBorderSlots
    = SetBorderSlots
        !(Maybe Word64)
        !(Maybe Bool)

{- | Put a window above every other window, of every output.

The outputs share one order of windows, so a window that spills onto a
second output is drawn above that output\'s windows that it was raised
after.
-}
type Raise :: Type
newtype Raise = Raise
    { raiseWindow :: Word64
    -- ^ The window\'s id.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Raise where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (raiseWindow value)
    decodeWire = do
        RaiseSlots s1 <- Wire.entries (RaiseSlots Nothing) $ \slots@(RaiseSlots a1) key -> case key of
            1 -> RaiseSlots <$> Wire.set "Raise" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Raise" "window" 1 s1
        pure Raise{raiseWindow = v1}

-- | The fields of 'Raise' read so far, while its map is read.
type RaiseSlots :: Type
newtype RaiseSlots
    = RaiseSlots
        (Maybe Word64)

-- | The properties only an X11 window has.
type PropsX11 :: Type
data PropsX11 = PropsX11
    { propsX11Class :: !Text
    -- ^ The class part of \`WM_CLASS\`.
    , propsX11Instance :: !Text
    -- ^ The instance part of \`WM_CLASS\`.
    , propsX11Role :: !Text
    -- ^ \`WM_WINDOW_ROLE\`. It is empty when the program sets none.
    }
    deriving stock (Eq, Show)

instance Wire.Wire PropsX11 where
    encodeWire value =
        Wire.mapHeader 3
            <> Wire.field 1 (propsX11Class value)
            <> Wire.field 2 (propsX11Instance value)
            <> Wire.field 3 (propsX11Role value)
    decodeWire = do
        PropsX11Slots s1 s2 s3 <- Wire.entries (PropsX11Slots Nothing Nothing Nothing) $ \slots@(PropsX11Slots a1 a2 a3) key -> case key of
            1 -> (\value -> PropsX11Slots value a2 a3) <$> Wire.set "Props.X11" 1 a1 Wire.decodeWire
            2 -> (\value -> PropsX11Slots a1 value a3) <$> Wire.set "Props.X11" 2 a2 Wire.decodeWire
            3 -> PropsX11Slots a1 a2 <$> Wire.set "Props.X11" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Props.X11" "class" 1 s1
        v2 <- Wire.required "Props.X11" "instance" 2 s2
        v3 <- Wire.required "Props.X11" "role" 3 s3
        pure PropsX11{propsX11Class = v1, propsX11Instance = v2, propsX11Role = v3}

-- | The fields of 'PropsX11' read so far, while its map is read.
type PropsX11Slots :: Type
data PropsX11Slots
    = PropsX11Slots
        !(Maybe Text)
        !(Maybe Text)
        !(Maybe Text)
