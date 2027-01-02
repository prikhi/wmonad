{- | Hexadecimal, in lower-case digits. Bytes take two digits a byte: how
the WM's check writes each of its diagnostics on a line of its own, and
how the front door reads them back. A code point takes at least four:
how the WM's stderr and the front door escape a character.
-}
module WMonad.Runtime.Hex (
    hex,
    paddedHex,
    parseHex,
    BadHex (NotHexPair, OddDigits),
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Kind (Type)
import Data.Word (Word8)
import Numeric (readHex, showHex)

-- | The bytes as lower-case hexadecimal, two digits a byte.
hex :: ByteString -> String
hex = concatMap (zeroPadded 2) . ByteString.unpack

-- | The hex of a number, zero-padded to at least four digits.
paddedHex :: (Integral a) => a -> String
paddedHex = zeroPadded 4

-- | The hex of a number, zero-padded to at least @width@ digits.
zeroPadded :: (Integral a) => Int -> a -> String
zeroPadded width n = replicate (width - length digits) '0' <> digits
  where
    digits = showHex n ""

-- | Why a text is not the hexadecimal of some bytes.
type BadHex :: Type
data BadHex
    = -- | A pair that is not two hexadecimal digits, and the whole text.
      NotHexPair String String
    | -- | A text with an odd count of digits.
      OddDigits String
    deriving stock (Eq, Show)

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
