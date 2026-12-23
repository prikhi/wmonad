{- | Stand-in WMs: this test program started again with one end of a
socket pair as its standard input, as the compositor starts a WM. The
test plays the compositor on the other end.

A stand-in has a role, which the test program's @main@ reads from
'roleVariable' to pick what the stand-in runs.
-}
module WMonad.Test.StandIn (
    roleVariable,
    withStandIn,
    standInConfig,
) where

import Control.Exception (finally)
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
import System.IO (Handle, IOMode (ReadWriteMode))
import System.Process.Typed (
    Process,
    ProcessConfig,
    proc,
    setCloseFds,
    setEnv,
    setStdin,
    useHandleClose,
    withProcessTerm,
 )

-- | The environment variable that names a stand-in's role.
roleVariable :: String
roleVariable = "WMONAD_TEST_ROLE"

{- | Start the stand-in of @role@ with one end of a fresh socket pair as its
stdin, and run the test with the other end. Afterwards the stand-in is
stopped and reaped, and our end is closed.
-}
withStandIn :: String -> (Socket -> Process () () () -> IO a) -> IO a
withStandIn role test = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    withFdSocket ours setCloseOnExecIfNeeded
    theirHandle <- socketToHandle theirs ReadWriteMode
    config <- standInConfig role theirHandle
    withProcessTerm config (test ours) `finally` close ours

{- | This test program as the stand-in of @role@, with the handle as its
stdin. Starting it closes our copy of the handle.
-}
standInConfig :: String -> Handle -> IO (ProcessConfig () () ())
standInConfig role stdinHandle = do
    exe <- getExecutablePath
    environment <- getEnvironment
    pure
        ( setStdin (useHandleClose stdinHandle)
            . setEnv ((roleVariable, role) : environment)
            . setCloseFds True
            $ proc exe []
        )
