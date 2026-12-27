{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | The runtime's side of log records (@docs\/agents\/logging.md@).

A record comes from pure code with its message and fields unforced. Before
the runtime sends it, 'guardRecord' forces them. A message that throws then
becomes @\<log message threw\>@, a field that throws gets that text as its
value, and a warning record says so. A record never stops the event it
belongs to: the event's other effects stay. A record too big for a batch
is cut to fit by 'cutToFit'.
-}
module WMonad.Runtime.Log (
    guardRecord,
    messageThrew,
    cutToFit,
) where

import Control.Exception (AsyncException (StackOverflow), SomeAsyncException, SomeException, evaluate, fromException, throwIO, try)
import Data.ByteString qualified as ByteString
import Data.Char (ord)
import Data.Either (fromRight, isLeft)
import Data.Maybe (catMaybes)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Text.Encoding (encodeUtf8)
import WMonad.Core.Log (
    Field (Field, fieldName, fieldValue),
    Level (Warn),
    LogRecord (LogRecord, recordFields, recordLocation, recordMessage, recordTarget),
    Value (FlagValue, IntValue, TextValue, UIntValue),
    target,
    targetText,
 )

-- | What stands in for a message or a field value that threw.
messageThrew :: Text
messageThrew = "<log message threw>"

{- | The record with its message and fields forced, and a warning record if
any of them threw. An asynchronous exception, such as a timeout, is thrown
on, since it is not the record's fault; a stack overflow while forcing is.
-}
guardRecord :: LogRecord -> IO (LogRecord, Maybe LogRecord)
guardRecord record = do
    message <- forced (recordMessage record)
    fields <- forcedFields (recordFields record)
    let threw = ["message" | isLeft message] <> [fieldName field | (field, True) <- fields]
        guarded =
            record
                { recordMessage = fromRight messageThrew message
                , recordFields = map fst fields
                }
    pure (guarded, if null threw then Nothing else Just (warning guarded threw))
  where
    warning guarded threw =
        LogRecord
            Warn
            (target "wm.log")
            "a log record threw when it was forced; its text is replaced"
            [ Field "target" (TextValue (targetText (recordTarget guarded)))
            , Field "threw" (TextValue (Text.intercalate ", " threw))
            ]
            (recordLocation guarded)

{- | The fields, each forced, and whether it threw. A field whose value
throws keeps its name; one whose name throws is called @field@. A list
that throws partway keeps the fields before it, and a field @fields@
stands for the rest.
-}
forcedFields :: [Field] -> IO [(Field, Bool)]
forcedFields fields = do
    spine <- forced fields
    case spine of
        Left _ -> pure [(Field "fields" (TextValue messageThrew), True)]
        Right [] -> pure []
        Right (Field{fieldName, fieldValue} : rest) -> do
            name <- forced fieldName
            value <- forced (forceValue fieldValue)
            more <- forcedFields rest
            let field = Field (fromRight "field" name) (fromRight (TextValue messageThrew) value)
            pure ((field, isLeft name || isLeft value) : more)

-- | A value whose contents are fully evaluated.
forceValue :: Value -> Value
forceValue value = case value of
    TextValue text -> text `seq` value
    IntValue n -> n `seq` value
    UIntValue n -> n `seq` value
    FlagValue b -> b `seq` value

{- | The value evaluated to weak head normal form, or the exception that
evaluating it threw. 'Text' is strict, so its weak head normal form is
whole. An asynchronous exception is thrown on, except a stack overflow,
which the evaluation itself caused.
-}
forced :: a -> IO (Either SomeException a)
forced value = do
    result <- try (evaluate value)
    case result of
        Left err
            | Just StackOverflow <- fromException err -> pure (Left err)
            | Just (_ :: SomeAsyncException) <- fromException err -> throwIO err
        other -> pure other

{- | The record cut to fit in @budget@ bytes, as @size@ measures it. Its
texts are the message and the text field values. Each text longer than one
cap is cut to that cap, at a character boundary. The cap is the largest
that lets the record fit. So the longest texts are cut first, and a record
that fits comes back as it is.

A cut text gets a field with its length in UTF-8 bytes before the cut, as
the compositor marks a message it cuts. The message's mark is
@message_bytes@, and a field's is /name/@_bytes@. The result is 'Nothing'
when the record cannot fit with every text cut to nothing and marked.
-}
cutToFit :: (LogRecord -> Int) -> Int -> LogRecord -> Maybe LogRecord
cutToFit size budget record
    | fits longest = Just record
    | not (fits 0) = Nothing
    | otherwise = Just (cappedAt (search 0 longest))
  where
    longest = maximum (0 : map utf8Bytes (recordMessage record : [text | Field _ (TextValue text) <- recordFields record]))
    fits cap = size (cappedAt cap) <= budget
    -- The cap between @low@, which fits, and @high@, which does not.
    search low high
        | high - low <= 1 = low
        | fits middle = search middle high
        | otherwise = search low middle
      where
        middle = (low + high) `div` 2
    -- The record with each text cut to @cap@, and the marks after its own fields.
    cappedAt cap =
        let (message, messageMark) = capped cap "message" (recordMessage record)
            fields = map (capField cap) (recordFields record)
         in record
                { recordMessage = message
                , recordFields = map fst fields <> catMaybes (messageMark : map snd fields)
                }
    capField cap field = case field of
        Field name (TextValue full) -> let (text, mark) = capped cap name full in (Field name (TextValue text), mark)
        _ -> (field, Nothing)

{- | The text cut to @cap@ bytes, and the field that marks it as cut, named
for @name@; the text as it is, and no mark, when it fits.
-}
capped :: Int -> Text -> Text -> (Text, Maybe Field)
capped cap name text
    | bytes <= cap = (text, Nothing)
    | otherwise = (prefixWithin cap text, Just (Field (name <> "_bytes") (UIntValue (fromIntegral bytes))))
  where
    bytes = utf8Bytes text

-- | The longest start of the text whose UTF-8 form takes at most @limit@ bytes.
prefixWithin :: Int -> Text -> Text
prefixWithin limit text = Text.take (count 0 0 (Text.unpack text)) text
  where
    count :: Int -> Int -> String -> Int
    count chars used = \case
        c : rest | used + charBytes c <= limit -> count (chars + 1) (used + charBytes c) rest
        _ -> chars

-- | How many bytes a character takes in UTF-8.
charBytes :: Char -> Int
charBytes c
    | ord c < 0x80 = 1
    | ord c < 0x800 = 2
    | ord c < 0x10000 = 3
    | otherwise = 4

-- | How many bytes a text takes in UTF-8.
utf8Bytes :: Text -> Int
utf8Bytes = ByteString.length . encodeUtf8
