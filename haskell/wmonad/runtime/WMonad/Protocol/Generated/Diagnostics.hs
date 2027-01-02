{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The diagnostics family, generated from protocol\/wmonad\/diagnostics\/v1\/diagnostics.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Diagnostics (
    Code (..),
    Severity (..),
    Diagnostic (..),
    SpawnFailed (..),
) where

import Data.Kind (Type)
import Data.Text (Text)
import WMonad.Protocol.Generated.Log qualified as Log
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
    = {- | A step of the WM threw. The step guard raises it. When config code
      threw, its layout or choice is the subject, with the place the config
      made it as the location. When that code has stock code, the stock tall
      layout for a layout or the default config\'s choice of its kind, a
      layout\'s subject also gives its place and tag, and a choice\'s gives
      none. The throw then counts toward the fault budget of that layout on
      that tag, or of that choice, and the WM ran the step again with the
      stock code in the place of the code that threw. When that attempt threw
      in the config code of another layout or choice, the throw counts for
      that code too, and the WM ran the step again with that code replaced as
      well, once for each code that throws. Otherwise the WM dropped the step
      whole, with its effects and its records, and went on from the model
      before it. A throw that blames no config code, such as one in the stock
      code, names the step as its subject.
      -}
      CodeStepThrew
    | {- | The WM exited by itself while it was joined: no restart asked it to,
      and no stop of the compositor\'s ended it. The compositor raises it, and
      the supervisor counts it as a failure of the WM.
      -}
      CodeWmExited
    | {- | The compositor refused the WM\'s hello, because the two share no
      protocol major version. The compositor raises it, and the supervisor
      steps down to the next WM of its chain.
      -}
      CodeHelloRefused
    | {- | The WM failed before it joined: it did not spawn, it exited or closed
      its socket before or during its hello, its hello did not come by the
      deadline, or the compositor could not watch it once its hello came.
      The compositor raises it, and the supervisor counts it as a failure of
      the WM.
      -}
      CodeWmDidNotStart
    | {- | The compositor stopped the joined WM, because of what it saw in the
      WM\'s session: a message it could not read, a cycle the WM did not
      answer in time, or a connection that closed or failed while the WM
      still ran. The compositor raises it, and the supervisor counts the
      WM\'s end as a failure.
      -}
      CodeWmEnded
    | {- | A step of the WM ran past the config\'s step budget, so the WM stopped
      it. The step guard raises it. When the budget stopped the step in the
      config code of a layout or choice, that code is its subject, as for a
      throw of that code, above, and the place the config made it its
      location. The run past the budget counts for that code alone, apart
      from throws, when the code has stock code. Otherwise nothing counts,
      and the step is its subject when no config code ran. After the step\'s
      first run past the budget, the WM ran the step once more with the
      stock config: the stock tall layout in the place of each layout, and
      the default config\'s choice of each kind in the place of each choice.
      When that attempt ran past the budget too, the WM dropped the step
      whole, with its effects and its records, and went on from the model
      before it. That drop has a diagnostic of its own, with the step as its
      subject.
      -}
      CodeStepOverBudget
    | {- | The config code of one layout at its place on a tag, or of the choice
      of one kind, threw, or ran past the step budget, in as many steps as
      the config\'s fault budget allows within its window: throws and runs
      past the budget count apart. The WM quarantines that code: it no longer
      runs it, and runs the stock code in its place. A quarantine for
      throws lasts until the WM restarts, and one for runs past the budget
      also ends with the window. The step guard raises it once for each
      quarantine, with the place the config made the code as its location.
      Its subject names the kind of failure, the layout or choice, and where
      it runs: a layout\'s place and tag.
      -}
      CodeFaultBudgetSpent
    | {- | A log record\'s message or field threw when the WM forced it, so the
      record went out with a stand-in text in its place, and the step it
      belongs to kept its effects. The log guard raises it, with the
      record\'s place in the source as its location, if it has one.
      -}
      CodeLogRecordThrew
    | {- | A step of the config\'s build exited with a failure, such as GHC on
      an error in the config. At the session\'s start the last WM that
      built starts. On mod+q the old WM keeps running. The compositor
      raises it, with an excerpt of the build\'s output from its first GHC
      error, and the place of that error as its location when GHC named
      one. Its next step names the kept build log.
      -}
      CodeBuildStepFailed
    | {- | Every step of the config\'s build succeeded, but no WM binary is
      where the build should leave it, as when a build script writes it
      elsewhere. At the session\'s start the last WM that built starts. On
      mod+q the old WM keeps running. The compositor raises it.
      -}
      CodeBuildLeftNoWm
    | {- | The tool that the config\'s build route needs, such as ghc or stack, is
      not on PATH, so the build could not run. At the session\'s start the
      last WM that built starts. On mod+q the old WM keeps running. The
      compositor raises it.
      -}
      CodeBuildToolMissing
    | {- | The config\'s build could not write a folder it builds in, as when
      the disk is full. At the session\'s start the last WM that built
      starts. On mod+q the old WM keeps running. The compositor raises it.
      -}
      CodeBuildCannotWrite
    | {- | The front door\'s build on mod+q ended without a result line, as when
      it crashed. The old WM keeps running. The compositor raises it.
      -}
      CodeBuildNoResult
    | {- | The front door could not start for the build on mod+q, or the
      compositor could not watch it. The old WM keeps running. The
      compositor raises it.
      -}
      CodeBuildDidNotStart
    | {- | A log record\'s message or field ran past the config\'s step budget when
      the WM forced it, so the WM stopped forcing it and dropped the record
      whole, as the step guard drops a step. The step it belongs to kept its
      effects. The log guard raises it, with the record\'s place in the
      source as its location, if it has one.
      -}
      CodeLogRecordOverBudget
    | {- | A binding\'s key is a plain string that is no key, such as \"M-Q-x\". The
      WM\'s load raises it, with the string and what is wrong with it, and the
      place the config made the binding as its location. The config fails to
      load: the rebuild\'s check keeps the old WM, and a WM that starts with
      it exits after its first answer.
      -}
      CodeKeyNotAKey
    | {- | A binding\'s key is a plain string with a keysym name in angle brackets
      that xkbcommon does not have, such as \"M-\<Rteurn\>\". The WM\'s load
      raises it, as for a string that is no key, above, and the config fails
      to load the same way.
      -}
      CodeKeyUnknownName
    | {- | More than one binding has the same key once each is normalized. A
      keysym with a lower case form becomes that form with Shift, so \"M-A\"
      and \"M-S-a\" are one key. The WM\'s load raises it once for each such
      key, with the first binding\'s place as its location. A diagnostic has
      one location, so its text names the place of each later binding.
      The config fails to load as for a string that is no key, above.
      -}
      CodeKeyBoundTwice
    | {- | A binding\'s key is a chord the compositor keeps for itself: mod+q,
      mod+shift+q or ctrl+mod+Escape. The WM\'s load raises it once for each
      such key, with its first binding\'s place as its location. The config
      fails to load as for a string that is no key, above.
      -}
      CodeKeyReserved
    | {- | A value of the config threw when the WM\'s load forced it. Such a value
      is the config itself, its tags, its layouts and their names, or a
      binding\'s action, key, description or group. The WM\'s load raises it.
      Its subject is what threw, and its location is the binding\'s place when
      a binding threw. The config fails to load as for a string that is no
      key, above.
      -}
      CodeConfigValueThrew
    | {- | The new WM\'s check of its config failed and gave no diagnostic the
      compositor could read. The check is its --check run, on mod+q or at the
      session\'s start. It ended without a report, as when it crashed, was
      killed or could not start. Or it wrote a report that does not read, or
      the lines of its diagnostics did not come whole. On mod+q the old WM
      keeps running. At the session\'s start the last WM that built starts.
      The compositor raises it, with what says which. Its next step names the
      kept build log, which holds the check\'s stdout and stderr. A check whose
      diagnostics read raises no code of its own: each of them enters the
      ring.
      -}
      CodeBuildCheckFailed
    | {- | A value of the config ran past the config\'s step budget when the WM\'s
      load forced it, so the load stopped it. It covers each value the code
      for a value that threw, above, names. The WM\'s load raises it, with the
      value as its subject and the binding\'s place as its location. A throw
      and a run past the budget count apart. The config fails to load as for
      a string that is no key, above.
      -}
      CodeConfigValueRanPast
    | {- | The new WM\'s check of its config did not finish within the front door\'s
      time limit, so the front door stopped it. The check is its --check run,
      on mod+q or at the session\'s start. On mod+q the old WM keeps running.
      At the session\'s start the last WM that built starts. The compositor
      raises it, with a next step that names what to look for. That is a
      config value that never ends, or a main that waits before it calls
      wmonad. The next step also names the kept build log.
      -}
      CodeBuildCheckTimedOut
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Code where
    number CodeStepThrew = 0
    number CodeWmExited = 1
    number CodeHelloRefused = 2
    number CodeWmDidNotStart = 3
    number CodeWmEnded = 4
    number CodeStepOverBudget = 5
    number CodeFaultBudgetSpent = 6
    number CodeLogRecordThrew = 7
    number CodeBuildStepFailed = 8
    number CodeBuildLeftNoWm = 9
    number CodeBuildToolMissing = 10
    number CodeBuildCannotWrite = 11
    number CodeBuildNoResult = 12
    number CodeBuildDidNotStart = 13
    number CodeLogRecordOverBudget = 14
    number CodeKeyNotAKey = 15
    number CodeKeyUnknownName = 16
    number CodeKeyBoundTwice = 17
    number CodeKeyReserved = 18
    number CodeConfigValueThrew = 19
    number CodeBuildCheckFailed = 20
    number CodeConfigValueRanPast = 21
    number CodeBuildCheckTimedOut = 22

instance Wire.Since Code where
    since CodeStepThrew = 5
    since CodeWmExited = 5
    since CodeHelloRefused = 5
    since CodeWmDidNotStart = 5
    since CodeWmEnded = 5
    since CodeStepOverBudget = 6
    since CodeFaultBudgetSpent = 6
    since CodeLogRecordThrew = 6
    since CodeBuildStepFailed = 7
    since CodeBuildLeftNoWm = 7
    since CodeBuildToolMissing = 7
    since CodeBuildCannotWrite = 7
    since CodeBuildNoResult = 7
    since CodeBuildDidNotStart = 7
    since CodeLogRecordOverBudget = 7
    since CodeKeyNotAKey = 8
    since CodeKeyUnknownName = 8
    since CodeKeyBoundTwice = 8
    since CodeKeyReserved = 8
    since CodeConfigValueThrew = 8
    since CodeBuildCheckFailed = 8
    since CodeConfigValueRanPast = 8
    since CodeBuildCheckTimedOut = 8

instance Wire.Wire Code where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Code" $ \case
        0 -> Just CodeStepThrew
        1 -> Just CodeWmExited
        2 -> Just CodeHelloRefused
        3 -> Just CodeWmDidNotStart
        4 -> Just CodeWmEnded
        5 -> Just CodeStepOverBudget
        6 -> Just CodeFaultBudgetSpent
        7 -> Just CodeLogRecordThrew
        8 -> Just CodeBuildStepFailed
        9 -> Just CodeBuildLeftNoWm
        10 -> Just CodeBuildToolMissing
        11 -> Just CodeBuildCannotWrite
        12 -> Just CodeBuildNoResult
        13 -> Just CodeBuildDidNotStart
        14 -> Just CodeLogRecordOverBudget
        15 -> Just CodeKeyNotAKey
        16 -> Just CodeKeyUnknownName
        17 -> Just CodeKeyBoundTwice
        18 -> Just CodeKeyReserved
        19 -> Just CodeConfigValueThrew
        20 -> Just CodeBuildCheckFailed
        21 -> Just CodeConfigValueRanPast
        22 -> Just CodeBuildCheckTimedOut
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

instance Wire.Since Severity where
    since SeverityError = 5
    since SeverityWarning = 5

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
    , diagnosticLocation :: !(Maybe Log.LogLocation)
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
        !(Maybe Log.LogLocation)
        !(Maybe Text)
        !(Maybe Text)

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
