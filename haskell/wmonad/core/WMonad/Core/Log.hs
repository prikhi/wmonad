{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RoleAnnotations #-}

{- | Log records, made by pure code (@docs\/agents\/logging.md@).

Code logs with 'logError', 'logWarn', 'logInfo', 'logDebug', 'logTrace'
and 'logWith' in any monad that 'Logs': the config's actions, and 'LogW',
a pure writer of records for library code such as layouts. A record is
built only when the log filter lets its level through for its target, so
a message the filter holds back is never forced, and logging never changes
what the code does.
-}
module WMonad.Core.Log (
    -- * Levels
    Level (..),
    Threshold (..),
    allows,

    -- * Targets
    Target,
    targetText,
    target,
    userTarget,
    parseTarget,
    TargetError (..),
    describeTargetError,

    -- * Records
    LogRecord (..),
    Field (..),
    Value (..),
    Location (..),
    locationOf,

    -- * Filters
    Filter (..),
    thresholdFor,

    -- * Logging
    Logs (..),
    logWith,
    logError,
    logWarn,
    logInfo,
    logDebug,
    logTrace,

    -- * A pure writer of records
    LogW,
    runLogW,
) where

import Control.Monad (when)
import Data.Char (isAsciiLower, isDigit)
import Data.Int (Int64)
import Data.Kind (Constraint, Type)
import Data.List (sortOn)
import Data.Ord (Down (Down))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32, Word64)
import GHC.Stack (CallStack, HasCallStack, SrcLoc (srcLocFile, srcLocStartLine), callStack, getCallStack, withFrozenCallStack)
import WMonad.Core.Log.Internal (Target (Target), maxTargetBytes, target, targetText)
import WMonad.Core.Model.Window (WindowId)

-- | How severe a record is, from the most severe to the most detailed.
type Level :: Type
data Level
    = -- | Something failed, and the user loses a feature.
      Error
    | -- | Something failed, but wmonad recovered.
      Warn
    | -- | A lifecycle event: a few lines a minute at most.
      Info
    | -- | One decision.
      Debug
    | -- | One event or one frame.
      Trace
    deriving stock (Eq, Ord, Show, Bounded, Enum)

-- | The most detailed level a filter lets through, or none.
type Threshold :: Type
data Threshold
    = -- | No record.
      Off
    | -- | Records of this level and every more severe one.
      Through !Level
    deriving stock (Eq, Show)

-- | Whether a threshold lets a record of the level through.
allows :: Threshold -> Level -> Bool
allows threshold level = case threshold of
    Off -> False
    Through most -> level <= most

-- | @user@: where config code logs when it names no target.
userTarget :: Target
userTarget = Target "user"

-- | Why a text is no target.
type TargetError :: Type
data TargetError
    = -- | The text is empty.
      EmptyTarget
    | -- | The first byte is not a lower-case letter.
      BadFirst
    | -- | A segment is empty: a dot starts, ends or doubles.
      EmptySegment
    | -- | A byte is not a lower-case letter, a digit, an underscore or a dot.
      BadByte !Char
    | -- | The text is over 64 bytes.
      TooLong
    | -- | The first segment is neither @wm@ nor @user@.
      BadRoot
    deriving stock (Eq, Show)

{- | The text as a target, by the rule 'target' checks at compile time,
which reads it byte by byte and names the first problem it meets.
-}
parseTarget :: Text -> Either TargetError Target
parseTarget text = grammar *> root
  where
    grammar = case Text.unpack text of
        [] -> Left EmptyTarget
        c : rest
            | isAsciiLower c -> inside (1 :: Int) rest
            | otherwise -> Left BadFirst
    inside n bytes = case bytes of
        [] -> Right ()
        _ | n >= maxTargetBytes -> Left TooLong
        '.' : rest -> start (n + 1) rest
        c : rest
            | inner c -> inside (n + 1) rest
            | otherwise -> Left (BadByte c)
    start n bytes = case bytes of
        [] -> Left EmptySegment
        '.' : _ -> Left EmptySegment
        _ | n >= maxTargetBytes -> Left TooLong
        c : rest
            | inner c -> inside (n + 1) rest
            | otherwise -> Left (BadByte c)
    inner c = isAsciiLower c || isDigit c || c == '_'
    root
        | Text.takeWhile (/= '.') text `elem` ["wm", "user"] = Right (Target text)
        | otherwise = Left BadRoot

{- | What is wrong, as the compile-time check says it: "it is empty",
"it is over 64 bytes" and so on.
-}
describeTargetError :: TargetError -> Text
describeTargetError err = case err of
    EmptyTarget -> "it is empty"
    BadFirst -> "it starts with a character other than a-z"
    EmptySegment -> "it has an empty segment"
    BadByte _ -> "it holds a character other than a-z, 0-9, _ and ."
    TooLong -> "it is over 64 bytes"
    BadRoot -> "it starts with neither wm nor user"

{- | One log record. Its message and fields stay unforced until something
reads them.
-}
type LogRecord :: Type
data LogRecord = LogRecord
    { recordLevel :: !Level
    -- ^ How severe it is.
    , recordTarget :: !Target
    -- ^ Where it comes from.
    , recordMessage :: Text
    -- ^ The message.
    , recordFields :: [Field]
    -- ^ Named values, in order.
    , recordLocation :: !(Maybe Location)
    -- ^ Where in the source it was made, if known.
    }
    deriving stock (Eq, Show)

-- | A named value of a record.
type Field :: Type
data Field = Field
    { fieldName :: Text
    -- ^ The name.
    , fieldValue :: Value
    -- ^ The value.
    }
    deriving stock (Eq, Show)

-- | A field's value.
type Value :: Type
data Value
    = -- | Text.
      TextValue Text
    | -- | A signed integer.
      IntValue Int64
    | -- | An unsigned integer.
      UIntValue Word64
    | -- | A boolean.
      FlagValue Bool
    | -- | A window, by its id.
      WindowValue WindowId
    deriving stock (Eq, Show)

-- | Where in the source a record was made.
type Location :: Type
data Location = Location
    { locationFile :: !Text
    -- ^ The source file.
    , locationLine :: !Word32
    -- ^ The line in it.
    }
    deriving stock (Eq, Show)

{- | Which records to make: a threshold for each target a directive names,
and a default for the rest. A directive names a dotted target as text, as
the compositor's filter sends it; one under another root, such as @comp@,
matches no record the WM makes.
-}
type Filter :: Type
data Filter = Filter
    { filterDefault :: !Threshold
    -- ^ The threshold of a target no directive names.
    , filterDirectives :: ![(Text, Threshold)]
    {- ^ The threshold of each target and of the targets below it, by whole
    segments. The most specific one wins, and of two for the same
    target, the later.
    -}
    }
    deriving stock (Eq, Show)

-- | The threshold of a target under a filter.
thresholdFor :: Filter -> Target -> Threshold
thresholdFor Filter{filterDefault, filterDirectives} (Target text) =
    case sortOn (Down . segmentCount . fst) (reverse (filter (covers . fst) filterDirectives)) of
        (_, threshold) : _ -> threshold
        [] -> filterDefault
  where
    covers directive = directive == text || (directive <> ".") `Text.isPrefixOf` text
    segmentCount = Text.count "."

-- | A monad that can make log records.
type Logs :: (Type -> Type) -> Constraint
class (Monad m) => Logs m where
    -- | The threshold the current filter gives a target.
    thresholdOf :: Target -> m Threshold

    -- | Keep a record the filter let through.
    emit :: LogRecord -> m ()

{- | Make a record of the level for the target, with the fields, if the
filter lets it through. The message and the fields are forced only then.
-}
logWith :: (HasCallStack, Logs m) => Level -> Target -> [Field] -> Text -> m ()
logWith level from fields message = do
    threshold <- thresholdOf from
    when (allows threshold level) $
        emit (LogRecord level from message fields (locationOf callStack))

{- | Where the call at the top of the stack was made: the call of 'logWith',
or of the function that froze the stack around it, such as 'logInfo'.
-}
locationOf :: CallStack -> Maybe Location
locationOf stack = case getCallStack stack of
    (_, loc) : _ -> Just (Location (Text.pack (srcLocFile loc)) (fromIntegral (srcLocStartLine loc)))
    [] -> Nothing

-- | An error record under @user@.
logError :: (HasCallStack, Logs m) => Text -> m ()
logError = withFrozenCallStack (logWith Error userTarget [])

-- | A warning record under @user@.
logWarn :: (HasCallStack, Logs m) => Text -> m ()
logWarn = withFrozenCallStack (logWith Warn userTarget [])

-- | An info record under @user@.
logInfo :: (HasCallStack, Logs m) => Text -> m ()
logInfo = withFrozenCallStack (logWith Info userTarget [])

-- | A debug record under @user@.
logDebug :: (HasCallStack, Logs m) => Text -> m ()
logDebug = withFrozenCallStack (logWith Debug userTarget [])

-- | A trace record under @user@.
logTrace :: (HasCallStack, Logs m) => Text -> m ()
logTrace = withFrozenCallStack (logWith Trace userTarget [])

-- | Pure code that makes log records under a filter.
type LogW :: Type -> Type

type role LogW representational
newtype LogW a = LogW (Filter -> ([LogRecord] -> [LogRecord], a))

instance Functor LogW where
    fmap f (LogW run) = LogW (fmap f . run)

instance Applicative LogW where
    pure x = LogW (const (id, x))
    LogW runF <*> LogW runX = LogW $ \logFilter ->
        let (before, f) = runF logFilter
            (after, x) = runX logFilter
         in (before . after, f x)

instance Monad LogW where
    LogW run >>= next = LogW $ \logFilter ->
        let (before, x) = run logFilter
            LogW runNext = next x
            (after, y) = runNext logFilter
         in (before . after, y)

instance Logs LogW where
    thresholdOf from = LogW (\logFilter -> (id, thresholdFor logFilter from))
    emit record = LogW (const ((record :), ()))

-- | Run pure code under a filter: its result, and its records in order.
runLogW :: Filter -> LogW a -> (a, [LogRecord])
runLogW logFilter (LogW run) = let (records, x) = run logFilter in (x, records [])
