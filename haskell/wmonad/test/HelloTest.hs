{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the WM's side of the hello (ADR 0034).
module HelloTest (tests) where

import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Text qualified as Text
import Effectful (runPureEff)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, assertBool, assertFailure, testCase, (@?=))
import WMonad.Protocol.Generated.Session (Clock (..), HelloAck (..), SessionStart (..), SessionStartFacts (..))
import WMonad.Runtime.Frame (FrameError (BadMagic), encodeFrame, magic)
import WMonad.Runtime.Hello
import WMonad.Runtime.Socket (runScriptedSocket)
import WMonad.Test.Bytes (hex, unhex)

tests :: TestTree
tests =
    testGroup
        "Hello"
        [ testCase "the hello and its answers are the bytes the Rust side writes" sharedBytes
        , testCase "an answer is whole only once all its bytes have come" incremental
        , testCase "an Ack the WM did not offer is a failure" notListed
        , testCase "an Ack without a session start after it is a failure" noStart
        , testCase "a failure says what happened without internal numbers" refused
        , testCase "an answer that is not one is a failure" notAnAnswer
        , testCase "on the socket, the WM says hello first and reads the answer in pieces" exchanged
        , testCase "on the socket, an answer cut short is a failure" cutShort
        ]

-- | The session start of the Rust side's shared bytes test.
start :: SessionStart
start =
    SessionStart
        { sessionStartRngSeed = 7
        , sessionStartSpawn = 1
        , sessionStartFacts = SessionStartFacts{sessionStartFactsNested = True, sessionStartFactsXwayland = False}
        , sessionStartClock = Clock{clockMonotonic = 2000, clockUnix = 1766000000000}
        }

{- | The compositor's Ack of protocol 1.0 and 'start', as the Rust test
@the_hello_and_its_answers_are_these_bytes@ writes it.
-}
ackHex :: String
ackHex = "776d6e64" <> "00000007" <> "8202a201010200" <> "0000001d" <> "8204a40107020103a201f502f404a2011907d0021b0000019b2dcd7c00"

sharedBytes :: Assertion
sharedBytes = do
    hex helloBytes @?= "776d6e640000000a8201a10181a201010200"
    readAnswer (unhex ackHex) @?= Right (Just (Agreed 1 0 start, ""))
    readAnswer (unhex "776d6e64000000078203a101626e6f") @?= Left (Refused "no")

incremental :: Assertion
incremental = do
    let whole = unhex ackHex <> "after"
    readAnswer whole @?= Right (Just (Agreed 1 0 start, "after"))
    for_ [0 .. ByteString.length whole - 6] $ \end ->
        case readAnswer (ByteString.take end whole) of
            Right Nothing -> pure ()
            other -> assertFailure ("after " <> show end <> " bytes: " <> show other)

-- | The magic, an Ack of @major.minor@, then 'start'.
ackOf :: Word -> Word -> ByteString.ByteString
ackOf major minor = magic <> encodeFrame (HelloAck (fromIntegral major) (fromIntegral minor)) <> encodeFrame start

notListed :: Assertion
notListed = do
    readAnswer (ackOf 2 0) @?= Left (NotListed 2 0)
    readAnswer (ackOf 1 5) @?= Left (NotListed 1 5)
    -- Positive control: the version this WM offered.
    fmap (fmap fst) (readAnswer (ackOf 1 0)) @?= Right (Just (Agreed 1 0 start))

noStart :: Assertion
noStart =
    readAnswer (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame hello) @?= Left (NoSessionStart 1)

refused :: Assertion
refused = do
    failureMessage (Refused "they share none") @?= "the compositor refused this WM: they share none"
    let missing = failureMessage (NoSessionStart 1)
    assertBool (Text.unpack missing) ("protocol 1.0" `Text.isInfixOf` missing && not ("type" `Text.isInfixOf` missing))

notAnAnswer :: Assertion
notAnAnswer = do
    readAnswer "wmnx" @?= Left (AnswerFrame (BadMagic "wmnx"))
    case readAnswer (magic <> encodeFrame hello) of
        Left (AnswerFrame _) -> pure ()
        other -> assertFailure ("a hello is no answer: " <> show other)
    let message = failureMessage (AnswerFrame (BadMagic "wmnx"))
    assertBool (Text.unpack message) ("cannot be read" `Text.isInfixOf` message && not ("BadMagic" `Text.isInfixOf` message))

exchanged :: Assertion
exchanged = do
    let whole = unhex ackHex <> "after"
        (first, rest) = ByteString.splitAt 9 whole
        (second, third) = ByteString.splitAt 20 rest
    runPureEff (runScriptedSocket [first, second, third] exchangeHello)
        @?= (Right (Agreed 1 0 start, "after"), [helloBytes])
    runPureEff (runScriptedSocket [unhex "776d6e64000000078203a101626e6f"] exchangeHello)
        @?= (Left (Refused "no"), [helloBytes])

cutShort :: Assertion
cutShort = do
    runPureEff (runScriptedSocket [ByteString.take 20 (unhex ackHex)] exchangeHello)
        @?= (Left AnswerEnded, [helloBytes])
    runPureEff (runScriptedSocket [] exchangeHello) @?= (Left AnswerEnded, [helloBytes])
    let message = failureMessage AnswerEnded
    assertBool (Text.unpack message) ("closed" `Text.isInfixOf` message && "protocol 1.0" `Text.isInfixOf` message)
