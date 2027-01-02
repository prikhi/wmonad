{- | The WM takes over its socket from standard input, and ends when the
compositor closes its end.

Each test starts this test program again as a stand-in WM ('childMain'),
with one end of a socket pair as its standard input. The test plays the
compositor on the other end.
-}
module SocketTest (tests, childRole, childMain) where

import Control.Concurrent.STM (atomically, newTQueueIO, readTQueue, writeTQueue)
import Control.Monad (forever, (>=>))
import Data.ByteString (ByteString)
import Data.ByteString.Char8 qualified as BC
import Data.Char (toUpper)
import Data.Text qualified as Text
import Effectful (Eff, liftIO, runEff, runPureEff, (:>))
import Effectful.Concurrent (runConcurrent)
import Effectful.Exception (throwIO)
import Foreign.StablePtr (newStablePtr)
import Network.Socket (close, withFdSocket)
import Network.Socket.ByteString (sendAll)
import System.Exit (ExitCode (ExitFailure, ExitSuccess), exitWith)
import System.IO (IOMode (ReadMode), openFile)
import System.IO.Error (fullErrorType, mkIOError, permissionErrorType)
import System.Posix.Files (readSymbolicLink)
import System.Posix.IO (FdOption (CloseOnExec), queryFdOption)
import System.Posix.Types (Fd (Fd))
import System.Process.Typed (getExitCode, waitExitCode)
import Test.Assert (assertContains, assertNotContains, assertNothing, assertStartsWith)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Runtime.Socket (AdoptError (CannotInspect, CannotMove, StdinNotASocket), WmSocket, adoptMessage, adoptSocket, forkReader, offerBytes, receive, runScriptedSocket, runScriptedSocketWithRoom, runWmSocket, sendBytes)
import WMonad.Test.Socket (recvExactly, recvLine)
import WMonad.Test.StandIn (withStandIn, withStandInOn, withStandInToItsEnd)

tests :: TestTree
tests =
    -- Each test waits on a child process and on reads from its socket.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "Socket"
            [ testCase "the WM moves its socket off stdin and talks on it" talks
            , testCase "the WM exits when the compositor closes its end" exitsOnClose
            , testCase "the WM exits when its handler throws, and says why" exitsOnThrow
            , testCase "a WM whose stdin is not a socket refuses to start" notASocket
            , testCase "a WM that cannot take its socket over says why in words" adoptFailureWords
            , testCase "the scripted socket hands out its chunks, then end of file" scripted
            , testCase "the scripted socket refuses offers as its room says, then finds room" scriptedRoom
            ]

-- | The role of this module's stand-in WM ("WMonad.Test.StandIn").
childRole :: String
childRole = "stdin-wm"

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
        Right socket -> runEff . runConcurrent . runWmSocket socket $ do
            chunks <- liftIO newTQueueIO
            -- Pinned, so that GHC never ends a main thread blocked on the
            -- queue: only the reader may end this process.
            _ <- liftIO (newStablePtr chunks)
            _ <- forkReader $ \chunk ->
                if chunk == BC.pack "boom"
                    then throwIO (userError "boom")
                    else liftIO (atomically (writeTQueue chunks chunk))
            stdinTarget <- liftIO (readSymbolicLink "/proc/self/fd/0")
            closeOnExec <- liftIO (withFdSocket socket (\fd -> queryFdOption (Fd fd) CloseOnExec))
            sendBytes (BC.pack (report stdinTarget closeOnExec))
            forever (liftIO (atomically (readTQueue chunks)) >>= sendBytes)

-- | The stand-in WM's exit code when its stdin is not a socket.
notASocketCode :: Int
notASocketCode = 3

-- | The stand-in WM's first line.
report :: FilePath -> Bool -> String
report stdinTarget closeOnExec =
    "stdin=" <> stdinTarget <> " cloexec=" <> show closeOnExec <> "\n"

talks :: IO ()
talks = withStandIn childRole $ \socket _ -> do
    recvLine socket >>= (@?= BC.pack (report "/dev/null" True))
    sendAll socket (BC.pack "ping")
    recvExactly 4 socket >>= (@?= BC.pack "ping")

exitsOnClose :: IO ()
exitsOnClose = withStandIn childRole $ \socket wm -> do
    recvLine socket >>= (@?= BC.pack (report "/dev/null" True))
    -- Positive control: the WM is alive and answering before the close.
    sendAll socket (BC.pack "ping")
    recvExactly 4 socket >>= (@?= BC.pack "ping")
    getExitCode wm >>= assertNothing "the exit code of a WM that is still running"
    close socket
    waitExitCode wm >>= (@?= ExitSuccess)

exitsOnThrow :: IO ()
exitsOnThrow = do
    ((), code, err) <- withStandInToItsEnd childRole $ \socket -> do
        recvLine socket >>= (@?= BC.pack (report "/dev/null" True))
        sendAll socket (BC.pack "boom")
    code @?= ExitFailure 1
    -- The reason in words, never GHC's form of the error.
    assertStartsWith "the stderr of a WM whose reader failed" "wmonad: error: reading the compositor's socket failed: boom. " err
    assertNotContains "the stderr of a WM whose reader failed" "user error" err

{- | Each failure to take the socket over says why in words, never GHC's
form of the error with the function that raised it.
-}
adoptFailureWords :: IO ()
adoptFailureWords = do
    let inspect = Text.unpack (adoptMessage (CannotInspect (mkIOError permissionErrorType "getFdStatus" Nothing Nothing)))
        move = Text.unpack (adoptMessage (CannotMove (mkIOError fullErrorType "dupTo" Nothing Nothing)))
    assertContains "the message of a stdin that cannot be inspected" "standard input could not be inspected: permission denied. " inspect
    assertNotContains "the message of a stdin that cannot be inspected" "getFdStatus" inspect
    assertContains "the message of a socket that cannot be moved" "moved off standard input: resource exhausted. " move
    assertNotContains "the message of a socket that cannot be moved" "dupTo" move

notASocket :: IO ()
notASocket = do
    devNull <- openFile "/dev/null" ReadMode
    withStandInOn devNull childRole (waitExitCode >=> (@?= ExitFailure notASocketCode))

scripted :: IO ()
scripted =
    runPureEff (runScriptedSocket (BC.pack <$> ["one", "two"]) echoAll)
        @?= (BC.pack <$> ["one", "two"], BC.pack <$> ["ONE", "TWO", "end"])
  where
    -- Echo each chunk in capitals until end of file, then say so.
    echoAll :: (WmSocket :> es) => Eff es [ByteString]
    echoAll =
        receive >>= \case
            Nothing -> [] <$ sendBytes (BC.pack "end")
            Just chunk -> do
                sendBytes (BC.map toUpper chunk)
                (chunk :) <$> echoAll

scriptedRoom :: IO ()
scriptedRoom =
    runPureEff (runScriptedSocketWithRoom [True, False] [] (traverse (offerBytes . BC.pack) ["a", "b", "c"]))
        @?= ([True, False, True], BC.pack <$> ["a", "c"])
