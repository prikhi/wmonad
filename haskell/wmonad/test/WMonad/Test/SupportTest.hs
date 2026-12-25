-- | Tests of the shared test helpers, so a helper that stops failing shows.
module WMonad.Test.SupportTest (tests, standIns) where

import Control.Concurrent.STM (atomically, check, newTVarIO, readTVar, writeTVar)
import Control.Exception (ErrorCall, evaluate)
import Control.Monad (void, when)
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Family (AF_UNIX), SocketType (Stream), close, defaultProtocol, mkSocket, socketPair)
import Network.Socket.ByteString (sendAll)
import System.Posix.Signals (Handler (Ignore), installHandler, sigTERM)
import Test.Assert (assertContains, assertJust, assertNothing, assertStartsWith, assertThrows)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure, testCase, (@?=))
import WMonad.Test (unhex)
import WMonad.Test.Bytes (BadHex (NotHexPair, OddDigits), hex, parseHex)
import WMonad.Test.Deadline (within)
import WMonad.Test.Golden (differs)
import WMonad.Test.Socket (recvExactly, recvLine, recvUntil)
import WMonad.Test.StandIn (withStandInWithin)

tests :: TestTree
tests =
    -- A reader that stops too late waits on the socket forever.
    localOption (mkTimeout 5_000_000) $
        testGroup
            "test support"
            [ testCase "a typed golden fails on another value and on a file that does not parse" goldenDiffers
            , testCase "the readers stop at their end" readersStop
            , testCase "the readers return a short read when the peer closes" readersShort
            , testCase "recvExactly takes no more than asked" exactlyNoMore
            , testCase "hex and unhex undo each other" hexBytes
            , testCase "unhex refuses a pair that is not hex and an odd count of digits" hexRefuses
            , testCase "a wait past its deadline fails with its progress" deadlinePassed
            , testCase "a stand-in that will not stop fails at its deadline, naming the step" standInPastDeadline
            ]

deadlinePassed :: Assertion
deadlinePassed = do
    -- Positive control: a wait that ends gives its value.
    within 1_000_000 (pure "unused") (pure 'a') >>= (@?= 'a')
    -- The gate stays reachable, so the runtime never calls the wait deadlocked.
    gate <- newTVarIO False
    failure <- assertThrows @HUnitFailure "a wait that never ends" (within 1_000 (pure "two of three") (atomically (readTVar gate >>= check)))
    assertContains "the failure of a wait past its deadline" "two of three" (show failure)
    atomically (writeTVar gate True)

hexBytes :: Assertion
hexBytes = do
    hex (unhex "00a1ff") @?= "00a1ff"
    unhex "0a" @?= BC.pack "\n"
    unhex "" @?= BC.pack ""

hexRefuses :: Assertion
hexRefuses = do
    parseHex "zz0b" @?= Left (NotHexPair "zz" "zz0b")
    parseHex "0a1" @?= Left (OddDigits "0a1")
    -- The pair is refused before the count.
    parseHex "zz1" @?= Left (NotHexPair "zz" "zz1")
    notHex <- assertThrows @ErrorCall "the bytes of a text with a pair that is not hex" (evaluate (unhex "zz0b"))
    assertContains "the refusal of a pair that is not hex" "\"zz\" in \"zz0b\" is not two hexadecimal digits" (show notHex)
    oddCount <- assertThrows @ErrorCall "the bytes of a text with an odd count of digits" (evaluate (unhex "0a1"))
    assertContains "the refusal of an odd count of digits" "\"0a1\" has 3 digits" (show oddCount)

goldenDiffers :: Assertion
goldenDiffers = do
    assertNothing "the difference between two equal values" (differs "file" (Just 'a') (Just 'a'))
    assertJust "the difference from another value" (differs "file" (Just 'a') (Just 'b')) >>= assertContains "the difference from another value" "differs"
    assertJust "the difference from a file that does not parse" (differs "file" Nothing (Just 'b')) >>= assertContains "the difference from a file that does not parse" "does not parse"

readersStop :: Assertion
readersStop = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "one\ntwo")
    line <- recvLine ours
    assertStartsWith "the line the reader stopped at" "one\n" (BC.unpack line)
    close theirs
    close ours

readersShort :: Assertion
readersShort = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "ab")
    close theirs
    recvExactly 4 ours >>= (@?= BC.pack "ab")
    close ours

exactlyNoMore :: Assertion
exactlyNoMore = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "abcdef")
    close theirs
    recvExactly 4 ours >>= (@?= BC.pack "abcd")
    recvExactly 4 ours >>= (@?= BC.pack "ef")
    close ours

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns = [(stopsRole, holdsStdin False), (deafRole, holdsStdin True)]

-- | A stand-in that stops at SIGTERM.
stopsRole :: String
stopsRole = "support-stops"

-- | A stand-in that ignores SIGTERM, so only the end of its stdin ends it.
deafRole :: String
deafRole = "support-ignores-sigterm"

{- | Ignore SIGTERM if asked, say so with one byte on the socket that is
stdin, then read it to its end.
-}
holdsStdin :: Bool -> IO ()
holdsStdin deaf = do
    when deaf (void (installHandler sigTERM Ignore Nothing))
    socket <- mkSocket 0
    sendAll socket (BC.pack "r")
    void (recvUntil (const False) (const 4096) socket)

standInPastDeadline :: Assertion
standInPastDeadline = do
    -- Positive control: a stand-in that stops at SIGTERM ends in time.
    withStandInWithin 2_000_000 stopsRole (\socket _ -> recvExactly 1 socket) >>= (@?= BC.pack "r")
    failure <- assertThrows @HUnitFailure "a stand-in that will not stop" (withStandInWithin 2_000_000 deafRole (\socket _ -> recvExactly 1 socket))
    assertContains "the failure of a stand-in that will not stop" "stopping the stand-in" (show failure)
