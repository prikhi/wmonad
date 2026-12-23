-- | Tests of the shared test helpers, so a helper that stops failing shows.
module WMonad.Test.SupportTest (tests) where

import Control.Exception (try)
import Control.Monad (void)
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Family (AF_UNIX), SocketType (Stream), close, defaultProtocol, socketPair)
import Network.Socket.ByteString (sendAll)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure (HUnitFailure), assertBool, testCase, (@?=))
import WMonad.Test.Assert (assertInfix, assertMatch, assertNotInfix, assertRight)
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
            , testCase "assertRight and assertMatch fail with their hint and the value" bindingFails
            , testCase "a typed golden fails on another value and on a file that does not parse" goldenDiffers
            , testCase "the readers stop at their end" readersStop
            , testCase "the readers return a short read when the peer closes" readersShort
            , testCase "recvExactly takes no more than asked" exactlyNoMore
            ]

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

-- | The assertion fails, and its message holds each fragment.
failsWith :: [String] -> Assertion -> Assertion
failsWith fragments assertion =
    try @HUnitFailure assertion >>= \case
        Left (HUnitFailure _ message) -> mapM_ (`assertInfix` message) fragments
        Right () -> assertBool "the assertion passed" False

bindingFails :: Assertion
bindingFails = do
    assertRight "the parse" (Right 'a' :: Either Int Char) >>= (@?= 'a')
    failsWith ["the parse", "Left 7"] (void (assertRight "the parse" (Left 7 :: Either Int Char)))
    let small n = if n < (10 :: Int) then Just (n * 2) else Nothing
    assertMatch "a small number" small 3 >>= (@?= 6)
    failsWith ["a small number", "12"] (void (assertMatch "a small number" small 12))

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
