{-# LANGUAGE OverloadedStrings #-}

{- | The WM joins its session on a real socket, or exits. The test plays
the compositor on the other end of a socket pair, and catches the exit,
which 'exitWith' throws as an exception.
-}
module StartTest (tests, standIns) where

import Control.Concurrent (forkIO)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, putTMVar, takeTMVar)
import Control.Exception (finally, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Text qualified as Text
import GHC.Stack (HasCallStack)
import Network.Socket (Family (AF_UNIX), Socket, SocketType (Stream), close, defaultProtocol, socketPair)
import Network.Socket.ByteString (recv, sendAll)
import System.Exit (ExitCode (ExitSuccess), exitSuccess)
import System.IO (BufferMode (LineBuffering), hGetBuffering, hGetLine, stdout)
import System.Process.Typed (createPipe, readProcessStderr, setStdin)
import Test.Assert (assertRight, assertStartsWith)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Protocol.Generated.Session (HelloAck (..), HelloRefused (..))
import WMonad.Runtime.Frame (encodeFrame, magic)
import WMonad.Runtime.Hello (Agreed (Agreed), HelloFailure (AnswerEnded), failureMessage, helloBytes)
import WMonad.Runtime.Start (Session (sessionAgreed, sessionRest, sessionSocket), cannotJoin, joinSession, startSession)
import WMonad.Test.Console (sayLine)
import WMonad.Test.Deadline (withinDeadline)
import WMonad.Test.Session (sessionStart)
import WMonad.Test.Socket (recvExactly)
import WMonad.Test.StandIn (roleProcess, withStandInStdout, withStandInToItsEnd, withStandInToItsEndEnv)

tests :: TestTree
tests =
    -- Each test waits on reads from a socket.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "Start"
            [ testCase "the WM joins on an Ack and keeps what came after it" joins
            , testCase "a refused WM exits and says why on one stderr line" saysWhyOnRefusal
            , testCase "a refused WM with a name stderr cannot encode exits and says so" saysWhyOnUnencodable
            , testCase "a WM whose compositor closes before answering exits and says so" saysWhyOnClose
            , testCase "a WM whose compositor is gone before its hello exits and says so" saysWhyWhenGone
            , testCase "a WM that joins writes nothing on stderr" quietOnJoin
            , testCase "a WM run by hand, not by the compositor, exits and says why" saysWhyByHand
            , testCase "a line a joined WM writes on stdout arrives while it runs" stdoutByLine
            ]

-- | The stand-ins of these tests: a WM that joins its session, then exits 0.
standIns :: [(String, IO ())]
standIns = [(joinRole, startSession *> exitSuccess), (printRole, printThenWait)]

-- | The role of the WM that joins, writes a line on stdout and waits.
printRole :: String
printRole = "start-wm-print"

{- | Join, write the buffering of its stdout as one line there, as a config
would write, then wait for the socket's end and exit 0.
-}
printThenWait :: IO ()
printThenWait = do
    session <- startSession
    sayLine . show =<< hGetBuffering stdout
    _ <- recv (sessionSocket session) 1
    exitSuccess

-- | The role of the WM that joins and exits.
joinRole :: String
joinRole = "start-wm-join"

{- | Play the compositor to the joining stand-in with @play@. Give its exit
code and what it wrote on stderr.
-}
asStandIn :: (Socket -> IO ()) -> IO (ExitCode, String)
asStandIn play = do
    ((), code, err) <- withStandInToItsEnd joinRole play
    pure (code, err)

-- | Take the stand-in's hello, then send @answer@.
answering :: (HasCallStack) => ByteString -> Socket -> IO ()
answering answer socket = takeHello socket *> sendAll socket answer

-- | Take the stand-in's hello, and check it.
takeHello :: (HasCallStack) => Socket -> IO ()
takeHello socket = do
    hello <- withinDeadline (pure "waiting for the stand-in's hello") (recvExactly (ByteString.length helloBytes) socket)
    hello @?= helloBytes

-- | The one line a WM that cannot join writes for @failure@.
whyLine :: HelloFailure -> String
whyLine why = "wmonad: error: " <> Text.unpack (failureMessage why) <> "\n"

saysWhyOnRefusal :: Assertion
saysWhyOnRefusal = do
    -- A newline and an escape in the reason show as spaces in the one line.
    (code, err) <- asStandIn (answering (magic <> encodeFrame (HelloRefused "protocol 2.0\nupdate \ESC[31mwmonad")))
    code @?= cannotJoin
    err @?= "wmonad: error: the compositor refused this WM: protocol 2.0 update  [31mwmonad\n"

{- | A refusal naming a character stderr cannot encode, on a stderr
whose encoding is ASCII, shows the name as an escape and the newline
as a space, and the WM still exits with 'cannotJoin'.
-}
saysWhyOnUnencodable :: Assertion
saysWhyOnUnencodable = do
    ((), code, err) <-
        withStandInToItsEndEnv
            joinRole
            [("LC_ALL", "C"), ("LANG", "C")]
            (answering (magic <> encodeFrame (HelloRefused "bad\xFF\nupdate")))
    code @?= cannotJoin
    err @?= "wmonad: error: the compositor refused this WM: bad\\u{00ff} update\n"

saysWhyOnClose :: Assertion
saysWhyOnClose = do
    (code, err) <- asStandIn (\socket -> takeHello socket *> close socket)
    code @?= cannotJoin
    err @?= whyLine AnswerEnded

saysWhyWhenGone :: Assertion
saysWhyWhenGone = do
    -- Its hello meets a closed socket, or its read meets the end.
    (code, err) <- asStandIn close
    code @?= cannotJoin
    err @?= whyLine AnswerEnded

saysWhyByHand :: Assertion
saysWhyByHand = do
    -- Standard input is a pipe, as when a built config runs by hand.
    config <- setStdin createPipe <$> roleProcess joinRole []
    (code, err) <- withinDeadline (pure "waiting for the WM run by hand") (readProcessStderr config)
    code @?= cannotJoin
    assertStartsWith "the stderr of a WM run by hand" "wmonad: error: standard input is not the compositor's socket" (BLC.unpack err)

stdoutByLine :: Assertion
stdoutByLine = withStandInStdout printRole $ \socket out -> do
    answering (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame sessionStart) socket
    -- Block-buffered, the line would wait for the stand-in's exit.
    line <- withinDeadline (pure "waiting for the stand-in's line") (hGetLine out)
    line @?= show LineBuffering

quietOnJoin :: Assertion
quietOnJoin = do
    (code, err) <- asStandIn (answering (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame sessionStart))
    code @?= ExitSuccess
    err @?= ""

joins :: Assertion
joins = do
    joined <- asCompositor (\socket -> sendAll socket (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame sessionStart <> "after"))
    session <- assertRight "the session a WM joins after an Ack" joined
    (sessionAgreed session, sessionRest session) @?= (Agreed 1 0 sessionStart, "after")

{- | Run 'joinSession' on one end of a socket pair. On the other, check
that the WM's hello comes first, then answer with @answer@. The result is
the session, or the exit code the WM exited with.
-}
asCompositor :: (HasCallStack) => (Socket -> IO ()) -> IO (Either ExitCode Session)
asCompositor answer = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    result <- newEmptyTMVarIO
    _ <- forkIO (try (joinSession theirs) >>= atomically . putTMVar result)
    hello <- recvExactly (ByteString.length helloBytes) ours
    hello @?= (helloBytes :: ByteString)
    (answer ours *> atomically (takeTMVar result)) `finally` (close ours *> close theirs)
