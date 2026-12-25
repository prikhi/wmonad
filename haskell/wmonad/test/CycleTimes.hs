{-# LANGUAGE OverloadedStrings #-}

{- | How long a manage cycle takes (#149, ADR 0040): a role of the test
program, run by hand (@just cycle-times@), that times many cycles and
prints their percentiles. It is no benchmark: tasty-bench gives no
percentiles, and the wire mode needs the fake compositor of the test
support. Each mode first checks that its cycles do the work it times.

@WMONAD_TEST_ROLE=cycle-times@ selects it, @CYCLE_MODE@ the way it
measures, and @CYCLE_COUNT@ the cycles, 10000 by default:

* @core@: the core's step and the encoding of its answer, on 100 windows
  over the nine stock tags, one output showing the first. Each cycle opens
  or closes one window more.
* @wire@: the runtime's 'WMonad.Runtime.Manage.serve' over a socket,
  driven by the fake compositor in this process, the same events each
  cycle. Over the wire every window lands on the shown tag, so all 100
  are laid out: more work than the nine tags of @core@.

Run it with @+RTS -S@ to see each collection.
-}
module CycleTimes (standIns, tests) where

import Control.Exception (evaluate)
import Control.Monad (forM, when)
import Data.ByteString qualified as ByteString
import Data.List (sort)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Word (Word64)
import GHC.Clock (getMonotonicTimeNSec)
import System.Environment (lookupEnv)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import Test.Assert (assertContains)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Text.Printf (printf)
import Text.Read (readMaybe)
import WMonad.Core (defaultConfig)
import WMonad.Core.Model (Model)
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Test.Console (sayLine)
import WMonad.Test.Cycle (cycleModel, cycleStep, heldWindows, placedWindows)
import WMonad.Test.FakeCompositor (Served (servedResult), manageCycle, withFakeCompositor)
import WMonad.Test.Session (connected, opened)
import WMonad.Test.StandIn (runRole)

-- | The role and what it runs.
standIns :: [(String, IO ())]
standIns = [("cycle-times", measure)]

-- | A few cycles of each mode, so a change that breaks the measurement shows.
tests :: TestTree
tests =
    localOption (mkTimeout 10_000_000) $
        testGroup
            "cycle times"
            [ testCase "each mode times the cycles it is asked for" $ do
                timedCore <- core 20
                timedWire <- wire 20
                (length timedCore, length timedWire) @?= (20, 20)
            , testCase "the role prints each mode's summary and refuses another mode" $ do
                (coreCode, coreOut, _) <- runRole "cycle-times" [("CYCLE_MODE", "core"), ("CYCLE_COUNT", "5")]
                (coreCode, takeWhile (/= ',') coreOut) @?= (ExitSuccess, "core: 5 cycles")
                (wireCode, wireOut, _) <- runRole "cycle-times" [("CYCLE_MODE", "wire"), ("CYCLE_COUNT", "5")]
                (wireCode, takeWhile (/= ',') wireOut) @?= (ExitSuccess, "wire: 5 cycles")
                (badCode, _, badErr) <- runRole "cycle-times" [("CYCLE_MODE", "other")]
                badCode @?= ExitFailure 1
                assertContains "the refusal of another mode" "CYCLE_MODE is core or wire, not other" badErr
            ]

-- | Time the cycles of the mode the environment names, and print them.
measure :: IO ()
measure = do
    mode <- fromMaybe "core" <$> lookupEnv "CYCLE_MODE"
    count <- fromMaybe 10000 . (>>= readMaybe) <$> lookupEnv "CYCLE_COUNT"
    times <- case mode of
        "wire" -> wire count
        "core" -> core count
        other -> fail ("CYCLE_MODE is core or wire, not " <> other)
    sayLine (summary mode times)

{- | The count, the 50th, 99th and 99.9th percentiles, the slowest and the
mean, in microseconds.
-}
summary :: String -> [Word64] -> String
summary mode times = case NonEmpty.nonEmpty (sort times) of
    Nothing -> mode <> ": no cycles"
    Just sorted ->
        let count = length sorted
            at :: Double -> Word64
            at p = fromMaybe (NonEmpty.last sorted) (listToMaybe (drop (floor (p * fromIntegral count)) (NonEmpty.toList sorted)))
         in printf "%s: %d cycles, p50 %.1f us, p99 %.1f us, p99.9 %.1f us, max %.1f us, mean %.1f us" mode count (micros (at 0.5)) (micros (at 0.99)) (micros (at 0.999)) (micros (NonEmpty.last sorted)) (micros (sum sorted) / fromIntegral count)
  where
    micros :: Word64 -> Double
    micros nanos = fromIntegral nanos / 1000

-- | The one window each cycle opens and the next closes.
churned :: Word64
churned = 101

-- | Each cycle through the runtime and the socket, after one that opens the output and 100 windows.
wire :: Int -> IO [Word64]
wire count = do
    served <- withFakeCompositor defaultConfig $ \fake -> do
        first <- either (fail . show) pure =<< manageCycle fake (connected : map opened [1 .. 100])
        -- Positive control: the first answer places all 100 windows.
        let firstPlaced = length [() | S.CommandSetGeometry _ <- first]
        when (firstPlaced < 100) (fail ("the first cycle placed " <> show firstPlaced <> " of 100 windows"))
        forM [1 .. count] $ \i -> do
            let event = if odd i then opened churned else S.EventWindowClosed (W.Closed churned)
            timed (either (fail . show) (const (pure ())) =<< manageCycle fake [event])
    pure (servedResult served)

-- | Each cycle's core step and answer, on 100 windows over the nine stock tags.
core :: Int -> IO [Word64]
core count = do
    start <- either (fail . show) evaluate cycleModel
    -- Positive controls: the model holds the 100 windows, and a step lays out the shown tag's.
    let held = heldWindows start
    when (held /= 100) (fail ("the model holds " <> show held <> " of 100 windows"))
    let (_, effects, _) = cycleStep 2 start
        shownPlaced = placedWindows effects
    when (shownPlaced < 11) (fail ("a step places " <> show shownPlaced <> " windows, not the shown tag's 11"))
    go 1 start []
  where
    go :: Int -> Model -> [Word64] -> IO [Word64]
    go i model times
        | i > count = pure times
        | otherwise = do
            (model', took) <- timedValue $ do
                let (stepped, _, frame) = cycleStep i model
                _ <- evaluate stepped
                _ <- evaluate (ByteString.length frame)
                pure stepped
            go (i + 1) model' (took : times)

-- | How long the action took, in nanoseconds.
timed :: IO () -> IO Word64
timed action = snd <$> timedValue action

-- | The action's result and how long it took, in nanoseconds.
timedValue :: IO a -> IO (a, Word64)
timedValue action = do
    before <- getMonotonicTimeNSec
    result <- action
    after <- getMonotonicTimeNSec
    pure (result, after - before)
