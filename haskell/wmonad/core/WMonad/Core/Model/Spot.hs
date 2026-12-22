{- | A window's spot on a tag, and the spots of one window.

A spot holds what a window stores about one of its tags: where it sorts
there and when it last had the focus there. 'Spots' is never empty and
holds one spot for each tag name, so a window always has a tag and never
has one twice.
-}
module WMonad.Core.Model.Spot (
    Spot (..),
    Spots,
    oneSpot,
    spotsList,
    spotOn,
    insertSpot,
    adjustSpot,
    deleteSpot,
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import WMonad.Core.Model.Tag (TagName)

-- | What a window stores about one of its tags.
type Spot :: Type
data Spot = Spot
    { spotRank :: !Integer
    -- ^ Where the window sorts on the tag: the lowest rank is the master.
    , spotFocus :: !Integer
    -- ^ When the window last got the tag's focus: the highest has it.
    }
    deriving stock (Eq, Show)

-- | A window's spots, one for each of its tags on its home output.
type Spots :: Type
data Spots
    = -- | The first tag name, its spot, and the spots of the later names.
      Spots !TagName !Spot !(Map TagName Spot)
    deriving stock (Eq, Show)

-- | The spots of a window on one tag.
oneSpot :: TagName -> Spot -> Spots
oneSpot name spot = Spots name spot Map.empty

-- | Every tag name with its spot, in the order of the names.
spotsList :: Spots -> NonEmpty (TagName, Spot)
spotsList (Spots name spot rest) = (name, spot) :| Map.toAscList rest

-- | The spot on a tag, if the window is on it.
spotOn :: TagName -> Spots -> Maybe Spot
spotOn name (Spots first spot rest)
    | name == first = Just spot
    | otherwise = Map.lookup name rest

-- | Add a tag with its spot, or replace the tag's spot.
insertSpot :: TagName -> Spot -> Spots -> Spots
insertSpot name spot (Spots first firstSpot rest) = case compare name first of
    LT -> Spots name spot (Map.insert first firstSpot rest)
    EQ -> Spots name spot rest
    GT -> Spots first firstSpot (Map.insert name spot rest)

-- | Change the spot on a tag. A tag the window is not on changes nothing.
adjustSpot :: (Spot -> Spot) -> TagName -> Spots -> Spots
adjustSpot change name (Spots first spot rest)
    | name == first = Spots first (change spot) rest
    | otherwise = Spots first spot (Map.adjust change name rest)

-- | Take a tag away. Nothing if it was the window's last tag.
deleteSpot :: TagName -> Spots -> Maybe Spots
deleteSpot name (Spots first spot rest)
    | name /= first = Just (Spots first spot (Map.delete name rest))
    | otherwise = case Map.minViewWithKey rest of
        Just ((next, nextSpot), later) -> Just (Spots next nextSpot later)
        Nothing -> Nothing
