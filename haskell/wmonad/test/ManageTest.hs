{-# LANGUAGE OverloadedStrings #-}

{- | The WM serves manage cycles (#24): each @ManageStart@ goes through the
core, and its records and commands go back, against the scripted socket.
-}
module ManageTest (tests) where

import Control.Exception (AsyncException (StackOverflow), throw)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text qualified as Text
import Effectful (runEff)
import Test.Assert (assertLength, assertMatch, assertMatch_, matching)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core (Config (configBorders), Effect, Event (Event), EventKind (OutputConnected, Started, WindowOpened), defaultConfig)
import WMonad.Core.Layout (Borders (Borders, bordersName, bordersPick), Framing (framingAlone), Rect (Rect))
import WMonad.Core.Model (emptyModel)
import WMonad.Core.Model.Tag (mkOutputId)
import WMonad.Core.Random (Seed (Seed))
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (Framed (frameType))
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError (ZeroLength), encodeFrame, frameMessage, takeFrame)
import WMonad.Runtime.Hello (Agreed (Agreed))
import WMonad.Runtime.Manage (ServeEnd (BadFrame, Closed, UnexpectedFrame), serve, wireCommand)
import WMonad.Runtime.Socket (runScriptedSocket)
import WMonad.Test (plainProps, runUnlogged, window)

tests :: TestTree
tests =
    testGroup
        "Manage"
        [ testCase "a cycle is answered with the commands the core gives for its events" oneCycle
        , testCase "the model carries over from one cycle to the next" twoCycles
        , testCase "a cycle in which no step runs answers with the model as it stands" emptyCycle
        , testCase "records follow the answer, under the filter the compositor set" records
        , testCase "a step's own records go in the cycle's batch" coreRecords
        , testCase "a step that throws is dropped with an error record, and the cycle is answered" throwing
        , testCase "a step that overflows the stack is dropped like any other" overflowing
        , testCase "the steps after a dropped one start from the model before it" afterDropped
        , testCase "a cycle whose every step throws answers with the model as it stands" allThrow
        , testCase "frames split across reads, or sharing one, are each read" framesRead
        , testCase "serving ends on a closed socket, an unexpected frame or a bad one" ends
        ]

start :: S.SessionStart
start = S.SessionStart 7 1 (S.SessionStartFacts True False) (S.Clock 2000 1766000000000)

agreed :: Agreed
agreed = Agreed 1 0 start

screen :: O.Rect
screen = O.Rect 0 0 1000 800

cycleOf :: Word -> Word -> [S.Event] -> ByteString
cycleOf seq_ now events = encodeFrame (S.ManageStart (fromIntegral seq_) (fromIntegral now) events)

connected :: S.Event
connected = S.EventOutputConnected (O.Connected "DP-1" screen)

opened :: Word -> S.Event
opened n = S.EventWindowOpened (W.Opened (fromIntegral n) (W.Props ("w" <> Text.pack (show n)) "app" Nothing))

-- | What 'serve' sent, as frames, and how it ended.
served :: Config -> [ByteString] -> IO (ServeEnd, [Sent])
served config script = do
    (end, sent) <- runEff (runScriptedSocket script (serve config agreed ""))
    pure (end, map decodeSent sent)

-- | One frame the WM sent.
type Sent :: Type
data Sent = Finish S.ManageFinish | Batch L.LogBatch | Other String
    deriving stock (Eq, Show)

decodeSent :: ByteString -> Sent
decodeSent bytes = case takeFrame S.frameCap bytes of
    Right (Just (frame, ""))
        | frameNumber frame == frameType (Proxy @S.ManageFinish) -> either (Other . show) Finish (frameMessage frame)
        | frameNumber frame == frameType (Proxy @L.LogBatch) -> either (Other . show) Batch (frameMessage frame)
    other -> Other (show other)

-- | The core's commands after these events, from the session's start.
coreCommands :: Config -> [EventKind] -> [S.Command]
coreCommands config kinds =
    let (_, effects) = runUnlogged config emptyModel (Event (Time 2000) (Started (Seed 7)) : [Event (Time 5) kind | kind <- kinds])
     in map wireCommand (lastOf effects)
  where
    lastOf :: [[Effect]] -> [Effect]
    lastOf = foldl (\_ x -> x) []

-- | The core's events for 'connected' and @opened 1@.
placedOne :: [EventKind]
placedOne = [OutputConnected (either (error . show) id (mkOutputId "DP-1")) (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "w1")]

oneCycle :: Assertion
oneCycle = do
    (end, sent) <- served defaultConfig [cycleOf 1 5 [connected, opened 1]]
    end @?= Closed
    -- Positive control: the core places the window, so there is something to answer.
    assertLength "the commands the core gives for one placed window" 2 (coreCommands defaultConfig placedOne)
    sent @?= [Finish (S.ManageFinish 1 (coreCommands defaultConfig placedOne))]

twoCycles :: Assertion
twoCycles = do
    (_, sent) <- served defaultConfig [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 [opened 2]]
    commands <- assertMatch "the frames sent for two cycles" (matching "two answers, the second to cycle 2" (\case [_, Finish (S.ManageFinish 2 commands)] -> Just commands; _ -> Nothing)) sent
    commands @?= coreCommands defaultConfig (placedOne <> [WindowOpened (window 2) (plainProps "w2")])

emptyCycle :: Assertion
emptyCycle = do
    (_, sent) <- served defaultConfig [cycleOf 4 5 []]
    sent @?= [Finish (S.ManageFinish 4 [])]
    -- After a cycle that placed a window, an empty one says where it still is.
    (_, later) <- served defaultConfig [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 []]
    drop 1 later @?= [Finish (S.ManageFinish 2 (coreCommands defaultConfig placedOne))]

-- | A filter set that lets warnings and more through, of this generation.
warnings :: Word -> ByteString
warnings generation = encodeFrame (L.LogFilterSet (fromIntegral generation) L.ThresholdWarn [])

records :: Assertion
records = do
    -- Without a filter set, nothing is logged.
    (_, quiet) <- served defaultConfig [cycleOf 1 5 [S.EventOutputConnected (O.Connected "" screen)]]
    quiet @?= [Finish (S.ManageFinish 1 [])]
    (_, sent) <- served defaultConfig [warnings 3, cycleOf 1 5 [S.EventOutputConnected (O.Connected "" screen)]]
    record <- assertMatch "the frames sent under a filter of warnings" (matching "the answer, then a batch of one record" (\case [Finish (S.ManageFinish 1 []), Batch (L.LogBatch [record] 0 3)] -> Just record; _ -> Nothing)) sent
    (L.logRecordLevel record, L.logRecordTarget record) @?= (L.LevelWarn, "wm.runtime")

-- | Borders that throw once a second window shares the screen.
crowdThrows :: Config
crowdThrows = defaultConfig{configBorders = Borders{bordersName = bordersName (configBorders defaultConfig), bordersPick = \framing -> framingAlone framing || error "boom"}}

coreRecords :: Assertion
coreRecords = do
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [connected, opened 1, opened 1]]
    recs <- assertMatch "the frames sent when a window id opens twice" (matching "the answer, then a batch of records" (\case [Finish _, Batch (L.LogBatch recs 0 1)] -> Just recs; _ -> Nothing)) sent
    map (\r -> (L.logRecordLevel r, L.logRecordTarget r)) recs @?= [(L.LevelWarn, "wm.core")]

throwing :: Assertion
throwing = do
    let config = crowdThrows
    (end, sent) <- served config [warnings 1, cycleOf 1 5 [connected, opened 1, opened 2]]
    end @?= Closed
    (commands, recs) <- assertMatch "the frames sent when a step throws" (matching "the answer, then a batch of records" (\case [Finish (S.ManageFinish 1 commands), Batch (L.LogBatch recs 0 1)] -> Just (commands, recs); _ -> Nothing)) sent
    map (\r -> (L.logRecordLevel r, L.logRecordTarget r)) recs @?= [(L.LevelError, "wm.runtime")]
    -- The second window's step threw, so the answer is the step before it.
    commands @?= coreCommands config placedOne
    assertLength "the commands of the step before the one that threw" 2 commands

overflowing :: Assertion
overflowing = do
    let config = defaultConfig{configBorders = Borders{bordersName = bordersName (configBorders defaultConfig), bordersPick = \framing -> framingAlone framing || throw StackOverflow}}
    (end, sent) <- served config [cycleOf 1 5 [connected, opened 1, opened 2]]
    (end, sent) @?= (Closed, [Finish (S.ManageFinish 1 (coreCommands config placedOne))])

afterDropped :: Assertion
afterDropped = do
    -- The second window's step throws; closing it then finds the model
    -- without it, which places the first alone, as before.
    (_, sent) <- served crowdThrows [cycleOf 1 5 [connected, opened 1, opened 2, S.EventWindowClosed (W.Closed 2), opened 3]]
    commands <- assertMatch "the frames sent after a dropped step" (matching "one answer" (\case [Finish (S.ManageFinish 1 commands)] -> Just commands; _ -> Nothing)) sent
    commands @?= coreCommands crowdThrows placedOne

allThrow :: Assertion
allThrow = do
    (_, sent) <- served crowdThrows [cycleOf 1 5 [connected, opened 1], cycleOf 2 5 [opened 2]]
    drop 1 sent @?= [Finish (S.ManageFinish 2 (coreCommands crowdThrows placedOne))]

framesRead :: Assertion
framesRead = do
    let one = cycleOf 1 5 [connected, opened 1]
        two = cycleOf 2 5 []
        (front, back) = ByteString.splitAt 7 one
    (_, split) <- served defaultConfig [front, back <> two]
    (_, joined) <- served defaultConfig [one <> two]
    let expected = [Finish (S.ManageFinish 1 (coreCommands defaultConfig placedOne)), Finish (S.ManageFinish 2 (coreCommands defaultConfig placedOne))]
    (split, joined) @?= (expected, expected)

ends :: Assertion
ends = do
    (closed, _) <- served defaultConfig []
    closed @?= Closed
    (unexpected, _) <- served defaultConfig [encodeFrame (S.HelloAck 1 0)]
    unexpected @?= UnexpectedFrame 2
    (bad, _) <- served defaultConfig ["\0\0\0\0"]
    bad @?= BadFrame ZeroLength
    -- A ManageStart frame whose map lacks its fields does not decode.
    (undecoded, _) <- served defaultConfig ["\0\0\0\3\x82\x05\xa0"]
    assertMatch_ "the end of a frame that does not decode" (matching "a BadFrame end" (\case BadFrame _ -> Just (); _ -> Nothing)) undecoded
