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
    withStandInToItsEnd,
    withStandInStdout,
    standInConfig,
    roleProcess,
    runRole,
) where

import Control.Concurrent.STM (atomically)
import Control.Exception (finally)
import Data.ByteString.Lazy.Char8 qualified as BLC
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
import WMonad.Test.Deadline (withinDeadline)

-- | The environment variable that names a stand-in's role.
roleVariable :: String
roleVariable = "WMONAD_TEST_ROLE"

{- | Start the stand-in of @role@ with one end of a fresh socket pair as its
stdin, and run the test with the other end. Afterwards the stand-in is
stopped and reaped, and our end is closed.
-}
withStandIn :: String -> (Socket -> Process () () () -> IO a) -> IO a
withStandIn role test = do
    (ours, config) <- standInPair role
    withProcessTerm config (test ours) `finally` close ours

{- | Start the stand-in of @role@ as 'withStandIn' does, run the test with
our end of the socket, then wait for the stand-in to end, and give the
test's result, the stand-in's exit code and what it wrote on stderr.
-}
withStandInToItsEnd :: String -> (Socket -> IO a) -> IO (a, ExitCode, String)
withStandInToItsEnd role test = do
    (ours, config) <- standInPair role
    flip finally (close ours) . withProcessTerm (setStderr byteStringOutput config) $ \standIn -> do
        result <- test ours
        code <- withinDeadline (pure "waiting for the stand-in to exit") (waitExitCode standIn)
        err <- atomically (getStderr standIn)
        pure (result, code, BLC.unpack err)

{- | Start the stand-in of @role@ as 'withStandIn' does, with its stdout a
pipe, and run the test with our end of the socket and the pipe's read end
while the stand-in runs.
-}
withStandInStdout :: String -> (Socket -> Handle -> IO a) -> IO a
withStandInStdout role test = do
    (ours, config) <- standInPair role
    withProcessTerm (setStdout createPipe config) (test ours . getStdout) `finally` close ours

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
runRole :: String -> [(String, String)] -> IO (ExitCode, String, String)
runRole role variables = do
    (code, out, err) <- readProcess =<< roleProcess role variables
    pure (code, BLC.unpack out, BLC.unpack err)
