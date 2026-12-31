{-# LANGUAGE OverloadedStrings #-}

{- | The fake compositor (#29): it drives the runtime in this process and
gets legal answers, it counts the log records, and it refuses what a WM that
the test scripts on the other end may not send: a command for a window that
is not open, an answer outside a cycle, a frame of another type or no frame,
and an end in the middle of a cycle.
-}
module FakeCompositorTest (tests) where

import Control.Concurrent (forkIO)
import Control.Exception (finally)
import Data.ByteString qualified as ByteString
import Network.Socket (Family (AF_UNIX), Socket, SocketType (Stream), close, defaultProtocol, socketPair)
import Network.Socket.ByteString (sendAll)
import Test.Assert (assertLeft, assertRight)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, assertBool, testCase, (@?=))
import WMonad.Core (defaultConfig)
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Runtime.Frame (FrameError (ZeroLength), encodeFrame)
import WMonad.Runtime.Manage (ServeEnd (Closed))
import WMonad.Test.FakeCompositor (
    FakeCompositor,
    Served (servedEnd, servedLeftover, servedResult),
    Violation (AnswerOutsideCycle, BadFrame, ClosedInCycle, UnexpectedFrame, UnknownWindow),
    fakeOn,
    finishFake,
    logDropped,
    logRecords,
    manageCycle,
    setLogFilter,
    withFakeCompositor,
 )
import WMonad.Test.Session (closed, connected, opened)
import WMonad.Test.Socket (recvExactly)

tests :: TestTree
tests =
    -- Each test reads from a socket that another thread writes.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "FakeCompositor"
            [ testCase "the runtime in this process answers each cycle for the windows it knows" drivesRuntime
            , testCase "the log records of each batch are counted" countsRecords
            , testCase "a command for a window that never opened is refused" unknownWindow
            , testCase "a command for a window that closed is refused" closedWindow
            , testCase "a focus on a window that never opened is refused, and a focus on none is not" unknownFocus
            , testCase "an answer to another cycle is refused" otherCycle
            , testCase "an answer between cycles is refused" betweenCycles
            , testCase "a frame of another type, a bad frame and an end in a cycle are refused" badFrames
            ]

-- | The windows the commands name.
named :: [S.Command] -> [Integer]
named = concatMap $ \case
    S.CommandSetGeometry command -> [toInteger (W.setGeometryWindow command)]
    S.CommandSetBorder command -> [toInteger (W.setBorderWindow command)]
    S.CommandRaise command -> [toInteger (W.raiseWindow command)]
    S.CommandFocus command -> maybe [] (pure . toInteger) (I.focusWindow command)
    S.CommandWarpPointer _ -> []
    S.CommandDiagnostic _ -> []

drivesRuntime :: Assertion
drivesRuntime = do
    served <- withFakeCompositor defaultConfig $ \fake -> do
        first <- assertRight "the answer to the first cycle" =<< manageCycle fake [connected, opened 1, opened 2]
        -- Positive control: the WM answers with commands for both windows.
        assertBool ("the windows of " <> show first) (all (`elem` named first) [1, 2])
        second <- assertRight "the answer after a window closed" =<< manageCycle fake [closed 1]
        assertBool ("the windows of " <> show second) (1 `notElem` named second && 2 `elem` named second)
    assertRight "what the WM sent after the test" (servedLeftover served)
    servedEnd served @?= Closed

countsRecords :: Assertion
countsRecords = do
    served <- withFakeCompositor defaultConfig $ \fake -> do
        setLogFilter fake (L.LogFilterSet 1 L.ThresholdWarn [])
        -- Each time window 1 opens again, the core warns once.
        _ <- assertRight "the answer to a cycle that opens a window three times" =<< manageCycle fake [connected, opened 1, opened 1, opened 1]
        pure fake
    assertRight "what the WM sent after the test" (servedLeftover served)
    logRecords (servedResult served) >>= (@?= 2)
    logDropped (servedResult served) >>= (@?= 0)

{- | Run the test with a fake compositor on one end of a socket pair, and
the scripted WM on the other end, which closes its end when it is done.
-}
scripted :: (Socket -> IO ()) -> (FakeCompositor -> IO a) -> IO a
scripted wm test = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    _ <- forkIO (wm theirs `finally` close theirs)
    (fakeOn ours >>= test) `finally` close ours

-- | Read one frame the fake sent.
readFrame :: Socket -> IO ()
readFrame socket = do
    size <- recvExactly 4 socket
    _ <- recvExactly (fromIntegral (ByteString.foldl' (\n b -> n * 256 + toInteger b) 0 size)) socket
    pure ()

-- | Answer the next cycle with the answer.
answerWith :: S.ManageFinish -> Socket -> IO ()
answerWith finish socket = readFrame socket >> sendAll socket (encodeFrame finish)

unknownWindow :: Assertion
unknownWindow = do
    let raise = S.CommandRaise (W.Raise 99)
    result <- scripted (answerWith (S.ManageFinish 1 [S.CommandSetBorder (W.SetBorder 1 True), raise] Nothing)) $ \fake ->
        manageCycle fake [connected, opened 1]
    assertLeft "the answer that raises window 99" result >>= (@?= UnknownWindow 99 raise)

unknownFocus :: Assertion
unknownFocus = do
    let none = S.CommandFocus (I.Focus Nothing True)
        focus = S.CommandFocus (I.Focus (Just 99) False)
        warp = S.CommandWarpPointer (I.WarpPointer (I.Point 5 5))
    result <- scripted (answerWith (S.ManageFinish 1 [none, warp, focus] Nothing)) $ \fake ->
        manageCycle fake [connected, opened 1]
    -- Positive control: the focus on no window and the warp come first and pass.
    assertLeft "the answer that focuses window 99" result >>= (@?= UnknownWindow 99 focus)

closedWindow :: Assertion
closedWindow = do
    let raise = S.CommandRaise (W.Raise 1)
        wm socket = answerWith (S.ManageFinish 1 [raise] Nothing) socket >> answerWith (S.ManageFinish 2 [raise] Nothing) socket
    (first, second) <- scripted wm $ \fake -> (,) <$> manageCycle fake [connected, opened 1] <*> manageCycle fake [closed 1]
    -- Positive control: the same command is legal while the window is open.
    assertRight "the answer that raises window 1 while it is open" first >>= (@?= [raise])
    assertLeft "the answer that raises window 1 after it closed" second >>= (@?= UnknownWindow 1 raise)

otherCycle :: Assertion
otherCycle = do
    result <- scripted (answerWith (S.ManageFinish 7 [] Nothing)) $ \fake -> manageCycle fake [connected]
    assertLeft "the answer to cycle 7" result >>= (@?= AnswerOutsideCycle 7)

betweenCycles :: Assertion
betweenCycles = do
    let wm socket = answerWith (S.ManageFinish 1 [] Nothing) socket >> sendAll socket (encodeFrame (S.ManageFinish 1 [] Nothing))
    (first, end) <- scripted wm $ \fake -> (,) <$> manageCycle fake [connected] <*> finishFake fake
    assertRight "the answer to cycle 1" first >>= (@?= [])
    assertLeft "the end after a second answer to cycle 1" end >>= (@?= AnswerOutsideCycle 1)

badFrames :: Assertion
badFrames = do
    let refusal wm = scripted (\socket -> readFrame socket >> wm socket) (\fake -> manageCycle fake [connected])
    unexpected <- refusal (\socket -> sendAll socket (encodeFrame (L.LogFilterSet 1 L.ThresholdWarn [])))
    assertLeft "a log filter from the WM" unexpected >>= (@?= UnexpectedFrame 7)
    zero <- refusal (`sendAll` "\0\0\0\0")
    assertLeft "a frame of length zero" zero >>= (@?= BadFrame ZeroLength)
    gone <- refusal (\_ -> pure ())
    assertLeft "an end in the middle of a cycle" gone >>= (@?= ClosedInCycle)
