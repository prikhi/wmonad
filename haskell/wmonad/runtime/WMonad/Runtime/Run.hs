{- | The WM's whole run: load the config, join the session on standard
input, serve its manage cycles, and exit (@docs\/architecture.md@,
section 5.1, and @docs\/adr\/0019-wm-socket-on-stdin-without-a-death-signal.md@).

The load forces the config's values and checks its keymap
("WMonad.Runtime.Load"). A config that fails to load is a failed start:
the WM joins, answers its first cycle with the diagnostic of each error
and no other command, and exits with 1, so the compositor counts the
failure (section 2.4). Run with @--check@ and the path of a report, the
WM only loads the config: it writes the report of "WMonad.Runtime.Check"
there, joins no session, and exits with 0 when the config loads and 1
when it does not.

Three threads share the socket. A reader thread puts what the compositor
sends on a queue of at most 'chunkBudget' bytes, and ends the whole WM at
end of file, even while config code runs; it never waits, so it always
sees that end. Past the budget the compositor counts the WM as hung, and
the reader ends it. The main thread serves the cycles from that queue. A
writer thread sends what the main thread queues, in order; a send that
fails is dropped, so the main thread never waits on a writer that stopped,
and the reader, which then sees the socket end, decides the exit code.

A config's program must be built with GHC's threaded runtime, so the
reader runs while a step computes.
-}
module WMonad.Runtime.Run (
    runWm,
    answerLoadFailure,
    serveSession,
    chunkBudget,
    replySlots,
) where

import Control.Concurrent.STM (atomically, readTBQueue)
import Control.Exception (IOException, displayException)
import Control.Monad (forever, unless)
import Data.Foldable (toList)
import Data.List.NonEmpty (NonEmpty)
import Data.Text qualified as Text
import Effectful (Eff, IOE, liftIO, runEff, (:>))
import Effectful.Concurrent (forkIO, runConcurrent)
import Effectful.Exception (try)
import Numeric.Natural (Natural)
import System.Environment (getArgs)
import System.Exit (ExitCode (ExitFailure), exitWith)
import System.Posix.Process (exitImmediately)
import WMonad.Core (Config)
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Runtime.Check (checkExitCode, checkReportPath, writeReport)
import WMonad.Runtime.Console (sayWhyItExits)
import WMonad.Runtime.Diagnostic (Diagnostic)
import WMonad.Runtime.Load (Loaded (loadedConfig), loadConfig)
import WMonad.Runtime.Manage (answerFailedLoad, serve)
import WMonad.Runtime.Socket (Replies, WmSocket, forkReader, newChunks, newReplies, offerChunk, repliesQueue, runQueuedSocket, runWmSocket, sendBytes)
import WMonad.Runtime.Start (Session (Session, sessionAgreed, sessionRest, sessionSocket), startSession)
import WMonad.Runtime.StepTimer (runStepTimer)

{- | Run the WM with the config: load it, join the session on standard
input, serve it, and exit. With the two arguments @--check@ and a path,
only load it and write its report at the path. Call it as the whole of
@main@.
-}
runWm :: Config -> IO a
runWm config = do
    args <- getArgs
    loaded <- runEff (runConcurrent (runStepTimer (loadConfig config)))
    case checkReportPath args of
        Just report -> do
            written <- writeReport report (either toList (const []) loaded)
            -- The exit code still says whether the config loads.
            either (sayWhyItExits . cannotWrite report) pure written
            exitWith (checkExitCode loaded)
        Nothing -> do
            session <- startSession
            either (answerLoadFailure session) (\good -> serveSession (loadedConfig good) session) loaded >>= exitWith
  where
    cannotWrite :: FilePath -> IOException -> Text.Text
    cannotWrite report err = Text.pack ("the check could not write its report to " <> report <> ": " <> displayException err)

{- | Answer the first cycle of a joined session with the diagnostics of a
config that failed to load, and give the exit code of a failed start, 1.
-}
answerLoadFailure :: Session -> NonEmpty Diagnostic -> IO ExitCode
answerLoadFailure Session{sessionSocket, sessionAgreed, sessionRest} diagnostics = do
    _ <- runEff (runWmSocket sessionSocket (answerFailedLoad sessionAgreed sessionRest diagnostics))
    pure (ExitFailure 1)

{- | Serve a joined session with its reader and writer threads. The reader
ends the WM: with exit code 0 at end of file, and with 1 on a failed read
or past the chunk budget. 'serveSession' itself returns only when the
compositor sends a frame that is not one, with exit code 1.
-}
serveSession :: Config -> Session -> IO ExitCode
serveSession config Session{sessionSocket, sessionAgreed, sessionRest} = do
    chunks <- newChunks chunkBudget
    replies <- newReplies replySlots
    runEff . runConcurrent $ do
        _ <- runWmSocket sessionSocket $ do
            _ <- forkReader $ \chunk -> do
                taken <- liftIO (offerChunk chunks chunk)
                unless taken (liftIO (exitImmediately (ExitFailure 1)))
            forkIO (writer replies)
        -- 'serve' ends here only on a bad frame: the reader ends the WM at
        -- end of file before the queue could report one.
        _ <- runQueuedSocket chunks replies (runStepTimer (serve config sessionAgreed sessionRest))
        pure (ExitFailure 1)

-- | Send what is queued, in order, dropping a send that fails.
writer :: (IOE :> es, WmSocket :> es) => Replies -> Eff es ()
writer replies = forever $ do
    reply <- liftIO (atomically (readTBQueue (repliesQueue replies)))
    sent <- try (sendBytes reply)
    case sent of
        Left (_ :: IOException) -> pure ()
        Right () -> pure ()

{- | How many bytes the chunk queue holds: the compositor's buffer toward
the WM, twice the frame cap, past which it counts the WM as hung
(architecture section 4.7).
-}
chunkBudget :: Int
chunkBudget = 2 * fromIntegral S.frameCap

{- | How many frames the reply queue holds: one cycle is in flight at a
time (architecture section 4.7), and it sends its answer and up to four
log batches ("WMonad.Runtime.LogQueue"), and one slot stays free for the
next answer: a batch is offered only while it does, so a stalled writer
holds back the batches, never the loop.
-}
replySlots :: Natural
replySlots = 6
