{-# LANGUAGE OverloadedStrings #-}

{- | The WM's whole run (#24): it joins, answers cycles, and exits at the end
of its socket even while config code is stuck. Each test starts this test
program again as a stand-in WM ("WMonad.Test.StandIn") that runs 'runWm',
and plays the compositor on the other end.
-}
module RunTest (tests, standIns) where

import Control.Concurrent.STM (newTBQueueIO)
import Control.Exception (IOException, evaluate, throw, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Effectful (runEff)
import Network.Socket (Socket, close)
import Network.Socket.ByteString (sendAll)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.Process.Typed (getExitCode, waitExitCode)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, assertFailure, testCase, (@?=))
import WMonad qualified
import WMonad.Core (Config (configBorders), Event (Event), EventKind (OutputConnected, WindowOpened), commands, defaultConfig, run)
import WMonad.Core.Layout (Borders (Borders, bordersName, bordersPick), Rect (Rect))
import WMonad.Core.Model (emptyModel)
import WMonad.Core.Model.Tag (mkOutputId)
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Runtime.Frame (encodeFrame, frameMessage, magic, takeFrame)
import WMonad.Runtime.Hello (helloBytes)
import WMonad.Runtime.Run (runWm)
import WMonad.Runtime.Socket (newChunks, offerChunk, receive, runQueuedSocket)
import WMonad.Test (plainProps, window)
import WMonad.Test.Socket (recvExactly)
import WMonad.Test.StandIn (withStandIn)

tests :: TestTree
tests =
    -- Each test waits on a child process and on reads from its socket.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "Run"
            [ testCase "the WM answers a cycle and exits 0 when the compositor closes" (answersThenExits "run-wm")
            , testCase "the public entry runs the same WM" (answersThenExits "wmonad")
            , testCase "the WM exits 0 at the end of its socket while a step is stuck" exitsWhileStuck
            , testCase "the WM exits 1 on a frame that is not one" exitsOnBadFrame
            , testCase "the chunk queue refuses a chunk past its budget, and takes one once drained" budget
            , testCase "the stuck config's layout does reach its border choice for one window" reachesBorders
            ]

-- | The stand-ins of this module: their roles, and what each runs.
standIns :: [(String, IO ())]
standIns =
    [ ("run-wm", runWm defaultConfig)
    , ("run-wm-stuck", runWm stuck)
    , ("wmonad", WMonad.wmonad WMonad.defaultConfig)
    ]

-- | A config whose layout never finishes once a window shows.
stuck :: Config
stuck = defaultConfig{configBorders = Borders{bordersName = bordersName (configBorders defaultConfig), bordersPick = \_ -> sum [0 :: Integer ..] > 0}}

start :: S.SessionStart
start = S.SessionStart 7 1 (S.SessionStartFacts True False) (S.Clock 2000 1766000000000)

{- | Read the WM's hello and answer it with an Ack of 1.0 and the session
start.
-}
joinAs :: Socket -> IO ()
joinAs socket = do
    hello <- recvExactly (ByteString.length helloBytes) socket
    hello @?= helloBytes
    sendAll socket (magic <> encodeFrame (S.HelloAck 1 0) <> encodeFrame start)

-- | One cycle that connects an output and opens a window.
placing :: ByteString
placing =
    encodeFrame
        ( S.ManageStart
            9
            5
            [ S.EventOutputConnected (O.Connected "DP-1" (O.Rect 0 0 1000 800))
            , S.EventWindowOpened (W.Opened 1 (W.Props "one" "app" Nothing))
            ]
        )

-- | The next frame from the WM, as a @ManageFinish@.
readFinish :: Socket -> IO (Maybe S.ManageFinish)
readFinish socket = do
    size <- recvExactly 4 socket
    body <- recvExactly (fromIntegral (ByteString.foldl' (\n b -> n * 256 + toInteger b) 0 size)) socket
    pure $ case takeFrame S.frameCap (size <> body) of
        Right (Just (frame, "")) -> either (const Nothing) Just (frameMessage frame)
        _ -> Nothing

-- | The stand-in of the role answers a cycle, then exits 0 at the close.
answersThenExits :: String -> Assertion
answersThenExits role = withStandIn role $ \socket wm -> do
    joinAs socket
    sendAll socket placing
    finish <- readFinish socket
    case finish of
        Just answer -> (S.manageFinishSeq answer, length (S.manageFinishCommands answer)) @?= (9, 2)
        Nothing -> assertFailure "no ManageFinish"
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsWhileStuck :: Assertion
exitsWhileStuck = withStandIn "run-wm-stuck" $ \socket wm -> do
    joinAs socket
    sendAll socket placing
    -- Positive control: the WM is still running, stuck in its layout.
    getExitCode wm >>= (@?= Nothing)
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsOnBadFrame :: Assertion
exitsOnBadFrame = withStandIn "run-wm" $ \socket wm -> do
    joinAs socket
    sendAll socket "\0\0\0\0"
    waitExitCode wm >>= (@?= ExitFailure 1)

budget :: Assertion
budget = do
    chunks <- newChunks 10
    first <- offerChunk chunks "123456"
    second <- offerChunk chunks "123456"
    (first, second) @?= (True, False)
    replies <- newTBQueueIO 1
    taken <- runEff (runQueuedSocket chunks replies receive)
    taken @?= Just "123456"
    again <- offerChunk chunks "123456"
    again @?= True

{- | If the layout never asked for the border choice, the stuck config
would not be stuck, and 'exitsWhileStuck' would prove nothing.
-}
reachesBorders :: Assertion
reachesBorders = do
    let asks = defaultConfig{configBorders = Borders{bordersName = bordersName (configBorders defaultConfig), bordersPick = \_ -> throw (userError "asked")}}
        output = either (error . show) id (mkOutputId "DP-1")
        events = [Event (Time 5) (OutputConnected output (Rect 0 0 1000 800)), Event (Time 5) (WindowOpened (window 1) (plainProps "one"))]
        (model, _) = run asks emptyModel events
    -- Each command forced, as the loop forces a step's commands.
    result <- try (mapM_ evaluate (commands asks model))
    case result of
        Left (_ :: IOException) -> pure ()
        Right () -> assertFailure "the layout gave its commands without asking for the border choice"
