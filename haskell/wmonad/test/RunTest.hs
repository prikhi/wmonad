{-# LANGUAGE OverloadedStrings #-}

{- | The WM's whole run (#24): it joins, answers cycles, and exits at the end
of its socket even while config code is stuck, and its step timer stops
config code that never ends (#50). Each test starts this test
program again as a stand-in WM ("WMonad.Test.StandIn") that runs 'runWm',
and plays the compositor on the other end.
-}
module RunTest (tests, standIns) where

import Control.Exception (IOException, evaluate, fromException, throw)
import Effectful (runEff)
import GHC.Stack (HasCallStack)
import Network.Socket (close)
import Network.Socket.ByteString (sendAll)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.Process.Typed (getExitCode, waitExitCode)
import Test.Assert (assertElem, assertJust_, assertLength, assertNothing, assertRight, assertThrows)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad qualified
import WMonad.Core (Config (configBorders, configStepBudget), Event (Event), EventKind (OutputConnected, WindowOpened), commands, defaultConfig)
import WMonad.Core.Budget (StepBudget, stepBudget)
import WMonad.Core.ConfigCode (Blamed (blamedCause))
import WMonad.Core.Layout (Rect (Rect), borders, bordersName)
import WMonad.Core.Model (emptyModel)
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Runtime.Diagnostic (Code (CodeStepOverBudget), Diagnostic (diagnosticCode, diagnosticSubject))
import WMonad.Runtime.Frame (encodeFrame)
import WMonad.Runtime.Run (runWm)
import WMonad.Runtime.Socket (newChunks, newReplies, offerChunk, receive, runQueuedSocket)
import WMonad.Test (outputNamed, plainProps, runUnlogged, window)
import WMonad.Test.FakeCompositor (joinFake, manageCycle)
import WMonad.Test.Session (connected)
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
            , testCase "the WM's step timer stops a layout that never ends, naming its border choice" timerStopsLoop
            , testCase "the WM exits 1 on a frame that is not one" exitsOnBadFrame
            , testCase "the chunk queue refuses a chunk past its budget, and takes one once drained" budget
            , testCase "the stuck config's layout does reach its border choice for one window" reachesBorders
            ]

-- | The stand-ins of this module: their roles, and what each runs.
standIns :: [(String, IO ())]
standIns =
    [ ("run-wm", runWm healthy)
    , ("run-wm-looping", runWm looping)
    , ("run-wm-stuck", runWm stuck)
    , ("wmonad", WMonad.wmonad healthy)
    ]

{- | The default config with a step budget of an hour, as 'stuck' has: far
past each test's 10 s timeout, so no stall of a busy machine drops a step
of a stand-in that must answer. Only 'timerStopsLoop' waits on the real
step timer.
-}
healthy :: Config
healthy = defaultConfig{configStepBudget = anHour}

{- | A config whose layout never finishes once a window shows, with a step
budget of an hour: far past each test's 10 s timeout, so the step stays
stuck for the whole test.
-}
stuck :: Config
stuck = looping{configStepBudget = anHour}

-- | A config whose layout never finishes once a window shows, under the default step budget.
looping :: Config
looping = defaultConfig{configBorders = borders (bordersName (configBorders defaultConfig)) (\_ -> sum [0 :: Integer ..] > 0)}

-- | A step budget of an hour.
anHour :: StepBudget
anHour = either (error . show) id (stepBudget 3_600_000)

-- | The events of one cycle that connects an output and opens a window.
placing :: [S.Event]
placing =
    [ connected
    , S.EventWindowOpened (W.Opened 1 (W.Props "one" "app" Nothing))
    ]

-- | The stand-in of the role answers a cycle, then exits 0 at the close.
answersThenExits :: (HasCallStack) => String -> Assertion
answersThenExits role = withStandIn role $ \socket wm -> do
    fake <- joinFake socket
    answer <- assertRight "the answer to the placing cycle" =<< manageCycle fake placing
    -- The focus on the window, its place and its border.
    assertLength "the commands of the placing cycle" 3 answer
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsWhileStuck :: Assertion
exitsWhileStuck = withStandIn "run-wm-stuck" $ \socket wm -> do
    _ <- joinFake socket
    -- Sent without waiting for the answer, which never comes: the step's
    -- budget is an hour.
    sendAll socket (encodeFrame (S.ManageStart 1 5 placing Nothing Nothing))
    -- Positive control: the WM is still running, stuck in its layout.
    getExitCode wm >>= assertNothing "the exit code of a WM stuck in its layout"
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

{- | Only the real step timer ends the looping config's layout, at the
default budget of 50 ms. The test reads no clock: a WM whose timer never
fires never answers, and the test fails at the deadline on that answer.
-}
timerStopsLoop :: Assertion
timerStopsLoop = withStandIn "run-wm-looping" $ \socket wm -> do
    fake <- joinFake socket
    answer <- assertRight "the answer to the placing cycle" =<< manageCycle fake placing
    assertElem
        "the code and subject of each diagnostic in the answer"
        (CodeStepOverBudget, Just "the borders choice \"smart\"")
        [(diagnosticCode d, diagnosticSubject d) | S.CommandDiagnostic d <- answer]
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsOnBadFrame :: Assertion
exitsOnBadFrame = withStandIn "run-wm" $ \socket wm -> do
    _ <- joinFake socket
    sendAll socket "\0\0\0\0"
    waitExitCode wm >>= (@?= ExitFailure 1)

budget :: Assertion
budget = do
    chunks <- newChunks 10
    first <- offerChunk chunks "123456"
    second <- offerChunk chunks "123456"
    (first, second) @?= (True, False)
    replies <- newReplies 1
    taken <- runEff (runQueuedSocket chunks replies receive)
    taken @?= Just "123456"
    again <- offerChunk chunks "123456"
    again @?= True

{- | If the layout never asked for the border choice, the stuck config
would not be stuck, and 'exitsWhileStuck' would prove nothing.
-}
reachesBorders :: Assertion
reachesBorders = do
    let asks = defaultConfig{configBorders = borders (bordersName (configBorders defaultConfig)) (\_ -> throw (userError "asked"))}
        output = outputNamed "DP-1"
        events = [Event (Time 5) (OutputConnected output (Rect 0 0 1000 800)), Event (Time 5) (WindowOpened (window 1) (plainProps "one"))]
        (model, _) = runUnlogged asks emptyModel events
    -- Each command forced, as the loop forces a step's commands. The
    -- borders' throw comes blamed on them.
    blamed <- assertThrows @Blamed "the commands of a layout whose border choice throws" (mapM_ evaluate (commands asks model))
    assertJust_ "the borders' own exception" (fromException @IOException (blamedCause blamed))
