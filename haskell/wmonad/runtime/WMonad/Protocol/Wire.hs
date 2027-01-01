{- | The CBOR the generated codecs write and read (ADR 0007).

A message is a CBOR map whose keys are the schema's field numbers. A
reader skips keys it does not know, so a newer peer may add optional
fields. A oneof is a message of its own whose map holds exactly one key,
and an enum is an unsigned integer. A variant or enum value the schema
does not name is a decode error: the version the peers agree on in the
hello keeps a correct peer from sending one.

The generated modules under "WMonad.Protocol.Generated" give each type a
'Wire' instance. The rest of this module is what those instances call.
-}
module WMonad.Protocol.Wire (
    -- * Messages
    Wire (..),
    Framed (..),
    Since (..),
    Numbered (..),
    toBytes,
    fromBytes,

    -- * Errors
    DecodeError (..),
    Problem (..),

    -- * For the generated codecs
    Reader,
    mapHeader,
    field,
    optionalField,
    nonEmptyField,
    present,
    entries,
    set,
    required,
    orEmpty,
    skip,
    variant,
    union,
    enumValue,
    enumeration,
) where

import Codec.CBOR.Decoding (
    Decoder,
    TokenType (TypeBytesIndef, TypeFloat32, TypeFloat64, TypeNInt64, TypeStringIndef, TypeUInt64),
    decodeBool,
    decodeBreakOr,
    decodeBytes,
    decodeBytesIndef,
    decodeDouble,
    decodeInt32,
    decodeInt64,
    decodeListLenOrIndef,
    decodeMapLenOrIndef,
    decodeString,
    decodeStringIndef,
    decodeWord32,
    decodeWord64,
    peekTokenType,
 )
import Codec.CBOR.Decoding qualified as Decoding
import Codec.CBOR.Encoding (
    Encoding,
    encodeBool,
    encodeBytes,
    encodeDouble,
    encodeInt32,
    encodeInt64,
    encodeListLen,
    encodeMapLen,
    encodeString,
    encodeWord32,
    encodeWord64,
 )
import Codec.CBOR.Encoding qualified as Encoding
import Codec.CBOR.Read (DeserialiseFailure (DeserialiseFailure), deserialiseFromBytes)
import Codec.CBOR.Term (decodeTerm)
import Codec.CBOR.Write (toStrictByteString)
import Control.Monad (foldM, unless, void, when)
import Control.Monad.Trans.Class (lift)
import Control.Monad.Trans.Except (ExceptT, runExceptT, throwE)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.ByteString.Lazy qualified as Lazy
import Data.Int (Int32, Int64)
import Data.Kind (Constraint, Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust)
import Data.Proxy (Proxy)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32, Word64)

{- | A value the codecs write and read: a scalar, a list, a map, an enum or
a message.
-}
type Wire :: Type -> Constraint
class Wire a where
    -- | The value's CBOR.
    encodeWire :: a -> Encoding

    -- | Read one value.
    decodeWire :: Reader s a

{- | The minor version a union's variant, or an enum's value, arrived in.
A sender withholds a value whose 'since' is newer than the minor agreed
in the hello.
-}
type Since :: Type -> Constraint
class Since a where
    -- | The minor version the value's variant, or the enum value, arrived in.
    since :: a -> Word32

{- | An enum whose values each carry the number the schema gives them,
which the wire carries. A caller that shows a value, such as a
diagnostic's code, reads the number here.
-}
type Numbered :: Type -> Constraint
class Numbered a where
    -- | The value's number in the schema.
    number :: a -> Word32

{- | A message that travels alone in a frame, under its own type number
(ADR 0034).
-}
type Framed :: Type -> Constraint
class (Wire a) => Framed a where
    -- | The type number a frame that carries the message holds.
    frameType :: Proxy a -> Word32

-- | Reading CBOR, which stops at the first 'DecodeError'.
type Reader :: Type -> Type -> Type
type Reader s = ExceptT DecodeError (Decoder s)

-- | Why bytes could not be read as a message.
type DecodeError :: Type
data DecodeError
    = {- | The bytes are not the CBOR the schema asks for: a value of the
      wrong type, or bytes that end too soon. It holds the byte offset and
      what the CBOR reader said.
      -}
      NotCbor !Int64 !Text
    | -- | The message or enum it names breaks the schema's rules.
      Refused !Text !Problem
    | -- | A map holds one key twice.
      MapKeyTwice
    | -- | This many bytes follow the message.
      Trailing !Int64
    deriving stock (Eq, Show)

-- | How a message or an enum breaks the schema's rules.
type Problem :: Type
data Problem
    = -- | It lacks this field, with this key, which it requires.
      Missing !Text !Word32
    | -- | It holds this key twice.
      Duplicate !Word32
    | {- | A oneof's map holds this many keys, not one. A map without a
      length that holds more than one reports 2: reading stops at the
      second key.
      -}
      NotOneVariant !Int
    | {- | A oneof holds this variant, which the agreed protocol version
      does not have. A peer that keeps to that version never sends one.
      -}
      UnknownVariant !Word32
    | {- | An enum holds this value, which the agreed protocol version does
      not have. A peer that keeps to that version never sends one.
      -}
      UnknownValue !Word32
    deriving stock (Eq, Show)

-- | The bytes of one value.
toBytes :: (Wire a) => a -> ByteString
toBytes = toStrictByteString . encodeWire

-- | The one value in the bytes, which must hold nothing else.
fromBytes :: (Wire a) => ByteString -> Either DecodeError a
fromBytes bytes = case deserialiseFromBytes (runExceptT decodeWire) (Lazy.fromStrict bytes) of
    Left (DeserialiseFailure offset reason) -> Left (NotCbor offset (Text.pack reason))
    Right (rest, decoded)
        | Lazy.null rest -> decoded
        | otherwise -> decoded >> Left (Trailing (Lazy.length rest))

instance Wire Bool where
    encodeWire = encodeBool
    decodeWire = lift decodeBool

-- | A reader refuses the eight-byte form, as the Rust reader does.
instance Wire Word32 where
    encodeWire = encodeWord32
    decodeWire = narrow decodeWord32

instance Wire Word64 where
    encodeWire = encodeWord64
    decodeWire = lift decodeWord64

-- | A reader refuses the eight-byte form, as the Rust reader does.
instance Wire Int32 where
    encodeWire = encodeInt32
    decodeWire = narrow decodeInt32

instance Wire Int64 where
    encodeWire = encodeInt64
    decodeWire = lift decodeInt64

-- | Single precision, written and read only in four bytes, as on the Rust side.
instance Wire Float where
    encodeWire = Encoding.encodeFloat
    decodeWire = exactly TypeFloat32 "a single-precision float" Decoding.decodeFloat

-- | Double precision, written and read only in eight bytes, as on the Rust side.
instance Wire Double where
    encodeWire = encodeDouble
    decodeWire = exactly TypeFloat64 "a double-precision float" decodeDouble

-- | A reader takes a string without a length too, made of chunks that have one.
instance Wire Text where
    encodeWire = encodeString
    decodeWire = chunked TypeStringIndef decodeStringIndef decodeString Text.concat

-- | The schema's @bytes@: a CBOR byte string.
instance Wire ByteString where
    encodeWire = encodeBytes
    decodeWire = chunked TypeBytesIndef decodeBytesIndef decodeBytes ByteString.concat

-- | Read a 32-bit integer, refusing one written in eight bytes.
narrow :: Decoder s a -> Reader s a
narrow decode =
    lift $
        peekTokenType >>= \case
            TypeUInt64 -> fail "an integer in eight bytes where the schema asks for 32 bits"
            TypeNInt64 -> fail "an integer in eight bytes where the schema asks for 32 bits"
            _ -> decode

-- | Read a float written at exactly this precision, which the text names.
exactly :: TokenType -> String -> Decoder s a -> Reader s a
exactly token name decode =
    lift $
        peekTokenType >>= \found ->
            if found == token then decode else fail ("not " <> name)

{- | Read a string or byte string, which may come without a length as
chunks that have one, ended by a break.
-}
chunked :: TokenType -> Decoder s () -> Decoder s a -> ([a] -> a) -> Reader s a
chunked indefinite start chunk join =
    lift $
        peekTokenType >>= \found ->
            if found == indefinite then start >> join <$> chunks [] else chunk
  where
    chunks acc = do
        done <- decodeBreakOr
        if done then pure (reverse acc) else chunk >>= \piece -> chunks (piece : acc)

-- | A list, which may give its length or end with a break.
instance (Wire a) => Wire [a] where
    encodeWire items = encodeListLen (fromIntegral (length items)) <> foldMap encodeWire items
    decodeWire = do
        len <- lift decodeListLenOrIndef
        reverse <$> collect len [] (\acc -> (: acc) <$> decodeWire)

-- | A map, written in key order. A reader refuses a key given twice.
instance (Ord k, Wire k, Wire v) => Wire (Map k v) where
    encodeWire map' = mapHeader (Map.size map') <> Map.foldMapWithKey (\k v -> encodeWire k <> encodeWire v) map'
    decodeWire = do
        len <- lift decodeMapLenOrIndef
        collect len Map.empty mapEntry

-- | Read one entry of a map into it, refusing a key it already holds.
mapEntry :: (Ord k, Wire k, Wire v) => Map k v -> Reader s (Map k v)
mapEntry acc = do
    k <- decodeWire
    v <- decodeWire
    when (Map.member k acc) (throwE MapKeyTwice)
    pure (Map.insert k v acc)

{- | Run the step once for each item of a list or a map: this many times
for one that gives its length, or until the break for one that does not.
-}
collect :: Maybe Int -> acc -> (acc -> Reader s acc) -> Reader s acc
collect (Just len) start step = foldM (\acc _ -> step acc) start [1 .. len]
collect Nothing start step = go start
  where
    go acc = do
        done <- lift decodeBreakOr
        if done then pure acc else step acc >>= go

-- | Start a map of this many entries.
mapHeader :: Int -> Encoding
mapHeader = encodeMapLen . fromIntegral

-- | A field's key and value.
field :: (Wire a) => Word32 -> a -> Encoding
field key value = encodeWord32 key <> encodeWire value

-- | A field that may be absent: nothing when it is.
optionalField :: (Wire a) => Word32 -> Maybe a -> Encoding
optionalField key = maybe mempty (field key)

-- | A list or a map field: nothing when it is empty.
nonEmptyField :: (Foldable f, Wire (f a)) => Word32 -> f a -> Encoding
nonEmptyField key value
    | null value = mempty
    | otherwise = field key value

-- | 1 for a present optional field or a non-empty list or map, else 0.
present :: (Foldable f) => f a -> Int
present value = if null value then 0 else 1

{- | Read every entry of a message's map, handing each key to the step,
which reads the value or calls 'skip'. The map may give its length or end
with a break.
-}
entries :: slots -> (slots -> Word32 -> Reader s slots) -> Reader s slots
entries start step = do
    len <- lift decodeMapLenOrIndef
    collect len start (\acc -> lift decodeWord32 >>= step acc)

{- | Read a field's value into its slot, refusing a key seen before in the
message it names.
-}
set :: Text -> Word32 -> Maybe a -> Reader s a -> Reader s (Maybe a)
set message key slot reader
    | isJust slot = throwE (Refused message (Duplicate key))
    | otherwise = Just <$> reader

-- | A required field's value, or the error that the message lacks it.
required :: Text -> Text -> Word32 -> Maybe a -> Reader s a
required message name key = maybe (throwE (Refused message (Missing name key))) pure

-- | A list or map field's value, empty when its key was absent.
orEmpty :: (Monoid m) => Maybe m -> m
orEmpty = fromMaybe mempty

-- | Skip a value this build does not know.
skip :: Reader s ()
skip = lift (void decodeTerm)

-- | A oneof: a map of one key, the variant's.
variant :: (Wire a) => Word32 -> a -> Encoding
variant key value = mapHeader 1 <> field key value

{- | Read a oneof that the message names. The pick reads the value of the
variant with this key, or gives 'Nothing' for a key the schema does not
name.
-}
union :: Text -> (Word32 -> Maybe (Reader s a)) -> Reader s a
union message pick = do
    indefinite <-
        lift decodeMapLenOrIndef >>= \case
            Just 1 -> pure False
            Just found -> throwE (Refused message (NotOneVariant found))
            Nothing -> do
                done <- lift decodeBreakOr
                when done (throwE (Refused message (NotOneVariant 0)))
                pure True
    key <- lift decodeWord32
    value <- fromMaybe (throwE (Refused message (UnknownVariant key))) (pick key)
    when indefinite $ do
        done <- lift decodeBreakOr
        unless done (throwE (Refused message (NotOneVariant 2)))
    pure value

-- | An enum's value.
enumValue :: Word32 -> Encoding
enumValue = encodeWord32

{- | Read an enum that the text names. The pick gives the value with this
number, or 'Nothing' for a number the schema does not name.
-}
enumeration :: Text -> (Word32 -> Maybe a) -> Reader s a
enumeration name pick = do
    raw <- lift decodeWord32
    maybe (throwE (Refused name (UnknownValue raw))) pure (pick raw)
