{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the WM's side of the hello (ADR 0034).
module HelloTest (tests) where

import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Text qualified as Text
import Effectful (runPureEff)
import Test.Assert (assertContains, assertMatch_, assertNotContains, assertNothing, assertRight, matching, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Protocol.Generated.Session (Hello (helloVersions), HelloAck (..), HelloVersion (..))
import WMonad.Protocol.Generated.Version qualified as Version
import WMonad.Runtime.Frame (FrameError (BadMagic), encodeFrame, magic)
import WMonad.Runtime.Hello
import WMonad.Runtime.Socket (runScriptedSocket)
import WMonad.Test (unhex)
import WMonad.Test.Bytes (hex)
import WMonad.Test.Session (sessionStart)

tests :: TestTree
tests =
    testGroup
        "Hello"
        [ testCase "the hello and its answers are the bytes the Rust side writes" sharedBytes
        , testCase "an answer is whole only once all its bytes have come" incremental
        , testCase "an Ack the WM did not offer is a failure" notListed
        , testCase "an Ack without a session start after it is a failure" noStart
        , testCase "a failure says what happened without internal numbers" refused
        , testCase "local failures name the restart chord and the version compare, not doctor" localFailures
        , testCase "an answer that is not one is a failure" notAnAnswer
        , testCase "on the socket, the WM says hello first and reads the answer in pieces" exchanged
        , testCase "on the socket, an answer cut short is a failure" cutShort
        ]

{- | The compositor's Ack of protocol 1.0 and 'sessionStart', as the Rust test
@the_hello_and_its_answers_are_these_bytes@ writes it.
-}
ackHex :: String
ackHex = "776d6e64" <> "00000007" <> "8202a201010200" <> "0000001d" <> "8204a40107020103a201f502f404a2011907d0021b0000019b2dcd7c00"

{- | The protocol version this WM speaks, as its messages name it, such as
@1.1@.
-}
spoken :: String
spoken = show Version.major <> "." <> show Version.minor

sharedBytes :: Assertion
sharedBytes = do
    -- A hello of 1.0 alone, as the Rust test writes it.
    hex (magic <> encodeFrame hello{helloVersions = [HelloVersion 1 0]}) @?= "776d6e640000000a8201a10181a201010200"
    -- This WM's own hello offers its major up to its newest minor.
    helloVersions hello @?= [HelloVersion Version.major Version.minor]
    helloBytes @?= magic <> encodeFrame hello
    readAnswer (unhex ackHex) @?= Right (Just (Agreed 1 0 sessionStart, ""))
    readAnswer (unhex "776d6e64000000078203a101626e6f") @?= Left (Refused "no")

incremental :: Assertion
incremental = do
    let whole = unhex ackHex <> "after"
    readAnswer whole @?= Right (Just (Agreed 1 0 sessionStart, "after"))
    for_ [0 .. ByteString.length whole - 6] $ \end ->
        withDetail ("the first " <> show end <> " bytes") (assertRight "the answer read from a part of the bytes" (readAnswer (ByteString.take end whole)) >>= assertNothing "the answer read from a part of the bytes")

-- | The magic, an Ack of @major.minor@, then 'sessionStart'.
ackOf :: Word -> Word -> ByteString.ByteString
ackOf major minor = magic <> encodeFrame (HelloAck (fromIntegral major) (fromIntegral minor)) <> encodeFrame sessionStart

notListed :: Assertion
notListed = do
    readAnswer (ackOf 2 0) @?= Left (NotListed 2 0)
    -- A minor far past any this WM speaks.
    readAnswer (ackOf 1 999) @?= Left (NotListed 1 999)
    -- Positive control: the version this WM offered.
    fmap (fmap fst) (readAnswer (ackOf 1 0)) @?= Right (Just (Agreed 1 0 sessionStart))

noStart :: Assertion
noStart =
    readAnswer (magic <> encodeFrame (HelloAck 1 0) <> encodeFrame hello) @?= Left (NoSessionStart 1)

refused :: Assertion
refused = do
    failureMessage (Refused "they share none") @?= "the compositor refused this WM: they share none"
    let missing = failureMessage (NoSessionStart 1)
    assertContains "the message for a missing session start" ("protocol " <> spoken) (Text.unpack missing)
    assertNotContains "the message for a missing session start" "type" (Text.unpack missing)

{- | Each failure the WM makes itself, not the compositor's refusal passed
through, names a step that works today.
-}
localFailures :: Assertion
localFailures = do
    for_
        [ AnswerFrame (BadMagic "wmnx")
        , NotListed 2 0
        , NoSessionStart 1
        , AnswerEnded
        ]
        $ \failure -> do
            let message = Text.unpack (failureMessage failure)
            assertContains "a local hello failure" "If wmonad was updated, restart the session; otherwise press the restart chord" message
            assertContains "a local hello failure" "`wmonad version` and `wmonad msg version`" message
            assertNotContains "a local hello failure" "wmonad doctor" message
            assertNotContains "a local hello failure" "wmonad build" message

notAnAnswer :: Assertion
notAnAnswer = do
    readAnswer "wmnx" @?= Left (AnswerFrame (BadMagic "wmnx"))
    assertMatch_ "a hello read as an answer" (matching "an AnswerFrame refusal" (\case Left (AnswerFrame _) -> Just (); _ -> Nothing)) (readAnswer (magic <> encodeFrame hello))
    let message = failureMessage (AnswerFrame (BadMagic "wmnx"))
    assertContains "the message for a bad magic" "cannot be read" (Text.unpack message)
    assertNotContains "the message for a bad magic" "BadMagic" (Text.unpack message)

exchanged :: Assertion
exchanged = do
    let whole = unhex ackHex <> "after"
        (first, rest) = ByteString.splitAt 9 whole
        (second, third) = ByteString.splitAt 20 rest
    runPureEff (runScriptedSocket [first, second, third] exchangeHello)
        @?= (Right (Agreed 1 0 sessionStart, "after"), [helloBytes])
    runPureEff (runScriptedSocket [unhex "776d6e64000000078203a101626e6f"] exchangeHello)
        @?= (Left (Refused "no"), [helloBytes])

cutShort :: Assertion
cutShort = do
    runPureEff (runScriptedSocket [ByteString.take 20 (unhex ackHex)] exchangeHello)
        @?= (Left AnswerEnded, [helloBytes])
    runPureEff (runScriptedSocket [] exchangeHello) @?= (Left AnswerEnded, [helloBytes])
    let message = failureMessage AnswerEnded
    assertContains "the message for an answer that ended" "closed" (Text.unpack message)
    assertContains "the message for an answer that ended" ("protocol " <> spoken) (Text.unpack message)
