{-# LANGUAGE TypeFamilies #-}

{- | The map that holds the model's windows: a map that also keeps an
index of its values. This module may change in any release, with no
deprecation first.

Import it qualified. Its names are those of "Data.Map":

> import WMonad.Unstable.IndexedMap qualified as IndexedMap
-}
module WMonad.Unstable.IndexedMap
    {-# WARNING in "x-wmonad-unstable" "WMonad.Unstable.IndexedMap may change in any release." #-} (
    module WMonad.Core.IndexedMap,
) where

import WMonad.Core.IndexedMap (
    Indexed (Group, Sort, entries),
    IndexedMap,
    delete,
    empty,
    fromMap,
    group,
    groupMax,
    groupMin,
    groups,
    insert,
    lookup,
    toMap,
 )
