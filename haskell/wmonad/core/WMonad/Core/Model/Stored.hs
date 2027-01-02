{-# LANGUAGE TypeFamilies #-}

{- | How the model is stored, apart from the `Model` record itself.

`WMonad.Core.Model.Base.Internal` holds `Model`, and only
`WMonad.Core.Model.Base` may import it. No public module shows these
records.

"WMonad.Core.Model" builds and reads these values and keeps them valid.
The types leave no way to store a fact twice, so a value built by hand,
as a test builds one, is still a model the reads can answer for.
-}
module WMonad.Core.Model.Stored (
    Window (..),
    Placement (..),
    Home (..),
    FloatPlace (..),
    WindowGroup (..),
    Output (..),
    TagLayout (..),
    unchangedLayout,
    OwnRatio (..),
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.Maybe (isNothing)
import Numeric.Natural (Natural)
import WMonad.Core.IndexedMap (Indexed (Group, Sort, entries))
import WMonad.Core.Layout (MasterCount, MasterRatio, Rect)
import WMonad.Core.Model.Spot (Spot (spotFocusedAt, spotRank), Spots)
import WMonad.Core.Model.Tag (OutputId, TagId (TagId), TagName)
import WMonad.Core.Model.Window (WindowProps)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.PointedMap (PointedMap)
import WMonad.Core.Stacking (FloatRect)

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
    | {- | The window opened while no output showed a tag, or a restart
      found no output for it. It waits for one, with a sequence number
      that orders it among the waiting windows, the lowest opened first,
      and where it floats if it floated before the restart.
      -}
      Waiting !Integer !(Maybe FloatPlace)
    deriving stock (Eq, Show)

{- | Where a placed window is. A window's tags share one home output, so
the output is stored once.
-}
type Home :: Type
data Home = Home
    { homeOutput :: !OutputId
    -- ^ The home output of the window's tags.
    , homeSpots :: !Spots
    {- ^ The window's tags on that output, each with the window's spot there.
    A floating window keeps its spots, so it keeps its place in each tag's
    order and goes back to it when it sinks.
    -}
    , homeFloat :: !(Maybe FloatPlace)
    -- ^ Where the window floats, or nothing when its layout places it.
    }
    deriving stock (Eq, Show)

{- | Where a floating window is and how high it lies among the floats
(@docs\/architecture.md@, section 5.2). Floating is a state of the window,
so the place is stored once, whatever its tags.
-}
type FloatPlace :: Type
data FloatPlace = FloatPlace
    { floatRect :: !FloatRect
    {- ^ Where the window's middle is on its home output, as a part of the
    output's width and height, and the window's size. So the window keeps
    its middle at the same part of another output it moves to.
    -}
    , floatRaisedAt :: !Integer
    {- ^ When the window was last raised, as a sequence number and not a
    time: of all floats, of every output, the one with the highest lies on
    top.
    -}
    }
    deriving stock (Eq, Show)

-- | The groups the model's index keeps for its windows, three for each tag.
type WindowGroup :: Type
data WindowGroup
    = -- | A tag's windows, sorted by rank: its order, its floating windows included.
      ByRank !TagId
    | -- | A tag's windows, sorted by when each last got the focus: the last one has it.
      ByFocus !TagId
    | {- | A tag's windows that do not float, sorted by rank: the windows
      its layout places, in its order.
      -}
      ByTile !TagId
    deriving stock (Eq, Ord, Show)

{- | A placed window is in the first two groups of each of its tags, and in
the third too unless it floats. A waiting window is in none. So a
floating window gives the tiled group no rank, as ADR 0027 allows, and
keeps its rank in its tags' orders.
-}
instance Indexed Window where
    type Group Window = WindowGroup
    type Sort Window = Integer
    entries known = case windowPlacement known of
        Waiting _ _ -> []
        Placed home ->
            concat
                [ [(ByRank tag, spotRank spot), (ByFocus tag, spotFocusedAt spot)] <> [(ByTile tag, spotRank spot) | isNothing (homeFloat home)]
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
    , outputViews :: !(PointedMap TagName Integer)
    {- ^ The output's own tags that it shows, each with its rank: the tag
    with the lowest rank is shown first. The pointed tag holds the
    output's focus: its own focus is the output's focused window.
    -}
    }
    deriving stock (Eq, Show)

{- | What the layout commands changed on one tag. The layout is a place in
the config's list and not a layout, because a layout is a function and
the config holds it; a place past the end of the list reads as the first.
The tiling holds only what a command set: a tag with no ratio or count of
its own takes the config's, so a changed config reaches every tag that no
command changed.
-}
type TagLayout :: Type
data TagLayout = TagLayout
    { tagLayoutPlace :: !Natural
    -- ^ The place of the tag's layout in the config's list, from 0.
    , tagLayoutRatio :: !(Maybe OwnRatio)
    -- ^ The tag's own master ratio, if a command set one.
    , tagLayoutMasters :: !(Maybe MasterCount)
    -- ^ The tag's own master count, if a command set one.
    }
    deriving stock (Eq, Show)

-- | What a tag holds that no command changed: the first layout and the config's tiling.
unchangedLayout :: TagLayout
unchangedLayout = TagLayout{tagLayoutPlace = 0, tagLayoutRatio = Nothing, tagLayoutMasters = Nothing}

{- | A master ratio that a command set on a tag, with the ratio that the
command's edge choice keeps for the next step, if it kept one.
-}
type OwnRatio :: Type
data OwnRatio = OwnRatio
    { ownRatio :: !MasterRatio
    -- ^ The tag's master ratio.
    , ownHeld :: !(Maybe MasterRatio)
    -- ^ What the edge choice kept on the last step, such as the ratio from before a clamp.
    }
    deriving stock (Eq, Show)
