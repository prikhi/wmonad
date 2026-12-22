-- | Time as the compositor reports it. The model never reads a clock.
module WMonad.Core.Time (
    Time (..),
) where

import Data.Kind (Type)
import Data.Word (Word64)

-- | A point in time, in milliseconds, as the compositor reports it.
type Time :: Type
newtype Time = Time Word64
    deriving stock (Eq, Ord, Show)
