{-# LANGUAGE TypeFamilies #-}

{- | A map that also keeps an index of its values.

Each value says which groups it belongs to and where it sorts in each. The
map then gives the keys of one group in sorted order without a pass over
every value.

The values are the only stored fact. The index is rebuilt from them by
'fromMap', and this module exports no constructor, so no other code can
make the index disagree with the values.
-}
module WMonad.Core.IndexedMap (
    -- * Values that can be indexed
    Indexed (..),

    -- * The map
    IndexedMap,
    empty,
    fromMap,
    toMap,
    lookup,
    insert,
    delete,

    -- * Reading the index
    group,
    groupMin,
    groupMax,
    groups,
) where

import Data.Kind (Constraint, Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Set (Set)
import Data.Set qualified as Set
import Prelude (Eq ((==)), Maybe (Just, Nothing), Ord ((>)), Show (showsPrec), foldr, maybe, showParen, showString, (.), (>>=))

-- | A value that an 'IndexedMap' can index.
type Indexed :: Type -> Constraint
class (Ord (Group v), Ord (Sort v)) => Indexed v where
    -- | What a value can belong to.
    type Group v :: Type

    -- | Where a value sorts within a group.
    type Sort v :: Type

    {- | The groups a value belongs to, each with its place there. A value
    that names one group twice, with two places, is in that group twice.
    -}
    entries :: v -> [(Group v, Sort v)]

{- | A map from @k@ to @v@ that knows the keys of each group, sorted by
their place in the group and then by key.
-}
type IndexedMap :: Type -> Type -> Type
data IndexedMap k v = IndexedMap
    { values :: !(Map k v)
    , index :: !(Map (Group v) (Set (Sort v, k)))
    }

type role IndexedMap nominal nominal

-- | Two maps are equal when their values are: the index follows from the values.
instance (Eq k, Eq v) => Eq (IndexedMap k v) where
    a == b = values a == values b

-- | Shown as the 'fromMap' call that builds it.
instance (Show k, Show v) => Show (IndexedMap k v) where
    showsPrec d m = showParen (d > 10) (showString "fromMap " . showsPrec 11 (values m))

-- | The map with no values.
empty :: IndexedMap k v
empty = IndexedMap Map.empty Map.empty

-- | The indexed map of these values. A decoder builds its map with this.
fromMap :: (Ord k, Indexed v) => Map k v -> IndexedMap k v
fromMap = Map.foldlWithKey' (\m k v -> insert k v m) empty
{-# INLINEABLE fromMap #-}

-- | The values, without the index.
toMap :: IndexedMap k v -> Map k v
toMap = values

-- | The value at a key.
lookup :: (Ord k) => k -> IndexedMap k v -> Maybe v
lookup k = Map.lookup k . values
{-# INLINEABLE lookup #-}

-- | Add a value, or replace the value at the key.
insert :: (Ord k, Indexed v) => k -> v -> IndexedMap k v -> IndexedMap k v
insert k v m =
    let cleared = delete k m
     in IndexedMap
            { values = Map.insert k v (values cleared)
            , index = foldr (\(g, s) -> Map.insertWith Set.union g (Set.singleton (s, k))) (index cleared) (entries v)
            }
{-# INLINEABLE insert #-}

-- | Remove the value at a key. A key with no value changes nothing.
delete :: (Ord k, Indexed v) => k -> IndexedMap k v -> IndexedMap k v
delete k m = case Map.lookup k (values m) of
    Nothing -> m
    Just v ->
        IndexedMap
            { values = Map.delete k (values m)
            , index = foldr (\(g, s) -> Map.update (nonEmptySet . Set.delete (s, k)) g) (index m) (entries v)
            }
{-# INLINEABLE delete #-}

nonEmptySet :: Set a -> Maybe (Set a)
nonEmptySet set = if Set.null set then Nothing else Just set

-- | The keys of a group with their places, the lowest place first.
group :: (Indexed v) => Group v -> IndexedMap k v -> [(Sort v, k)]
group g = maybe [] Set.toAscList . Map.lookup g . index
{-# INLINEABLE group #-}

-- | The key with the lowest place in a group.
groupMin :: (Indexed v) => Group v -> IndexedMap k v -> Maybe (Sort v, k)
groupMin g m = Map.lookup g (index m) >>= Set.lookupMin
{-# INLINEABLE groupMin #-}

-- | The key with the highest place in a group.
groupMax :: (Indexed v) => Group v -> IndexedMap k v -> Maybe (Sort v, k)
groupMax g m = Map.lookup g (index m) >>= Set.lookupMax
{-# INLINEABLE groupMax #-}

-- | The groups that hold a value.
groups :: IndexedMap k v -> Set (Group v)
groups = Map.keysSet . index
