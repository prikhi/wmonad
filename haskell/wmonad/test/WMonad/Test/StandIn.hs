{- | Stand-ins: this test program started again in a role, for a test
that needs a process of its own. A stand-in WM gets one end of a socket
pair as its standard input, as the compositor starts a WM, and the test
plays the compositor on the other end.

The test program's @main@ reads the role from 'roleVariable' to pick
what the stand-in runs.
-}
module WMonad.Test.StandIn (
    roleVariable,
    withStandIn,
    withStandInWithin,
    withStandInToItsEnd,
    withStandInStdout,
    standInConfig,
    roleProcess,
    runRole,
) where

import Control.Concurrent.STM (atomically)
import Control.Exception (finally)
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.IORef (newIORef, readIORef, writeIORef)
import GHC.Stack (HasCallStack)
import Network.Socket (
    Family (AF_UNIX),
    Socket,
    SocketType (Stream),
    close,
    defaultProtocol,
    setCloseOnExecIfNeeded,
    socketPair,
    socketToHandle,
    withFdSocket,
 )
import System.Environment (getEnvironment, getExecutablePath)
import System.Exit (ExitCode)
import System.IO (Handle, IOMode (ReadWriteMode))
import System.Process.Typed (
    Process,
    ProcessConfig,
    byteStringOutput,
    createPipe,
    getStderr,
    getStdout,
    proc,
    readProcess,
    setCloseFds,
    setEnv,
    setStderr,
    setStdin,
    setStdout,
    useHandleClose,
    waitExitCode,
    withProcessTerm,
 )
import WMonad.Test.Deadline (within, withinDeadline)

-- | The environment variable that names a stand-in's role.
roleVariable :: String
roleVariable = "WMONAD_TEST_ROLE"

{- | How long a stand-in may take from its start to its stop, in
microseconds: under the 10 s tasty timeout of each test that starts one,
so a start or a stop that hangs fails at this deadline, naming the step it
reached, rather than at the harness's timeout.
-}
standInDeadline :: Int
standInDeadline = 9_000_000

{- | Start the stand-in of @role@ with one end of a fresh socket pair as its
stdin, and run the test with the other end. Afterwards the stand-in is
stopped and reaped, and our end is closed, all within 'standInDeadline'.
-}
withStandIn :: (HasCallStack) => String -> (Socket -> Process () () () -> IO a) -> IO a
withStandIn = withStandInWithin standInDeadline

-- | 'withStandIn', with a deadline of this many microseconds.
withStandInWithin :: (HasCallStack) => Int -> String -> (Socket -> Process () () () -> IO a) -> IO a
withStandInWithin micros role test = do
    (ours, config) <- standInPair role
    runStandIn micros role config (test ours) `finally` close ours

{- | Start the stand-in of @role@ as 'withStandIn' does, run the test with
our end of the socket, then wait for the stand-in to end, and give the
test's result, the stand-in's exit code and what it wrote on stderr.
-}
withStandInToItsEnd :: (HasCallStack) => String -> (Socket -> IO a) -> IO (a, ExitCode, String)
withStandInToItsEnd role test = do
    (ours, config) <- standInPair role
    flip finally (close ours) . runStandIn standInDeadline role (setStderr byteStringOutput config) $ \standIn -> do
        result <- test ours
        code <- withinDeadline (pure "waiting for the stand-in to exit") (waitExitCode standIn)
        err <- atomically (getStderr standIn)
        pure (result, code, BLC.unpack err)

{- | Start the stand-in of @role@ as 'withStandIn' does, with its stdout a
pipe, and run the test with our end of the socket and the pipe's read end
while the stand-in runs.
-}
withStandInStdout :: (HasCallStack) => String -> (Socket -> Handle -> IO a) -> IO a
withStandInStdout role test = do
    (ours, config) <- standInPair role
    runStandIn standInDeadline role (setStdout createPipe config) (test ours . getStdout) `finally` close ours

{- | Start the stand-in of @role@ from @config@, run the test while it runs,
then stop and reap it, all within @micros@. A miss names the step it
reached: starting the stand-in, the test, or stopping it.
-}
runStandIn :: (HasCallStack) => Int -> String -> ProcessConfig i o e -> (Process i o e -> IO a) -> IO a
runStandIn micros role config test = do
    step <- newIORef "starting"
    let progress = (<> (" the stand-in of " <> role)) <$> readIORef step
    within micros progress . withProcessTerm config $ \standIn -> do
        writeIORef step "running the test against"
        result <- test standIn
        writeIORef step "stopping"
        pure result

{- | Our end of a fresh socket pair, and the stand-in of @role@ with the
other end as its stdin.
-}
standInPair :: String -> IO (Socket, ProcessConfig () () ())
standInPair role = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    withFdSocket ours setCloseOnExecIfNeeded
    theirHandle <- socketToHandle theirs ReadWriteMode
    config <- standInConfig role theirHandle
    pure (ours, config)

{- | This test program as the stand-in of @role@, with the handle as its
stdin. Starting it closes our copy of the handle.
-}
standInConfig :: String -> Handle -> IO (ProcessConfig () () ())
standInConfig role stdinHandle = setStdin (useHandleClose stdinHandle) <$> roleProcess role []

{- | This test program in @role@, with the variables set over this
program's environment.
-}
roleProcess :: String -> [(String, String)] -> IO (ProcessConfig () () ())
roleProcess role variables = do
    exe <- getExecutablePath
    environment <- getEnvironment
    let overridden = map fst variables
    pure
        ( setEnv
            ( (roleVariable, role)
                : variables
                    <> filter ((`notElem` (roleVariable : overridden)) . fst) environment
            )
            . setCloseFds True
            $ proc exe []
        )

{- | Run this test program in @role@ to its end, with the variables set as
'roleProcess' sets them, and give its exit code, stdout and stderr.
-}
runRole :: (HasCallStack) => String -> [(String, String)] -> IO (ExitCode, String, String)
runRole role variables = do
    config <- roleProcess role variables
    (code, out, err) <- within standInDeadline (pure ("running the stand-in of " <> role <> " to its end")) (readProcess config)
    pure (code, BLC.unpack out, BLC.unpack err)
