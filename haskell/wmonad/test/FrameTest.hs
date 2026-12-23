{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the frames on the WM's socket (ADR 0034).
module FrameTest (tests) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Word (Word8)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Text.Printf (printf)
import WMonad.Protocol.Generated.Session (Hello (..), HelloAck, HelloRefused (..), HelloVersion (..))
import WMonad.Protocol.Wire (DecodeError (Trailing))
import WMonad.Runtime.Frame
import WMonad.Test.Assert (assertMatch, assertRight)

tests :: TestTree
tests =
    testGroup
        "Frame"
        [ testCase "a frame is its length, then its type and its map" frameBytes
        , testCase "a frame is whole only once all its bytes have come" incremental
        , testCase "a zero length or a length over the cap is refused at once" lengths
        , testCase "a frame reads only as the message its type names" wrongType
        , testCase "a body that is not a type and a map is refused" notAFrame
        , testCase "bytes after the message are refused" trailing
        , testCase "an array without a length reads the same" indefinite
        , testCase "a type number may take one to four bytes" typeWidths
        , testCase "the stream starts with the magic" theMagic
        ]

-- | Hexadecimal as bytes.
unhex :: String -> ByteString
unhex = ByteString.pack . go
  where
    go :: String -> [Word8]
    go (high : low : rest) = read ['0', 'x', high, low] : go rest
    go _ = []

-- | Bytes as lower-case hexadecimal.
hex :: ByteString -> String
hex = concatMap (printf "%02x") . ByteString.unpack

-- | A frame of the body, given as hexadecimal.
framed :: String -> ByteString
framed body = ByteString.pack (map fromIntegral [0, 0, 0, size]) <> unhex body
  where
    size = length body `div` 2

hello :: Hello
hello = Hello{helloVersions = [HelloVersion{helloVersionMajor = 1, helloVersionMaxMinor = 3}], helloBuild = Just "b"}

-- | The whole first frame of the bytes and what follows it.
taken :: ByteString -> IO (Frame, ByteString)
taken bytes = assertRight "the frame" (takeFrame helloCap bytes) >>= assertMatch "a whole frame" id

frameBytes :: Assertion
frameBytes = do
    -- 13 bytes of body: [1, {1: [{1: 1, 2: 3}], 2: "b"}], the hello's frozen bytes.
    hex (encodeFrame hello) @?= "0000000d" <> "8201" <> "a20181a201010203026162"
    (frame, rest) <- taken (encodeFrame hello <> unhex "ff")
    frameNumber frame @?= 1
    rest @?= unhex "ff"
    frameMessage frame @?= Right hello

incremental :: Assertion
incremental = do
    let bytes = encodeFrame hello
    for_ [0 .. ByteString.length bytes - 1] $ \n ->
        takeFrame helloCap (ByteString.take n bytes) @?= Right Nothing
    -- Positive control: all of it is a frame.
    fmap (fmap snd) (takeFrame helloCap bytes) @?= Right (Just ByteString.empty)

lengths :: Assertion
lengths = do
    takeFrame helloCap (unhex "00000000") @?= Left ZeroLength
    -- One byte over the hello's cap, refused before its body comes.
    takeFrame helloCap (unhex "00100001") @?= Left (OverCap 1_048_577 helloCap)
    -- Positive control: at the cap, it waits for the body, and takes it.
    takeFrame helloCap (unhex "00100000") @?= Right Nothing
    let atCap = unhex "00100000" <> unhex "8201" <> ByteString.replicate (1_048_576 - 2) 0
    fmap (fmap (frameNumber . fst)) (takeFrame helloCap atCap) @?= Right (Just 1)

wrongType :: Assertion
wrongType = do
    (frame, _) <- taken (encodeFrame hello)
    (frameMessage frame :: Either FrameError HelloAck) @?= Left (WrongType 2 1)

notAFrame :: Assertion
notAFrame =
    for_
        [ "8301a0a0" -- three items
        , "8101" -- one item
        , "9f01ff" -- one item, without a length
        , "82" -- the header cut short
        , "8261" <> "78" <> "a0" -- a text type
        , "8220" <> "a0" -- a negative type
        , "821b0000000000000001" <> "a0" -- a type in eight bytes
        , "a0" -- a map, no array
        ]
        $ \body -> assertMatch (body <> " refused as not a frame") notAFrame' (takeFrame helloCap (framed body))

trailing :: Assertion
trailing = do
    (frame, _) <- taken (framed ("8203" <> "a101626e6f" <> "00"))
    (frameMessage frame :: Either FrameError HelloRefused) @?= Left (BadMessage (Trailing 1))

indefinite :: Assertion
indefinite = do
    (frame, _) <- taken (framed ("9f03" <> "a101626e6f" <> "ff"))
    frameMessage frame @?= Right HelloRefused{helloRefusedReason = "no"}
    -- A message that does not decode is refused for its own fault.
    (bad, _) <- taken (framed ("9f03" <> "a0" <> "ff"))
    assertMatch "an empty refusal refused as a bad message" badMessage (frameMessage bad :: Either FrameError HelloRefused)
    -- Bytes after the break, and a missing break, are the message's fault,
    -- as `frame.rs` reports them too.
    (after, _) <- taken (framed ("9f03" <> "a101626e6f" <> "ff00"))
    (frameMessage after :: Either FrameError HelloRefused) @?= Left (BadMessage (Trailing 1))
    (unended, _) <- taken (framed ("9f03" <> "a101626e6f"))
    assertMatch "an array without its break refused as a bad message" badMessage (frameMessage unended :: Either FrameError HelloRefused)
    (longer, _) <- taken (framed ("9f03" <> "a101626e6f" <> "a0ff"))
    assertMatch "three items refused as not a frame" notAFrame' (frameMessage longer :: Either FrameError HelloRefused)

typeWidths :: Assertion
typeWidths =
    for_ ["01", "1801", "190001", "1a00000001"] $ \number ->
        fmap (fmap (frameNumber . fst)) (takeFrame helloCap (framed ("82" <> number <> "a0"))) @?= Right (Just 1)

-- | A refusal of a body that is not a frame.
notAFrame' :: Either FrameError a -> Maybe ()
notAFrame' = \case
    Left (NotAFrame _) -> Just ()
    _ -> Nothing

-- | A refusal of a message that does not decode.
badMessage :: Either FrameError a -> Maybe ()
badMessage = \case
    Left (BadMessage _) -> Just ()
    _ -> Nothing

theMagic :: Assertion
theMagic = do
    magic @?= "wmnd"
    takeMagic "wm" @?= Right Nothing
    -- Refused as soon as the bytes cannot start the magic.
    takeMagic "xy" @?= Left (BadMagic "xy")
    takeMagic "wmndxy" @?= Right (Just "xy")
    takeMagic "xmnd" @?= Left (BadMagic "xmnd")
