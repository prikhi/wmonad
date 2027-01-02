{- | Hedgehog generators for every message and enum of the schema in
protocol, and a round trip of every message, for the tests.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Gen.Generated (
    depth,
    genDiagnosticsCode,
    genDiagnosticsSeverity,
    genDiagnosticsDiagnostic,
    genDiagnosticsSpawnFailed,
    genInputPoint,
    genInputEntered,
    genInputClicked,
    genInputOutputEntered,
    genInputOutputClicked,
    genInputFocus,
    genInputWarpPointer,
    genLogLevel,
    genLogThreshold,
    genLogLogFilterSet,
    genLogLogDirective,
    genLogLogBatch,
    genLogLogRecord,
    genLogLogField,
    genLogLogValue,
    genLogLogLocation,
    genOutputsRect,
    genOutputsConnected,
    genSessionHello,
    genSessionHelloAck,
    genSessionHelloRefused,
    genSessionSessionStart,
    genSessionClock,
    genSessionClockChanged,
    genSessionManageStart,
    genSessionEvent,
    genSessionManageFinish,
    genSessionCommand,
    genSessionHelloVersion,
    genSessionSessionStartFacts,
    genWindowsProps,
    genWindowsOpened,
    genWindowsChanged,
    genWindowsClosed,
    genWindowsSetGeometry,
    genWindowsSetBorder,
    genWindowsRaise,
    genWindowsPropsX11,
    roundTrips,
    roundTrip,
) where

import Hedgehog (Gen, Property, forAll, property, tripping)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import WMonad.Protocol.Generated.Diagnostics qualified as Diagnostics
import WMonad.Protocol.Generated.Input qualified as Input
import WMonad.Protocol.Generated.Log qualified as Log
import WMonad.Protocol.Generated.Outputs qualified as Outputs
import WMonad.Protocol.Generated.Session qualified as Session
import WMonad.Protocol.Generated.Windows qualified as Windows
import WMonad.Protocol.Wire (Wire, fromBytes, toBytes)

{- | How many lists or maps of messages deep a value goes before they are
empty.
-}
depth :: Int
depth = 3

-- | Any @Code@.
genDiagnosticsCode :: Int -> Gen Diagnostics.Code
genDiagnosticsCode _ = Gen.element [Diagnostics.CodeStepThrew, Diagnostics.CodeWmExited, Diagnostics.CodeHelloRefused, Diagnostics.CodeWmDidNotStart, Diagnostics.CodeWmEnded, Diagnostics.CodeStepOverBudget, Diagnostics.CodeFaultBudgetSpent, Diagnostics.CodeLogRecordThrew, Diagnostics.CodeBuildStepFailed, Diagnostics.CodeBuildLeftNoWm, Diagnostics.CodeBuildToolMissing, Diagnostics.CodeBuildCannotWrite, Diagnostics.CodeBuildNoResult, Diagnostics.CodeBuildDidNotStart, Diagnostics.CodeLogRecordOverBudget, Diagnostics.CodeKeyNotAKey, Diagnostics.CodeKeyUnknownName, Diagnostics.CodeKeyBoundTwice, Diagnostics.CodeKeyReserved, Diagnostics.CodeConfigValueThrew, Diagnostics.CodeBuildCheckFailed, Diagnostics.CodeConfigValueRanPast, Diagnostics.CodeBuildCheckTimedOut]

-- | Any @Severity@.
genDiagnosticsSeverity :: Int -> Gen Diagnostics.Severity
genDiagnosticsSeverity _ = Gen.element [Diagnostics.SeverityError, Diagnostics.SeverityWarning]

-- | Any @Diagnostic@, with lists and maps of messages @d@ deep.
genDiagnosticsDiagnostic :: Int -> Gen Diagnostics.Diagnostic
genDiagnosticsDiagnostic d =
    Diagnostics.Diagnostic
        <$> genDiagnosticsCode d
        <*> genDiagnosticsSeverity d
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.maybe (genLogLogLocation d)
        <*> Gen.maybe (Gen.text (Range.linear 0 32) Gen.unicode)
        <*> Gen.maybe (Gen.text (Range.linear 0 32) Gen.unicode)

-- | Any @SpawnFailed@, with lists and maps of messages @d@ deep.
genDiagnosticsSpawnFailed :: Int -> Gen Diagnostics.SpawnFailed
genDiagnosticsSpawnFailed _ =
    Diagnostics.SpawnFailed
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode

-- | Any @Point@, with lists and maps of messages @d@ deep.
genInputPoint :: Int -> Gen Input.Point
genInputPoint _ =
    Input.Point
        <$> Gen.int32 Range.linearBounded
        <*> Gen.int32 Range.linearBounded

-- | Any @Entered@, with lists and maps of messages @d@ deep.
genInputEntered :: Int -> Gen Input.Entered
genInputEntered _ =
    Input.Entered
        <$> Gen.word64 Range.linearBounded

-- | Any @Clicked@, with lists and maps of messages @d@ deep.
genInputClicked :: Int -> Gen Input.Clicked
genInputClicked _ =
    Input.Clicked
        <$> Gen.word64 Range.linearBounded

-- | Any @OutputEntered@, with lists and maps of messages @d@ deep.
genInputOutputEntered :: Int -> Gen Input.OutputEntered
genInputOutputEntered _ =
    Input.OutputEntered
        <$> Gen.text (Range.linear 0 32) Gen.unicode

-- | Any @OutputClicked@, with lists and maps of messages @d@ deep.
genInputOutputClicked :: Int -> Gen Input.OutputClicked
genInputOutputClicked _ =
    Input.OutputClicked
        <$> Gen.text (Range.linear 0 32) Gen.unicode

-- | Any @Focus@, with lists and maps of messages @d@ deep.
genInputFocus :: Int -> Gen Input.Focus
genInputFocus _ =
    Input.Focus
        <$> Gen.maybe (Gen.word64 Range.linearBounded)
        <*> Gen.bool

-- | Any @WarpPointer@, with lists and maps of messages @d@ deep.
genInputWarpPointer :: Int -> Gen Input.WarpPointer
genInputWarpPointer d =
    Input.WarpPointer
        <$> genInputPoint d

-- | Any @Level@.
genLogLevel :: Int -> Gen Log.Level
genLogLevel _ = Gen.element [Log.LevelError, Log.LevelWarn, Log.LevelInfo, Log.LevelDebug, Log.LevelTrace]

-- | Any @Threshold@.
genLogThreshold :: Int -> Gen Log.Threshold
genLogThreshold _ = Gen.element [Log.ThresholdOff, Log.ThresholdError, Log.ThresholdWarn, Log.ThresholdInfo, Log.ThresholdDebug, Log.ThresholdTrace]

-- | Any @LogFilterSet@, with lists and maps of messages @d@ deep.
genLogLogFilterSet :: Int -> Gen Log.LogFilterSet
genLogLogFilterSet d =
    Log.LogFilterSet
        <$> Gen.word64 Range.linearBounded
        <*> genLogThreshold d
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genLogLogDirective (d - 1)))

-- | Any @LogDirective@, with lists and maps of messages @d@ deep.
genLogLogDirective :: Int -> Gen Log.LogDirective
genLogLogDirective d =
    Log.LogDirective
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> genLogThreshold d

-- | Any @LogBatch@, with lists and maps of messages @d@ deep.
genLogLogBatch :: Int -> Gen Log.LogBatch
genLogLogBatch d =
    Log.LogBatch
        <$> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genLogLogRecord (d - 1)))
        <*> Gen.word64 Range.linearBounded
        <*> Gen.word64 Range.linearBounded

-- | Any @LogRecord@, with lists and maps of messages @d@ deep.
genLogLogRecord :: Int -> Gen Log.LogRecord
genLogLogRecord d =
    Log.LogRecord
        <$> genLogLevel d
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genLogLogField (d - 1)))
        <*> Gen.maybe (Gen.word64 Range.linearBounded)
        <*> Gen.list (Range.linear 0 32) (Gen.word64 Range.linearBounded)
        <*> Gen.maybe (genLogLogLocation d)

-- | Any @LogField@, with lists and maps of messages @d@ deep.
genLogLogField :: Int -> Gen Log.LogField
genLogLogField d =
    Log.LogField
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> genLogLogValue d

-- | Any @LogValue@, with lists and maps of messages @d@ deep.
genLogLogValue :: Int -> Gen Log.LogValue
genLogLogValue _ =
    Gen.choice
        [ Log.LogValueText <$> Gen.text (Range.linear 0 32) Gen.unicode
        , Log.LogValueInt <$> Gen.int64 Range.linearBounded
        , Log.LogValueUint <$> Gen.word64 Range.linearBounded
        , Log.LogValueFlag <$> Gen.bool
        ]

-- | Any @LogLocation@, with lists and maps of messages @d@ deep.
genLogLogLocation :: Int -> Gen Log.LogLocation
genLogLogLocation _ =
    Log.LogLocation
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.word32 Range.linearBounded

-- | Any @Rect@, with lists and maps of messages @d@ deep.
genOutputsRect :: Int -> Gen Outputs.Rect
genOutputsRect _ =
    Outputs.Rect
        <$> Gen.int32 Range.linearBounded
        <*> Gen.int32 Range.linearBounded
        <*> Gen.word32 Range.linearBounded
        <*> Gen.word32 Range.linearBounded

-- | Any @Connected@, with lists and maps of messages @d@ deep.
genOutputsConnected :: Int -> Gen Outputs.Connected
genOutputsConnected d =
    Outputs.Connected
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> genOutputsRect d

-- | Any @Hello@, with lists and maps of messages @d@ deep.
genSessionHello :: Int -> Gen Session.Hello
genSessionHello d =
    Session.Hello
        <$> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genSessionHelloVersion (d - 1)))
        <*> Gen.maybe (Gen.text (Range.linear 0 32) Gen.unicode)

-- | Any @HelloAck@, with lists and maps of messages @d@ deep.
genSessionHelloAck :: Int -> Gen Session.HelloAck
genSessionHelloAck _ =
    Session.HelloAck
        <$> Gen.word32 Range.linearBounded
        <*> Gen.word32 Range.linearBounded

-- | Any @HelloRefused@, with lists and maps of messages @d@ deep.
genSessionHelloRefused :: Int -> Gen Session.HelloRefused
genSessionHelloRefused _ =
    Session.HelloRefused
        <$> Gen.text (Range.linear 0 32) Gen.unicode

-- | Any @SessionStart@, with lists and maps of messages @d@ deep.
genSessionSessionStart :: Int -> Gen Session.SessionStart
genSessionSessionStart d =
    Session.SessionStart
        <$> Gen.word64 Range.linearBounded
        <*> Gen.word32 Range.linearBounded
        <*> genSessionSessionStartFacts d
        <*> genSessionClock d

-- | Any @Clock@, with lists and maps of messages @d@ deep.
genSessionClock :: Int -> Gen Session.Clock
genSessionClock _ =
    Session.Clock
        <$> Gen.word64 Range.linearBounded
        <*> Gen.int64 Range.linearBounded

-- | Any @ClockChanged@, with lists and maps of messages @d@ deep.
genSessionClockChanged :: Int -> Gen Session.ClockChanged
genSessionClockChanged d =
    Session.ClockChanged
        <$> genSessionClock d

-- | Any @ManageStart@, with lists and maps of messages @d@ deep.
genSessionManageStart :: Int -> Gen Session.ManageStart
genSessionManageStart d =
    Session.ManageStart
        <$> Gen.word64 Range.linearBounded
        <*> Gen.word64 Range.linearBounded
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genSessionEvent (d - 1)))
        <*> Gen.maybe (Gen.bytes (Range.linear 0 32))
        <*> Gen.maybe (genInputPoint d)

-- | Any @Event@, with lists and maps of messages @d@ deep.
genSessionEvent :: Int -> Gen Session.Event
genSessionEvent d =
    Gen.choice
        [ Session.EventOutputConnected <$> genOutputsConnected d
        , Session.EventWindowOpened <$> genWindowsOpened d
        , Session.EventWindowClosed <$> genWindowsClosed d
        , Session.EventClockChanged <$> genSessionClockChanged d
        , Session.EventWindowChanged <$> genWindowsChanged d
        , Session.EventPointerEntered <$> genInputEntered d
        , Session.EventPointerClicked <$> genInputClicked d
        , Session.EventPointerEnteredOutput <$> genInputOutputEntered d
        , Session.EventPointerClickedOutput <$> genInputOutputClicked d
        , Session.EventSpawnFailed <$> genDiagnosticsSpawnFailed d
        ]

-- | Any @ManageFinish@, with lists and maps of messages @d@ deep.
genSessionManageFinish :: Int -> Gen Session.ManageFinish
genSessionManageFinish d =
    Session.ManageFinish
        <$> Gen.word64 Range.linearBounded
        <*> (if d == 0 then pure [] else Gen.list (Range.linear 0 4) (genSessionCommand (d - 1)))
        <*> Gen.maybe (Gen.bytes (Range.linear 0 32))

-- | Any @Command@, with lists and maps of messages @d@ deep.
genSessionCommand :: Int -> Gen Session.Command
genSessionCommand d =
    Gen.choice
        [ Session.CommandSetGeometry <$> genWindowsSetGeometry d
        , Session.CommandSetBorder <$> genWindowsSetBorder d
        , Session.CommandRaise <$> genWindowsRaise d
        , Session.CommandFocus <$> genInputFocus d
        , Session.CommandWarpPointer <$> genInputWarpPointer d
        , Session.CommandDiagnostic <$> genDiagnosticsDiagnostic d
        ]

-- | Any @Hello.Version@, with lists and maps of messages @d@ deep.
genSessionHelloVersion :: Int -> Gen Session.HelloVersion
genSessionHelloVersion _ =
    Session.HelloVersion
        <$> Gen.word32 Range.linearBounded
        <*> Gen.word32 Range.linearBounded

-- | Any @SessionStart.Facts@, with lists and maps of messages @d@ deep.
genSessionSessionStartFacts :: Int -> Gen Session.SessionStartFacts
genSessionSessionStartFacts _ =
    Session.SessionStartFacts
        <$> Gen.bool
        <*> Gen.bool

-- | Any @Props@, with lists and maps of messages @d@ deep.
genWindowsProps :: Int -> Gen Windows.Props
genWindowsProps d =
    Windows.Props
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.maybe (genWindowsPropsX11 d)

-- | Any @Opened@, with lists and maps of messages @d@ deep.
genWindowsOpened :: Int -> Gen Windows.Opened
genWindowsOpened d =
    Windows.Opened
        <$> Gen.word64 Range.linearBounded
        <*> genWindowsProps d

-- | Any @Changed@, with lists and maps of messages @d@ deep.
genWindowsChanged :: Int -> Gen Windows.Changed
genWindowsChanged d =
    Windows.Changed
        <$> Gen.word64 Range.linearBounded
        <*> genWindowsProps d

-- | Any @Closed@, with lists and maps of messages @d@ deep.
genWindowsClosed :: Int -> Gen Windows.Closed
genWindowsClosed _ =
    Windows.Closed
        <$> Gen.word64 Range.linearBounded

-- | Any @SetGeometry@, with lists and maps of messages @d@ deep.
genWindowsSetGeometry :: Int -> Gen Windows.SetGeometry
genWindowsSetGeometry d =
    Windows.SetGeometry
        <$> Gen.word64 Range.linearBounded
        <*> genOutputsRect d

-- | Any @SetBorder@, with lists and maps of messages @d@ deep.
genWindowsSetBorder :: Int -> Gen Windows.SetBorder
genWindowsSetBorder _ =
    Windows.SetBorder
        <$> Gen.word64 Range.linearBounded
        <*> Gen.bool

-- | Any @Raise@, with lists and maps of messages @d@ deep.
genWindowsRaise :: Int -> Gen Windows.Raise
genWindowsRaise _ =
    Windows.Raise
        <$> Gen.word64 Range.linearBounded

-- | Any @Props.X11@, with lists and maps of messages @d@ deep.
genWindowsPropsX11 :: Int -> Gen Windows.PropsX11
genWindowsPropsX11 _ =
    Windows.PropsX11
        <$> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode
        <*> Gen.text (Range.linear 0 32) Gen.unicode

{- | A round trip through the bytes of every message and enum, by its family
and name.
-}
roundTrips :: [(String, Property)]
roundTrips =
    [ ("diagnostics Code", roundTrip (genDiagnosticsCode depth))
    , ("diagnostics Severity", roundTrip (genDiagnosticsSeverity depth))
    , ("diagnostics Diagnostic", roundTrip (genDiagnosticsDiagnostic depth))
    , ("diagnostics SpawnFailed", roundTrip (genDiagnosticsSpawnFailed depth))
    , ("input Point", roundTrip (genInputPoint depth))
    , ("input Entered", roundTrip (genInputEntered depth))
    , ("input Clicked", roundTrip (genInputClicked depth))
    , ("input OutputEntered", roundTrip (genInputOutputEntered depth))
    , ("input OutputClicked", roundTrip (genInputOutputClicked depth))
    , ("input Focus", roundTrip (genInputFocus depth))
    , ("input WarpPointer", roundTrip (genInputWarpPointer depth))
    , ("log Level", roundTrip (genLogLevel depth))
    , ("log Threshold", roundTrip (genLogThreshold depth))
    , ("log LogFilterSet", roundTrip (genLogLogFilterSet depth))
    , ("log LogDirective", roundTrip (genLogLogDirective depth))
    , ("log LogBatch", roundTrip (genLogLogBatch depth))
    , ("log LogRecord", roundTrip (genLogLogRecord depth))
    , ("log LogField", roundTrip (genLogLogField depth))
    , ("log LogValue", roundTrip (genLogLogValue depth))
    , ("log LogLocation", roundTrip (genLogLogLocation depth))
    , ("outputs Rect", roundTrip (genOutputsRect depth))
    , ("outputs Connected", roundTrip (genOutputsConnected depth))
    , ("session Hello", roundTrip (genSessionHello depth))
    , ("session HelloAck", roundTrip (genSessionHelloAck depth))
    , ("session HelloRefused", roundTrip (genSessionHelloRefused depth))
    , ("session SessionStart", roundTrip (genSessionSessionStart depth))
    , ("session Clock", roundTrip (genSessionClock depth))
    , ("session ClockChanged", roundTrip (genSessionClockChanged depth))
    , ("session ManageStart", roundTrip (genSessionManageStart depth))
    , ("session Event", roundTrip (genSessionEvent depth))
    , ("session ManageFinish", roundTrip (genSessionManageFinish depth))
    , ("session Command", roundTrip (genSessionCommand depth))
    , ("session Hello.Version", roundTrip (genSessionHelloVersion depth))
    , ("session SessionStart.Facts", roundTrip (genSessionSessionStartFacts depth))
    , ("windows Props", roundTrip (genWindowsProps depth))
    , ("windows Opened", roundTrip (genWindowsOpened depth))
    , ("windows Changed", roundTrip (genWindowsChanged depth))
    , ("windows Closed", roundTrip (genWindowsClosed depth))
    , ("windows SetGeometry", roundTrip (genWindowsSetGeometry depth))
    , ("windows SetBorder", roundTrip (genWindowsSetBorder depth))
    , ("windows Raise", roundTrip (genWindowsRaise depth))
    , ("windows Props.X11", roundTrip (genWindowsPropsX11 depth))
    ]

-- | The value reads back from its bytes.
roundTrip :: (Wire a, Eq a, Show a) => Gen a -> Property
roundTrip gen = property $ do
    value <- forAll gen
    tripping value toBytes fromBytes
