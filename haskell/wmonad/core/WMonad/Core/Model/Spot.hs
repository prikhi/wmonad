{- | A window's spot on a tag, and the spots of one window.

A spot holds what a window stores about one of its tags: where it sorts
there and when it last had the focus there. 'Spots' is never empty and
holds one spot for each tag name, so a window always has a tag and never
has one twice.
-}
module WMonad.Core.Model.Spot (
    Spot (..),
    Spots,
) where

import Data.Kind (Type)
import WMonad.Core.Model.Tag (TagName)
import WMonad.Core.NonEmptyMap (NonEmptyMap)

-- | What a window stores about one of its tags.
type Spot :: Type
data Spot = Spot
    { spotRank :: !Integer
    -- ^ Where the window sorts on the tag: the lowest rank is the master.
    , spotFocusedAt :: !Integer
    {- ^ When the window last got the tag's focus, as a sequence number
    and not a time: the window with the highest has the focus.
    -}
    }
    deriving stock (Eq, Show)

-- | A window's spots, one for each of its tags on its home output.
type Spots :: Type
type Spots = NonEmptyMap TagName Spot
