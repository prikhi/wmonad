{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}

{- | A map that also keeps an index of its values, for sketch D of issue
#43. A throwaway spike.

Each value says which groups it belongs to and where it sorts in each. The
map answers "which keys are in this group, in order" without a scan of
every value. The values are the only truth: the index is rebuilt from them
by 'fromMap', and no constructor leaves this module, so no other code can
make the index disagree with the values.
-}
module WMonad.Core.Sketch.IndexedMap (
    Indexed (..),
    IndexedMap,
    empty,
    fromMap,
    toMap,
    lookup,
    insert,
    delete,
    group,
    groupMax,
    groups,
) where

import Data.Kind (Constraint, Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Set (Set)
import Data.Set qualified as Set
import Prelude hiding (lookup)

-- | A value that an 'IndexedMap' can index.
type Indexed :: Type -> Constraint
class (Ord (Group v), Ord (Sort v)) => Indexed v where
    -- | What a value can belong to.
    type Group v :: Type

    -- | Where a value sorts within a group.
    type Sort v :: Type

    -- | The groups a value belongs to, each with its place there.
    entries :: v -> [(Group v, Sort v)]

-- | A map from @k@ to @v@, with the keys of each group in sorted order.
type IndexedMap :: Type -> Type -> Type
data IndexedMap k v = IndexedMap
    { values :: !(Map k v)
    , index :: !(Map (Group v) (Set (Sort v, k)))
    }

deriving stock instance (Eq k, Eq v, Eq (Group v), Eq (Sort v)) => Eq (IndexedMap k v)
deriving stock instance (Show k, Show v, Show (Group v), Show (Sort v)) => Show (IndexedMap k v)

-- | No values.
empty :: IndexedMap k v
empty = IndexedMap Map.empty Map.empty

{- | The indexed map of these values. A decoder calls this, and
@fromMap (toMap m) == m@ holds for every value.
-}
fromMap :: (Ord k, Indexed v) => Map k v -> IndexedMap k v
fromMap = Map.foldrWithKey insert empty

-- | The values.
toMap :: IndexedMap k v -> Map k v
toMap = values

-- | The value at a key.
lookup :: (Ord k) => k -> IndexedMap k v -> Maybe v
lookup k = Map.lookup k . values

-- | Add a value, or replace the one at the key.
insert :: (Ord k, Indexed v) => k -> v -> IndexedMap k v -> IndexedMap k v
insert k v m =
    let cleared = delete k m
     in IndexedMap
            { values = Map.insert k v (values cleared)
            , index = foldr (\(g, s) -> Map.insertWith Set.union g (Set.singleton (s, k))) (index cleared) (entries v)
            }

-- | Remove the value at a key.
delete :: (Ord k, Indexed v) => k -> IndexedMap k v -> IndexedMap k v
delete k m = case Map.lookup k (values m) of
    Nothing -> m
    Just v ->
        IndexedMap
            { values = Map.delete k (values m)
            , index = foldr (\(g, s) -> Map.update (nonEmpty . Set.delete (s, k)) g) (index m) (entries v)
            }
  where
    nonEmpty set = if Set.null set then Nothing else Just set

-- | The keys of a group, lowest sort first.
group :: (Indexed v) => Group v -> IndexedMap k v -> [(Sort v, k)]
group g = maybe [] Set.toAscList . Map.lookup g . index

-- | The key that sorts last in a group.
groupMax :: (Indexed v) => Group v -> IndexedMap k v -> Maybe (Sort v, k)
groupMax g m = Map.lookup g (index m) >>= Set.lookupMax

-- | The groups that have a value.
groups :: IndexedMap k v -> Set (Group v)
groups = Map.keysSet . index
