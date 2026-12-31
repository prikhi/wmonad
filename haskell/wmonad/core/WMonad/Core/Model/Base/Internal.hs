{-# LANGUAGE TypeFamilies #-}

{- | The `Model` record itself.

Only `WMonad.Core.Model.Base` may import this module. It builds a `Model`
with 'WMonad.Core.Model.Base.emptyModel' and changes its windows and its
outputs only through `putWindow`, `putOutput` and `deleteWindow`.
-}
module WMonad.Core.Model.Base.Internal (
    Model (Model, modelStoredWindows, modelTags, modelStoredOutputs, modelLayouts, modelViewedAt, modelNow, modelPointer, modelGen),
) where

import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Set (Set)
import WMonad.Core.IndexedMap (IndexedMap)
import WMonad.Core.Layout (Point)
import WMonad.Core.Model.Stored (Output, TagLayout, Window)
import WMonad.Core.Model.Tag (OutputId, TagId)
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Random (Gen)
import WMonad.Core.Time (Time)

-- | The window manager's state.
type Model :: Type
data Model = Model
    { modelStoredWindows :: !(IndexedMap WindowId Window)
    -- ^ Every window. Only a window says which tags it is on.
    , modelTags :: !(Set TagId)
    -- ^ The tags that exist even with no window on them. A tag may belong to an output that is not connected.
    , modelStoredOutputs :: !(Map OutputId Output)
    -- ^ The connected outputs. The one that got the focus last has it.
    , modelLayouts :: !(Map TagId TagLayout)
    {- ^ What the layout commands changed on each tag: its layout and its
    tiling. A tag that is not here has the config's first layout and the
    config's tiling, and so has a tag whose entry would say nothing else.
    -}
    , modelViewedAt :: !(Map TagId Integer)
    {- ^ When each tag was last viewed, as a sequence number and not a
    time: the tag with the highest was viewed last. A tag that is gone may
    keep its number, which no read uses.
    -}
    , modelNow :: !Time
    -- ^ The time of the last event.
    , modelPointer :: !(Maybe Point)
    {- ^ Where the pointer is, as the compositor said when the cycle started.
    No saved state holds it, since each cycle says it again.
    -}
    , modelGen :: !Gen
    -- ^ The generator for layouts.
    }
    deriving stock (Show)
