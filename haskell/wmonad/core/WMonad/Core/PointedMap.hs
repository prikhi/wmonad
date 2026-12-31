{- | A map that always holds at least one key, one of which is pointed at.

The module exports no constructor. The pointed key is stored apart from
the others, so it is always a key of the map. 'delete' refuses to take
the pointed key, and 'point' points only at a key the map has, so no
function here can give an empty map or a pointer to a key it lacks.
Import it qualified:

> import WMonad.Core.PointedMap qualified as PointedMap
-}
module WMonad.Core.PointedMap (
    PointedMap,
    singleton,
    toList,
    pointed,
    lookup,
    insert,
    point,
    delete,
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Prelude (Eq ((==)), Maybe (Just, Nothing), Ord, Show, otherwise)

-- | A map from @k@ to @v@ with one key or more, one of them pointed at.
type PointedMap :: Type -> Type -> Type
data PointedMap k v
    = -- | The pointed key, its value, and the other keys, which never hold the pointed one.
      PointedMap !k !v !(Map k v)
    deriving stock (Eq, Show)

type role PointedMap nominal representational

-- | The map of one key, which is pointed at.
singleton :: k -> v -> PointedMap k v
singleton key value = PointedMap key value Map.empty

-- | Every key with its value, in the order of the keys.
toList :: (Ord k) => PointedMap k v -> NonEmpty (k, v)
toList (PointedMap key value rest) = case Map.toAscList (Map.insert key value rest) of
    first : later -> first :| later
    -- The map holds the pointed key, so its list is never empty.
    [] -> (key, value) :| []

-- | The pointed key and its value.
pointed :: PointedMap k v -> (k, v)
pointed (PointedMap key value _) = (key, value)

-- | The value of a key, if the map has it.
lookup :: (Ord k) => k -> PointedMap k v -> Maybe v
lookup key (PointedMap at value rest)
    | key == at = Just value
    | otherwise = Map.lookup key rest

-- | Add a key with its value, or replace the key's value. The pointer stays where it is.
insert :: (Ord k) => k -> v -> PointedMap k v -> PointedMap k v
insert key value (PointedMap at atValue rest)
    | key == at = PointedMap at value rest
    | otherwise = PointedMap at atValue (Map.insert key value rest)

-- | Point at another key of the map. Nothing if the map does not have the key.
point :: (Ord k) => k -> PointedMap k v -> Maybe (PointedMap k v)
point key whole@(PointedMap at atValue rest)
    | key == at = Just whole
    | otherwise = case Map.lookup key rest of
        Just value -> Just (PointedMap key value (Map.insert at atValue (Map.delete key rest)))
        Nothing -> Nothing

{- | Take a key away. Nothing if it is the pointed key: point at another key
first. A key the map does not have changes nothing.
-}
delete :: (Ord k) => k -> PointedMap k v -> Maybe (PointedMap k v)
delete key (PointedMap at atValue rest)
    | key == at = Nothing
    | otherwise = Just (PointedMap at atValue (Map.delete key rest))
