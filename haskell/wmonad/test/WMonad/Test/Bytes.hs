-- | Bytes written as hexadecimal, for tests that hold CBOR to known bytes.
module WMonad.Test.Bytes (
    hex,
    unhex,
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Word (Word8)
import Numeric (readHex)
import Text.Printf (printf)

-- | The bytes as lower-case hexadecimal, two digits a byte.
hex :: ByteString -> String
hex = concatMap (printf "%02x") . ByteString.unpack

{- | Hexadecimal as bytes, two digits a byte. A pair that is not two hex
digits, and a trailing odd digit, are dropped, so the bytes a test holds
then differ from the ones it means.
-}
unhex :: String -> ByteString
unhex = ByteString.pack . go
  where
    go :: String -> [Word8]
    go (high : low : rest) = case readHex [high, low] of
        [(byte, "")] -> byte : go rest
        _ -> go rest
    go _ = []
