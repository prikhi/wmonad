{-# LANGUAGE OverloadedStrings #-}

{- | The WM serves manage cycles (#24): each @ManageStart@ goes through the
core, and its records and commands go back, against the scripted socket.
-}
module ManageTest (tests) where

import Control.Arrow ((&&&))
import Control.Concurrent (forkIO, myThreadId, throwTo)
import Control.Concurrent.STM (TBQueue, TMVar, atomically, flushTBQueue, lengthTBQueue, newEmptyTMVarIO, newTVarIO, putTMVar, readTBQueue, readTVar, retry, takeTMVar, writeTVar)
import Control.Exception (ArithException (Overflow), AsyncException (StackOverflow), ErrorCall (ErrorCall), SomeException, evaluate, throw, toException, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (isJust)
import Data.Text qualified as Text
import Data.Word (Word32, Word64)
import Effectful (runEff)
import Effectful.Concurrent (runConcurrent)
import GHC.Stack (HasCallStack)
import Numeric.Natural (Natural)
import Test.Assert (assertAll, assertContains, assertDistinct, assertElem, assertJust, assertLeft, assertLength, assertMatch, assertMatch_, assertNotContains, assertNothing, assertPredicate, assertRight, matching, satisfying, throwsWhenForced, withDetail)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, assertFailure, testCase, (@?=))
import WMonad.Core (Config (configBorders, configFaultBudget, configFocusStyle, configLayouts, configStepBudget, configTags, configWarp), Effect, Event (Event), EventKind (OutputConnected, PointerClicked, PointerClickedOutput, PointerEntered, PointerEnteredOutput, Started, StateRestored, WindowChanged, WindowClosed, WindowOpened), StandIns (EveryStandIn), defaultConfig, placeStandIns, savedState, withStandIns)
import WMonad.Core.Budget (FaultBudgetError (FaultBudgetNoFailures, FaultBudgetNoWindow), StepBudget, StepBudgetError (StepBudgetZero), defaultFaultBudget, defaultStepBudget, faultBudget, faultBudgetFailures, faultBudgetWindow, stepBudget, stepBudgetMillis)
import WMonad.Core.ChoiceName (mkChoiceName)
import WMonad.Core.ConfigCode (Blame (Blame, blameLocation, blameSlot, blameSubject), Blamed (blamedBy), ChoiceKind (BordersChoice, FocusStyleChoice, RatioEdgeChoice), Slot (ChoiceSlot, LayoutSlot), StepTimeout (StepTimeout), Subject (ChoiceSubject, LayoutSubject), timedOut)
import WMonad.Core.Layout (Framing (Framing, framingAlone, framingFullscreen, framingOutputs), Layout, Rect (Rect), Shape (Tiles), arrange, borders, bordersName, bordersPick, layout, mkLayoutName, named, smartBorders)
import WMonad.Core.Log (Field (Field), Filter (Filter), Level (Debug, Warn), LogRecord (LogRecord, recordLevel, recordMessage, recordTarget), Threshold (Off, Through), Value (TextValue, UIntValue, WindowValue), runLogW, targetText)
import WMonad.Core.Log qualified as CoreLog
import WMonad.Core.Model (emptyModel)
import WMonad.Core.Model.Tag (TagId (TagId, tagName, tagOutput))
import WMonad.Core.Pointer (Fractions (Fractions, fractionAcross, fractionDown), focusStyle, focusStyleName, warpInto)
import WMonad.Core.Random (Seed (Seed))
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Fixture.Sample (Choice (..))
import WMonad.Protocol.Generated.Diagnostics qualified as D
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Version qualified as Version
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (Since (since), toBytes)
import WMonad.Runtime.Diagnostic (Code (CodeFaultBudgetSpent, CodeHelloRefused, CodeLogRecordThrew, CodeStepOverBudget, CodeStepThrew, CodeWmExited), Diagnostic (diagnosticWhat), commandsOverBudget, commandsStep, commandsThrew, errorThrew, faultBudgetSpent, logRecordOverBudget, logRecordThrew, renderCode, spanText, stepOverBudget, stepThrew, stockAttemptOverBudget, stoodInOverBudget, stoodInThrew, whatCap)
import WMonad.Runtime.Faults (Failure (RanOver, Threw))
import WMonad.Runtime.Frame (FrameError (ZeroLength), encodeFrame, takeFrame)
import WMonad.Runtime.Hello (Agreed (Agreed))
import WMonad.Runtime.LogQueue (Placement (InBatch), batchCap, place, recordBudget, startPacking)
import WMonad.Runtime.Manage (Gated (gatedKept, gatedLogged), ServeEnd (BadFrame, Closed, UnexpectedFrame), coreEvent, gateValues, serve, stepName, wireCommand, wireRecord)
import WMonad.Runtime.Run (chunkBudget, replySlots)
import WMonad.Runtime.Socket (Chunks, newChunks, newReplies, offerChunk, repliesQueue, runQueuedSocket, runScriptedSocket, runScriptedSocketWithRoom)
import WMonad.Runtime.StepTimer (Budgeted (Ended, PastBudget), budgetMicros, runStepsAs, runStepsScripted, runStepsTaking, withinBudget)
import WMonad.Test (blamedOf, firstTagOf, madeAt, outputNamed, plainProps, recordFacts, runUnlogged, tagNamed, tiling, valid, window)
import WMonad.Test.Deadline (withinDeadline)
import WMonad.Test.FakeCompositor (WmFrame (WmBatch, WmFinish), wmFrame)
import WMonad.Test.Model (withBordersPick)
import WMonad.Test.Session (changed, closed, connected, opened, screen, sessionStart)

tests :: TestTree
tests =
    testGroup
        "Manage"
        [ testCase "a cycle is answered with the commands the core gives for its events" oneCycle
        , testCase "the model carries over from one cycle to the next" twoCycles
        , testCase "a window's change on the wire reaches the core as its new props" windowChanged
        , testCase "a cycle in which no step runs answers with the model as it stands" emptyCycle
        , testCase "records follow the answer, under the filter the compositor set" records
        , testCase "the WM makes one info record when it starts serving, under the first filter" servingStarts
        , testCase "a filter that drops info at the first cycle makes no start record, and a later filter makes none" servingStartsUnderFirstFilterOnly
        , testCase "the start record comes once, however often the filter changes" servingStartsOnce
        , testCase "each record names the cycle it was made in" recordEvents
        , testCase "a step's own records go in the cycle's batch" coreRecords
        , testCase "a duplicate-open warning carries its window in windows, and a record with no window carries none" duplicateOpenWindow
        , testCase "wireRecord lists each window once, in field order, and sends each as an unsigned number" wireRecordWindows
        , testCase "a step whose choice throws runs again with the default choice of its kind, with an error record, and the cycle is answered" throwing
        , testCase "a window whose opening step's layout throws opens, placed by tall, and stays in the model" layoutStandsIn
        , testCase "a cycle in which no step runs, whose layout throws, answers with tall's commands in its place" emptyCycleStandsIn
        , testCase "a step that overflows the stack is dropped, blaming no config code" overflowing
        , testCase "a step that throws a long error sends its record cut, with the length it had" longThrow
        , testCase "the steps after a dropped one start from the model before it" afterDropped
        , testCase "a cycle whose every step throws answers with the model as it stands" allThrow
        , testCase "a compositor whose minor lacks diagnostics gets none, and one warning" olderCompositor
        , testCase "a code shows as WMONAD and its number in four digits" codesRender
        , testCase "a step's diagnostic carries its error cut to the cap" stepThrewCut
        , testCase "each kind of step has a name of its own" stepNames
        , testCase "a step's diagnostic is an error with the guard's code, naming the step and its error" stepThrewShape
        , testCase "the diagnostic of a step run again with stock code names the code, where it runs and the stock code that ran in its place" stoodInShape
        , testCase "a step whose attempt with stock code fails outside config code is dropped, blaming none" standInRunFails
        , testCase "a step whose attempt with stock code throws in a choice's code runs again with that choice replaced too, counting each" standInRunFailsElsewhere
        , testCase "a step that throws in one layout on two tags runs with stock code on both, and its window enters the model" standInsAddUp
        , testCase "a step whose error message throws too is answered, its diagnostic saying the message threw" messageThrowsToo
        , testCase "a throw in the cycle's window commands says the cycle sent no commands" commandsThrewShape
        , testGroup
            "budgets"
            [ testCase "a step that passes its budget in a choice runs again with the stock config, naming the choice and the place the config made it" choicePastBudget
            , testCase "a step that passes its budget in a layout runs again with tall, naming the layout and the place the config made it" layoutPastBudget
            , testCase "a step whose layout throws runs again with tall, naming the layout by the name named gives it and the place the config made it" layoutThrows
            , testCase "a step past its budget in a layout runs once more with the stock config: a choice that would throw runs no code, and only the layout counts" pastBudgetStocksAll
            , testCase "a step whose attempt with the stock config passes its budget too is dropped, with no attempt after it" stockAttemptPastBudget
            , testCase "a step past its budget in no counted config code runs once more with the stock config, counting nothing, and is dropped when that attempt passes it too" uncountedPastBudgetStocksAll
            , testCase "a choice's steps past the budget count toward its fault budget, and its tenth spends it" pastBudgetSpendsFaultBudget
            , testCase "a choice quarantined for steps past the budget runs its code again once the window of the first ends" overrunQuarantineEnds
            , testCase "a step past its budget outside config code runs once more with the stock config, and is dropped when that attempt passes it too, blaming none and never counted" pastBudgetOutsideConfigCode
            , testCase "a step whose error text passes its budget is dropped, its diagnostic showing the guard's text" errorTextPastBudget
            , testCase "a step that meets an earlier step's budget exception is dropped as a throw, never counted, and the next step runs" staleTimeout
            , testCase "a step whose error text meets an earlier step's budget exception is dropped, its diagnostic showing the guard's text" staleTimeoutInErrorText
            , localOption (mkTimeout 10_000_000) $
                testCase "the step timer stops a running step thrown its own exception, and lets an earlier step's through" timerStopsRunningStep
            , testCase "the test double stops a step past its budget, blaming no config code, and keeps one at it" doubleUnblamed
            , testCase "the real step timer waits a budget's milliseconds in microseconds" realTimer
            , testCase "a step at the config's step budget is kept, and one past it runs once more with the stock config, then is dropped with an error record" pastConfigBudget
            , testCase "a step budget's diagnostic names the step and the budget" stepOverBudgetShape
            , testCase "a diagnostic's time span reads as wmonad log --since takes one" spanTexts
            , testCase "a choice's tenth throw in the window quarantines it with one warning, past the window, until the WM restarts" faultBudgetTrips
            , testCase "only the quarantined choice gives way to stock code: another choice still runs, and its throws have their diagnostics" faultBudgetPerSubject
            , testCase "a quarantined layout runs tall on its tag alone, without running its code, and the same layout on another tag runs" quarantineStandsIn
            , testCase "a step that ran again with stock code gives its warp that stock code: each failing step counts once, and the tenth spends the budget" warpStandsIn
            , testCase "two tags' layouts that share a name count their throws apart" slotsCountApart
            , testCase "a throw that blames no config code, or a step past its budget, never counts" untaggedNeverCounted
            , testCase "a fault budget's diagnostic is a warning naming the subject, where it runs, its stock code and what ends the quarantine" faultBudgetSpentShape
            , testCase "the diagnostics of one layout on each tag and at each place in the list, and its two kinds of quarantine, list apart in the ring" slotsListApart
            , testCase "the budgets refuse zero, and default to 50 ms and 10 failures in 60 s" budgetValues
            ]
        , testCase "a log record that throws gives a warning diagnostic at the record's place" logRecordThrewShape
        , testCase "a log record past the step budget gives a warning diagnostic of its own code at the record's place" logRecordOverBudgetShape
        , testCase "a compositor at minor 5 gets no diagnostic of a newer code, and one warning a session" newerCodeWithheld
        , testCase "a failed spawn from the compositor reaches no step, with a debug record" spawnFailedDropped
        , testCase "frames split across reads, or sharing one, are each read" framesRead
        , testCase "serving ends on a closed socket, an unexpected frame or a bad one" ends
        , testCase "a flood of records is capped per batch and per cycle, and its drops are counted" flood
        , testCase "records a cycle could not send go out in the next" leftovers
        , testCase "a record no batch can hold goes out cut, with the length it had" tooBig
        , testCase "records keep the filter generation they were made under" generations
        , testCase "a full batch with the widest count and generation stays under its cap" widest
        , localOption (mkTimeout 10_000_000) $
            testCase "a cycle is read and answered while its log batches wait for a stalled writer" stalledWriter
        , testCase "a batch with no room at a change of filter generation goes back whole" refusedAtGeneration
        , localOption (mkTimeout 10_000_000) $
            testCase "the reply queue holds a cycle's answer and four batches with a slot to spare" replyRoom
        , testCase "gateValues withholds a newer variant and logs one record" gateValuesLogsOnce
        , testCase "gateValues logs no second record once it has logged" gateValuesLogsNoSecond
        , testCase "gateValues keeps every variant at the agreed minor" gateValuesAtAgreed
        , testCase "gateValues logs nothing when nothing is withheld" gateValuesNothingWithheld
        , testCase "gateValues keeps nothing and logs nothing when given no values" gateValuesNoValues
        , testCase "gateValues logs one record for a single withheld value" gateValuesSingleWithheld
        , testCase "gateValues keeps a logged flag when nothing is withheld" gateValuesKeepsLogged
        , testCase "gateValues logs the highest since among the withheld values" gateValuesHighestSince
        , testCase "gateValues keeps several values in their input order" gateValuesKeepsInputOrder
        ]

agreed :: Agreed
agreed = Agreed Version.major Version.minor sessionStart

-- | A filter that lets warnings for @wm.runtime@ through.
warnFilter :: Filter
warnFilter = Filter Off [("wm.runtime", Through Warn)]

-- | The fixture's since-1 variant.
word :: Choice
word = ChoiceWord "w"

-- | The fixture's since-0 variant.
number :: Choice
number = ChoiceNumber 4

{- | A value with the minor it arrived in, for the gate tests.
The fixture's values arrive only in minors 0 and 1.
-}
type Dated :: Type
newtype Dated = Dated
    { datedSince :: Word32
    }
    deriving stock (Eq, Show)

instance Since Dated where
    since = datedSince

-- | A log record as its level, target and fields, and its message.
whole :: LogRecord -> ((Level, Text.Text, [Field]), Text.Text)
whole record = (recordFacts record, recordMessage record)

gateValuesLogsOnce :: Assertion
gateValuesLogsOnce = do
    let (gated, made) = runLogW warnFilter (gateValues 0 False [word, number, word])
    gatedKept gated @?= [number]
    gatedLogged gated @?= True
    map whole made @?= [((Warn, "wm.runtime", [Field "since" (UIntValue 1), Field "agreed" (UIntValue 0)]), "the compositor's protocol version lacks a value the WM made; it is not sent")]

gateValuesLogsNoSecond :: Assertion
gateValuesLogsNoSecond = do
    let (gated, made) = runLogW warnFilter (gateValues 0 True [word, number, word])
    gatedKept gated @?= [number]
    gatedLogged gated @?= True
    made @?= []

gateValuesAtAgreed :: Assertion
gateValuesAtAgreed = do
    let (gated, made) = runLogW warnFilter (gateValues 1 False [word, number, word])
    gatedKept gated @?= [word, number, word]
    gatedLogged gated @?= False
    made @?= []

gateValuesNothingWithheld :: Assertion
gateValuesNothingWithheld = do
    let (gated, made) = runLogW warnFilter (gateValues 0 False [number])
    gatedKept gated @?= [number]
    gatedLogged gated @?= False
    made @?= []

gateValuesNoValues :: Assertion
gateValuesNoValues = do
    let (gated, made) = runLogW warnFilter (gateValues 0 False ([] :: [Choice]))
    gatedKept gated @?= []
    gatedLogged gated @?= False
    made @?= []

gateValuesSingleWithheld :: Assertion
gateValuesSingleWithheld = do
    let (gated, made) = runLogW warnFilter (gateValues 0 False [word])
    gatedKept gated @?= []
    gatedLogged gated @?= True
    map whole made @?= [((Warn, "wm.runtime", [Field "since" (UIntValue 1), Field "agreed" (UIntValue 0)]), "the compositor's protocol version lacks a value the WM made; it is not sent")]

gateValuesKeepsLogged :: Assertion
gateValuesKeepsLogged = do
    let (gated, made) = runLogW warnFilter (gateValues 0 True [number])
    gatedKept gated @?= [number]
    gatedLogged gated @?= True
    made @?= []

gateValuesHighestSince :: Assertion
gateValuesHighestSince = do
    -- The withheld values arrive in minors 2, 5 and 3, in that order,
    -- so the highest is neither the first nor the last of them.
    let (gated, made) = runLogW warnFilter (gateValues 1 False [Dated 2, Dated 0, Dated 5, Dated 3])
    gatedKept gated @?= [Dated 0]
    gatedLogged gated @?= True
    map whole made @?= [((Warn, "wm.runtime", [Field "since" (UIntValue 5), Field "agreed" (UIntValue 1)]), "the compositor's protocol version lacks a value the WM made; it is not sent")]

gateValuesKeepsInputOrder :: Assertion
gateValuesKeepsInputOrder = do
    -- The kept numbers come in as 3, 1 and 2, with a withheld word
    -- between each pair, so reversing or sorting them changes the list.
    let (gated, made) = runLogW warnFilter (gateValues 0 False [ChoiceNumber 3, word, ChoiceNumber 1, word, ChoiceNumber 2])
    gatedKept gated @?= [ChoiceNumber 3, ChoiceNumber 1, ChoiceNumber 2]
    gatedLogged gated @?= True
    map whole made @?= [((Warn, "wm.runtime", [Field "since" (UIntValue 1), Field "agreed" (UIntValue 0)]), "the compositor's protocol version lacks a value the WM made; it is not sent")]

cycleOf :: Word -> Word -> [S.Event] -> ByteString
cycleOf seq_ now events = encodeFrame (S.ManageStart (fromIntegral seq_) (fromIntegral now) events Nothing Nothing)

-- | What 'serve' sent, as frames, and how it ended, with every step taking no time.
served :: Config -> [ByteString] -> IO (ServeEnd, [Sent])
served = servedTaking 0

{- | What 'serve' sent, as frames, and how it ended, with each step given
the next outcome of the script ('runStepsScripted').
-}
servedScripted :: [Budgeted ()] -> Config -> [ByteString] -> IO (ServeEnd, [Sent])
servedScripted script config bytes = do
    (end, sent) <- runEff (runScriptedSocket bytes (runStepsScripted script (serve config agreed "")))
    pure (end, map decodeSent sent)

-- | What 'serve' sent, as frames, and how it ended, with every step taking this many milliseconds.
servedTaking :: Word32 -> Config -> [ByteString] -> IO (ServeEnd, [Sent])
servedTaking took config script = do
    (end, sent) <- runEff (runScriptedSocket script (runStepsTaking took (serve config agreed "")))
    pure (end, map decodeSent sent)

{- | What 'serve' sent, as frames, and how it ended, with every step run
as step 'currentStep' under the test timer: a step passes its budget when
it throws that step's 'StepTimeout', as 'pastBudget' does.
-}
servedAs :: Config -> [ByteString] -> IO (ServeEnd, [Sent])
servedAs config script = do
    (end, sent) <- runEff (runConcurrent (runScriptedSocket script (runStepsAs currentStep (serve config agreed ""))))
    pure (end, map decodeSent sent)

-- | The number every step of 'servedAs' runs as.
currentStep :: Word64
currentStep = 2

-- | The number of a step before 'currentStep'.
earlierStep :: Word64
earlierStep = 1

{- | Code that passes the current step's budget: it throws the exception
the timer throws a step past its budget. Thrown in config code, 'call'
blames it as it blames a timer's, which it rethrows as a plain exception.
-}
pastBudget :: a
pastBudget = throw (StepTimeout currentStep)

{- | A value that an earlier step's budget stopped: it throws that step's
exception each time it is forced.
-}
stale :: a
stale = throw (StepTimeout earlierStep)

-- | One frame the WM sent.
type Sent :: Type
data Sent = Finish S.ManageFinish | Batch L.LogBatch | Other String
    deriving stock (Eq, Show)

decodeSent :: ByteString -> Sent
decodeSent bytes = case takeFrame S.frameCap bytes of
    Right (Just (frame, "")) -> case wmFrame frame of
        Just (Right (WmFinish finish)) -> Finish finish
        Just (Right (WmBatch batch)) -> Batch batch
        other -> Other (show other)
    other -> Other (show other)

-- | The core's commands after these events, from the session's start.
coreCommands :: Config -> [EventKind] -> [S.Command]
coreCommands config kinds =
    let (_, effects) = runUnlogged config emptyModel (Event (Time 2000) (Started (Seed 7)) : [Event (Time 5) kind | kind <- kinds])
     in map wireCommand (lastOf effects)
  where
    lastOf :: [[Effect]] -> [Effect]
    lastOf = foldl (\_ x -> x) []

{- | The state the core's model saves after these events, from the
session's start: what the WM's first answer carries.
-}
coreState :: Config -> [EventKind] -> Maybe ByteString
coreState config kinds =
    let (model, _) = runUnlogged config emptyModel (Event (Time 2000) (Started (Seed 7)) : [Event (Time 5) kind | kind <- kinds])
     in Just (savedState config model)

-- | The core's events for 'connected' and @opened 1@.
placedOne :: [EventKind]
placedOne = [OutputConnected (outputNamed "DP-1") (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "w1")]

oneCycle :: Assertion
oneCycle = do
    (end, sent) <- served defaultConfig [cycleOf 1 5 [connected, opened 1]]
    end @?= Closed
    -- Positive control: the core places the window, so there is something to answer.
    assertLength "the commands the core gives for one placed window" 3 (coreCommands defaultConfig placedOne)
    sent @?= [Finish (S.ManageFinish 1 (coreCommands defaultConfig placedOne) (coreState defaultConfig placedOne))]

twoCycles :: Assertion
twoCycles = do
    (_, sent) <- served defaultConfig [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 [opened 2]]
    commands <- assertMatch "the frames sent for two cycles" (matching "two answers, the second to cycle 2" (\case [_, Finish (S.ManageFinish 2 commands _)] -> Just commands; _ -> Nothing)) sent
    commands @?= coreCommands defaultConfig (placedOne <> [WindowOpened (window 2) (plainProps "w2")])

windowChanged :: Assertion
windowChanged =
    fst (runLogW (Filter Off []) (coreEvent (Time 5) (changed 1 "renamed")))
        @?= Just (Event (Time 5) (WindowChanged (window 1) (plainProps "renamed")))

emptyCycle :: Assertion
emptyCycle = do
    (_, sent) <- served defaultConfig [cycleOf 4 5 []]
    sent @?= [Finish (S.ManageFinish 4 [S.CommandFocus (I.Focus Nothing False)] (coreState defaultConfig []))]
    -- After a cycle that placed a window, an empty one says where it still is.
    (_, later) <- served defaultConfig [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 []]
    -- Its state is the one the cycle before sent, so it sends none.
    drop 1 later @?= [Finish (S.ManageFinish 2 (coreCommands defaultConfig placedOne) Nothing)]

-- | A filter set that lets warnings and more through, of this generation.
warnings :: Word -> ByteString
warnings generation = encodeFrame (L.LogFilterSet (fromIntegral generation) L.ThresholdWarn [])

-- | A filter set that lets info and more through, of this generation.
infoFilter :: Word -> ByteString
infoFilter generation = encodeFrame (L.LogFilterSet (fromIntegral generation) L.ThresholdInfo [])

-- | A filter set that lets debug and more through, of this generation.
debugFilter :: Word -> ByteString
debugFilter generation = encodeFrame (L.LogFilterSet (fromIntegral generation) L.ThresholdDebug [])

records :: Assertion
records = do
    -- Without a filter set, nothing is logged.
    (_, quiet) <- served defaultConfig [cycleOf 1 5 [S.EventOutputConnected (O.Connected "" screen)]]
    -- With no output, the answer gives the keyboard to no window.
    quiet @?= [Finish (S.ManageFinish 1 [S.CommandFocus (I.Focus Nothing False)] (coreState defaultConfig []))]
    (_, sent) <- served defaultConfig [warnings 3, cycleOf 1 5 [S.EventOutputConnected (O.Connected "" screen)]]
    record <- assertMatch "the frames sent under a filter of warnings" (matching "the answer, then a batch of one record" (\case [Finish (S.ManageFinish 1 [S.CommandFocus (I.Focus Nothing False)] _), Batch (L.LogBatch [record] 0 3)] -> Just record; _ -> Nothing)) sent
    (L.logRecordLevel record, L.logRecordTarget record) @?= (L.LevelWarn, "wm.runtime")

recordEvents :: Assertion
recordEvents = do
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 3 5 [connected, opened 1, opened 1], cycleOf 4 5 [opened 2, opened 2]]
    -- One warning per window id that opens twice, from the core, in each cycle.
    [(L.logRecordTarget r, L.logRecordEvent r) | Batch b <- sent, r <- L.logBatchRecords b] @?= [("wm.core", Just 3), ("wm.core", Just 4)]

-- | Borders that throw once a second window shares the screen.
crowdThrows :: Config
crowdThrows = crowdedBorders (const throwsWhenForced)

{- | Borders that overflow the stack once a second window shares the
screen: a throw that blames no config code, since config code passes an
asynchronous exception on as it came.
-}
crowdOverflows :: Config
crowdOverflows = crowdedBorders (const (throw StackOverflow))

-- | The config with the stock code of the borders choice in its place: the default borders.
bordersStoodIn :: Config -> Config
bordersStoodIn = withStandIns [ChoiceSlot BordersChoice]

-- | The default borders, as the stock code for a borders choice.
smartSubject :: Subject
smartSubject = ChoiceSubject BordersChoice (bordersName smartBorders)

-- | The stock tall layout, as the stock code for a layout.
tallSubject :: Subject
tallSubject = LayoutSubject (valid (mkLayoutName "tall"))

-- | Where the config's first layout runs on the first tag of @DP-1@, which 'connected' connects.
squareSlot :: Slot
squareSlot = LayoutSlot (firstTagOf "DP-1") 0

-- | The event that connects output @DP-2@, right of the one 'connected' connects.
connectedRight :: S.Event
connectedRight = S.EventOutputConnected (O.Connected "DP-2" (O.Rect 1000 0 1000 800))

-- | The pointer's entry onto the empty part of @DP-2@, which gives it the focus.
enteredRight :: S.Event
enteredRight = S.EventPointerEnteredOutput (I.OutputEntered "DP-2")

{- | A layout named @square@ that places a window alone in a square of 10
pixels at the top left of its screen, and throws once two windows share
its tag, with the line the test made it on.
-}
squareLayout :: (Layout, Word32)
squareLayout = madeAt (layout (valid (mkLayoutName "square")) Tiles (\_ (Rect x y _ _) n -> if n > 1 then throw Overflow else replicate n (Rect x y 10 10)))

-- | The default config with the square as its one layout.
squareConfig :: Config
squareConfig = defaultConfig{configLayouts = fst squareLayout :| []}

-- | What a throw of the square blames, where it runs.
squareBlame :: (HasCallStack) => Slot -> IO Blame
squareBlame slot = do
    thrown <- blamedOf (arrange (fst squareLayout) (tiling 0.5 1) (Rect 0 0 100 100) [1, 2 :: Int]) ((`seq` ()) . length)
    by <- blamedBy <$> assertJust "the blame of the square's throw" thrown
    pure by{blameSlot = Just slot}

-- | The square at its place on tag @1@ of the output of this name, as a diagnostic's subject names it.
squareSubject :: Text.Text -> Text.Text
squareSubject output = "the layout \"square\" (number 1 in the config's layouts) on tag \"1\" of output \"" <> output <> "\""

-- | The square at its place on tag @1@ of the output of this name, as a diagnostic names it, with this code.
squareDiagnostic :: Text.Text -> D.Code -> (D.Code, Maybe Text.Text)
squareDiagnostic output code = (code, Just (squareSubject output))

-- | The kinds of 'placedOne' and the opening of window 2.
placedTwo :: [EventKind]
placedTwo = placedOne <> [WindowOpened (window 2) (plainProps "w2")]

-- | The openings of these windows, as 'opened' sends them.
openings :: [Word64] -> [EventKind]
openings numbers = [WindowOpened (window n) (plainProps ("w" <> Text.pack (show n))) | n <- numbers]

{- | The default config with the default borders' names, whose border
pick runs @crowded@ once a second window shares the screen.
-}
crowdedBorders :: (Framing -> Bool) -> Config
crowdedBorders crowded = withBordersPick (\framing -> framingAlone framing || crowded framing)

{- | What a throw of the config's borders blames once a second window
shares the screen: the borders choice, made in 'withBordersPick' for
'crowdedBorders'. The borders must throw there.
-}
crowdBlame :: (HasCallStack) => Config -> IO Blame
crowdBlame config = do
    thrown <- blamedOf (bordersPick (configBorders config) Framing{framingAlone = False, framingOutputs = 1, framingFullscreen = False}) (`seq` ())
    blamedBy <$> assertJust "the blame of the crowded borders' throw" thrown

coreRecords :: Assertion
coreRecords = do
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [connected, opened 1, opened 1]]
    recs <- assertMatch "the frames sent when a window id opens twice" (matching "the answer, then a batch of records" (\case [Finish _, Batch (L.LogBatch recs 0 1)] -> Just recs; _ -> Nothing)) sent
    map (\r -> (L.logRecordLevel r, L.logRecordTarget r)) recs @?= [(L.LevelWarn, "wm.core")]

duplicateOpenWindow :: Assertion
duplicateOpenWindow = do
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [connected, opened 1, opened 1]]
    record <- assertMatch "the frames sent when a window id opens twice" (matching "the answer, then a batch of one record" (\case [Finish _, Batch (L.LogBatch [record] 0 1)] -> Just record; _ -> Nothing)) sent
    L.logRecordWindows record @?= [1]
    L.logRecordFields record @?= [L.LogField "window" (L.LogValueUint 1)]
    -- Positive control: a warning about an output names no window.
    (_, quiet) <- served defaultConfig [warnings 1, cycleOf 1 5 [S.EventOutputConnected (O.Connected "" screen)]]
    control <- assertMatch "the frames sent for a bad output name" (matching "the answer, then a batch of one record" (\case [Finish _, Batch (L.LogBatch [control] 0 1)] -> Just control; _ -> Nothing)) quiet
    L.logRecordWindows control @?= []

wireRecordWindows :: Assertion
wireRecordWindows = do
    let record =
            LogRecord
                Warn
                (CoreLog.target "wm.core")
                "about two windows"
                [Field "first" (WindowValue (window 2)), Field "note" (TextValue "x"), Field "count" (UIntValue 42), Field "again" (WindowValue (window 2)), Field "second" (WindowValue (window 1))]
                Nothing
        wire = wireRecord 9 record
    L.logRecordWindows wire @?= [2, 1]
    L.logRecordFields wire
        @?= [L.LogField "first" (L.LogValueUint 2), L.LogField "note" (L.LogValueText "x"), L.LogField "count" (L.LogValueUint 42), L.LogField "again" (L.LogValueUint 2), L.LogField "second" (L.LogValueUint 1)]

throwing :: Assertion
throwing = do
    let config = defaultConfig{configBorders = borders (valid (mkChoiceName "crowded")) (\framing -> framingAlone framing || throwsWhenForced)}
    (end, sent) <- served config [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    (commands, recs) <- assertMatch "the frames sent when a step's choice throws" (matching "the answer, then a batch of records" (\case [Finish (S.ManageFinish 1 commands _), Batch (L.LogBatch recs 0 1)] -> Just (commands, recs); _ -> Nothing)) sent
    [(L.logRecordLevel r, L.logRecordTarget r, L.logRecordMessage r) | r <- recs] @?= [(L.LevelError, "wm.runtime", "a step threw in config code; it runs again with stock code in the place of that code")]
    -- The second window's step threw in the crowded borders, so it ran
    -- again with the default config's borders: the answer places both
    -- windows as the default config does, with an error diagnostic that
    -- blames the choice and names its stock code.
    by <- crowdBlame config
    commands @?= coreCommands defaultConfig placedTwo <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by (ChoiceSlot BordersChoice) smartSubject "ThrownWhenForced")]

{- | The fixture of a throw in a layout: a window whose opening throws in
its tag's layout opens all the same, placed by tall, and is in the model,
so that the layout places it once it is alone.
-}
layoutStandsIn :: Assertion
layoutStandsIn = do
    (_, sent) <- served squareConfig [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2], cycleOf 2 5 [closed 1]]
    (first, recs, second) <- assertMatch "the frames sent when a layout throws" (matching "an answer, a batch of records, an answer" (\case [Finish (S.ManageFinish 1 first _), Batch (L.LogBatch recs 0 1), Finish (S.ManageFinish 2 second _)] -> Just (first, recs, second); _ -> Nothing)) sent
    by <- squareBlame squareSlot
    first @?= coreCommands (withStandIns [squareSlot] squareConfig) placedTwo <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by squareSlot tallSubject "arithmetic overflow")]
    [(L.logRecordMessage r, L.logRecordFields r) | r <- recs]
        @?= [
                ( "a step threw in config code; it runs again with stock code in the place of that code"
                ,
                    [ L.LogField "error" (L.LogValueText "arithmetic overflow")
                    , L.LogField "step" (L.LogValueText "a window's opening")
                    , L.LogField "subject" (L.LogValueText "the layout \"square\"")
                    , L.LogField "output" (L.LogValueText "DP-1")
                    , L.LogField "tag" (L.LogValueText "1")
                    , L.LogField "place" (L.LogValueUint 0)
                    , L.LogField "replaced_by" (L.LogValueText "the layout \"tall\"")
                    ]
                )
            ]
    -- Window 2 is in the model: once the first closes, the square places it alone.
    second @?= coreCommands squareConfig (placedTwo <> [WindowClosed (window 1)])
    assertElem "the commands once window 1 closes" (S.CommandSetGeometry (W.SetGeometry 2 (O.Rect 0 0 10 10))) second

{- | A cycle with no events runs only its window commands, and the
square throws in them once two windows share its tag: they run again with
tall in its place, so the cycle still answers where the windows are.
-}
emptyCycleStandsIn :: Assertion
emptyCycleStandsIn = do
    (_, sent) <- served squareConfig [cycleOf 1 5 [connected, opened 1, opened 2], cycleOf 2 5 []]
    commands <- assertMatch "the frames sent for a cycle with no events" (matching "two answers, the second to cycle 2" (\case [Finish _, Finish (S.ManageFinish 2 commands _)] -> Just commands; _ -> Nothing)) sent
    by <- squareBlame squareSlot
    -- Positive control: tall places both windows, so there is something to answer.
    assertLength "tall's commands for two windows" 5 (coreCommands (withStandIns [squareSlot] squareConfig) placedTwo)
    commands @?= coreCommands (withStandIns [squareSlot] squareConfig) placedTwo <> [S.CommandDiagnostic (stoodInThrew commandsStep by squareSlot tallSubject "arithmetic overflow")]

longThrow :: Assertion
longThrow = do
    -- The second window's step throws twenty thousand characters: more
    -- than a batch holds, so the error record goes out cut, none dropped.
    let config = crowdedBorders (const (error (replicate 20000 'x')))
    (_, sent) <- served config [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]]
    record <- assertMatch "the frames sent when a step throws a long error" (matching "the answer, then a batch of one record and no drop" (\case [Finish _, Batch (L.LogBatch [record] 0 1)] -> Just record; _ -> Nothing)) sent
    (L.logRecordLevel record, L.logRecordTarget record, L.logRecordMessage record) @?= (L.LevelError, "wm.runtime", "a step threw in config code; it runs again with stock code in the place of that code")
    cut <- assertMatch "the record's error field" (matching "a text" (\case L.LogValueText text -> Just text; _ -> Nothing)) (fieldNamed "error" record)
    assertPredicate "the cut error" (satisfying "a nonempty run of x, shorter than the error" (\text -> not (Text.null text) && Text.all (== 'x') text && Text.length text < 20000)) cut
    before <- assertMatch "the record's error_bytes field" (matching "a count" (\case L.LogValueUint n -> Just n; _ -> Nothing)) (fieldNamed "error_bytes" record)
    -- The error's text is the twenty thousand x.
    before @?= 20000
    assertPredicate "the cut record's size" (satisfying "within a batch's budget for records" (<= recordBudget)) (ByteString.length (toBytes record))
    -- The message fits, so it is neither cut nor marked.
    [name | L.LogField name _ <- L.logRecordFields record] @?= ["error", "step", "subject", "replaced_by", "error_bytes"]
  where
    fieldNamed name record = case [value | L.LogField field value <- L.logRecordFields record, field == name] of
        [value] -> value
        _ -> L.LogValueFlag False

{- | A stack overflow in config code, as a deep recursion in the borders
gives one, is dropped as a throw. It blames no config code: config code
passes an asynchronous exception on as it came. The test throws the
overflow itself, since the runtime's stack limit is most of the memory.
-}
overflowing :: Assertion
overflowing = do
    let config = crowdOverflows
    (end, sent) <- served config [cycleOf 1 5 [connected, opened 1, opened 2]]
    (end, sent) @?= (Closed, [Finish (S.ManageFinish 1 (coreCommands config placedOne <> [S.CommandDiagnostic (stepThrew "a window's opening" Nothing "stack overflow")]) (coreState config placedOne))])

afterDropped :: Assertion
afterDropped = do
    -- The second window's step throws outside config code; closing it then
    -- finds the model without it, which places the first alone, as before.
    (_, sent) <- served crowdOverflows [cycleOf 1 5 [connected, opened 1, opened 2, closed 2, opened 3]]
    commands <- assertMatch "the frames sent after a dropped step" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    -- Both openings of a second window threw: one diagnostic each, oldest first.
    commands @?= coreCommands crowdOverflows placedOne <> replicate 2 (S.CommandDiagnostic (stepThrew "a window's opening" Nothing "stack overflow"))

allThrow :: Assertion
allThrow = do
    (_, sent) <- served crowdOverflows [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 [opened 2]]
    -- The step threw, so the model and its state are those of the cycle before.
    drop 1 sent @?= [Finish (S.ManageFinish 2 (coreCommands crowdOverflows placedOne <> [S.CommandDiagnostic (stepThrew "a window's opening" Nothing "stack overflow")]) Nothing)]

olderCompositor :: Assertion
olderCompositor = do
    let older = Agreed Version.major (since (S.CommandDiagnostic (stepThrew "" Nothing "")) - 1) sessionStart
    (_, raw) <- runEff (runScriptedSocket [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]] (runStepsTaking 0 (serve crowdOverflows older "")))
    (commands, recs) <- assertMatch "the frames sent to an older compositor when a step throws" (matching "the answer, then a batch of records" (\case [Finish (S.ManageFinish 1 commands _), Batch (L.LogBatch recs 0 1)] -> Just (commands, recs); _ -> Nothing)) (map decodeSent raw)
    -- The answer holds the step before the throw, and no diagnostic.
    commands @?= coreCommands crowdOverflows placedOne
    -- The throw's error record, then the gate's one warning.
    map L.logRecordMessage recs @?= ["an event's step threw; it is dropped", "the compositor's protocol version lacks a value the WM made; it is not sent"]
    -- Positive control: at the minor that has diagnostics, the answer carries one.
    (_, current) <- served crowdOverflows [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]]
    assertMatch_ "the answer at the current minor" (matching "an answer that ends in a diagnostic" (\case Finish (S.ManageFinish 1 cs _) : _ | S.CommandDiagnostic _ <- last cs -> Just (); _ -> Nothing)) current

stepThrewShape :: Assertion
stepThrewShape = do
    let d = stepThrew "a window's opening" Nothing "boom"
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d, D.diagnosticLocation d, D.diagnosticOutput d)
        @?= (CodeStepThrew, D.SeverityError, Just "a window's opening", Nothing, Nothing)
    D.diagnosticWhat d @?= "The WM's step for a window's opening threw, so the WM dropped it and went on without it: boom"
    assertPredicate "the next step" (satisfying "says to press mod+q" ("press mod+q" `Text.isInfixOf`)) (D.diagnosticNext d)
    -- A throw of config code names its subject and the place the config made it.
    let blamed = stepThrew "a window's opening" (Just smartAtWmonadHs) "boom"
    (D.diagnosticCode blamed, D.diagnosticSubject blamed, D.diagnosticLocation blamed)
        @?= (CodeStepThrew, Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12))
    says (D.diagnosticWhat blamed) ["a window's opening", "threw in the config code of the borders choice \"smart\"", ": boom"]
    says (D.diagnosticNext blamed) ["the borders choice \"smart\"", "press mod+q"]

-- | A blame of the default borders choice, made at line 12 of @wmonad.hs@.
smartAtWmonadHs :: Blame
smartAtWmonadHs = Blame{blameSubject = ChoiceSubject BordersChoice (bordersName (configBorders defaultConfig)), blameLocation = Just (CoreLog.Location "wmonad.hs" 12), blameSlot = Just (ChoiceSlot BordersChoice)}

stoodInShape :: Assertion
stoodInShape = do
    let d = stoodInThrew "a window's opening" smartAtWmonadHs (ChoiceSlot BordersChoice) smartSubject "boom"
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d, D.diagnosticLocation d, D.diagnosticOutput d)
        @?= (CodeStepThrew, D.SeverityError, Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12), Nothing)
    D.diagnosticWhat d @?= "The WM's step for a window's opening threw in the config code of the borders choice \"smart\", so the WM ran the step again with the borders choice \"smart\" in its place: boom"
    says (D.diagnosticNext d) ["the borders choice \"smart\"", "press mod+q"]
    Text.takeEnd 3 (D.diagnosticWhat (stoodInThrew "s" smartAtWmonadHs (ChoiceSlot BordersChoice) smartSubject (Text.replicate (whatCap + 1) "x"))) @?= "..."
    -- Where a layout runs names its place in the config's list and its tag.
    let gridSlot = LayoutSlot (firstTagOf "DP-1") 1
        grid = Blame{blameSubject = LayoutSubject (valid (mkLayoutName "grid")), blameLocation = Nothing, blameSlot = Just gridSlot}
    D.diagnosticSubject (stoodInThrew "a window's opening" grid gridSlot tallSubject "boom") @?= Just "the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\""
    D.diagnosticSubject (stoodInOverBudget "a window's opening" grid gridSlot (budgetOf 50)) @?= Just "the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\""
    says (D.diagnosticWhat (stoodInThrew "a window's opening" grid gridSlot tallSubject "boom")) ["threw in the config code of the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\", so the WM ran the step again with the layout \"tall\" in its place: boom"]
    let over = stoodInOverBudget "a window's opening" smartAtWmonadHs (ChoiceSlot BordersChoice) (budgetOf 50)
    (D.diagnosticCode over, D.diagnosticSeverity over, D.diagnosticSubject over, D.diagnosticLocation over) @?= (CodeStepOverBudget, D.SeverityError, Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12))
    D.diagnosticWhat over @?= "The WM's step for a window's opening ran past its time budget of 50ms in the config code of the borders choice \"smart\", so the WM stopped it and tried the step once more with the stock config in the place of all config code: the stock tall layout for each layout, and the default choice of its kind for each choice."
    says (D.diagnosticWhat (stoodInOverBudget "a window's opening" grid gridSlot (budgetOf 50))) ["in the config code of the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\", so the WM stopped it"]

{- | The square throws, so the step runs again with tall, and the crowded
borders overflow the stack in that attempt: a failure that blames no config
code. The step is dropped, with a diagnostic for each failure.
-}
standInRunFails :: Assertion
standInRunFails = do
    let config = crowdOverflows{configLayouts = fst squareLayout :| []}
    (_, sent) <- served config [cycleOf 1 5 [connected, opened 1, opened 2]]
    by <- squareBlame squareSlot
    sent
        @?= [ Finish
                ( S.ManageFinish
                    1
                    ( coreCommands config placedOne
                        <> map S.CommandDiagnostic [stoodInThrew "a window's opening" by squareSlot tallSubject "arithmetic overflow", stepThrew "a window's opening" Nothing "stack overflow"]
                    )
                    (coreState config placedOne)
                )
            ]

{- | One layout that throws once two windows share its tag, on two
outputs: windows 1 and 2 open on @DP-1@, then 3 and 4 on @DP-2@. The
opening of window 4 fails in the layout on @DP-1@'s tag, then on @DP-2@'s
with tall on the first, and runs a third time with tall on both: the window
enters the model, placed by tall.
-}
standInsAddUp :: Assertion
standInsAddUp = do
    let rightSlot = LayoutSlot (firstTagOf "DP-2") 0
        kinds =
            [OutputConnected (outputNamed "DP-1") (Rect 0 0 1000 800), OutputConnected (outputNamed "DP-2") (Rect 1000 0 1000 800)]
                <> openings [1, 2]
                <> [PointerEnteredOutput (outputNamed "DP-2")]
                <> openings [3, 4]
    (_, sent) <- served squareConfig [cycleOf 1 5 [connected, connectedRight, opened 1, opened 2, enteredRight, opened 3, opened 4]]
    finish <- assertMatch "the answers sent" (matching "one answer" (\case [answer] -> Just answer; _ -> Nothing)) [f | Finish f <- sent]
    [c | c <- S.manageFinishCommands finish, not (isDiagnostic c)] @?= coreCommands (withStandIns [squareSlot, rightSlot] squareConfig) kinds
    leftBy <- squareBlame squareSlot
    rightBy <- squareBlame rightSlot
    let stoodIn step by slot = stoodInThrew step by slot tallSubject "arithmetic overflow"
        opening :: Text.Text
        opening = "a window's opening"
    -- Window 2's opening, the pointer's entry and window 3's opening each
    -- run the square on @DP-1@'s two windows. Window 4's opening runs it on
    -- both outputs' tags.
    diagnosticsIn finish
        @?= [ stoodIn opening leftBy squareSlot
            , stoodIn "the pointer's entry onto an output" leftBy squareSlot
            , stoodIn opening leftBy squareSlot
            , stoodIn opening leftBy squareSlot
            , stoodIn opening rightBy rightSlot
            ]

{- | The square throws, so the step runs again with tall, and the crowded
borders throw in that attempt: the step runs a third time, with the default
borders in their place too, and its window opens. Each throw counts for
its own code, so the borders' tenth throw spends their budget, as the
square's spends its own.
-}
standInRunFailsElsewhere :: Assertion
standInRunFailsElsewhere = do
    let config = crowdThrows{configLayouts = fst squareLayout :| []}
    (_, sent) <- served config [cycleOf 1 5 (connected : map opened [1 .. 11])]
    squareBy <- squareBlame squareSlot
    bordersBy <- crowdBlame config
    let squareStoodIn = stoodInThrew "a window's opening" squareBy squareSlot tallSubject "arithmetic overflow"
        bordersStoodIn' = stoodInThrew "a window's opening" bordersBy (ChoiceSlot BordersChoice) smartSubject "ThrownWhenForced"
    finish <- assertMatch "the answers sent" (matching "one answer" (\case [answer] -> Just answer; _ -> Nothing)) [f | Finish f <- sent]
    diagnosticsIn finish
        @?= concat (replicate 9 [squareStoodIn, bordersStoodIn'])
            <> [ squareStoodIn
               , faultBudgetSpent squareBy squareSlot tallSubject Threw defaultFaultBudget
               , bordersStoodIn'
               , faultBudgetSpent bordersBy (ChoiceSlot BordersChoice) smartSubject Threw defaultFaultBudget
               ]
    -- Every window opened, placed with the stock code of both in place.
    [c | c <- S.manageFinishCommands finish, not (isDiagnostic c)] @?= coreCommands (withStandIns [squareSlot, ChoiceSlot BordersChoice] config) (placedOne <> openings [2 .. 11])

messageThrowsToo :: Assertion
messageThrowsToo =
    mapM_
        ( \(name, inner) -> withDetail name $ do
            let config = crowdedBorders (const inner)
            (end, sent) <- served config [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]]
            end @?= Closed
            commands <- assertMatch "the frames sent when a step's error message throws" (matching "the answer, then a batch of records" (\case [Finish (S.ManageFinish 1 commands _), Batch _] -> Just commands; _ -> Nothing)) sent
            -- The answer goes out, its diagnostic carrying the replacement text.
            by <- crowdBlame config
            commands @?= coreCommands (bordersStoodIn config) placedTwo <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by (ChoiceSlot BordersChoice) smartSubject errorThrew)]
        )
        [ ("an error whose message is partial", error ("no tag " <> error "inner"))
        , ("an ErrorCall whose message throws", throw (toException (ErrorCall (error "inner"))))
        , ("an error whose message overflows the stack", error ("no tag " <> throw StackOverflow))
        ]

commandsThrewShape :: Assertion
commandsThrewShape = do
    let d = commandsThrew Nothing "boom"
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d) @?= (CodeStepThrew, D.SeverityError, Just "the cycle's window commands")
    D.diagnosticWhat d @?= "The WM's step for the cycle's window commands threw, so the cycle sent no commands: boom"
    -- The error's text is cut like a step's.
    Text.takeEnd 3 (D.diagnosticWhat (commandsThrew Nothing (Text.replicate (whatCap + 1) "x"))) @?= "..."
    -- A throw of config code names its subject there too.
    let blamed = commandsThrew (Just smartAtWmonadHs) "boom"
    (D.diagnosticSubject blamed, D.diagnosticLocation blamed) @?= (Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12))
    says (D.diagnosticWhat blamed) ["the cycle's window commands threw in the config code of the borders choice \"smart\"", "sent no commands: boom"]

spawnFailedDropped :: Assertion
spawnFailedDropped = do
    let (event, made) = runLogW (Filter (Through Debug) []) (coreEvent (Time 5) (S.EventSpawnFailed (D.SpawnFailed "foot" "No such file")))
    assertNothing "the core event of a failed spawn" event
    map (\r -> (recordLevel r, targetText (recordTarget r))) made @?= [(Debug, "wm.runtime")]

stepNames :: Assertion
stepNames =
    map stepName kinds
        @?= [ "the session's start"
            , "an output's connection"
            , "a window's opening"
            , "a window's closing"
            , "a window's change"
            , "the saved state's restore"
            , "the pointer's entry into a window"
            , "a click on a window"
            , "the pointer's entry onto an output"
            , "a click on an output"
            ]
  where
    output = outputNamed "DP-1"
    kinds =
        [ Started (Seed 1)
        , OutputConnected output (Rect 0 0 1 1)
        , WindowOpened (window 1) (plainProps "w")
        , WindowClosed (window 1)
        , WindowChanged (window 1) (plainProps "w")
        , StateRestored ""
        , PointerEntered (window 1)
        , PointerClicked (window 1)
        , PointerEnteredOutput output
        , PointerClickedOutput output
        ]

codesRender :: Assertion
codesRender =
    map renderCode [CodeStepThrew, CodeWmExited, CodeHelloRefused] @?= ["WMONAD-0000", "WMONAD-0001", "WMONAD-0002"]

stepThrewCut :: Assertion
stepThrewCut = do
    let what = diagnosticWhat (stepThrew "a window's opening" Nothing (Text.replicate 20000 "x"))
    -- The error's first whatCap characters, then the marker.
    Text.takeEnd (whatCap + 3) what @?= Text.replicate whatCap "x" <> "..."
    assertPredicate "the cut description" (satisfying "shorter than the error" ((< 20000) . Text.length)) what
    -- Positive control: an error at the cap stays whole.
    Text.takeEnd whatCap (diagnosticWhat (stepThrew "s" Nothing (Text.replicate whatCap "y"))) @?= Text.replicate whatCap "y"

framesRead :: Assertion
framesRead = do
    let one = cycleOf 1 5 [connected, opened 1]
        two = cycleOf 2 5 []
        (front, back) = ByteString.splitAt 7 one
    (_, split) <- served defaultConfig [front, back <> two]
    (_, joined) <- served defaultConfig [one <> two]
    let expected = [Finish (S.ManageFinish 1 (coreCommands defaultConfig placedOne) (coreState defaultConfig placedOne)), Finish (S.ManageFinish 2 (coreCommands defaultConfig placedOne) Nothing)]
    (split, joined) @?= (expected, expected)

ends :: Assertion
ends = do
    (atEnd, _) <- served defaultConfig []
    atEnd @?= Closed
    (unexpected, _) <- served defaultConfig [encodeFrame (S.HelloAck 1 0)]
    unexpected @?= UnexpectedFrame 2
    (bad, _) <- served defaultConfig ["\0\0\0\0"]
    bad @?= BadFrame ZeroLength
    -- A ManageStart frame whose map lacks its fields does not decode.
    (undecoded, _) <- served defaultConfig ["\0\0\0\3\x82\x05\xa0"]
    assertMatch_ "the end of a frame that does not decode" (matching "a BadFrame end" (\case BadFrame _ -> Just (); _ -> Nothing)) undecoded

-- | A cycle in which window 1 opens @n@ more times: each again is a warning.
floodCycle :: Word -> Int -> ByteString
floodCycle seq_ n = cycleOf seq_ 5 (connected : replicate (n + 1) (opened 1))

-- | The size of a batch's message, which the cap bounds.
batchSize :: L.LogBatch -> Int
batchSize = ByteString.length . toBytes

flood :: Assertion
flood = do
    (_, sent) <- served defaultConfig [warnings 1, floodCycle 1 10000]
    (first, sentBatches) <- assertMatch "the frames of a flooded cycle" (matching "the answer, then batches" (\case Finish f : rest -> Just (f, rest); _ -> Nothing)) sent
    S.manageFinishSeq first @?= 1
    batchesOf <- mapM (assertMatch "a frame after the answer" (matching "a batch" (\case Batch b -> Just b; _ -> Nothing))) sentBatches
    assertLength "the batches of one cycle" 4 batchesOf
    assertAll "the sizes of the batches" (satisfying "at most 16 KiB" (<= 16384)) (map batchSize batchesOf)
    sum (map batchSize batchesOf) <= 65536 @?= True
    -- 10000 warnings, of which the queue keeps the newest 4096.
    map L.logBatchDropped batchesOf @?= [10000 - 4096, 0, 0, 0]

leftovers :: Assertion
leftovers = do
    -- A cycle sends 64 KiB of these records, about 488: nine empty cycles
    -- after the flood drain the queue.
    (_, sent) <- served defaultConfig ([warnings 1, floodCycle 1 10000] <> [cycleOf n 6 [] | n <- [2 .. 11]])
    let counts = [length (L.logBatchRecords b) | Batch b <- sent]
        finishes = [S.manageFinishSeq f | Finish f <- sent]
    finishes @?= [1 .. 11]
    -- The later cycles send what the first could not: 4096 in all, the
    -- queue's limit, and the last cycles send nothing.
    sum counts @?= 4096
    assertMatch_ "the last frame" (matching "the last cycle's answer, with no batch after it" (\case Finish f | S.manageFinishSeq f == 11 -> Just (); _ -> Nothing)) (last sent)
    -- The first frame is the first cycle's answer.
    assertMatch_ "the first frame" (matching "an answer" (\case Finish _ : _ -> Just (); _ -> Nothing)) sent
    -- Each record names the cycle that made it, not the one it went out in.
    [L.logRecordEvent r | Batch b <- sent, r <- L.logBatchRecords b] @?= replicate 4096 (Just 1)

tooBig :: Assertion
tooBig = do
    -- A name with a control character is no name, and its warning carries
    -- the whole name: twenty thousand and one characters, more than a
    -- batch holds. The warning goes out with the name cut, none dropped.
    let huge = S.EventOutputConnected (O.Connected ("\t" <> Text.replicate 20000 "x") screen)
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [huge]]
    record <- assertMatch "the frames sent for the long name" (matching "the answer, then a batch of one record and no drop" (\case [Finish (S.ManageFinish 1 [S.CommandFocus (I.Focus Nothing False)] _), Batch (L.LogBatch [record] 0 1)] -> Just record; _ -> Nothing)) sent
    L.logRecordMessage record @?= "an output's name is no name; its event is dropped"
    case [(name, value) | L.LogField name value <- L.logRecordFields record] of
        [("output", L.LogValueText name), ("output_bytes", L.LogValueUint before)] -> do
            assertPredicate "the cut name" (satisfying "the tab and a run of x, shorter than the name" (\text -> Text.isPrefixOf "\tx" text && Text.length text < 20001)) name
            before @?= 20001
        fields -> assertFailure ("the warning's fields: " <> take 200 (show fields))
    assertPredicate "the cut record's size" (satisfying "within a batch's budget for records" (<= recordBudget)) (ByteString.length (toBytes record))

generations :: Assertion
generations = do
    -- The flood's leftovers were made under generation 1; a new filter
    -- arrives before the next cycle, whose own record is of generation 2.
    (_, sent) <- served defaultConfig [warnings 1, floodCycle 1 10000, warnings 2, cycleOf 2 6 [opened 1]]
    let laterGenerations = [L.logBatchFilterGeneration b | Batch b <- dropWhile (not . isFinish 2) sent]
    -- The second cycle sends leftovers, still under generation 1; its own
    -- record, of generation 2, waits behind them.
    take 1 laterGenerations @?= [1]
    assertAll "the generations of the second cycle's batches" (satisfying "1 or 2" (`elem` [1, 2])) laterGenerations
  where
    isFinish n = \case
        Finish f -> S.manageFinishSeq f == n
        _ -> False

widest :: Assertion
widest = do
    -- Records of one size, as many as one batch takes, under the widest
    -- drop count and generation a batch can carry.
    let record = L.LogRecord L.LevelInfo "wm.flood" (Text.replicate 50 "x") [] Nothing [] Nothing
        size = ByteString.length (toBytes record)
        count = recordBudget `div` size
        batch = L.LogBatch (replicate count record) maxBound maxBound
    assertMatch_ "the records of one batch" (matching "a batch that takes them all" (\case InBatch _ -> Just (); _ -> Nothing)) (place (count * size) startPacking)
    assertPredicate "the size of the widest full batch" (satisfying "at most 16 KiB" (<= batchCap)) (ByteString.length (toBytes batch))
    -- The frame around it adds its four bytes of length and its head.
    assertPredicate "the size of its frame" (satisfying "at most 16 KiB and the frame's own bytes" (<= batchCap + 8)) (ByteString.length (encodeFrame batch))

-- | @count@ outputs, numbered from @from@, whose names are no names: each makes one warning, which carries the name.
numbered :: Int -> Int -> [S.Event]
numbered from count = [S.EventOutputConnected (O.Connected ("\t" <> Text.pack (show i)) screen) | i <- [from .. from + count - 1]]

-- | The numbers of the records the batches sent, in order, each with the filter generation of its batch.
numbersSent :: [Sent] -> [(Word64, Int)]
numbersSent sent = [(L.logBatchFilterGeneration b, read (Text.unpack (Text.drop 1 name))) | Batch b <- sent, r <- L.logBatchRecords b, L.LogField "output" (L.LogValueText name) <- L.logRecordFields r]

-- | Serve on the queues the WM's loop runs on, with this many reply slots; give the chunks, the replies and the end of serving.
queuedServe :: Natural -> IO (Chunks, TBQueue ByteString, TMVar ServeEnd)
queuedServe slots = do
    chunks <- newChunks chunkBudget
    replies <- newReplies slots
    ended <- newEmptyTMVarIO
    _ <- forkIO (runEff (runQueuedSocket chunks replies (runStepsTaking 0 (serve defaultConfig agreed ""))) >>= atomically . putTMVar ended)
    pure (chunks, repliesQueue replies, ended)

-- | Every frame in the queue, once it holds @count@; nothing reads it before.
whenHolding :: (HasCallStack) => TBQueue ByteString -> Natural -> IO [Sent]
whenHolding queue count =
    withinDeadline (("the queue held " <>) . show <$> atomically (lengthTBQueue queue)) . atomically $ do
        held <- lengthTBQueue queue
        if held == count then map decodeSent <$> flushTBQueue queue else retry

-- | Serving's end, once a frame that is not one has gone in.
endServe :: (HasCallStack) => Chunks -> TMVar ServeEnd -> IO ServeEnd
endServe chunks ended = do
    _ <- offerChunk chunks "\0\0\0\0"
    withinDeadline (pure "serving had not ended") (atomically (takeTMVar ended))

{- | A writer that stalls: the loop still reads and answers each cycle, the
batches that find no room wait in the log queue, and none of their records
or counts is lost, nor their order.
-}
stalledWriter :: Assertion
stalledWriter = do
    -- Seven slots: the first cycle's answer and its four batches, the
    -- second cycle's answer, and one more.
    (chunks, queue, ended) <- queuedServe 7
    mapM_ (offerChunk chunks) [warnings 1, cycleOf 1 5 (numbered 0 10000), cycleOf 2 6 (numbered 10000 10000), cycleOf 3 7 []]
    -- The writer takes nothing until every slot is full. The second
    -- cycle's batches, the first of them with its count of dropped
    -- records, find no room behind its answer, and the third cycle is
    -- still read and answered, in the last slot.
    stalled <- whenHolding queue 7
    [S.manageFinishSeq f | Finish f <- stalled] @?= [1, 2, 3]
    -- Now the writer takes every frame, and empty cycles drain the log
    -- queue: each of the 20000 warnings goes out or is counted as dropped.
    (cycles, sent) <- drain chunks queue 20000 4 stalled
    endServe chunks ended >>= (@?= BadFrame ZeroLength)
    withDetail (show cycles <> " cycles") (accounted sent @?= 20000)
    [S.manageFinishSeq f | Finish f <- sent] @?= [1 .. fromIntegral cycles]
    -- A batch that went back keeps its place: the records go out in the
    -- order they were made.
    let numbers = map snd (numbersSent sent)
    assertLength "the records sent, by their output's name" (20000 - fromIntegral (sum [L.logBatchDropped b | Batch b <- sent])) numbers
    assertPredicate "the numbers of the records sent" (satisfying "increasing" (\ns -> and (zipWith (<) ns (drop 1 ns)))) numbers

{- | A batch that finds no room where the filter generation changes goes
back whole, and the records of the new generation stay behind it.
-}
refusedAtGeneration :: Assertion
refusedAtGeneration = do
    -- The first cycle's batch, of generation 1, finds no room. The second
    -- cycle's records are of generation 2, so its first batch closes on
    -- the leftovers of generation 1, and finds no room either. The third
    -- cycle sends both.
    let script = [warnings 1, cycleOf 1 5 (numbered 0 3), warnings 2, cycleOf 2 6 (numbered 3 3), cycleOf 3 7 []]
    (_, raw) <- runEff (runScriptedSocketWithRoom [False, False] script (runStepsTaking 0 (serve defaultConfig agreed "")))
    let sent = map decodeSent raw
    map shape sent @?= ["answer 1", "answer 2", "answer 3", "batch", "batch"]
    numbersSent sent @?= [(1, 0), (1, 1), (1, 2), (2, 3), (2, 4), (2, 5)]
    -- Positive control: with room for every offer, each cycle sends its own.
    (_, roomy) <- runEff (runScriptedSocketWithRoom [] script (runStepsTaking 0 (serve defaultConfig agreed "")))
    let roomySent = map decodeSent roomy
    map shape roomySent @?= ["answer 1", "batch", "answer 2", "batch", "answer 3"]
    numbersSent roomySent @?= numbersSent sent

{- | The WM's own reply queue holds a flooded cycle's answer and four
batches with a slot to spare: nothing reads it, and the next cycle's
answer still finds that slot.
-}
replyRoom :: Assertion
replyRoom = do
    (chunks, queue, ended) <- queuedServe replySlots
    mapM_ (offerChunk chunks) [warnings 1, cycleOf 1 5 (numbered 0 10000), cycleOf 2 6 []]
    frames <- whenHolding queue replySlots
    map shape frames @?= ["answer 1", "batch", "batch", "batch", "batch", "answer 2"]
    endServe chunks ended >>= (@?= BadFrame ZeroLength)

-- | What kind of frame it is, and the cycle of an answer.
shape :: Sent -> String
shape = \case
    Finish f -> "answer " <> show (S.manageFinishSeq f)
    Batch _ -> "batch"
    Other o -> o

-- | The records the batches sent carry or count as dropped.
accounted :: [Sent] -> Int
accounted sent = sum [length (L.logBatchRecords b) + fromIntegral (L.logBatchDropped b) | Batch b <- sent]

{- | Send empty cycles from @n@ on, taking every frame, until the frames
account for @target@ records or 200 cycles have gone by. Give the cycles
sent and every frame.
-}
drain :: (HasCallStack) => Chunks -> TBQueue ByteString -> Int -> Word -> [Sent] -> IO (Word, [Sent])
drain chunks queue target n sent
    | accounted sent >= target || n > 200 = pure (n - 1, sent)
    | otherwise = do
        _ <- offerChunk chunks (cycleOf n 8 [])
        frames <- framesUntil queue n
        drain chunks queue target (n + 1) (sent <> frames)

-- | Take the frames from the queue up to the answer to cycle @n@, that answer last.
framesUntil :: (HasCallStack) => TBQueue ByteString -> Word -> IO [Sent]
framesUntil queue n = go []
  where
    go taken = do
        frame <- withinDeadline (pure ("waiting for the answer to cycle " <> show n <> " after " <> show (length taken) <> " frames")) (decodeSent <$> atomically (readTBQueue queue))
        case frame of
            Finish f | S.manageFinishSeq f == fromIntegral n -> pure (reverse (frame : taken))
            _ -> go (frame : taken)

-- | A step budget of this many milliseconds, one or more.
budgetOf :: (HasCallStack) => Word32 -> StepBudget
budgetOf = valid . stepBudget

{- | The second window's opening passes its budget in the borders' config
code. The step is dropped as past its budget, not as a throw, and names
the borders choice and the place 'withBordersPick' made it. The cycle
is answered.
-}
choicePastBudget :: Assertion
choicePastBudget = do
    let config = (crowdedBorders (const pastBudget)){configStepBudget = budgetOf 1000}
    (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    commands <- assertMatch "the frames sent when a step passes its budget" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    -- The budget is passed in the borders that 'withBordersPick' makes, as
    -- the throw is, so the step ran again with the default borders.
    by <- crowdBlame crowdThrows
    commands @?= coreCommands (placeStandIns EveryStandIn config) placedTwo <> [S.CommandDiagnostic (stoodInOverBudget "a window's opening" by (ChoiceSlot BordersChoice) (budgetOf 1000))]

pastConfigBudget :: Assertion
pastConfigBudget = do
    let atBudget = defaultConfig{configStepBudget = budgetOf 100}
        script = [warnings 1, cycleOf 1 5 [connected, opened 1]]
    -- At the budget, every step is kept: the default's 50 ms would drop them.
    (_, kept) <- servedTaking 100 atBudget script
    kept @?= [Finish (S.ManageFinish 1 (coreCommands atBudget placedOne) (coreState atBudget placedOne))]
    -- Past it, every step runs once more with the stock config, past the
    -- budget again, and is dropped, the window commands too. Forcing each
    -- attempt's error record takes as long, so the log guard drops each
    -- one and counts it, with a warning in its place, and the next answer
    -- carries one warning diagnostic for the records' one place.
    (_, past) <- servedTaking 101 atBudget (script <> [cycleOf 2 5 []])
    (commands, recs, next) <- assertMatch "the frames sent when every step runs past its budget" (matching "the answer, then a batch of records, then the next answer" (\case [Finish (S.ManageFinish 1 commands _), Batch (L.LogBatch recs 6 1), Finish (S.ManageFinish 2 next _), Batch _] -> Just (commands, recs, next); _ -> Nothing)) past
    let triedThenDropped step = [stockAttemptOverBudget step Nothing (budgetOf 100), stepOverBudget step Nothing (budgetOf 100)]
        commandsTriedThenDropped = [stockAttemptOverBudget commandsStep Nothing (budgetOf 100), commandsOverBudget Nothing (budgetOf 100)]
    commands @?= map S.CommandDiagnostic (triedThenDropped "an output's connection" <> triedThenDropped "a window's opening" <> commandsTriedThenDropped)
    [(L.logRecordLevel r, L.logRecordMessage r, L.logRecordFields r) | r <- recs]
        @?= replicate 6 (L.LevelWarn, "a log record ran past the step budget when it was forced; it is dropped", [L.LogField "target" (L.LogValueText "wm.runtime"), L.LogField "budget_ms" (L.LogValueUint 100)])
    guardPlace <- assertMatch "the place of the dropped records" (matching "one place" (\case places@(at : _) | all (== at) places -> at; _ -> Nothing)) (map L.logRecordLocation recs)
    next @?= map S.CommandDiagnostic (logRecordOverBudget (Just guardPlace) : commandsTriedThenDropped)
    -- The default budget is 50 ms: a step of 50 ms is kept, one of 51 dropped.
    (_, defaultKept) <- servedTaking 50 defaultConfig [cycleOf 1 5 [connected, opened 1]]
    defaultKept @?= [Finish (S.ManageFinish 1 (coreCommands defaultConfig placedOne) (coreState defaultConfig placedOne))]
    (_, defaultPast) <- servedTaking 51 defaultConfig [cycleOf 1 5 [connected, opened 1]]
    [map (D.diagnosticCode &&& D.diagnosticSubject) (diagnosticsIn finish) | Finish finish <- defaultPast]
        @?= [concatMap (replicate 2 . (CodeStepOverBudget,) . Just) ["an output's connection", "a window's opening", "the cycle's window commands"]]

stepOverBudgetShape :: Assertion
stepOverBudgetShape = do
    let d = stepOverBudget "a window's opening" Nothing (budgetOf 50)
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d, D.diagnosticLocation d, D.diagnosticOutput d)
        @?= (CodeStepOverBudget, D.SeverityError, Just "a window's opening", Nothing, Nothing)
    says (D.diagnosticWhat d) ["a window's opening", "time budget of 50ms", "stopped it"]
    says (D.diagnosticWhat (stepOverBudget "a window's opening" Nothing (budgetOf 2000))) ["time budget of 2s"]
    -- Stopped in config code, it names the code's subject and place.
    let blamed = stepOverBudget "a window's opening" (Just smartAtWmonadHs) (budgetOf 50)
    (D.diagnosticCode blamed, D.diagnosticSubject blamed, D.diagnosticLocation blamed)
        @?= (CodeStepOverBudget, Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12))
    says (D.diagnosticWhat blamed) ["a window's opening", "time budget of 50ms in the config code of the borders choice \"smart\"", "stopped it"]
    says (D.diagnosticNext blamed) ["the borders choice \"smart\"", "ends sooner", "press mod+q"]
    let blamedCommands = commandsOverBudget (Just smartAtWmonadHs) (budgetOf 50)
    (D.diagnosticSubject blamedCommands, D.diagnosticLocation blamedCommands) @?= (Just "the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12))
    -- The next step names where the code ran, and gives no budget advice:
    -- no config can set the budget yet.
    says (D.diagnosticNext d) ["a window's opening", "press mod+q"]
    assertNotContains "the next step" "budget" (Text.unpack (D.diagnosticNext d))
    let c = commandsOverBudget Nothing (budgetOf 50)
    (D.diagnosticCode c, D.diagnosticSeverity c, D.diagnosticSubject c) @?= (CodeStepOverBudget, D.SeverityError, Just "the cycle's window commands")
    says (D.diagnosticWhat c) ["the cycle's window commands", "time budget of 50ms", "sent no commands"]

{- | Time spans in diagnostics read as @wmonad log --since@ takes one: the
largest whole units first, with no space.
-}
spanTexts :: Assertion
spanTexts =
    map spanText [0, 1, 50, 999, 1000, 1500, 60000, 61500, 3600000, 86400000]
        @?= ["0ms", "1ms", "50ms", "999ms", "1s", "1s500ms", "1m", "1m1s500ms", "1h", "1d"]

-- | Each fragment is in the text.
says :: (HasCallStack) => Text.Text -> [Text.Text] -> Assertion
says text = mapM_ (\fragment -> assertContains "the diagnostic's text" (Text.unpack fragment) (Text.unpack text))

-- | The diagnostics an answer carries, in order.
diagnosticsIn :: S.ManageFinish -> [Diagnostic]
diagnosticsIn finish = [d | S.CommandDiagnostic d <- S.manageFinishCommands finish]

-- | Whether an answer's command is a diagnostic, not a command for the windows.
isDiagnostic :: S.Command -> Bool
isDiagnostic = \case
    S.CommandDiagnostic _ -> True
    _ -> False

-- | The code and subject of each answer's diagnostics, an answer at a time.
answerDiagnostics :: [Sent] -> [[(D.Code, Maybe Text.Text)]]
answerDiagnostics sent = [map (D.diagnosticCode &&& D.diagnosticSubject) (diagnosticsIn finish) | Finish finish <- sent]

{- | Ten throws of a window's opening under the default fault budget, at
5 ms and at 30005 ms, the first window's failures: five in each cycle.
-}
tenFailures :: [ByteString]
tenFailures = [warnings 1, cycleOf 1 5 (connected : map opened [1 .. 6]), cycleOf 2 30005 (map opened [7 .. 11])]

-- | The subject of the borders that throw, as a diagnostic names it.
crowdSubject :: Maybe Text.Text
crowdSubject = Just "the borders choice \"smart\""

-- | A diagnostic of a throw in the crowded borders with this code.
crowdDiagnostic :: D.Code -> (D.Code, Maybe Text.Text)
crowdDiagnostic code = (code, crowdSubject)

-- | The warning of the crowded borders' quarantine for throws.
crowdThrowsSpent :: (D.Code, Maybe Text.Text)
crowdThrowsSpent = (CodeFaultBudgetSpent, Just "the throws of the borders choice \"smart\"")

-- | The warning of the crowded borders' quarantine for runs past the budget.
crowdOverrunsSpent :: (D.Code, Maybe Text.Text)
crowdOverrunsSpent = (CodeFaultBudgetSpent, Just "the runs past the time budget of the borders choice \"smart\"")

faultBudgetTrips :: Assertion
faultBudgetTrips = do
    -- Nine throws leave the budget unspent: the tenth opening runs the borders and throws.
    (_, nine) <- served crowdThrows [cycleOf 1 5 (connected : map opened [1 .. 10]), cycleOf 2 30005 [opened 11]]
    answerDiagnostics nine @?= [replicate 9 (crowdDiagnostic CodeStepThrew), [crowdDiagnostic CodeStepThrew, crowdThrowsSpent]]
    -- The tenth spends it: from then on the default borders run in the
    -- crowded ones' place, with no diagnostic, past the window of the
    -- first throw too.
    (_, sent) <- served crowdThrows (tenFailures <> [cycleOf 3 30005 [opened 12], cycleOf 4 60005 [opened 13], cycleOf 5 600005 [opened 14]])
    answerDiagnostics sent @?= [replicate 5 (crowdDiagnostic CodeStepThrew), replicate 5 (crowdDiagnostic CodeStepThrew) <> [crowdThrowsSpent], [], [], []]
    spent <- assertMatch "the second answer's diagnostics" (matching "six" (\case [_, _, _, _, _, d] -> Just d; _ -> Nothing)) [d | Finish finish <- take 1 (drop 2 sent), d <- diagnosticsIn finish]
    by <- crowdBlame crowdThrows
    spent @?= faultBudgetSpent by (ChoiceSlot BordersChoice) smartSubject Threw defaultFaultBudget
    -- Every window opened, placed as the default borders place them.
    finish <- assertMatch "the answers sent" (matching "an answer last" (\case [] -> Nothing; answers -> Just (last answers))) [f | Finish f <- sent]
    S.manageFinishCommands finish @?= coreCommands (bordersStoodIn crowdThrows) (placedOne <> openings [2 .. 14])
    -- One warning record says so, beside the five error records of the throws.
    warned <- assertMatch "the second cycle's records" (matching "one batch" (\case [recs] -> Just recs; _ -> Nothing)) [L.logBatchRecords b | Batch b <- sent, all ((== Just 2) . L.logRecordEvent) (L.logBatchRecords b)]
    [(L.logRecordMessage r, L.logRecordFields r) | r <- warned, L.logRecordLevel r == L.LevelWarn]
        @?= [
                ( "config code threw as often as the fault budget allows; the WM runs stock code in its place until the WM restarts"
                , [L.LogField "step" (L.LogValueText "a window's opening"), L.LogField "subject" (L.LogValueText "the borders choice \"smart\""), L.LogField "replaced_by" (L.LogValueText "the borders choice \"smart\""), L.LogField "failures" (L.LogValueUint 10), L.LogField "window_ms" (L.LogValueUint 60000)]
                )
            ]
    assertLength "the second cycle's error records" 5 [r | r <- warned, L.logRecordLevel r == L.LevelError]
    -- The later cycles run no code of the crowded borders: they make no record.
    [r | Batch b <- sent, r <- L.logBatchRecords b, L.logRecordEvent r > Just 2] @?= []
    -- A WM that starts, as after mod+q, starts with no faults: it runs the borders again.
    (_, restarted) <- served crowdThrows [cycleOf 1 600005 (connected : map opened [1, 2])]
    answerDiagnostics restarted @?= [[crowdDiagnostic CodeStepThrew]]

{- | A pointer's entry into a window, which the config's focus style
decides on.
-}
entered :: Word64 -> S.Event
entered w = S.EventPointerEntered (I.Entered w)

faultBudgetPerSubject :: Assertion
faultBudgetPerSubject = do
    -- The borders throw when crowded, and the focus style always.
    let config = crowdThrows{configFocusStyle = focusStyle (focusStyleName (configFocusStyle defaultConfig)) (const throwsWhenForced)}
        later = [WindowClosed (window 1), WindowOpened (window 12) (plainProps "w12"), PointerEntered (window 12)]
    -- With the borders quarantined, the focus style's throw is its own:
    -- the pointer's entry runs again with the default focus style,
    -- with its diagnostic.
    (_, sent) <- served config (tenFailures <> [cycleOf 3 30005 [closed 1, opened 12, entered 12]])
    finish <- assertMatch "the answers sent" (matching "an answer last" (\case [] -> Nothing; answers -> Just (last answers))) [f | Finish f <- sent]
    [c | c <- S.manageFinishCommands finish, not (isDiagnostic c)] @?= coreCommands (withStandIns [ChoiceSlot BordersChoice, ChoiceSlot FocusStyleChoice] config) (placedOne <> openings [2 .. 11] <> later)
    map (D.diagnosticCode &&& D.diagnosticSubject) (diagnosticsIn finish) @?= [(CodeStepThrew, Just "the focus style choice \"enter\"")]

{- | The square throws on @DP-1@'s tag until its budget is spent there.
Then tall places that tag's windows, and the square's code does not run
there: the cycle makes no error record. The square on @DP-2@'s tag, which
never threw, still places its window.
-}
quarantineStandsIn :: Assertion
quarantineStandsIn = do
    let kinds =
            [OutputConnected (outputNamed "DP-1") (Rect 0 0 1000 800), OutputConnected (outputNamed "DP-2") (Rect 1000 0 1000 800)]
                <> openings [1 .. 12]
                <> [PointerEnteredOutput (outputNamed "DP-2")]
                <> openings [13]
    (_, sent) <- served squareConfig [warnings 1, cycleOf 1 5 (connected : connectedRight : map opened [1 .. 11]), cycleOf 2 10 [opened 12, enteredRight, opened 13]]
    answerDiagnostics sent @?= [replicate 10 (squareDiagnostic "DP-1" CodeStepThrew) <> [(CodeFaultBudgetSpent, Just ("the throws of " <> squareSubject "DP-1"))], []]
    [r | Batch b <- sent, r <- L.logBatchRecords b, L.logRecordEvent r == Just 2] @?= []
    finish <- assertMatch "the answers sent" (matching "an answer last" (\case [] -> Nothing; answers -> Just (last answers))) [f | Finish f <- sent]
    S.manageFinishCommands finish @?= coreCommands (withStandIns [squareSlot] squareConfig) kinds
    assertElem "the last answer's commands" (S.CommandSetGeometry (W.SetGeometry 13 (O.Rect 1000 0 10 10))) (S.manageFinishCommands finish)

{- | The square with a warp to the middle of the focused window, and the
pointer away from every output, so that each answer after the first
warps. Each opening from the second throws in the square and runs again
with tall. The warp then measures the window as tall places it, without
running the square's code again: each opening counts one throw and gives
one diagnostic, and the tenth spends the budget.
-}
warpStandsIn :: Assertion
warpStandsIn = do
    let middle = Fractions{fractionAcross = 1 / 2, fractionDown = 1 / 2}
        config = squareConfig{configWarp = warpInto middle Fractions{fractionAcross = 0, fractionDown = 0}}
    (_, sent) <- served config (pointedCycle 1 [connected, opened 1] : [pointedCycle n [opened n] | n <- [2 .. 11]])
    answerDiagnostics sent @?= [] : replicate 9 [squareDiagnostic "DP-1" CodeStepThrew] <> [[squareDiagnostic "DP-1" CodeStepThrew, (CodeFaultBudgetSpent, Just ("the throws of " <> squareSubject "DP-1"))]]
    -- Each answer after the first warps into its focused window, as tall places it.
    let warped = drop 1 [S.manageFinishCommands finish | Finish finish <- sent]
    assertLength "the answers after the first" 10 warped
    assertAll "the answers after the first" (satisfying "a warp into the focused window" warpsIntoFocus) warped

{- | A cycle of this number at 5 ms with these events, the pointer away
from every output when it starts.
-}
pointedCycle :: Word64 -> [S.Event] -> ByteString
pointedCycle seq_ events = encodeFrame (S.ManageStart seq_ 5 events Nothing (Just (I.Point 5000 5000)))

-- | Whether the commands focus one window and warp the pointer once, into that window's rectangle.
warpsIntoFocus :: [S.Command] -> Bool
warpsIntoFocus answer = case ([w | S.CommandFocus I.Focus{I.focusWindow = Just w} <- answer], [p | S.CommandWarpPointer (I.WarpPointer p) <- answer]) of
    ([focused], [I.Point{I.pointX, I.pointY}]) -> or [inside pointX pointY rect | S.CommandSetGeometry (W.SetGeometry w rect) <- answer, w == focused]
    _ -> False
  where
    inside x y O.Rect{O.rectX, O.rectY, O.rectWidth, O.rectHeight} = rectX <= x && x < rectX + fromIntegral rectWidth && rectY <= y && y < rectY + fromIntegral rectHeight

{- | The square throws six times on each output's tag: a second window
opens there and closes again, six times, so that each tag's square throws
in that window's opening alone. That is twelve throws of layouts of one
name, yet no tag's layout spends its budget of ten.
-}
slotsCountApart :: Assertion
slotsCountApart = do
    let openAndClose :: [Word64] -> [S.Event]
        openAndClose = concatMap (\n -> [opened n, closed n])
    (_, sent) <- served squareConfig [cycleOf 1 5 ([connected, connectedRight, opened 1] <> openAndClose [2 .. 7] <> [enteredRight, opened 8] <> openAndClose [9 .. 14])]
    answerDiagnostics sent @?= [replicate 6 (squareDiagnostic "DP-1" CodeStepThrew) <> replicate 6 (squareDiagnostic "DP-2" CodeStepThrew)]

{- | A throw that blames no config code, and a step past its budget, drop
their step alone: however many come, none counts toward a fault budget.
-}
untaggedNeverCounted :: Assertion
untaggedNeverCounted = do
    -- Twelve stack overflows in the borders, which config code passes on unblamed.
    (_, overflows) <- served (crowdedBorders (const (throw StackOverflow))) [cycleOf 1 5 (connected : map opened [1 .. 13])]
    answerDiagnostics overflows @?= [replicate 12 (CodeStepThrew, Just "a window's opening")]
    -- Twelve openings past their budget, each twice: with the config, then
    -- with the stock config.
    (_, past) <- servedTaking 101 defaultConfig{configStepBudget = budgetOf 100} [cycleOf 1 5 (connected : map opened [1 .. 12])]
    answerDiagnostics past
        @?= [replicate 2 (CodeStepOverBudget, Just "an output's connection") <> replicate 24 (CodeStepOverBudget, Just "a window's opening") <> replicate 2 (CodeStepOverBudget, Just "the cycle's window commands")]

faultBudgetSpentShape :: Assertion
faultBudgetSpentShape = do
    let spent = faultBudgetSpent smartAtWmonadHs (ChoiceSlot BordersChoice) smartSubject
        d = spent Threw defaultFaultBudget
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d, D.diagnosticLocation d, D.diagnosticOutput d)
        @?= (CodeFaultBudgetSpent, D.SeverityWarning, Just "the throws of the borders choice \"smart\"", Just (L.LogLocation "wmonad.hs" 12), Nothing)
    says (D.diagnosticWhat d) ["The config code of the borders choice \"smart\" threw in 10 of the WM's steps within 1m", "no longer runs it", "runs the borders choice \"smart\" in its place until the WM restarts"]
    says (D.diagnosticNext d) ["the borders choice \"smart\"", "press mod+q"]
    -- A quarantine for steps past the budget also ends with its window.
    let over = spent RanOver defaultFaultBudget
    says (D.diagnosticWhat over) ["ran past the time budget in 10 of the WM's steps within 1m", "runs the borders choice \"smart\" in its place until 1m has passed since the first, or the WM restarts"]
    says (D.diagnosticNext over) ["once 1m has passed since the first", "ends sooner", "press mod+q"]
    -- Where a layout runs names its place in the config's list and its tag.
    let gridSlot = LayoutSlot (firstTagOf "DP-1") 1
        grid = Blame{blameSubject = LayoutSubject (valid (mkLayoutName "grid")), blameLocation = Nothing, blameSlot = Just gridSlot}
    map (\failure -> D.diagnosticSubject (faultBudgetSpent grid gridSlot tallSubject failure defaultFaultBudget)) [Threw, RanOver]
        @?= [ Just "the throws of the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\""
            , Just "the runs past the time budget of the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\""
            ]
    says (D.diagnosticWhat (faultBudgetSpent grid gridSlot tallSubject Threw defaultFaultBudget)) ["The config code of the layout \"grid\" (number 2 in the config's layouts) on tag \"1\" of output \"DP-1\" threw", "runs the layout \"tall\" in its place"]
    budget <- assertRight "a fault budget of 3 failures in 1500 ms" (faultBudget 3 1500)
    says (D.diagnosticWhat (spent Threw budget)) ["3 of the WM's steps within 1s500ms"]

{- | What the compositor's ring compares to fold a repeat into an entry
(@crates\/wmonad-comp\/src\/diag\/mod.rs@, @same@, ADR 0044): the code,
the location and the subject. Two diagnostics with different keys list
as two entries.
-}
ringKey :: Diagnostic -> (Text.Text, Maybe (Text.Text, Word32), Maybe Text.Text)
ringKey d = (renderCode (D.diagnosticCode d), fmap (\at -> (L.logLocationFile at, L.logLocationLine at)) (D.diagnosticLocation d), D.diagnosticSubject d)

{- | One layout made at one place in the config, at its place on two
outputs' tags: their errors and their quarantine warnings list apart in
the ring, and so do the two kinds of quarantine of one layout on one tag.
The same diagnostic again keeps its key, so a repeat still folds.
-}
slotsListApart :: Assertion
slotsListApart = do
    let first = LayoutSlot (firstTagOf "DP-1") 0
        -- The same layout on another output's tag, on another tag of the
        -- same output, and at another place in the list.
        slots = [first, LayoutSlot (firstTagOf "DP-2") 0, LayoutSlot TagId{tagOutput = outputNamed "DP-1", tagName = tagNamed "2"} 0, LayoutSlot (firstTagOf "DP-1") 1]
        grid slot = Blame{blameSubject = LayoutSubject (valid (mkLayoutName "grid")), blameLocation = Just (CoreLog.Location "wmonad.hs" 20), blameSlot = Just slot}
        spent slot = faultBudgetSpent (grid slot) slot tallSubject
        stoodIn slot = stoodInThrew "a window's opening" (grid slot) slot tallSubject "boom"
        over slot = stoodInOverBudget "a window's opening" (grid slot) slot (budgetOf 50)
    assertDistinct "the ring keys of both kinds of quarantine where each layout runs" [ringKey (spent slot failure defaultFaultBudget) | slot <- slots, failure <- [Threw, RanOver]]
    assertDistinct "the ring keys of the errors of the layout where it runs" (map (ringKey . stoodIn) slots)
    assertDistinct "the ring keys of the errors past the budget of the layout where it runs" (map (ringKey . over) slots)
    -- Positive control: the same diagnostic for the same place again folds.
    ringKey (spent first Threw defaultFaultBudget) @?= ringKey (spent first Threw defaultFaultBudget)
    ringKey (stoodIn first) @?= ringKey (stoodIn first)

budgetValues :: Assertion
budgetValues = do
    stepBudget 0 @?= Left StepBudgetZero
    fmap stepBudgetMillis (stepBudget 1) @?= Right 1
    stepBudgetMillis defaultStepBudget @?= 50
    faultBudget 0 60000 @?= Left FaultBudgetNoFailures
    faultBudget 10 0 @?= Left FaultBudgetNoWindow
    fmap (faultBudgetFailures &&& faultBudgetWindow) (faultBudget 1 1) @?= Right (1, 1)
    (faultBudgetFailures &&& faultBudgetWindow) defaultFaultBudget @?= (10, 60000)
    (configStepBudget defaultConfig, configFaultBudget defaultConfig) @?= (defaultStepBudget, defaultFaultBudget)

logRecordOverBudgetShape :: Assertion
logRecordOverBudgetShape = do
    let source = L.LogLocation "Config.hs" 7
        d = logRecordOverBudget (Just source)
    (renderCode (D.diagnosticCode d), D.diagnosticSeverity d, D.diagnosticLocation d, D.diagnosticSubject d) @?= ("WMONAD-0014", D.SeverityWarning, Just source, Nothing)
    assertContains "what the diagnostic says" "ran past the step budget" (Text.unpack (D.diagnosticWhat d))
    assertContains "what the diagnostic says" "dropped the record" (Text.unpack (D.diagnosticWhat d))
    assertContains "the diagnostic's next step" "wmonad log --last 300" (Text.unpack (D.diagnosticNext d))

logRecordThrewShape :: Assertion
logRecordThrewShape = do
    let source = L.LogLocation "wmonad.hs" 12
        d = logRecordThrew (Just source)
    (D.diagnosticCode d, D.diagnosticSeverity d, D.diagnosticSubject d, D.diagnosticLocation d, D.diagnosticOutput d)
        @?= (CodeLogRecordThrew, D.SeverityWarning, Nothing, Just source, Nothing)
    assertNothing "the place of a record that has none" (D.diagnosticLocation (logRecordThrew Nothing))
    assertPredicate "the next step" (satisfying "says to press mod+q" ("press mod+q" `Text.isInfixOf`)) (D.diagnosticNext d)
    -- The codes of the guards' budgets and of the log guard follow the
    -- compositor's own, in the order they were added.
    map renderCode [CodeStepOverBudget, CodeFaultBudgetSpent, CodeLogRecordThrew] @?= ["WMONAD-0005", "WMONAD-0006", "WMONAD-0007"]

realTimer :: Assertion
realTimer = map (budgetMicros . budgetOf) [1, 50, 60000] @?= [1000, 50000, 60000000]

-- | What 'serve' sent, as frames, at the agreed minor, with every step taking this many milliseconds.
servedAt :: Word32 -> Word32 -> Config -> [ByteString] -> IO [Sent]
servedAt minor took config script = do
    (_, sent) <- runEff (runScriptedSocket script (runStepsTaking took (serve config (Agreed Version.major minor sessionStart) "")))
    pure (map decodeSent sent)

newerCodeWithheld :: Assertion
newerCodeWithheld = do
    -- The premise: a step budget's code is newer than minor 5, and the
    -- command that carries it is not.
    (since (S.CommandDiagnostic (stepOverBudget "" Nothing (budgetOf 100))), since CodeStepOverBudget) @?= (5, 6)
    -- Every output's connection runs past its budget, on a tag name that
    -- does, in two cycles: no answer carries a diagnostic, and the session
    -- warns once.
    let slowTag = defaultConfig{configTags = tagNamed "1" :| [tagNamed pastBudget]}
    sent <- servedAsAt 5 slowTag [warnings 1, cycleOf 1 5 [connected], cycleOf 2 5 [connected]]
    answerDiagnostics sent @?= [[], []]
    [(L.logRecordMessage r, L.logRecordFields r) | Batch b <- sent, r <- L.logBatchRecords b, L.logRecordLevel r == L.LevelWarn]
        @?= [("the compositor's protocol version lacks a value the WM made; it is not sent", [L.LogField "since" (L.LogValueUint 6), L.LogField "agreed" (L.LogValueUint 5)])]
    -- Positive control: at minor 5, a throw's code, which minor 5 has, goes out.
    thrown <- servedAt 5 0 crowdThrows [cycleOf 1 5 [connected, opened 1, opened 2]]
    [answerDiagnostics thrown] @?= [[[crowdDiagnostic CodeStepThrew]]]
    -- And at minor 6 the newer code goes out, for the attempt with the
    -- config and for the one with the stock config.
    current <- servedAsAt 6 slowTag [cycleOf 1 5 [connected]]
    answerDiagnostics current @?= [replicate 2 (CodeStepOverBudget, Just "an output's connection")]

-- | What 'serve' sent, as frames, at the agreed minor, as 'servedAs' runs it.
servedAsAt :: Word32 -> Config -> [ByteString] -> IO [Sent]
servedAsAt minor config script = do
    (_, sent) <- runEff (runConcurrent (runScriptedSocket script (runStepsAs currentStep (serve config (Agreed Version.major minor sessionStart) ""))))
    pure (map decodeSent sent)

{- | The borders throw an error whose text passes the step's budget when
the guard forces it. The guard shows its own text for it, as for any
text that throws.
-}
errorTextPastBudget :: Assertion
errorTextPastBudget = do
    let config = crowdedBorders (const (error ("crowded: " <> show (pastBudget :: Int))))
    (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    commands <- assertMatch "the frames sent when an error's text passes its budget" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    by <- crowdBlame config
    commands @?= coreCommands (bordersStoodIn config) placedTwo <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by (ChoiceSlot BordersChoice) smartSubject errorThrew)]

{- | A stale step budget exception. The crowded borders force a value
that an earlier step's budget stopped ('stale'): each opening after the
first is dropped as a throw that blames no config code and never counts,
eleven of them spending no fault budget, and the closing after them runs.
-}
staleTimeout :: Assertion
staleTimeout = do
    let config = crowdedBorders (const stale)
    (end, sent) <- servedAs config [cycleOf 1 5 ((connected : map opened [1 .. 12]) <> [closed 1])]
    end @?= Closed
    commands <- assertMatch "the frames sent when steps meet a stale budget exception" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    let kinds = placedOne <> [WindowClosed (window 1)]
    -- Positive control: the closing changes the commands, so they show that it ran.
    assertPredicate "the commands after the closing" (satisfying "not those of one placed window" (/= coreCommands config placedOne)) (coreCommands config kinds)
    commands @?= coreCommands config kinds <> replicate 11 (S.CommandDiagnostic (stepThrew "a window's opening" Nothing "an earlier step ran past its time budget while it computed this value"))

{- | A stale step budget exception in an error's text. The borders throw
an error whose text shows a value that an earlier step's budget stopped,
inside config code, so that it throws that exception blamed, or outside
it, so that it throws it as it came. Either way the guard shows its own
text for it, as for any text that throws, and the closing after the step
runs.
-}
staleTimeoutInErrorText :: Assertion
staleTimeoutInErrorText = do
    let stopped = bordersPick (borders (bordersName (configBorders defaultConfig)) (const stale)) Framing{framingAlone = False, framingOutputs = 1, framingFullscreen = False}
    -- Positive control: the value throws the earlier step's exception, blamed.
    thrown <- try (evaluate stopped)
    fmap (fmap isJust) (either timedOut (const Nothing) thrown) @?= Just (StepTimeout earlierStep, True)
    for_ [("blamed", show stopped), ("as it came", show (stale :: Bool))] $ \(how, shown) -> withDetail how $ do
        let config = crowdedBorders (const (error ("crowded: " <> shown)))
        (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2, closed 1]]
        end @?= Closed
        commands <- assertMatch "the frames sent when an error's text meets a stale budget exception" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
        by <- crowdBlame config
        commands @?= coreCommands config (placedTwo <> [WindowClosed (window 1)]) <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by (ChoiceSlot BordersChoice) smartSubject errorThrew)]

{- | A layout that passes its budget once two windows share its tag. The
second window's opening is dropped at the budget, and its diagnostic
names the layout and the line the config made it on.
-}
layoutPastBudget :: Assertion
layoutPastBudget = do
    let name = valid (mkLayoutName "slow")
        (slow, line) = madeAt (layout name Tiles (\_ rect n -> if n > 1 then pastBudget else replicate n rect))
        config = defaultConfig{configLayouts = slow :| [], configStepBudget = budgetOf 1000}
    (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    commands <- assertMatch "the frames sent when a layout passes its budget" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    location <- assertMatch "the answer's diagnostic" (matching "one, with a place" (\case [S.CommandDiagnostic D.Diagnostic{D.diagnosticLocation = Just at}] -> Just at; _ -> Nothing)) (drop (length (coreCommands (withStandIns [squareSlot] config) placedTwo)) commands)
    assertPredicate "the file of the place" (satisfying "this test's" ("ManageTest.hs" `Text.isSuffixOf`)) (L.logLocationFile location)
    let by = Blame{blameSubject = LayoutSubject name, blameLocation = Just (CoreLog.Location (L.logLocationFile location) line), blameSlot = Just squareSlot}
    commands @?= coreCommands (placeStandIns EveryStandIn config) placedTwo <> [S.CommandDiagnostic (stoodInOverBudget "a window's opening" by squareSlot (budgetOf 1000))]

{- | A layout that throws once two windows share its tag, under the name
'named' gives it: the fixture of a throw in a layout. The second window's
opening is dropped, and its diagnostic names the layout by that name and
the line the config made it on.
-}
layoutThrows :: Assertion
layoutThrows = do
    let (made, line) = madeAt (layout (valid (mkLayoutName "tall")) Tiles (\_ rect n -> if n > 1 then throw Overflow else replicate n rect))
        grid = valid (mkLayoutName "grid")
        config = defaultConfig{configLayouts = named grid made :| []}
    (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    commands <- assertMatch "the frames sent when a layout throws" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands _)] -> Just commands; _ -> Nothing)) sent
    location <- assertMatch "the answer's diagnostic" (matching "one, with a place" (\case [S.CommandDiagnostic D.Diagnostic{D.diagnosticLocation = Just at}] -> Just at; _ -> Nothing)) (drop (length (coreCommands (withStandIns [squareSlot] config) placedTwo)) commands)
    let by = Blame{blameSubject = LayoutSubject grid, blameLocation = Just (CoreLog.Location (L.logLocationFile location) line), blameSlot = Just squareSlot}
    commands @?= coreCommands (withStandIns [squareSlot] config) placedTwo <> [S.CommandDiagnostic (stoodInThrew "a window's opening" by squareSlot tallSubject "arithmetic overflow")]

{- | The slow layout passes its budget at the second window, and the
crowded borders would throw there. The step runs once more with the
stock config, so the borders' code does not run in it: the one failure
is the layout's. A fault budget of one failure quarantines the layout
alone. At the third window, in the next cycle, the stock tall layout runs
in the layout's place, and the borders run, throw and count.
-}
pastBudgetStocksAll :: Assertion
pastBudgetStocksAll = do
    let name = valid (mkLayoutName "slow")
        (slow, line) = madeAt (layout name Tiles (\_ rect n -> if n > 1 then pastBudget else replicate n rect))
        once = valid (faultBudget 1 60_000)
        config = crowdThrows{configLayouts = slow :| [], configStepBudget = budgetOf 1000, configFaultBudget = once}
    (end, sent) <- servedAs config [cycleOf 1 5 [connected, opened 1, opened 2], cycleOf 2 10 [opened 3]]
    end @?= Closed
    (first, second) <- assertMatch "the answers sent" (matching "two answers" (\case [one, two] -> Just (one, two); _ -> Nothing)) [f | Finish f <- sent]
    location <- assertMatch "the first answer's diagnostics" (matching "a first one, with a place" (\case D.Diagnostic{D.diagnosticLocation = Just at} : _ -> Just at; _ -> Nothing)) (diagnosticsIn first)
    bordersBy <- crowdBlame config
    let slowBy = Blame{blameSubject = LayoutSubject name, blameLocation = Just (CoreLog.Location (L.logLocationFile location) line), blameSlot = Just squareSlot}
    diagnosticsIn first @?= [stoodInOverBudget "a window's opening" slowBy squareSlot (budgetOf 1000), faultBudgetSpent slowBy squareSlot tallSubject RanOver once]
    [c | c <- S.manageFinishCommands first, not (isDiagnostic c)] @?= coreCommands (placeStandIns EveryStandIn config) placedTwo
    diagnosticsIn second @?= [stoodInThrew "a window's opening" bordersBy (ChoiceSlot BordersChoice) smartSubject "ThrownWhenForced", faultBudgetSpent bordersBy (ChoiceSlot BordersChoice) smartSubject Threw once]
    [c | c <- S.manageFinishCommands second, not (isDiagnostic c)] @?= coreCommands (withStandIns [squareSlot, ChoiceSlot BordersChoice] config) (placedTwo <> openings [3])

{- | Under load the stock tall layout passes its budget at the second
window, and passes it again in the step's attempt with the stock config.
The WM tries the step no more: it drops it, blaming no config code, and
the answer places the first window alone.
-}
stockAttemptPastBudget :: Assertion
stockAttemptPastBudget = do
    let tallBy = Blame{blameSubject = tallSubject, blameLocation = Nothing, blameSlot = Just squareSlot}
        config = defaultConfig{configStepBudget = budgetOf 1000}
        -- The connection and the first opening run. Both attempts at the
        -- second opening pass the budget. Each step after them runs.
        script = [Ended (), Ended (), PastBudget (Just tallBy), PastBudget (Just tallBy)]
    (end, sent) <- servedScripted script config [cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    finish <- assertMatch "the answers sent" (matching "one answer" (\case [answer] -> Just answer; _ -> Nothing)) [f | Finish f <- sent]
    diagnosticsIn finish @?= [stoodInOverBudget "a window's opening" tallBy squareSlot (budgetOf 1000), stepOverBudget "a window's opening" Nothing (budgetOf 1000)]
    [c | c <- S.manageFinishCommands finish, not (isDiagnostic c)] @?= coreCommands config placedOne

{- | The second window's opening passes its budget where no fault budget
counts it, and the crowded borders would throw in that step. The step
runs once more with the stock config, so the borders' code does not run
and the window opens. A fault budget of one failure stays unspent. Each
case is one such pass: outside config code, in the stock code that
replaced the borders after their throw, and in config code with no stock
version. When the attempt with the stock config passes the budget too,
the WM drops the step.
-}
uncountedPastBudgetStocksAll :: Assertion
uncountedPastBudgetStocksAll = do
    let once = valid (faultBudget 1 60_000)
        config = crowdThrows{configStepBudget = budgetOf 1000, configFaultBudget = once}
        opening :: Text.Text
        opening = "a window's opening"
        tried by = stockAttemptOverBudget opening by (budgetOf 1000)
        ratioBy = Blame{blameSubject = ChoiceSubject RatioEdgeChoice (valid (mkChoiceName "stay put")), blameLocation = Nothing, blameSlot = Just (ChoiceSlot RatioEdgeChoice)}
        -- The connection and the first opening run. The outcomes after
        -- them are those of the second opening's attempts, and of the
        -- forcing of a throw's text.
        answered outcomes = do
            (end, sent) <- servedScripted ([Ended (), Ended ()] <> outcomes) config [cycleOf 1 5 [connected, opened 1, opened 2]]
            end @?= Closed
            assertMatch "the answers sent" (matching "one answer" (\case [answer] -> Just answer; _ -> Nothing)) [f | Finish f <- sent]
    bordersBy <- crowdBlame config
    for_
        [ ("outside config code", [PastBudget Nothing], [tried Nothing])
        , ("in the stock code after a throw", [Ended (), Ended (), PastBudget Nothing], [stoodInThrew opening bordersBy (ChoiceSlot BordersChoice) smartSubject "ThrownWhenForced", faultBudgetSpent bordersBy (ChoiceSlot BordersChoice) smartSubject Threw once, tried Nothing])
        , ("in config code with no stock version", [PastBudget (Just ratioBy)], [tried (Just ratioBy)])
        ]
        $ \(how, outcomes, expected) -> withDetail how $ do
            finish <- answered outcomes
            diagnosticsIn finish @?= expected
            [c | c <- S.manageFinishCommands finish, not (isDiagnostic c)] @?= coreCommands (placeStandIns EveryStandIn config) placedTwo
    -- The attempt with the stock config passes the budget too: the step is dropped.
    dropped <- answered [PastBudget Nothing, PastBudget Nothing]
    diagnosticsIn dropped @?= [tried Nothing, stepOverBudget opening Nothing (budgetOf 1000)]
    [c | c <- S.manageFinishCommands dropped, not (isDiagnostic c)] @?= coreCommands config placedOne

{- | Borders that pass the budget once a second window shares the screen:
each opening after the first runs past the budget, runs again with the
default borders, and counts toward the borders' fault budget. The tenth
spends it, with its warning, and the eleventh runs the default borders
with no diagnostic.
-}
pastBudgetSpendsFaultBudget :: Assertion
pastBudgetSpendsFaultBudget = do
    let config = crowdedBorders (const pastBudget)
    (end, sent) <- servedAs config [cycleOf 1 5 (connected : map opened [1 .. 12])]
    end @?= Closed
    answerDiagnostics sent @?= [replicate 10 (crowdDiagnostic CodeStepOverBudget) <> [crowdOverrunsSpent]]
    by <- crowdBlame crowdThrows
    spent <- assertMatch "the answer's diagnostics" (matching "one last" (\case [] -> Nothing; ds -> Just (last ds))) [d | Finish finish <- sent, d <- diagnosticsIn finish]
    spent @?= faultBudgetSpent by (ChoiceSlot BordersChoice) smartSubject RanOver defaultFaultBudget

{- | The borders' steps past the budget quarantine them from the tenth,
at 5 ms, until the window of the first ends, 60 s after it: then the
borders run again, and pass the budget again.
-}
overrunQuarantineEnds :: Assertion
overrunQuarantineEnds = do
    let config = crowdedBorders (const pastBudget)
    (_, sent) <- servedAs config [cycleOf 1 5 (connected : map opened [1 .. 11]), cycleOf 2 60004 [opened 12], cycleOf 3 60005 [opened 13]]
    answerDiagnostics sent @?= [replicate 10 (crowdDiagnostic CodeStepOverBudget) <> [crowdOverrunsSpent], [], [crowdDiagnostic CodeStepOverBudget]]

{- | A tag whose name passes the budget when it is forced: a value of the
config outside config code. Each output connection forces it, so each
runs once more with the stock config, which forces it too. Then the WM
drops the step. Each attempt has a diagnostic that names the step and
blames no code, and twelve steps never spend a budget.
-}
pastBudgetOutsideConfigCode :: Assertion
pastBudgetOutsideConfigCode = do
    let config = defaultConfig{configTags = tagNamed "1" :| [tagNamed pastBudget]}
    (end, sent) <- servedAs config [warnings 1, cycleOf 1 5 (replicate 12 connected)]
    end @?= Closed
    -- The cycle's window commands, with no output, force no tag.
    answerDiagnostics sent @?= [replicate 24 (CodeStepOverBudget, Just "an output's connection")]
    -- Each attempt's error record goes out: the test timer stops no record.
    let fields = [L.LogField "step" (L.LogValueText "an output's connection"), L.LogField "budget_ms" (L.LogValueUint 50)]
    [(L.logRecordLevel r, L.logRecordMessage r, L.logRecordFields r) | Batch b <- sent, r <- L.logBatchRecords b]
        @?= concat (replicate 12 [(L.LevelError, "a step ran past its time budget; it runs once more with the stock config in the place of all config code", fields), (L.LevelError, "a step ran past its time budget; it is dropped", fields)])

{- | An IO step that never ends, under the test timer, which never throws
of itself: the step writes its thread to a TVar on each turn. Once it
has, the test throws it the step's own budget exception, and the step
comes back past its budget, blaming no config code. An earlier step's
exception comes through as the step's throw. The test's deadline is its
only bound in time.
-}
timerStopsRunningStep :: Assertion
timerStopsRunningStep = do
    own <- stoppedBy (StepTimeout currentStep)
    _ <- assertRight "the step thrown its own exception" own >>= (@?= PastBudget Nothing)
    earlier <- stoppedBy (StepTimeout earlierStep)
    thrown <- assertLeft "the step thrown an earlier step's exception" earlier
    timedOut thrown @?= Just (StepTimeout earlierStep, Nothing)

{- | What the test timer gives for an IO step that never ends, once the
test throws the step's thread this exception.
-}
stoppedBy :: (HasCallStack) => StepTimeout -> IO (Either SomeException (Budgeted ()))
stoppedBy thrown = do
    running <- newTVarIO Nothing
    result <- newEmptyTMVarIO
    let spin :: IO ()
        spin = do
            self <- myThreadId
            atomically (writeTVar running (Just self))
            spin
    _ <- forkIO (try (runEff (runConcurrent (runStepsAs currentStep (withinBudget (budgetOf 50) spin)))) >>= atomically . putTMVar result)
    withinDeadline (pure "the step that never ends was not seen running, or did not come back") $ do
        stepThread <- atomically (readTVar running >>= maybe retry pure)
        throwTo stepThread thrown
        atomically (takeTMVar result)

doubleUnblamed :: Assertion
doubleUnblamed = do
    past <- runEff (runStepsTaking 101 (withinBudget (budgetOf 100) (pure 'x')))
    past @?= PastBudget Nothing
    kept <- runEff (runStepsTaking 100 (withinBudget (budgetOf 100) (pure 'x')))
    kept @?= Ended 'x'

-- | The start record, as its level, target, fields, message and cycle.
startRecord :: L.LogRecord -> ((L.Level, Text.Text, [L.LogField]), Text.Text, Maybe Word64)
startRecord record = ((L.logRecordLevel record, L.logRecordTarget record, L.logRecordFields record), L.logRecordMessage record, L.logRecordEvent record)

servingStarts :: Assertion
servingStarts = do
    (_, sent) <- served defaultConfig [debugFilter 1, cycleOf 1 5 [connected]]
    batch <- assertMatch "the frames sent when the WM starts serving" (matching "the answer, then a batch of records" (\case [Finish _, Batch (L.LogBatch batch 0 1)] -> Just batch; _ -> Nothing)) sent
    -- The start record comes first, before the cycle's own records.
    map startRecord batch
        @?= [ ((L.LevelInfo, "wm.runtime", [L.LogField "protocol" (L.LogValueText "1.7")]), "serving the session", Just 1)
            , ((L.LevelDebug, "wm.core", [L.LogField "output" (L.LogValueText "DP-1"), L.LogField "tag" (L.LogValueText "1")]), "an output connects and shows its first tag", Just 1)
            ]

servingStartsUnderFirstFilterOnly :: Assertion
servingStartsUnderFirstFilterOnly = do
    -- The first cycle drops info, so the start record is tried and held
    -- back. A later filter that lets info through makes no second one.
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [connected], infoFilter 2, cycleOf 2 5 []]
    [record | Batch batch <- sent, record <- L.logBatchRecords batch, L.logRecordMessage record == "serving the session"] @?= []

servingStartsOnce :: Assertion
servingStartsOnce = do
    (_, sent) <- served defaultConfig [infoFilter 1, cycleOf 1 5 [connected], infoFilter 2, cycleOf 2 5 []]
    -- Exactly one start record, naming the first cycle.
    [L.logRecordEvent record | Batch batch <- sent, record <- L.logBatchRecords batch, L.logRecordMessage record == "serving the session"] @?= [Just 1]
