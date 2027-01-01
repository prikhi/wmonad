{-# LANGUAGE OverloadedStrings #-}

{- HLINT ignore "Avoid lambda using `infix`" -}

{- | The log family, generated from protocol\/wmonad\/log\/v1\/log.proto.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Generated.Log (
    Level (..),
    Threshold (..),
    LogFilterSet (..),
    LogDirective (..),
    LogBatch (..),
    LogRecord (..),
    LogField (..),
    LogValue (..),
    LogLocation (..),
) where

import Data.Int (Int64)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word32, Word64)
import WMonad.Protocol.Wire qualified as Wire

-- | How severe a record is.
type Level :: Type
data Level
    = -- | Something failed, and the user loses a feature.
      LevelError
    | -- | Something failed, but wmonad recovered.
      LevelWarn
    | -- | A lifecycle event.
      LevelInfo
    | -- | One decision.
      LevelDebug
    | -- | One event or one frame.
      LevelTrace
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Level where
    number LevelError = 0
    number LevelWarn = 1
    number LevelInfo = 2
    number LevelDebug = 3
    number LevelTrace = 4

instance Wire.Since Level where
    since LevelError = 0
    since LevelWarn = 0
    since LevelInfo = 0
    since LevelDebug = 0
    since LevelTrace = 0

instance Wire.Wire Level where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Level" $ \case
        0 -> Just LevelError
        1 -> Just LevelWarn
        2 -> Just LevelInfo
        3 -> Just LevelDebug
        4 -> Just LevelTrace
        _ -> Nothing

-- | The most detailed level a filter lets through, or none at all.
type Threshold :: Type
data Threshold
    = -- | No record.
      ThresholdOff
    | -- | Errors only.
      ThresholdError
    | -- | Warnings and errors.
      ThresholdWarn
    | -- | Info and above.
      ThresholdInfo
    | -- | Debug and above.
      ThresholdDebug
    | -- | Every record.
      ThresholdTrace
    deriving stock (Eq, Ord, Show, Bounded, Enum)

instance Wire.Numbered Threshold where
    number ThresholdOff = 0
    number ThresholdError = 1
    number ThresholdWarn = 2
    number ThresholdInfo = 3
    number ThresholdDebug = 4
    number ThresholdTrace = 5

instance Wire.Since Threshold where
    since ThresholdOff = 0
    since ThresholdError = 0
    since ThresholdWarn = 0
    since ThresholdInfo = 0
    since ThresholdDebug = 0
    since ThresholdTrace = 0

instance Wire.Wire Threshold where
    encodeWire = Wire.enumValue . Wire.number
    decodeWire = Wire.enumeration "Threshold" $ \case
        0 -> Just ThresholdOff
        1 -> Just ThresholdError
        2 -> Just ThresholdWarn
        3 -> Just ThresholdInfo
        4 -> Just ThresholdDebug
        5 -> Just ThresholdTrace
        _ -> Nothing

{- | The WM\'s log filter, from the compositor after the hello and on every
change. The WM builds no record the filter holds back.
-}
type LogFilterSet :: Type
data LogFilterSet = LogFilterSet
    { logFilterSetFilterGeneration :: !Word64
    {- ^ The filter\'s generation, which each \`LogBatch\` names, so the
    compositor can tell records made under an older filter.
    -}
    , logFilterSetDefault :: !Threshold
    -- ^ The threshold of a target no directive names.
    , logFilterSetDirectives :: ![LogDirective]
    {- ^ The threshold of each dotted target, such as \`wm.layout\`, and of the
    targets below it, by whole segments. The most specific one wins, and
    of two for the same target, the later.
    -}
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogFilterSet where
    encodeWire value =
        Wire.mapHeader (2 + Wire.present (logFilterSetDirectives value))
            <> Wire.field 1 (logFilterSetFilterGeneration value)
            <> Wire.field 2 (logFilterSetDefault value)
            <> Wire.nonEmptyField 3 (logFilterSetDirectives value)
    decodeWire = do
        LogFilterSetSlots s1 s2 s3 <- Wire.entries (LogFilterSetSlots Nothing Nothing Nothing) $ \slots@(LogFilterSetSlots a1 a2 a3) key -> case key of
            1 -> (\value -> LogFilterSetSlots value a2 a3) <$> Wire.set "LogFilterSet" 1 a1 Wire.decodeWire
            2 -> (\value -> LogFilterSetSlots a1 value a3) <$> Wire.set "LogFilterSet" 2 a2 Wire.decodeWire
            3 -> LogFilterSetSlots a1 a2 <$> Wire.set "LogFilterSet" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "LogFilterSet" "filter_generation" 1 s1
        v2 <- Wire.required "LogFilterSet" "default" 2 s2
        pure LogFilterSet{logFilterSetFilterGeneration = v1, logFilterSetDefault = v2, logFilterSetDirectives = Wire.orEmpty s3}

-- | The fields of 'LogFilterSet' read so far, while its map is read.
type LogFilterSetSlots :: Type
data LogFilterSetSlots
    = LogFilterSetSlots
        !(Maybe Word64)
        !(Maybe Threshold)
        !(Maybe [LogDirective])

instance Wire.Framed LogFilterSet where
    frameType _ = 7

-- | One target\'s threshold in a filter.
type LogDirective :: Type
data LogDirective = LogDirective
    { logDirectiveTarget :: !Text
    {- ^ The dotted target, such as \`wm.layout\`, as \`docs\/agents\/logging.md\`
    (\"Targets\") shapes one: at most 64 bytes.
    -}
    , logDirectiveThreshold :: !Threshold
    -- ^ Its threshold.
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogDirective where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (logDirectiveTarget value)
            <> Wire.field 2 (logDirectiveThreshold value)
    decodeWire = do
        LogDirectiveSlots s1 s2 <- Wire.entries (LogDirectiveSlots Nothing Nothing) $ \slots@(LogDirectiveSlots a1 a2) key -> case key of
            1 -> (\value -> LogDirectiveSlots value a2) <$> Wire.set "LogDirective" 1 a1 Wire.decodeWire
            2 -> LogDirectiveSlots a1 <$> Wire.set "LogDirective" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "LogDirective" "target" 1 s1
        v2 <- Wire.required "LogDirective" "threshold" 2 s2
        pure LogDirective{logDirectiveTarget = v1, logDirectiveThreshold = v2}

-- | The fields of 'LogDirective' read so far, while its map is read.
type LogDirectiveSlots :: Type
data LogDirectiveSlots
    = LogDirectiveSlots
        !(Maybe Text)
        !(Maybe Threshold)

-- | The WM\'s log records since its last batch.
type LogBatch :: Type
data LogBatch = LogBatch
    { logBatchRecords :: ![LogRecord]
    -- ^ The records, oldest first.
    , logBatchDropped :: !Word64
    {- ^ How many records the WM dropped since its last batch, because its
    queue was full or a record was too big to send even cut.
    -}
    , logBatchFilterGeneration :: !Word64
    -- ^ The generation of the filter the records were made under.
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogBatch where
    encodeWire value =
        Wire.mapHeader (2 + Wire.present (logBatchRecords value))
            <> Wire.nonEmptyField 1 (logBatchRecords value)
            <> Wire.field 2 (logBatchDropped value)
            <> Wire.field 3 (logBatchFilterGeneration value)
    decodeWire = do
        LogBatchSlots s1 s2 s3 <- Wire.entries (LogBatchSlots Nothing Nothing Nothing) $ \slots@(LogBatchSlots a1 a2 a3) key -> case key of
            1 -> (\value -> LogBatchSlots value a2 a3) <$> Wire.set "LogBatch" 1 a1 Wire.decodeWire
            2 -> (\value -> LogBatchSlots a1 value a3) <$> Wire.set "LogBatch" 2 a2 Wire.decodeWire
            3 -> LogBatchSlots a1 a2 <$> Wire.set "LogBatch" 3 a3 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v2 <- Wire.required "LogBatch" "dropped" 2 s2
        v3 <- Wire.required "LogBatch" "filter_generation" 3 s3
        pure LogBatch{logBatchRecords = Wire.orEmpty s1, logBatchDropped = v2, logBatchFilterGeneration = v3}

-- | The fields of 'LogBatch' read so far, while its map is read.
type LogBatchSlots :: Type
data LogBatchSlots
    = LogBatchSlots
        !(Maybe [LogRecord])
        !(Maybe Word64)
        !(Maybe Word64)

instance Wire.Framed LogBatch where
    frameType _ = 8

{- | One log record the WM made. The compositor gives it its number, its
time, its process and the WM\'s generation.
-}
type LogRecord :: Type
data LogRecord = LogRecord
    { logRecordLevel :: !Level
    -- ^ How severe it is.
    , logRecordTarget :: !Text
    {- ^ Where it comes from: a dotted target under \`wm\` or \`user\`, as
    \`docs\/agents\/logging.md\` (\"Targets\") shapes one: at most 64 bytes.
    -}
    , logRecordMessage :: !Text
    -- ^ The message.
    , logRecordFields :: ![LogField]
    -- ^ Named values, in order.
    , logRecordEvent :: !(Maybe Word64)
    -- ^ The manage cycle it belongs to, by its \`seq\`, if any.
    , logRecordWindows :: ![Word64]
    -- ^ The windows it is about.
    , logRecordLocation :: !(Maybe LogLocation)
    -- ^ Where in the WM\'s source it was made, if known.
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogRecord where
    encodeWire value =
        Wire.mapHeader (3 + Wire.present (logRecordFields value) + Wire.present (logRecordEvent value) + Wire.present (logRecordWindows value) + Wire.present (logRecordLocation value))
            <> Wire.field 1 (logRecordLevel value)
            <> Wire.field 2 (logRecordTarget value)
            <> Wire.field 3 (logRecordMessage value)
            <> Wire.nonEmptyField 4 (logRecordFields value)
            <> Wire.optionalField 5 (logRecordEvent value)
            <> Wire.nonEmptyField 6 (logRecordWindows value)
            <> Wire.optionalField 7 (logRecordLocation value)
    decodeWire = do
        LogRecordSlots s1 s2 s3 s4 s5 s6 s7 <- Wire.entries (LogRecordSlots Nothing Nothing Nothing Nothing Nothing Nothing Nothing) $ \slots@(LogRecordSlots a1 a2 a3 a4 a5 a6 a7) key -> case key of
            1 -> (\value -> LogRecordSlots value a2 a3 a4 a5 a6 a7) <$> Wire.set "LogRecord" 1 a1 Wire.decodeWire
            2 -> (\value -> LogRecordSlots a1 value a3 a4 a5 a6 a7) <$> Wire.set "LogRecord" 2 a2 Wire.decodeWire
            3 -> (\value -> LogRecordSlots a1 a2 value a4 a5 a6 a7) <$> Wire.set "LogRecord" 3 a3 Wire.decodeWire
            4 -> (\value -> LogRecordSlots a1 a2 a3 value a5 a6 a7) <$> Wire.set "LogRecord" 4 a4 Wire.decodeWire
            5 -> (\value -> LogRecordSlots a1 a2 a3 a4 value a6 a7) <$> Wire.set "LogRecord" 5 a5 Wire.decodeWire
            6 -> (\value -> LogRecordSlots a1 a2 a3 a4 a5 value a7) <$> Wire.set "LogRecord" 6 a6 Wire.decodeWire
            7 -> LogRecordSlots a1 a2 a3 a4 a5 a6 <$> Wire.set "LogRecord" 7 a7 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "LogRecord" "level" 1 s1
        v2 <- Wire.required "LogRecord" "target" 2 s2
        v3 <- Wire.required "LogRecord" "message" 3 s3
        pure LogRecord{logRecordLevel = v1, logRecordTarget = v2, logRecordMessage = v3, logRecordFields = Wire.orEmpty s4, logRecordEvent = s5, logRecordWindows = Wire.orEmpty s6, logRecordLocation = s7}

-- | The fields of 'LogRecord' read so far, while its map is read.
type LogRecordSlots :: Type
data LogRecordSlots
    = LogRecordSlots
        !(Maybe Level)
        !(Maybe Text)
        !(Maybe Text)
        !(Maybe [LogField])
        !(Maybe Word64)
        !(Maybe [Word64])
        !(Maybe LogLocation)

-- | One named value of a record.
type LogField :: Type
data LogField = LogField
    { logFieldName :: !Text
    -- ^ The name.
    , logFieldValue :: !LogValue
    -- ^ The value.
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogField where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (logFieldName value)
            <> Wire.field 2 (logFieldValue value)
    decodeWire = do
        LogFieldSlots s1 s2 <- Wire.entries (LogFieldSlots Nothing Nothing) $ \slots@(LogFieldSlots a1 a2) key -> case key of
            1 -> (\value -> LogFieldSlots value a2) <$> Wire.set "LogField" 1 a1 Wire.decodeWire
            2 -> LogFieldSlots a1 <$> Wire.set "LogField" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "LogField" "name" 1 s1
        v2 <- Wire.required "LogField" "value" 2 s2
        pure LogField{logFieldName = v1, logFieldValue = v2}

-- | The fields of 'LogField' read so far, while its map is read.
type LogFieldSlots :: Type
data LogFieldSlots
    = LogFieldSlots
        !(Maybe Text)
        !(Maybe LogValue)

-- | A field\'s value.
type LogValue :: Type
data LogValue
    = -- | Text.
      LogValueText !Text
    | -- | A signed integer.
      LogValueInt !Int64
    | -- | An unsigned integer.
      LogValueUint !Word64
    | -- | A boolean.
      LogValueFlag !Bool
    deriving stock (Eq, Show)

instance Wire.Wire LogValue where
    encodeWire (LogValueText value) = Wire.variant 1 value
    encodeWire (LogValueInt value) = Wire.variant 2 value
    encodeWire (LogValueUint value) = Wire.variant 3 value
    encodeWire (LogValueFlag value) = Wire.variant 4 value
    decodeWire = Wire.union "LogValue" $ \case
        1 -> Just (LogValueText <$> Wire.decodeWire)
        2 -> Just (LogValueInt <$> Wire.decodeWire)
        3 -> Just (LogValueUint <$> Wire.decodeWire)
        4 -> Just (LogValueFlag <$> Wire.decodeWire)
        _ -> Nothing

instance Wire.Since LogValue where
    since (LogValueText _) = 0
    since (LogValueInt _) = 0
    since (LogValueUint _) = 0
    since (LogValueFlag _) = 0

-- | Where in the source a record was made.
type LogLocation :: Type
data LogLocation = LogLocation
    { logLocationFile :: !Text
    -- ^ The source file.
    , logLocationLine :: !Word32
    -- ^ The line in it.
    }
    deriving stock (Eq, Show)

instance Wire.Wire LogLocation where
    encodeWire value =
        Wire.mapHeader 2
            <> Wire.field 1 (logLocationFile value)
            <> Wire.field 2 (logLocationLine value)
    decodeWire = do
        LogLocationSlots s1 s2 <- Wire.entries (LogLocationSlots Nothing Nothing) $ \slots@(LogLocationSlots a1 a2) key -> case key of
            1 -> (\value -> LogLocationSlots value a2) <$> Wire.set "LogLocation" 1 a1 Wire.decodeWire
            2 -> LogLocationSlots a1 <$> Wire.set "LogLocation" 2 a2 Wire.decodeWire
            _ -> slots <$ Wire.skip
        v1 <- Wire.required "LogLocation" "file" 1 s1
        v2 <- Wire.required "LogLocation" "line" 2 s2
        pure LogLocation{logLocationFile = v1, logLocationLine = v2}

-- | The fields of 'LogLocation' read so far, while its map is read.
type LogLocationSlots :: Type
data LogLocationSlots
    = LogLocationSlots
        !(Maybe Text)
        !(Maybe Word32)
