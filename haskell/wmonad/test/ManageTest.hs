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
import Test.Assert (assertAll, assertLength, assertMatch, assertMatch_, assertPredicate, matching, satisfying, throwsWhenForced)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core (Config (configBorders), Effect, Event (Event), EventKind (OutputConnected, Started, WindowOpened), defaultConfig)
import WMonad.Core.Layout (Borders (Borders, bordersName, bordersPick), Framing (framingAlone), Rect (Rect))
import WMonad.Core.Model (emptyModel)
import WMonad.Core.Random (Seed (Seed))
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (Framed (frameType), toBytes)
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError (ZeroLength), encodeFrame, frameMessage, takeFrame)
import WMonad.Runtime.Hello (Agreed (Agreed))
import WMonad.Runtime.LogQueue (Placement (InBatch), batchCap, place, recordBudget, startPacking)
import WMonad.Runtime.Manage (ServeEnd (BadFrame, Closed, UnexpectedFrame), serve, wireCommand)
import WMonad.Runtime.Socket (runScriptedSocket)
import WMonad.Test (outputNamed, plainProps, runUnlogged, window)
import WMonad.Test.Session (sessionStart)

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
        , testCase "a flood of records is capped per batch and per cycle, and its drops are counted" flood
        , testCase "records a cycle could not send go out in the next" leftovers
        , testCase "a record no batch can hold is dropped, and its count still goes out" tooBig
        , testCase "records keep the filter generation they were made under" generations
        , testCase "a full batch with the widest count and generation stays under its cap" widest
        ]

agreed :: Agreed
agreed = Agreed 1 0 sessionStart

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
placedOne = [OutputConnected (outputNamed "DP-1") (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "w1")]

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
crowdThrows = defaultConfig{configBorders = Borders{bordersName = bordersName (configBorders defaultConfig), bordersPick = \framing -> framingAlone framing || throwsWhenForced}}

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

tooBig :: Assertion
tooBig = do
    -- A name with a control character is no name, and its warning carries
    -- the whole name: twenty thousand characters, more than a batch holds.
    let huge = S.EventOutputConnected (O.Connected ("\t" <> Text.replicate 20000 "x") screen)
    (_, sent) <- served defaultConfig [warnings 1, cycleOf 1 5 [huge]]
    sent @?= [Finish (S.ManageFinish 1 []), Batch (L.LogBatch [] 1 1)]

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
