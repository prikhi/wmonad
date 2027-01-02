-- | Bytes written as hexadecimal, for tests that hold CBOR to known bytes.
module WMonad.Test.Bytes (
    hex,
    parseHex,
    BadHex (NotHexPair, OddDigits),
    badHexMessage,
) where

import WMonad.Runtime.Hex (BadHex (NotHexPair, OddDigits), hex, parseHex)

-- | What a test's author reads when their hexadecimal is refused.
badHexMessage :: BadHex -> String
badHexMessage = \case
    NotHexPair pair text -> show pair <> " in " <> show text <> " is not two hexadecimal digits. Write each byte as two of 0-9 and a-f."
    OddDigits text -> show text <> " has " <> show (length text) <> " digits, an odd count. Write each byte as two digits."
