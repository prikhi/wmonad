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
    standInConfig,
    roleProcess,
    runRole,
) where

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
    proc,
    readProcess,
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
