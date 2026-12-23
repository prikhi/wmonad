-- | Tests of the shared test helpers, so a helper that stops failing shows.
module WMonad.Test.SupportTest (tests) where

import Control.Exception (try)
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Family (AF_UNIX), SocketType (Stream), close, defaultProtocol, socketPair)
import Network.Socket.ByteString (sendAll)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure, assertBool, testCase, (@?=))
import WMonad.Test.Assert (assertInfix, assertNotInfix)
import WMonad.Test.Bytes (hex, unhex)
import WMonad.Test.Golden (differs)
import WMonad.Test.Socket (recvExactly, recvLine)

tests :: TestTree
tests =
    -- A reader that stops too late waits on the socket forever.
    localOption (mkTimeout 5_000_000) $
        testGroup
            "test support"
            [ testCase "assertInfix fails without the fragment" infixFails
            , testCase "assertNotInfix fails with the fragment" notInfixFails
            , testCase "a typed golden fails on another value and on a file that does not parse" goldenDiffers
            , testCase "the readers stop at their end" readersStop
            , testCase "the readers return a short read when the peer closes" readersShort
            , testCase "recvExactly takes no more than asked" exactlyNoMore
            , testCase "hex and unhex undo each other" hexBytes
            ]

hexBytes :: Assertion
hexBytes = do
    hex (unhex "00a1ff") @?= "00a1ff"
    unhex "0a" @?= BC.pack "\n"
    -- A trailing odd digit, and a pair that is not hex, are dropped.
    hex (unhex "0a1") @?= "0a"
    hex (unhex "zz0b") @?= "0b"

goldenDiffers :: Assertion
goldenDiffers = do
    differs "file" (Just 'a') (Just 'a') @?= Nothing
    maybe (fail "equal") (assertInfix "differs") (differs "file" (Just 'a') (Just 'b'))
    maybe (fail "equal") (assertInfix "does not parse") (differs "file" Nothing (Just 'b'))

-- | The assertion fails.
fails :: Assertion -> Assertion
fails assertion = do
    result <- try @HUnitFailure assertion
    assertBool "the assertion passed" (either (const True) (const False) result)

infixFails :: Assertion
infixFails = do
    assertInfix "b" "abc"
    fails (assertInfix "x" "abc")

notInfixFails :: Assertion
notInfixFails = do
    assertNotInfix "x" "abc"
    fails (assertNotInfix "b" "abc")

readersStop :: Assertion
readersStop = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "one\ntwo")
    line <- recvLine ours
    assertBool (show line) (BC.pack "one\n" `BC.isPrefixOf` line)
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
