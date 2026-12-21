{- | The WM takes over its socket from standard input, and ends when the
compositor closes its end.

Each test starts this test program again as a stand-in WM ('childMain'),
with one end of a socket pair as its standard input. The test plays the
compositor on the other end.
-}
module SocketTest (tests, childRole, childMain) where

import Control.Concurrent.STM (atomically, newTQueueIO, readTQueue, writeTQueue)
import Control.Exception (finally, throwIO)
import Control.Monad (forever, (>=>))
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Foreign.StablePtr (newStablePtr)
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
import Network.Socket.ByteString (recv, sendAll)
import System.Environment (getEnvironment, getExecutablePath)
import System.Exit (ExitCode (ExitFailure, ExitSuccess), exitWith)
import System.IO (Handle, IOMode (ReadMode, ReadWriteMode), openFile)
import System.Posix.Files (readSymbolicLink)
import System.Posix.IO (FdOption (CloseOnExec), queryFdOption)
import System.Posix.Types (Fd (Fd))
import System.Process.Typed (
    Process,
    ProcessConfig,
    getExitCode,
    proc,
    setCloseFds,
    setEnv,
    setStdin,
    useHandleClose,
    waitExitCode,
    withProcessTerm,
 )
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (assertFailure, testCase, (@?=))
import WMonad.Runtime.Socket (AdoptError (StdinNotASocket), adoptSocket, forkReader)

tests :: TestTree
tests =
    -- Each test waits on a child process and on reads from its socket.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "Socket"
            [ testCase "the WM moves its socket off stdin and talks on it" talks
            , testCase "the WM exits when the compositor closes its end" exitsOnClose
            , testCase "the WM exits when its handler throws" exitsOnThrow
            , testCase "a WM whose stdin is not a socket refuses to start" notASocket
            ]

-- | The environment variable that makes this test program the stand-in WM.
childRole :: (String, String)
childRole = ("WMONAD_TEST_ROLE", "stdin-wm")

{- | The stand-in WM. It takes over its socket, reports what is on fd 0 and
whether the socket is close-on-exec, then echoes every chunk it reads. Its
handler throws on the chunk @boom@.
-}
childMain :: IO ()
childMain = do
    adopted <- adoptSocket
    case adopted of
        Left StdinNotASocket -> exitWith (ExitFailure notASocketCode)
        Left _ -> exitWith (ExitFailure 4)
        Right socket -> do
            chunks <- newTQueueIO
            -- Pinned, so that GHC never ends a main thread blocked on the
            -- queue: only the reader may end this process.
            _ <- newStablePtr chunks
            _ <- forkReader socket $ \chunk ->
                if chunk == BC.pack "boom"
                    then throwIO (userError "boom")
                    else atomically (writeTQueue chunks chunk)
            stdinTarget <- readSymbolicLink "/proc/self/fd/0"
            closeOnExec <- withFdSocket socket (\fd -> queryFdOption (Fd fd) CloseOnExec)
            sendAll socket (BC.pack (report stdinTarget closeOnExec))
            forever (atomically (readTQueue chunks) >>= sendAll socket)

-- | The stand-in WM's exit code when its stdin is not a socket.
notASocketCode :: Int
notASocketCode = 3

-- | The stand-in WM's first line.
report :: FilePath -> Bool -> String
report stdinTarget closeOnExec =
    "stdin=" <> stdinTarget <> " cloexec=" <> show closeOnExec <> "\n"

talks :: IO ()
talks = withWm $ \socket _ -> do
    firstLine socket >>= (@?= BC.pack (report "/dev/null" True))
    sendAll socket (BC.pack "ping")
    recvExactly socket 4 >>= (@?= BC.pack "ping")

exitsOnClose :: IO ()
exitsOnClose = withWm $ \socket wm -> do
    _ <- firstLine socket
    -- Positive control: the WM is alive and answering before the close.
    sendAll socket (BC.pack "ping")
    _ <- recvExactly socket 4
    getExitCode wm >>= (@?= Nothing)
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsOnThrow :: IO ()
exitsOnThrow = withWm $ \socket wm -> do
    _ <- firstLine socket
    sendAll socket (BC.pack "boom")
    waitExitCode wm >>= (@?= ExitFailure 1)

notASocket :: IO ()
notASocket = do
    devNull <- openFile "/dev/null" ReadMode
    config <- wmConfig devNull
    withProcessTerm config (waitExitCode >=> (@?= ExitFailure notASocketCode))

{- | Start the stand-in WM with one end of a fresh socket pair as its
stdin, and run the test with the other end. Afterwards the WM is stopped
and reaped, and our end is closed.
-}
withWm :: (Socket -> Process () () () -> IO a) -> IO a
withWm test = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    withFdSocket ours setCloseOnExecIfNeeded
    theirHandle <- socketToHandle theirs ReadWriteMode
    config <- wmConfig theirHandle
    withProcessTerm config (test ours) `finally` close ours

{- | This test program as the stand-in WM, with the handle as its stdin.
Starting it closes our copy of the handle.
-}
wmConfig :: Handle -> IO (ProcessConfig () () ())
wmConfig stdinHandle = do
    exe <- getExecutablePath
    environment <- getEnvironment
    pure
        ( setStdin (useHandleClose stdinHandle)
            . setEnv (childRole : environment)
            . setCloseFds True
            $ proc exe []
        )

-- | Read up to and including the first newline.
firstLine :: Socket -> IO ByteString
firstLine socket = go BS.empty
  where
    go acc
        | BC.elem '\n' acc = pure acc
        | otherwise = do
            chunk <- recv socket 4096
            if BS.null chunk
                then assertFailure ("end of file after " <> show acc)
                else go (acc <> chunk)

-- | Read exactly this many bytes.
recvExactly :: Socket -> Int -> IO ByteString
recvExactly socket n = go BS.empty
  where
    go acc
        | BS.length acc >= n = pure acc
        | otherwise = do
            chunk <- recv socket (n - BS.length acc)
            if BS.null chunk
                then assertFailure ("end of file after " <> show acc)
                else go (acc <> chunk)
