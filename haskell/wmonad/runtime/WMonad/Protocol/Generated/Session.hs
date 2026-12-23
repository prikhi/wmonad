{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The session family, generated from protocol\/wmonad\/session\/v1\/session.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Session (
    Hello (..),
    HelloAck (..),
    HelloRefused (..),
    SessionStart (..),
    ManageStart (..),
    Event (..),
    ManageFinish (..),
    Command (..),
    HelloVersion (..),
    SessionStartClock (..),
    SessionStartFacts (..),
    frameCap,
) where

import Data.Int (Int64)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word32, Word64)
import WMonad.Protocol.Generated.Outputs qualified as Outputs
import WMonad.Protocol.Generated.Windows qualified as Windows
import WMonad.Protocol.Wire qualified as Wire

-- | The WM\'s first frame: the protocol versions it speaks.
type Hello :: Type
data Hello = Hello
    { helloVersions :: ![HelloVersion]
    {- ^ Each major version the WM speaks, at most once, in any order. It is
    never empty.
    -}
    , helloBuild :: !(Maybe Text)
    {- ^ The WM library\'s version and commit, for logs, the mismatch notice and
    \`wmonad doctor\`. No code branches on it.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire Hello where
    encodeWire value =
        Wire.mapHeader (Wire.present (helloVersions value) + Wire.present (helloBuild value))
            <> Wire.nonEmptyField 1 (helloVersions value)
            <> Wire.optionalField 2 (helloBuild value)
    decodeWire = do
        HelloSlots s1 s2 <- Wire.entries (HelloSlots Nothing Nothing) $ \slots@(HelloSlots a1 a2) key -> case key of
            1 -> (\value -> HelloSlots value a2) <$> Wire.set "Hello" 1 a1 Wire.decodeWire
            2 -> HelloSlots a1 <$> Wire.set "Hello" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        pure Hello{helloVersions = Wire.orEmpty s1, helloBuild = s2}

-- | The fields of 'Hello' read so far, while its map is read.
type HelloSlots :: Type
data HelloSlots
    = HelloSlots
        !(Maybe [HelloVersion])
        !(Maybe Text)

instance Wire.Framed Hello where
    frameType _ = 1

{- | The compositor\'s first frame when the two sides share a major version:
the version every later frame uses.
-}
type HelloAck :: Type
data HelloAck = HelloAck
    { helloAckMajor :: !Word32
    -- ^ The highest major version both sides speak.
    , helloAckMinor :: !Word32
    -- ^ The lower of the two sides\' highest minor versions of it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire HelloAck where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (helloAckMajor value)
            <> Wire.field 2 (helloAckMinor value)
    decodeWire = do
        HelloAckSlots s1 s2 <- Wire.entries (HelloAckSlots Nothing Nothing) $ \slots@(HelloAckSlots a1 a2) key -> case key of
            1 -> (\value -> HelloAckSlots value a2) <$> Wire.set "HelloAck" 1 a1 Wire.decodeWire
            2 -> HelloAckSlots a1 <$> Wire.set "HelloAck" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "HelloAck" "major" 1 s1
        v2 <- Wire.required "HelloAck" "minor" 2 s2
        pure HelloAck{helloAckMajor = v1, helloAckMinor = v2}

-- | The fields of 'HelloAck' read so far, while its map is read.
type HelloAckSlots :: Type
data HelloAckSlots
    = HelloAckSlots
        !(Maybe Word32)
        !(Maybe Word32)

instance Wire.Framed HelloAck where
    frameType _ = 2

{- | The compositor\'s first frame when the two sides share no major version.
The compositor closes the socket after it.
-}
type HelloRefused :: Type
newtype HelloRefused = HelloRefused
    { helloRefusedReason :: Text
    -- ^ Why, as text for logs.
    }
    deriving stock (Eq, Show)

instance Wire.Wire HelloRefused where
    encodeWire value =
        Wire.mapHeader 1
            <> Wire.field 1 (helloRefusedReason value)
    decodeWire = do
        HelloRefusedSlots s1 <- Wire.entries (HelloRefusedSlots Nothing) $ \slots@(HelloRefusedSlots a1) key -> case key of
            1 -> HelloRefusedSlots <$> Wire.set "HelloRefused" 1 a1 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "HelloRefused" "reason" 1 s1
        pure HelloRefused{helloRefusedReason = v1}

-- | The fields of 'HelloRefused' read so far, while its map is read.
type HelloRefusedSlots :: Type
newtype HelloRefusedSlots
    = HelloRefusedSlots
        (Maybe Text)

instance Wire.Framed HelloRefused where
    frameType _ = 3

-- | What the session is, sent in the same write as the \`HelloAck\`.
type SessionStart :: Type
data SessionStart = SessionStart
    { sessionStartRngSeed :: !Word64
    {- ^ The seed of the WM\'s random streams, so a replay makes the same
    choices.
    -}
    , sessionStartSpawn :: !Word32
    {- ^ How many WMs the compositor started before this one in the session,
    from 0.
    -}
    , sessionStartFacts :: !SessionStartFacts
    -- ^ What this session has.
    , sessionStartClock :: !SessionStartClock
    {- ^ The wall clock against the monotonic clock, so the WM reads the time of
    day from a cycle\'s \`now\` and never from a clock of its own.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire SessionStart where
    encodeWire value =
        Wire.mapHeader 4
            <> Wire.field 1 (sessionStartRngSeed value)
            <> Wire.field 2 (sessionStartSpawn value)
            <> Wire.field 3 (sessionStartFacts value)
            <> Wire.field 4 (sessionStartClock value)
    decodeWire = do
        SessionStartSlots s1 s2 s3 s4 <- Wire.entries (SessionStartSlots Nothing Nothing Nothing Nothing) $ \slots@(SessionStartSlots a1 a2 a3 a4) key -> case key of
            1 -> (\value -> SessionStartSlots value a2 a3 a4) <$> Wire.set "SessionStart" 1 a1 Wire.decodeWire
            2 -> (\value -> SessionStartSlots a1 value a3 a4) <$> Wire.set "SessionStart" 2 a2 Wire.decodeWire
            3 -> (\value -> SessionStartSlots a1 a2 value a4) <$> Wire.set "SessionStart" 3 a3 Wire.decodeWire
            4 -> SessionStartSlots a1 a2 a3 <$> Wire.set "SessionStart" 4 a4 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SessionStart" "rng_seed" 1 s1
        v2 <- Wire.required "SessionStart" "spawn" 2 s2
        v3 <- Wire.required "SessionStart" "facts" 3 s3
        v4 <- Wire.required "SessionStart" "clock" 4 s4
        pure SessionStart{sessionStartRngSeed = v1, sessionStartSpawn = v2, sessionStartFacts = v3, sessionStartClock = v4}

-- | The fields of 'SessionStart' read so far, while its map is read.
type SessionStartSlots :: Type
data SessionStartSlots
    = SessionStartSlots
        !(Maybe Word64)
        !(Maybe Word32)
        !(Maybe SessionStartFacts)
        !(Maybe SessionStartClock)

instance Wire.Framed SessionStart where
    frameType _ = 4

-- | One manage cycle\'s events, from the compositor.
type ManageStart :: Type
data ManageStart = ManageStart
    { manageStartSeq :: !Word64
    -- ^ The cycle\'s number. Its \`ManageFinish\` carries the same one.
    , manageStartNow :: !Word64
    {- ^ The compositor\'s monotonic clock when the cycle starts, in
    milliseconds.
    -}
    , manageStartEvents :: ![Event]
    -- ^ Every event since the last cycle, in the order they happened.
    }
    deriving stock (Eq, Show)

instance Wire.Wire ManageStart where
    encodeWire value =
        Wire.mapHeader (2 + Wire.present (manageStartEvents value))
            <> Wire.field 1 (manageStartSeq value)
            <> Wire.field 2 (manageStartNow value)
            <> Wire.nonEmptyField 3 (manageStartEvents value)
    decodeWire = do
        ManageStartSlots s1 s2 s3 <- Wire.entries (ManageStartSlots Nothing Nothing Nothing) $ \slots@(ManageStartSlots a1 a2 a3) key -> case key of
            1 -> (\value -> ManageStartSlots value a2 a3) <$> Wire.set "ManageStart" 1 a1 Wire.decodeWire
            2 -> (\value -> ManageStartSlots a1 value a3) <$> Wire.set "ManageStart" 2 a2 Wire.decodeWire
            3 -> ManageStartSlots a1 a2 <$> Wire.set "ManageStart" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "ManageStart" "seq" 1 s1
        v2 <- Wire.required "ManageStart" "now" 2 s2
        pure ManageStart{manageStartSeq = v1, manageStartNow = v2, manageStartEvents = Wire.orEmpty s3}

-- | The fields of 'ManageStart' read so far, while its map is read.
type ManageStartSlots :: Type
data ManageStartSlots
    = ManageStartSlots
        !(Maybe Word64)
        !(Maybe Word64)
        !(Maybe [Event])

instance Wire.Framed ManageStart where
    frameType _ = 5

-- | One event of a manage cycle.
type Event :: Type
data Event
    = -- | An output was connected, or changed its rectangle.
      EventOutputConnected !Outputs.Connected
    | -- | A window opened.
      EventWindowOpened !Windows.Opened
    | -- | A window closed.
      EventWindowClosed !Windows.Closed
    deriving stock (Eq, Show)

instance Wire.Wire Event where
    encodeWire (EventOutputConnected value) = Wire.variant 1 value
    encodeWire (EventWindowOpened value) = Wire.variant 2 value
    encodeWire (EventWindowClosed value) = Wire.variant 3 value
    decodeWire = Wire.union "Event" $ \case
        1 -> Just (EventOutputConnected <$> Wire.decodeWire)
        2 -> Just (EventWindowOpened <$> Wire.decodeWire)
        3 -> Just (EventWindowClosed <$> Wire.decodeWire)
        _ -> Nothing

-- | One manage cycle\'s commands, from the WM.
type ManageFinish :: Type
data ManageFinish = ManageFinish
    { manageFinishSeq :: !Word64
    -- ^ The number of the \`ManageStart\` this answers.
    , manageFinishCommands :: ![Command]
    -- ^ Every command, applied together in one frame.
    }
    deriving stock (Eq, Show)

instance Wire.Wire ManageFinish where
    encodeWire value =
        Wire.mapHeader (1 + Wire.present (manageFinishCommands value))
            <> Wire.field 1 (manageFinishSeq value)
            <> Wire.nonEmptyField 2 (manageFinishCommands value)
    decodeWire = do
        ManageFinishSlots s1 s2 <- Wire.entries (ManageFinishSlots Nothing Nothing) $ \slots@(ManageFinishSlots a1 a2) key -> case key of
            1 -> (\value -> ManageFinishSlots value a2) <$> Wire.set "ManageFinish" 1 a1 Wire.decodeWire
            2 -> ManageFinishSlots a1 <$> Wire.set "ManageFinish" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "ManageFinish" "seq" 1 s1
        pure ManageFinish{manageFinishSeq = v1, manageFinishCommands = Wire.orEmpty s2}

-- | The fields of 'ManageFinish' read so far, while its map is read.
type ManageFinishSlots :: Type
data ManageFinishSlots
    = ManageFinishSlots
        !(Maybe Word64)
        !(Maybe [Command])

instance Wire.Framed ManageFinish where
    frameType _ = 6

-- | One command of a manage cycle.
type Command :: Type
data Command
    = -- | Place a window in a rectangle.
      CommandSetGeometry !Windows.SetGeometry
    | -- | Draw a window\'s border, or draw none.
      CommandSetBorder !Windows.SetBorder
    | -- | Put a window above the other windows of its output.
      CommandRaise !Windows.Raise
    deriving stock (Eq, Show)

instance Wire.Wire Command where
    encodeWire (CommandSetGeometry value) = Wire.variant 1 value
    encodeWire (CommandSetBorder value) = Wire.variant 2 value
    encodeWire (CommandRaise value) = Wire.variant 3 value
    decodeWire = Wire.union "Command" $ \case
        1 -> Just (CommandSetGeometry <$> Wire.decodeWire)
        2 -> Just (CommandSetBorder <$> Wire.decodeWire)
        3 -> Just (CommandRaise <$> Wire.decodeWire)
        _ -> Nothing

-- | One major version and the highest minor of it the WM speaks.
type HelloVersion :: Type
data HelloVersion = HelloVersion
    { helloVersionMajor :: !Word32
    -- ^ The major version.
    , helloVersionMaxMinor :: !Word32
    -- ^ The highest minor version of it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire HelloVersion where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (helloVersionMajor value)
            <> Wire.field 2 (helloVersionMaxMinor value)
    decodeWire = do
        HelloVersionSlots s1 s2 <- Wire.entries (HelloVersionSlots Nothing Nothing) $ \slots@(HelloVersionSlots a1 a2) key -> case key of
            1 -> (\value -> HelloVersionSlots value a2) <$> Wire.set "Hello.Version" 1 a1 Wire.decodeWire
            2 -> HelloVersionSlots a1 <$> Wire.set "Hello.Version" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Hello.Version" "major" 1 s1
        v2 <- Wire.required "Hello.Version" "max_minor" 2 s2
        pure HelloVersion{helloVersionMajor = v1, helloVersionMaxMinor = v2}

-- | The fields of 'HelloVersion' read so far, while its map is read.
type HelloVersionSlots :: Type
data HelloVersionSlots
    = HelloVersionSlots
        !(Maybe Word32)
        !(Maybe Word32)

-- | One instant on both of the compositor\'s clocks.
type SessionStartClock :: Type
data SessionStartClock = SessionStartClock
    { sessionStartClockMonotonic :: !Word64
    -- ^ The monotonic clock, in milliseconds, as a cycle\'s \`now\` reads it.
    , sessionStartClockUnix :: !Int64
    {- ^ The wall clock at the same instant, in milliseconds since
    1970-01-01 00:00 UTC.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire SessionStartClock where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (sessionStartClockMonotonic value)
            <> Wire.field 2 (sessionStartClockUnix value)
    decodeWire = do
        SessionStartClockSlots s1 s2 <- Wire.entries (SessionStartClockSlots Nothing Nothing) $ \slots@(SessionStartClockSlots a1 a2) key -> case key of
            1 -> (\value -> SessionStartClockSlots value a2) <$> Wire.set "SessionStart.Clock" 1 a1 Wire.decodeWire
            2 -> SessionStartClockSlots a1 <$> Wire.set "SessionStart.Clock" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SessionStart.Clock" "monotonic" 1 s1
        v2 <- Wire.required "SessionStart.Clock" "unix" 2 s2
        pure SessionStartClock{sessionStartClockMonotonic = v1, sessionStartClockUnix = v2}

-- | The fields of 'SessionStartClock' read so far, while its map is read.
type SessionStartClockSlots :: Type
data SessionStartClockSlots
    = SessionStartClockSlots
        !(Maybe Word64)
        !(Maybe Int64)

-- | What this session has, each a typed fact.
type SessionStartFacts :: Type
data SessionStartFacts = SessionStartFacts
    { sessionStartFactsNested :: !Bool
    -- ^ Whether the compositor runs in a window on another session.
    , sessionStartFactsXwayland :: !Bool
    -- ^ Whether \`XWayland\` runs, so X11 windows can open.
    }
    deriving stock (Eq, Show)

instance Wire.Wire SessionStartFacts where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (sessionStartFactsNested value)
            <> Wire.field 2 (sessionStartFactsXwayland value)
    decodeWire = do
        SessionStartFactsSlots s1 s2 <- Wire.entries (SessionStartFactsSlots Nothing Nothing) $ \slots@(SessionStartFactsSlots a1 a2) key -> case key of
            1 -> (\value -> SessionStartFactsSlots value a2) <$> Wire.set "SessionStart.Facts" 1 a1 Wire.decodeWire
            2 -> SessionStartFactsSlots a1 <$> Wire.set "SessionStart.Facts" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SessionStart.Facts" "nested" 1 s1
        v2 <- Wire.required "SessionStart.Facts" "xwayland" 2 s2
        pure SessionStartFacts{sessionStartFactsNested = v1, sessionStartFactsXwayland = v2}

-- | The fields of 'SessionStartFacts' read so far, while its map is read.
type SessionStartFactsSlots :: Type
data SessionStartFactsSlots
    = SessionStartFactsSlots
        !(Maybe Bool)
        !(Maybe Bool)

{- | The most bytes a frame's body may hold under this protocol major, in
both directions (ADR 0034).
-}
frameCap :: Word32
frameCap = 16777216
