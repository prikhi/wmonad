{-# LANGUAGE OverloadedStrings #-}

{- | The WM joins its session on a real socket, or exits. The test plays
the compositor on the other end of a socket pair, and catches the exit,
which 'exitWith' throws as an exception.
-}
module StartTest (tests) where

import Control.Concurrent (forkIO)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, putTMVar, takeTMVar)
import Control.Exception (finally, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Network.Socket (Family (AF_UNIX), Socket, SocketType (Stream), close, defaultProtocol, socketPair)
import Network.Socket.ByteString (sendAll)
import System.Exit (ExitCode)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, assertFailure, testCase, (@?=))
import WMonad.Protocol.Generated.Session (Clock (..), HelloAck (..), HelloRefused (..), SessionStart (..), SessionStartFacts (..))
import WMonad.Runtime.Frame (encodeFrame, magic)
import WMonad.Runtime.Hello (Agreed (Agreed), helloBytes)
import WMonad.Runtime.Start (Session (sessionAgreed, sessionRest), cannotJoin, joinSession)
import WMonad.Test.Socket (recvExactly)

tests :: TestTree
tests =
    -- Each test waits on reads from a socket.
    localOption (mkTimeout 10_000_000) $
        testGroup
            "Start"
            [ testCase "the WM joins on an Ack and keeps what came after it" joins
            , testCase "the WM exits when the compositor refuses it" exitsOnRefusal
            , testCase "the WM exits when the compositor closes before answering" exitsOnClose
            ]

start :: SessionStart
start =
    SessionStart
        { sessionStartRngSeed = 7
        , sessionStartSpawn = 1
        , sessionStartFacts = SessionStartFacts{sessionStartFactsNested = True, sessionStartFactsXwayland = False}
        , sessionStartClock = Clock{clockMonotonic = 2000, clockUnix = 1766000000000}
        }

joins :: Assertion
joins = do
    joined <- asCompositor (\socket -> sendAll socket (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame start <> "after"))
    case joined of
        Right session -> (sessionAgreed session, sessionRest session) @?= (Agreed 1 0 start, "after")
        Left code -> assertFailure ("the WM exited " <> show code)

exitsOnRefusal :: Assertion
exitsOnRefusal = do
    joined <- asCompositor (\socket -> sendAll socket (magic <> encodeFrame (HelloRefused "no")))
    either (@?= cannotJoin) (const (assertFailure "the WM joined a refused session")) joined

exitsOnClose :: Assertion
exitsOnClose = do
    joined <- asCompositor close
    either (@?= cannotJoin) (const (assertFailure "the WM joined without an answer")) joined

{- | Run 'joinSession' on one end of a socket pair. On the other, check
that the WM's hello comes first, then answer with @answer@. The result is
the session, or the exit code the WM exited with.
-}
asCompositor :: (Socket -> IO ()) -> IO (Either ExitCode Session)
asCompositor answer = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    result <- newEmptyTMVarIO
    _ <- forkIO (try (joinSession theirs) >>= atomically . putTMVar result)
    hello <- recvExactly (ByteString.length helloBytes) ours
    hello @?= (helloBytes :: ByteString)
    (answer ours *> atomically (takeTMVar result)) `finally` (close ours *> close theirs)
