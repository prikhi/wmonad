{-# LANGUAGE OverloadedStrings #-}

{- | The bytes the WM and the compositor exchange on their socket
(@docs\/adr\/0034-the-transport-and-a-frozen-hello.md@).

Each side starts its stream once with the 'magic'. Then come frames: a
four-byte length in network byte order, then that many bytes of body, a
CBOR array of the message's type number and its map. A hello frame holds
at most 'helloCap' bytes; a later frame holds at most the agreed major
version's cap, @frameCap@ of the session family.

Everything here is pure: the socket's reader hands it what it has read,
and it says what is whole, what to wait for, and what is wrong.
-}
module WMonad.Runtime.Frame (
    -- * The magic
    magic,
    takeMagic,

    -- * Frames
    helloCap,
    encodeFrame,
    Frame (..),
    takeFrame,
    frameMessage,

    -- * Errors
    FrameError (..),
) where

import Codec.CBOR.Decoding (Decoder, TokenType (TypeUInt, TypeUInt64), decodeBreakOr, decodeListLenOrIndef, decodeWord32, peekTokenType)
import Codec.CBOR.Encoding (encodeListLen, encodeWord32)
import Codec.CBOR.Read (DeserialiseFailure (DeserialiseFailure), deserialiseFromBytes)
import Codec.CBOR.Write (toStrictByteString)
import Control.Monad (unless, when)
import Control.Monad.Trans.Class (lift)
import Control.Monad.Trans.Except (ExceptT, runExceptT, throwE)
import Data.Bits (shiftL, (.|.))
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.ByteString.Builder (toLazyByteString, word32BE)
import Data.ByteString.Lazy qualified as Lazy
import Data.Either (isRight)
import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import WMonad.Protocol.Wire (DecodeError (NotCbor, Trailing), Framed (frameType), Wire (decodeWire, encodeWire))

-- | The four bytes, @wmnd@ in ASCII, that start each side's stream.
magic :: ByteString
magic = "wmnd"

{- | The bytes after the magic: 'Nothing' while fewer than four bytes have
come and they start the magic, and 'BadMagic' as soon as they cannot.
-}
takeMagic :: ByteString -> Either FrameError (Maybe ByteString)
takeMagic bytes
    | not (start `ByteString.isPrefixOf` magic) = Left (BadMagic start)
    | ByteString.length start < ByteString.length magic = Right Nothing
    | otherwise = Right (Just rest)
  where
    (start, rest) = ByteString.splitAt (ByteString.length magic) bytes

-- | The most bytes a hello frame's body may hold, frozen: 1 MiB.
helloCap :: Word32
helloCap = 1_048_576

-- | A message as one frame: its length, then its type number and its map.
encodeFrame :: forall a. (Framed a) => a -> ByteString
encodeFrame message = Lazy.toStrict (toLazyByteString (word32BE (fromIntegral (ByteString.length body)))) <> body
  where
    body = toStrictByteString (encodeListLen 2 <> encodeWord32 (frameType (Proxy @a)) <> encodeWire message)

-- | One whole frame, not yet read as a message.
type Frame :: Type
data Frame = Frame
    { frameNumber :: !Word32
    -- ^ The type number it holds, which names its message.
    , frameBody :: !ByteString
    -- ^ Its body: the array of the type number and the message's map.
    }
    deriving stock (Eq, Show)

-- | Why bytes are not the frames they should be.
type FrameError :: Type
data FrameError
    = -- | The stream starts with these bytes, not the magic.
      BadMagic !ByteString
    | -- | A frame's length is zero.
      ZeroLength
    | -- | A frame's length, the first number, is over the cap, the second.
      OverCap !Word32 !Word32
    | -- | A body is not an array of a type number and a map, and why.
      NotAFrame !Text
    | -- | A frame holds the type number second, where the first was asked for.
      WrongType !Word32 !Word32
    | -- | The message in a frame does not decode.
      BadMessage !DecodeError
    deriving stock (Eq, Show)

{- | The first frame of the bytes and the bytes after it, or 'Nothing'
while the frame has not all come. A length over @cap@ is an error at
once, before its body comes.
-}
takeFrame :: Word32 -> ByteString -> Either FrameError (Maybe (Frame, ByteString))
takeFrame cap bytes
    | ByteString.length bytes < 4 = Right Nothing
    | size == 0 = Left ZeroLength
    | size > cap = Left (OverCap size cap)
    | ByteString.length afterLength < fromIntegral size = Right Nothing
    | otherwise = do
        number <- typeOf body
        Right (Just (Frame{frameNumber = number, frameBody = body}, rest))
  where
    (prefix, afterLength) = ByteString.splitAt 4 bytes
    size = ByteString.foldl' (\acc byte -> acc `shiftL` 8 .|. fromIntegral byte) 0 prefix
    (body, rest) = ByteString.splitAt (fromIntegral size) afterLength

-- | The type number at the start of a body.
typeOf :: ByteString -> Either FrameError Word32
typeOf body = case deserialiseFromBytes (runExceptT header) (Lazy.fromStrict body) of
    Left (DeserialiseFailure _ reason) -> Left (NotAFrame (Text.pack reason))
    Right (_, result) -> either (Left . NotAFrame) Right result
  where
    header :: Header s Word32
    header = do
        indefinite <- arrayOfTwo
        number <- typeNumber
        when indefinite secondItem
        pure number

-- | The frame's message, which must be of the type asked for.
frameMessage :: forall a. (Framed a) => Frame -> Either FrameError a
frameMessage Frame{frameNumber, frameBody}
    | frameNumber /= expected = Left (WrongType expected frameNumber)
    | otherwise = case deserialiseFromBytes (runExceptT body) (Lazy.fromStrict frameBody) of
        Left (DeserialiseFailure offset reason) -> Left (BadMessage (NotCbor offset (Text.pack reason)))
        Right (rest, decoded) -> case decoded of
            Left why -> Left (NotAFrame why)
            Right (Left err) -> Left (BadMessage err)
            Right (Right message)
                | Lazy.null rest -> Right message
                | otherwise -> Left (BadMessage (Trailing (Lazy.length rest)))
  where
    expected = frameType (Proxy @a)
    body :: Header s (Either DecodeError a)
    body = do
        indefinite <- arrayOfTwo
        _ <- typeNumber
        when indefinite secondItem
        message <- lift (runExceptT decodeWire)
        -- A message that does not decode may stop inside its map, where no
        -- break can be read.
        when (indefinite && isRight message) $ do
            ended <- lift decodeBreakOr
            unless ended (throwE "the array holds more than two items")
        pure message

-- | Reading a frame's header, which stops with why the body is not a frame.
type Header :: Type -> Type -> Type
type Header s = ExceptT Text (Decoder s)

-- | The start of an array of two items: whether it has no length.
arrayOfTwo :: Header s Bool
arrayOfTwo =
    lift decodeListLenOrIndef >>= \case
        Just 2 -> pure False
        Nothing -> pure True
        Just other -> throwE ("the body is an array of " <> Text.pack (show other) <> " items, not 2")

-- | In an array without a length, a second item must follow the type.
secondItem :: Header s ()
secondItem = do
    ended <- lift decodeBreakOr
    when ended (throwE "the array holds one item, not 2")

{- | A type number: an unsigned integer that fits 32 bits, in at most four
bytes, as the codecs read a 32-bit field.
-}
typeNumber :: Header s Word32
typeNumber =
    lift peekTokenType >>= \case
        TypeUInt -> lift decodeWord32
        TypeUInt64 -> throwE "the type number is written in eight bytes, where a 32-bit number takes at most four"
        other -> throwE ("the type number is a " <> Text.pack (show other) <> ", not an unsigned integer")
