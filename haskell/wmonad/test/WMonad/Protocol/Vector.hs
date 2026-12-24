{- | The shared test vectors' checks (ADR 0007): each message's vector
decodes, from the bytes a reader is given and from the expected bytes,
to the same value, which encodes to the expected bytes exactly.
"WMonad.Protocol.Vector.Generated" holds the table that @just gen@
writes from @protocol/vectors/@.
-}
module WMonad.Protocol.Vector (
    Valid (..),
    Invalid (..),
    check,
) where

import Data.ByteString qualified as ByteString
import Data.Kind (Type)
import Data.Proxy (Proxy)
import WMonad.Protocol.Wire (Wire, fromBytes, toBytes)
import WMonad.Test (unhex)
import WMonad.Test.Bytes (hex)

-- | One message's vector.
type Valid :: Type
data Valid = Valid
    { validPath :: String
    -- ^ Its file under @protocol/vectors/@, without @.cbor@.
    , validCheck :: Either String ()
    -- ^ Its check's verdict, for its message's type.
    }

-- | One invalid frame.
type Invalid :: Type
data Invalid = Invalid
    { invalidName :: String
    {- ^ How a reader must refuse it: @truncated@, @unknown-type@ or
    @over-cap@.
    -}
    , invalidBytes :: String
    -- ^ The bytes after the magic, as hex.
    }

{- | Whether the given bytes and the expected ones, both as hex, decode to
the same value of the proxy's type, which encodes to the expected bytes.
-}
check :: forall a. (Wire a, Eq a, Show a) => Proxy a -> String -> String -> Either String ()
check _ givenHex expectedHex = do
    let expected = unhex expectedHex
    fromGiven <- either (Left . ("the given bytes: " <>) . show) Right (fromBytes @a (unhex givenHex))
    fromExpected <- either (Left . ("the expected bytes: " <>) . show) Right (fromBytes @a expected)
    if fromGiven /= fromExpected
        then Left ("the given bytes decode to " <> show fromGiven <> ", the expected ones to " <> show fromExpected)
        else
            let again = toBytes fromExpected
             in if again == expected
                    then Right ()
                    else Left ("the value encodes to " <> hex again <> ", not the expected " <> hex expected <> " (" <> show (ByteString.length again) <> " bytes)")
