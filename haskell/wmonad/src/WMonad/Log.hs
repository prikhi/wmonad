{- | Logging from config and library code (@docs\/agents\/logging.md@).

Config code logs with 'logError', 'logWarn', 'logInfo', 'logDebug' and
'logTrace', under the target @user@, or with 'logWith' for a level, a
target of its own and named values:

> logWith Debug (target "user.layout") [Field "windows" (UIntValue 3)] "tiled"

Pure library code, such as a layout, logs the same way in 'LogW'. A record
is made only when the session's log filter lets its level through for its
target, so a message the filter holds back is never built.
-}
module WMonad.Log (
    -- * Logging
    logError,
    logWarn,
    logInfo,
    logDebug,
    logTrace,
    logWith,
    Logs,
    LogW,

    -- * Levels
    Level (..),

    -- * Targets
    Target,
    target,
    userTarget,
    targetText,
    parseTarget,
    TargetError (..),
    describeTargetError,

    -- * Named values
    Field (..),
    Value (..),
) where

import WMonad.Core.Log (
    Field (Field, fieldName, fieldValue),
    Level (Debug, Error, Info, Trace, Warn),
    LogW,
    Logs,
    Target,
    TargetError (BadByte, BadFirst, BadRoot, EmptySegment, EmptyTarget, TooLong),
    Value (FlagValue, IntValue, TextValue, UIntValue),
    describeTargetError,
    logDebug,
    logError,
    logInfo,
    logTrace,
    logWarn,
    logWith,
    parseTarget,
    target,
    targetText,
    userTarget,
 )
