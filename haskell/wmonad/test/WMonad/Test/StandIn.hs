{- | Stand-ins: this test program started again in a role, for a test
that needs a process of its own. A stand-in WM gets one end of a socket
pair as its standard input, as the compositor starts a WM, and the test
plays the compositor on the other end.

The test program's @main@ reads the role from 'roleVariable' to pick
what the stand-in runs.
-}
module WMonad.Test.StandIn (
    roleVariable,
    capOpenFiles,
    withStandIn,
    withStandInWithin,
    withStandInToItsEnd,
    withStandInToItsEndEnv,
    withStandInStdout,
    withStandInOn,
    roleProcess,
    runRole,
    runRoleWithin,
) where

import Control.Concurrent.STM (atomically, newTVarIO, readTVarIO, writeTVar)
import Control.Exception (bracketOnError, finally)
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Foldable (traverse_)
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
import System.Posix.Resource (Resource (ResourceOpenFiles), ResourceLimit (ResourceLimit, ResourceLimitInfinity), ResourceLimits (softLimit), getResourceLimit, setResourceLimit)
import System.Posix.Signals (Signal, sigKILL, sigTERM, signalProcess)
import System.Process.Typed (
    Process,
    ProcessConfig,
    byteStringOutput,
    createPipe,
    getPid,
    getStderr,
    getStdout,
    proc,
    setCloseFds,
    setEnv,
    setStderr,
    setStdin,
    setStdout,
    startProcess,
    stopProcess,
    useHandleClose,
    waitExitCode,
 )
import WMonad.Test.Deadline (within, withinDeadline)

-- | The environment variable that names a stand-in's role.
roleVariable :: String
roleVariable = "WMONAD_TEST_ROLE"

-- | The variable that names the file a coverage build writes its counts to.
tixFileVariable :: String
tixFileVariable = "HPCTIXFILE"

{- | Lower this program's soft limit on open files to 'openFilesCap' when it
is higher, before any test runs. A stand-in starts with every inherited
file above stderr closed ('setCloseFds'), one at a time up to that
limit, so a start takes time in proportion to it: about 0.05 s at 1024
and 0.15 s at 524288 on an idle machine, and on a loaded CI runner a
start was seen to take over 1 s. Stand-ins inherit the lower limit.
-}
capOpenFiles :: IO ()
capOpenFiles = do
    limits <- getResourceLimit ResourceOpenFiles
    let capped = setResourceLimit ResourceOpenFiles limits{softLimit = ResourceLimit openFilesCap}
    case softLimit limits of
        ResourceLimit soft | soft > openFilesCap -> capped
        ResourceLimitInfinity -> capped
        _ -> pure ()

-- | The most files the tests may hold open at once.
openFilesCap :: Integer
openFilesCap = 4096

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
withStandInToItsEnd role = withStandInToItsEndEnv role []

{- | 'withStandInToItsEnd', with the given variables set over this
program's environment for the stand-in.
-}
withStandInToItsEndEnv :: (HasCallStack) => String -> [(String, String)] -> (Socket -> IO a) -> IO (a, ExitCode, String)
withStandInToItsEndEnv role variables test = do
    (ours, config) <- standInPairEnv role variables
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

{- | Start the stand-in of @role@ as 'withStandIn' does, with the handle as
its stdin in place of a socket, and run the test, which gets only the
stand-in, while it runs.
-}
withStandInOn :: (HasCallStack) => Handle -> String -> (Process () () () -> IO a) -> IO a
withStandInOn stdinHandle role test = do
    config <- standInConfig role stdinHandle
    runStandIn standInDeadline role config test

{- | Start the stand-in of @role@ from @config@, run the test while it runs,
then stop it with SIGTERM and reap it, all within @micros@. A miss names
the step it reached: starting the stand-in, the test, or stopping it. A
stand-in that a miss or a failure leaves running is killed with SIGKILL
and reaped, so a stand-in that ignores SIGTERM is killed at the deadline,
not waited for.
-}
runStandIn :: (HasCallStack) => Int -> String -> ProcessConfig i o e -> (Process i o e -> IO a) -> IO a
runStandIn micros role config test = do
    step <- newTVarIO "starting"
    let progress = (<> (" the stand-in of " <> role)) <$> readTVarIO step
    within micros progress . bracketOnError (startProcess config) kill $ \standIn -> do
        atomically (writeTVar step "running the test against")
        result <- test standIn
        atomically (writeTVar step "stopping")
        endWith sigTERM standIn
        pure result

-- | Kill the stand-in with SIGKILL, which it cannot ignore, and reap it.
kill :: Process i o e -> IO ()
kill = endWith sigKILL

{- | Send the stand-in @signal@, wait until typed-process's own thread has
reaped it, then release what it holds. 'stopProcess' comes only after the
reap: on a live stand-in it cancels that thread and waits itself, and a
stand-in that dies during the cancel is then waited for twice.
-}
endWith :: Signal -> Process i o e -> IO ()
endWith signal standIn = do
    getPid standIn >>= traverse_ (signalProcess signal)
    _ <- waitExitCode standIn
    stopProcess standIn

{- | Our end of a fresh socket pair, and the stand-in of @role@ with the
other end as its stdin.
-}
standInPair :: String -> IO (Socket, ProcessConfig () () ())
standInPair role = standInPairEnv role []

standInPairEnv :: String -> [(String, String)] -> IO (Socket, ProcessConfig () () ())
standInPairEnv role variables = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    withFdSocket ours setCloseOnExecIfNeeded
    theirHandle <- socketToHandle theirs ReadWriteMode
    config <- standInConfigEnv role variables theirHandle
    pure (ours, config)

{- | This test program as the stand-in of @role@, with the handle as its
stdin. Starting it closes our copy of the handle.
-}
standInConfig :: String -> Handle -> IO (ProcessConfig () () ())
standInConfig role = standInConfigEnv role []

standInConfigEnv :: String -> [(String, String)] -> Handle -> IO (ProcessConfig () () ())
standInConfigEnv role variables stdinHandle = setStdin (useHandleClose stdinHandle) <$> roleProcess role variables

{- | This test program in @role@, with the variables set over this
program's environment.

A stand-in writes its coverage to @\/dev\/null@ ('tixFileVariable'): in a
coverage run the test program owns its tix file, which cabal reads after
the suite, and a stand-in that wrote there too could leave it half written
or mixed with another's. A variable that @role@ is given overrides that.
-}
roleProcess :: String -> [(String, String)] -> IO (ProcessConfig () () ())
roleProcess role variables = do
    exe <- getExecutablePath
    environment <- getEnvironment
    let given = (roleVariable, role) : variables <> [(tixFileVariable, "/dev/null") | tixFileVariable `notElem` map fst variables]
        overridden = map fst given
    pure
        ( setEnv
            ( given
                <> filter ((`notElem` overridden) . fst) environment
            )
            . setCloseFds True
            $ proc exe []
        )

{- | Run this test program in @role@ to its end, with the variables set as
'roleProcess' sets them, and give its exit code, stdout and stderr.
-}
runRole :: (HasCallStack) => String -> [(String, String)] -> IO (ExitCode, String, String)
runRole = runRoleWithin standInDeadline

-- | 'runRole', with a deadline of this many microseconds.
runRoleWithin :: (HasCallStack) => Int -> String -> [(String, String)] -> IO (ExitCode, String, String)
runRoleWithin micros role variables = do
    config <- setStdout byteStringOutput . setStderr byteStringOutput <$> roleProcess role variables
    runStandIn micros role config $ \standIn -> do
        code <- waitExitCode standIn
        out <- atomically (getStdout standIn)
        err <- atomically (getStderr standIn)
        pure (code, BLC.unpack out, BLC.unpack err)
