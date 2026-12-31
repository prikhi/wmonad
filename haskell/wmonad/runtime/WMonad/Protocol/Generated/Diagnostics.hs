{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The diagnostics family, generated from protocol\/wmonad\/diagnostics\/v1\/diagnostics.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Diagnostics (
    Code (..),
    Severity (..),
    Diagnostic (..),
    Location (..),
    SpawnFailed (..),
) where

import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word32)
import WMonad.Protocol.Wire qualified as Wire

{- | What went wrong, as a stable code.

A code shows as \`WMONAD-\` and its number in four digits, such as
\`WMONAD-0002\`, on the banner, in the log record\'s \`code\` field and in
\`wmonad msg errors\`. A number is never renumbered or reused: a removed
code\'s number is reserved. Each issue that raises a new failure adds its
code here.
-}
type Code :: Type
data Code
    = {- | A step of the WM threw, so the WM dropped it whole, with its effects
      and its records, and went on from the model before it. The step guard
      raises it, with the step as its subject.
      -}
      CodeStepThrew
    | {- | The WM exited while it was joined, and the supervisor did not ask it
      to. The compositor raises it, and the supervisor starts a WM again.
      -}
      CodeWmExited
    | {- | The compositor refused the WM\'s hello, because the two share no
      protocol major version. The compositor raises it, and the supervisor
      steps down to the next WM of its chain.
      -}
      CodeHelloRefused
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Code where
    number CodeStepThrew = 0
    number CodeWmExited = 1
    number CodeHelloRefused = 2

instance Wire.Wire Code where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Code" $ \case
        0 -> Just CodeStepThrew
        1 -> Just CodeWmExited
        2 -> Just CodeHelloRefused
        _ -> Nothing

-- | How severe a diagnostic is.
type Severity :: Type
data Severity
    = -- | Something failed, and the user loses a feature.
      SeverityError
    | -- | Something failed, but wmonad recovered.
      SeverityWarning
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Severity where
    number SeverityError = 0
    number SeverityWarning = 1

instance Wire.Wire Severity where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Severity" $ \case
        0 -> Just SeverityError
        1 -> Just SeverityWarning
        _ -> Nothing

{- | One failure a user must see: what went wrong and what to do next. Two
diagnostics are the same when their code, location and subject agree.
-}
type Diagnostic :: Type
data Diagnostic = Diagnostic
    { diagnosticCode :: !Code
    -- ^ What went wrong, as a stable code.
    , diagnosticSeverity :: !Severity
    -- ^ How severe it is.
    , diagnosticWhat :: !Text
    -- ^ What went wrong, as a sentence for the user.
    , diagnosticNext :: !Text
    {- ^ What to do next, as a sentence for the user. Every diagnostic says
    it.
    -}
    , diagnosticLocation :: !(Maybe Location)
    -- ^ Where in the user\'s source it went wrong, if a place is known.
    , diagnosticSubject :: !(Maybe Text)
    {- ^ What it is about, such as a binding\'s, a rule\'s or a layout\'s name, if
    anything.
    -}
    , diagnosticOutput :: !(Maybe Text)
    {- ^ Another tool\'s output, such as GHC\'s, in that tool\'s own words, if a
    tool said why.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire Diagnostic where
    encodeWire value =
        Wire.mapHeader (4 + Wire.present (diagnosticLocation value) + Wire.present (diagnosticSubject value) + Wire.present (diagnosticOutput value))
            <> Wire.field 1 (diagnosticCode value)
            <> Wire.field 2 (diagnosticSeverity value)
            <> Wire.field 3 (diagnosticWhat value)
            <> Wire.field 4 (diagnosticNext value)
            <> Wire.optionalField 5 (diagnosticLocation value)
            <> Wire.optionalField 6 (diagnosticSubject value)
            <> Wire.optionalField 7 (diagnosticOutput value)
    decodeWire = do
        DiagnosticSlots s1 s2 s3 s4 s5 s6 s7 <- Wire.entries (DiagnosticSlots Nothing Nothing Nothing Nothing Nothing Nothing Nothing) $ \slots@(DiagnosticSlots a1 a2 a3 a4 a5 a6 a7) key -> case key of
            1 -> (\value -> DiagnosticSlots value a2 a3 a4 a5 a6 a7) <$> Wire.set "Diagnostic" 1 a1 Wire.decodeWire
            2 -> (\value -> DiagnosticSlots a1 value a3 a4 a5 a6 a7) <$> Wire.set "Diagnostic" 2 a2 Wire.decodeWire
            3 -> (\value -> DiagnosticSlots a1 a2 value a4 a5 a6 a7) <$> Wire.set "Diagnostic" 3 a3 Wire.decodeWire
            4 -> (\value -> DiagnosticSlots a1 a2 a3 value a5 a6 a7) <$> Wire.set "Diagnostic" 4 a4 Wire.decodeWire
            5 -> (\value -> DiagnosticSlots a1 a2 a3 a4 value a6 a7) <$> Wire.set "Diagnostic" 5 a5 Wire.decodeWire
            6 -> (\value -> DiagnosticSlots a1 a2 a3 a4 a5 value a7) <$> Wire.set "Diagnostic" 6 a6 Wire.decodeWire
            7 -> DiagnosticSlots a1 a2 a3 a4 a5 a6 <$> Wire.set "Diagnostic" 7 a7 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Diagnostic" "code" 1 s1
        v2 <- Wire.required "Diagnostic" "severity" 2 s2
        v3 <- Wire.required "Diagnostic" "what" 3 s3
        v4 <- Wire.required "Diagnostic" "next" 4 s4
        pure Diagnostic{diagnosticCode = v1, diagnosticSeverity = v2, diagnosticWhat = v3, diagnosticNext = v4, diagnosticLocation = s5, diagnosticSubject = s6, diagnosticOutput = s7}

-- | The fields of 'Diagnostic' read so far, while its map is read.
type DiagnosticSlots :: Type
data DiagnosticSlots
    = DiagnosticSlots
        !(Maybe Code)
        !(Maybe Severity)
        !(Maybe Text)
        !(Maybe Text)
        !(Maybe Location)
        !(Maybe Text)
        !(Maybe Text)

-- | A place in a source file.
type Location :: Type
data Location = Location
    { locationFile :: !Text
    -- ^ The file\'s path, as the tool that read it names it.
    , locationLine :: !Word32
    -- ^ The line, from 1.
    }
    deriving stock (Eq, Show)

instance Wire.Wire Location where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (locationFile value)
            <> Wire.field 2 (locationLine value)
    decodeWire = do
        LocationSlots s1 s2 <- Wire.entries (LocationSlots Nothing Nothing) $ \slots@(LocationSlots a1 a2) key -> case key of
            1 -> (\value -> LocationSlots value a2) <$> Wire.set "Location" 1 a1 Wire.decodeWire
            2 -> LocationSlots a1 <$> Wire.set "Location" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "Location" "file" 1 s1
        v2 <- Wire.required "Location" "line" 2 s2
        pure Location{locationFile = v1, locationLine = v2}

-- | The fields of 'Location' read so far, while its map is read.
type LocationSlots :: Type
data LocationSlots
    = LocationSlots
        !(Maybe Text)
        !(Maybe Word32)

{- | A program the WM asked the compositor to start did not start. The
compositor starts no program for the WM yet: the spawn of \#52 sends
this, and no compositor sends it before then.
-}
type SpawnFailed :: Type
data SpawnFailed = SpawnFailed
    { spawnFailedProgram :: !Text
    -- ^ The program, as the WM named it.
    , spawnFailedError :: !Text
    -- ^ Why it did not start, in the system\'s own words.
    }
    deriving stock (Eq, Show)

instance Wire.Wire SpawnFailed where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (spawnFailedProgram value)
            <> Wire.field 2 (spawnFailedError value)
    decodeWire = do
        SpawnFailedSlots s1 s2 <- Wire.entries (SpawnFailedSlots Nothing Nothing) $ \slots@(SpawnFailedSlots a1 a2) key -> case key of
            1 -> (\value -> SpawnFailedSlots value a2) <$> Wire.set "SpawnFailed" 1 a1 Wire.decodeWire
            2 -> SpawnFailedSlots a1 <$> Wire.set "SpawnFailed" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "SpawnFailed" "program" 1 s1
        v2 <- Wire.required "SpawnFailed" "error" 2 s2
        pure SpawnFailed{spawnFailedProgram = v1, spawnFailedError = v2}

-- | The fields of 'SpawnFailed' read so far, while its map is read.
type SpawnFailedSlots :: Type
data SpawnFailedSlots
    = SpawnFailedSlots
        !(Maybe Text)
        !(Maybe Text)
