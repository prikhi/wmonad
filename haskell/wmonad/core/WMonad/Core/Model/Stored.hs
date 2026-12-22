{-# LANGUAGE TypeFamilies #-}

{- | How the model is stored. No public module shows these records.

"WMonad.Core.Model" builds and reads these values and keeps them valid.
The types leave no way to store a fact twice, so a value built by hand,
as a test builds one, is still a model the reads can answer for.
-}
module WMonad.Core.Model.Stored (
    Model (..),
    Window (..),
    Placement (..),
    Home (..),
    WindowGroup (..),
    Output (..),
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Set (Set)
import WMonad.Core.IndexedMap (Indexed (Group, Sort, entries), IndexedMap)
import WMonad.Core.Layout (Rect)
import WMonad.Core.Model.Spot (Spot (spotFocusedAt, spotRank), Spots)
import WMonad.Core.Model.Tag (OutputId, TagId (TagId), TagName)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.NonEmptyMap (NonEmptyMap)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.Random (Gen)
import WMonad.Core.Time (Time)

-- | The window manager's state.
type Model :: Type
data Model = Model
    { modelWindows :: !(IndexedMap WindowId Window)
    -- ^ Every window. Only a window says which tags it is on.
    , modelTags :: !(Set TagId)
    -- ^ The tags that exist even with no window on them. A tag may belong to an output that is not connected.
    , modelOutputs :: !(Map OutputId Output)
    -- ^ The connected outputs. The one that got the focus last has it.
    , modelViewedAt :: !(Map TagId Integer)
    {- ^ When each tag was last viewed, as a sequence number and not a
    time: the tag with the highest was viewed last. A tag that is gone may
    keep its number, which no read uses.
    -}
    , modelNow :: !Time
    -- ^ The time of the last event.
    , modelGen :: !Gen
    -- ^ The generator for layouts.
    }
    deriving stock (Show)

-- | What the model keeps for one window.
type Window :: Type
data Window = Window
    { windowProps :: !WindowProps
    -- ^ What the window's program reports.
    , windowPlacement :: !Placement
    -- ^ Where the window is, or that it waits for an output.
    }
    deriving stock (Eq, Show)

{- | Whether a window is on tags or waits for an output (ADR 0033). A
window cannot be both, so no read has to choose.
-}
type Placement :: Type
data Placement
    = -- | The window is on tags of one output.
      Placed !Home
    | {- | The window opened while no output showed a tag. It waits for
      one, with a sequence number that orders it among the waiting
      windows: the lowest opened first.
      -}
      Waiting !Integer
    deriving stock (Eq, Show)

{- | Where a placed window is. A window's tags share one home output, so
the output is stored once.
-}
type Home :: Type
data Home = Home
    { homeOutput :: !OutputId
    -- ^ The home output of the window's tags.
    , homeSpots :: !Spots
    -- ^ The window's tags on that output, each with the window's spot there.
    }
    deriving stock (Eq, Show)

-- | The groups the model's index keeps for its windows, two for each tag.
type WindowGroup :: Type
data WindowGroup
    = -- | A tag's windows, sorted by rank: its order.
      ByRank !TagId
    | -- | A tag's windows, sorted by when each last got the focus: the last one has it.
      ByFocus !TagId
    deriving stock (Eq, Ord, Show)

-- | A placed window is in both groups of each of its tags, and a waiting one in none.
instance Indexed Window where
    type Group Window = WindowGroup
    type Sort Window = Integer
    entries known = case windowPlacement known of
        Waiting _ -> []
        Placed home ->
            concat
                [ [(ByRank tag, spotRank spot), (ByFocus tag, spotFocusedAt spot)]
                | (name, spot) <- toList (NonEmptyMap.toList (homeSpots home))
                , let tag = TagId (homeOutput home) name
                ]

-- | What the model keeps for one connected output.
type Output :: Type
data Output = Output
    { outputRect :: !Rect
    -- ^ The output's rectangle in physical pixels.
    , outputFocusedAt :: !Integer
    {- ^ When the output last got the focus, as a sequence number and not
    a time: the connected output with the highest has the focus.
    -}
    , outputViews :: !(NonEmptyMap TagName Integer)
    {- ^ The output's own tags that it shows, each with its rank: the tag
    with the lowest rank is shown first.
    -}
    }
    deriving stock (Eq, Show)
