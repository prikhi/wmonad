{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | The runtime's side of log records (@docs\/agents\/logging.md@).

A record comes from pure code with its message and fields unforced. Before
the runtime sends it, 'guardRecord' forces them. A message that throws then
becomes @\<log message threw\>@, a field that throws gets that text as its
value, and a warning record says so. A record never stops the event it
belongs to: the event's other effects stay.
-}
module WMonad.Runtime.Log (
    guardRecord,
    messageThrew,
) where

import Control.Exception (AsyncException (StackOverflow), SomeAsyncException, SomeException, evaluate, fromException, throwIO, try)
import Data.Either (fromRight, isLeft)
import Data.Text (Text)
import Data.Text qualified as Text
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
