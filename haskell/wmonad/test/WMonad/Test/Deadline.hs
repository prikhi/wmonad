{- | A test's own deadline on a wait that can hang (docs/agents/testing.md):
the test fails before the harness's timeout, and says how far it got.
-}
module WMonad.Test.Deadline (
    withinDeadline,
    within,
) where

import GHC.Stack (HasCallStack)
import System.Timeout (timeout)
import Test.Assert (assertJust, withDetail)

{- | What @wait@ gives, or a failure after 5 s, half a test's usual 10 s
timeout, with what @progress@ says then as its detail.
-}
withinDeadline :: (HasCallStack) => IO String -> IO a -> IO a
withinDeadline = within 5_000_000

-- | 'withinDeadline', with a deadline of this many microseconds.
within :: (HasCallStack) => Int -> IO String -> IO a -> IO a
within micros progress wait = do
    done <- timeout micros wait
    reached <- progress
    withDetail reached (assertJust "the wait, within its deadline" done)
