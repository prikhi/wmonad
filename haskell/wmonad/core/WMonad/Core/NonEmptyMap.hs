{- | A map that always holds at least one key.

The module exports no constructor. 'delete' refuses to take the last key,
so no function here can give an empty map. Import it qualified:

> import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
-}
module WMonad.Core.NonEmptyMap (
    NonEmptyMap,
    singleton,
    toList,
    lookup,
    insert,
    adjust,
    delete,
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Prelude (Eq ((/=), (==)), Maybe (Just, Nothing), Ord (compare), Ordering (EQ, GT, LT), Show, otherwise)

-- | A map from @k@ to @v@ with one key or more.
type NonEmptyMap :: Type -> Type -> Type
data NonEmptyMap k v
    = -- | The least key, its value, and the later keys.
      NonEmptyMap !k !v !(Map k v)
    deriving stock (Eq, Show)

type role NonEmptyMap nominal representational

-- | The map of one key.
singleton :: k -> v -> NonEmptyMap k v
singleton key value = NonEmptyMap key value Map.empty

-- | Every key with its value, in the order of the keys.
toList :: NonEmptyMap k v -> NonEmpty (k, v)
toList (NonEmptyMap key value rest) = (key, value) :| Map.toAscList rest

-- | The value of a key, if the map has it.
lookup :: (Ord k) => k -> NonEmptyMap k v -> Maybe v
lookup key (NonEmptyMap first value rest)
    | key == first = Just value
    | otherwise = Map.lookup key rest

-- | Add a key with its value, or replace the key's value.
insert :: (Ord k) => k -> v -> NonEmptyMap k v -> NonEmptyMap k v
insert key value (NonEmptyMap first firstValue rest) = case compare key first of
    LT -> NonEmptyMap key value (Map.insert first firstValue rest)
    EQ -> NonEmptyMap key value rest
    GT -> NonEmptyMap first firstValue (Map.insert key value rest)

-- | Change the value of a key. A key the map does not have changes nothing.
adjust :: (Ord k) => (v -> v) -> k -> NonEmptyMap k v -> NonEmptyMap k v
adjust change key (NonEmptyMap first value rest)
    | key == first = NonEmptyMap first (change value) rest
    | otherwise = NonEmptyMap first value (Map.adjust change key rest)

-- | Take a key away. Nothing if it was the map's last key.
delete :: (Ord k) => k -> NonEmptyMap k v -> Maybe (NonEmptyMap k v)
delete key (NonEmptyMap first value rest)
    | key /= first = Just (NonEmptyMap first value (Map.delete key rest))
    | otherwise = case Map.minViewWithKey rest of
        Just ((next, nextValue), later) -> Just (NonEmptyMap next nextValue later)
        Nothing -> Nothing
