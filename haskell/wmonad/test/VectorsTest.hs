{- | The shared test vectors under @protocol/vectors/@, which the Rust tests
read too: every message's vector decodes to its expected value, and the
frame reader takes each invalid frame as its name says. It waits on one
cut short, reads one of an unknown type for the WM's loop to refuse, and
refuses one over the cap.
-}
module VectorsTest (tests) where

import Data.ByteString (ByteString)
import Data.Either (isRight)
import Data.Proxy (Proxy (Proxy))
import GHC.Stack (HasCallStack)
import Test.Assert (
    assertAll,
    assertLeft_,
    assertLength,
    assertMatch,
    assertNonEmpty_,
    assertNotElem,
    assertOne,
    matching,
    satisfying,
 )
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Protocol.Generated.Session (frameCap)
import WMonad.Protocol.Generated.Session qualified as Session
import WMonad.Protocol.Generated.Version (major, minor)
import WMonad.Protocol.Vector (Invalid (..), Valid (..), check)
import WMonad.Protocol.Vector.Generated (frameTypes, invalid, unknownType, valid)
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError (OverCap), takeFrame)
import WMonad.Test (unhex)

tests :: TestTree
tests =
    testGroup
        "Vectors"
        [ testCase "every vector decodes to its expected value" decodes
        , testCase "every framed message has a vector of this version" everyMessage
        , testCase "a check fails when the bytes do not decode to the expected value" fails
        , testCase "the frame reader takes each invalid frame as its name says" refused
        ]

decodes :: Assertion
decodes = do
    assertNonEmpty_ "the valid vectors" valid
    assertAll "the vectors' verdicts" (satisfying "a Right for each" (isRight . snd)) [(validPath v, validCheck v) | v <- valid]

fails :: Assertion
fails = do
    -- Positive control: the hello's own bytes pass.
    check (Proxy @Session.HelloAck) "a201010202" "a201010202" @?= Right ()
    assertLeft_ "a check of other bytes" (check (Proxy @Session.HelloAck) "a201010202" "a201010203")
    assertLeft_ "a check of bytes of another message" (check (Proxy @Session.HelloAck) "a10166726561736f6e" "a201010202")

everyMessage :: Assertion
everyMessage =
    assertLength
        "the valid vectors of this version, one per frame type"
        (length frameTypes)
        [validPath v | v <- valid, takeWhile (/= '/') (validPath v) == show major <> "." <> show minor]

refused :: Assertion
refused = do
    map invalidName invalid @?= ["over-cap", "truncated", "unknown-type"]
    truncated <- readInvalid "truncated"
    (fmap fst <$> truncated) @?= Right Nothing
    readInvalid "unknown-type"
        >>= assertMatch
            "the frame of an unknown type"
            (matching "a frame" (\case Right (Just (taken, _)) -> Just (frameNumber taken); _ -> Nothing))
        >>= (@?= unknownType)
    assertNotElem "the frame types the schema names" unknownType frameTypes
    readInvalid "over-cap"
        >>= assertMatch
            "the frame over the cap"
            (matching "an over-cap refusal" (\case Left (OverCap _ cap) -> Just cap; _ -> Nothing))
        >>= (@?= frameCap)

-- | How the frame reader takes the one invalid frame named @name@.
readInvalid :: (HasCallStack) => String -> IO (Either FrameError (Maybe (Frame, ByteString)))
readInvalid name = do
    bytes <- assertOne "the invalid frames of that name" [invalidBytes frame | frame <- invalid, invalidName frame == name]
    pure (takeFrame frameCap (unhex bytes))
