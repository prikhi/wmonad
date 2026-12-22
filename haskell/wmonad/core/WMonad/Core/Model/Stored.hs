{-# LANGUAGE TypeFamilies #-}

{- | How the model is stored. No public module shows these records.

"WMonad.Core.Model" builds and reads these values and keeps them valid.
Code that builds one by hand, as a test does, must keep
'WMonad.Core.Model.validModel' empty itself.
-}
module WMonad.Core.Model.Stored (
    Model (..),
    Window (..),
    WindowGroup (..),
    Output (..),
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Set (Set)
import WMonad.Core.IndexedMap (Indexed (Group, Sort, entries), IndexedMap)
import WMonad.Core.Layout (Rect)
import WMonad.Core.Model.Spot (Spot (spotFocus, spotRank), Spots)
import WMonad.Core.Model.Tag (OutputId, TagId (TagId), TagName)
import WMonad.Core.Model.Window (WindowId, WindowProps)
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
    -- ^ The connected outputs.
    , modelFocus :: !(Maybe OutputId)
    -- ^ The output with the focus. It is set whenever an output is connected.
    , modelNow :: !Time
    -- ^ The time of the last event.
    , modelGen :: !Gen
    -- ^ The generator for layouts.
    }
    deriving stock (Show)

{- | What the model keeps for one window. A window's tags share one home
output, so the output is stored once.
-}
type Window :: Type
data Window = Window
    { windowProps :: !WindowProps
    -- ^ What the window's program reports.
    , windowOutput :: !OutputId
    -- ^ The home output of the window's tags.
    , windowSpots :: !Spots
    -- ^ The window's tags on that output, each with the window's spot there.
    }
    deriving stock (Eq, Show)

-- | The groups the model's index keeps for its windows, two for each tag.
type WindowGroup :: Type
data WindowGroup
    = -- | A tag's windows, sorted by rank: its order.
      ByRank !TagId
    | -- | A tag's windows, sorted by focus stamp: the last one has its focus.
      ByFocus !TagId
    deriving stock (Eq, Ord, Show)

-- | A window is in both groups of each of its tags.
instance Indexed Window where
    type Group Window = WindowGroup
    type Sort Window = Integer
    entries known =
        concat
            [ [(ByRank tag, spotRank spot), (ByFocus tag, spotFocus spot)]
            | (name, spot) <- toList (NonEmptyMap.toList (windowSpots known))
            , let tag = TagId (windowOutput known) name
            ]

-- | What the model keeps for one connected output.
type Output :: Type
data Output = Output
    { outputRect :: !Rect
    -- ^ The output's rectangle in physical pixels.
    , outputViews :: ![TagName]
    -- ^ The output's own tags that it shows, the one viewed first at the head.
    }
    deriving stock (Eq, Show)
