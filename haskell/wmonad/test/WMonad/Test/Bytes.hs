-- | Bytes written as hexadecimal, for tests that hold CBOR to known bytes.
module WMonad.Test.Bytes (
    hex,
    parseHex,
    BadHex (NotHexPair, OddDigits),
    badHexMessage,
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Kind (Type)
import Data.Word (Word8)
import Numeric (readHex)
import Text.Printf (printf)

-- | The bytes as lower-case hexadecimal, two digits a byte.
hex :: ByteString -> String
hex = concatMap (printf "%02x") . ByteString.unpack

-- | Why a text is not the hexadecimal of some bytes.
type BadHex :: Type
data BadHex
    = -- | A pair that is not two hexadecimal digits, and the whole text.
      NotHexPair String String
    | -- | A text with an odd count of digits.
      OddDigits String
    deriving stock (Eq, Show)

-- | What a test's author reads when their hexadecimal is refused.
badHexMessage :: BadHex -> String
badHexMessage = \case
    NotHexPair pair text -> show pair <> " in " <> show text <> " is not two hexadecimal digits. Write each byte as two of 0-9 and a-f."
    OddDigits text -> show text <> " has " <> show (length text) <> " digits, an odd count. Write each byte as two digits."

{- | Hexadecimal as bytes, two digits a byte. A pair that is not two hex
digits is refused, and so is an odd count of digits.
-}
parseHex :: String -> Either BadHex ByteString
parseHex text = ByteString.pack <$> go text
  where
    go :: String -> Either BadHex [Word8]
    go (high : low : rest) = case readHex [high, low] of
        [(byte, "")] -> (byte :) <$> go rest
        _ -> Left (NotHexPair [high, low] text)
    go [_] = Left (OddDigits text)
    go [] = Right []
