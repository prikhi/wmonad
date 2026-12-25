{- | A test's own deadline on a wait that can hang (docs/agents/testing.md):
the test fails before the harness's timeout, and says how far it got.
-}
module WMonad.Test.Deadline (
    withinDeadline,
    within,
    abandonAfter,
) where

import Control.Applicative ((<|>))
import Control.Concurrent (forkIO)
import Control.Concurrent.STM (atomically, check, newEmptyTMVarIO, putTMVar, readTVar, registerDelay, takeTMVar)
import Control.Exception (SomeException, throwIO, try)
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

{- | What @action@ gives, run in a thread of its own, or a failure with
@what@ as its detail once @micros@ pass. A miss leaves the thread as it is
and does not wait for it, so an action whose own cleanup hangs, which
'within' would wait for, fails the test instead of hanging the suite.
-}
abandonAfter :: (HasCallStack) => Int -> String -> IO a -> IO a
abandonAfter micros what action = do
    result <- newEmptyTMVarIO
    _ <- forkIO (try action >>= atomically . putTMVar result)
    late <- registerDelay micros
    outcome <- atomically ((Just <$> takeTMVar result) <|> (Nothing <$ (readTVar late >>= check)))
    ended <- withDetail what (assertJust "the action, before it was abandoned" outcome)
    either (throwIO @SomeException) pure ended
