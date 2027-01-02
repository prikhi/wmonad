{- | A tag's layout and tiling: what the layout commands change on one
tag, and what a tag reads of them.

A tag stores only what a command changed (ADR 0042). A tag that no
command changed has the config's first layout and its 'Tiling'.
"WMonad.Core.Model" re-exports all of this.
-}
module WMonad.Core.Model.Layouts (
    TagLayoutError (..),
    stepTagLayout,
    firstTagLayout,
    resizeTagMaster,
    addTagMasters,
    layoutPlaceOn,
    layoutOn,
    placedLayoutOn,
    tilingOn,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isNothing, listToMaybe)
import Numeric.Natural (Natural)
import WMonad.Core.Layout (
    CountEdge,
    CountStep (CountStep, countStepBy, countStepFrom),
    Layout,
    RatioEdge,
    RatioStep (RatioStep, ratioStepBy, ratioStepFrom, ratioStepHeld),
    Resized (Resized),
    Tiling (Tiling, tilingMasters, tilingRatio),
    countEdgeStep,
    ratioEdgeStep,
 )
import WMonad.Core.Model.Base (Model (modelLayouts), windowsOn)
import WMonad.Core.Model.Step (Direction, Stepping, steppingPick, stepsFrom)
import WMonad.Core.Model.Stored (
    OwnRatio (OwnRatio, ownHeld, ownRatio),
    TagLayout (tagLayoutMasters, tagLayoutPlace, tagLayoutRatio),
    unchangedLayout,
 )
import WMonad.Core.Model.Tag (TagId)

-- | Why a tag's layout or tiling cannot change.
type TagLayoutError :: Type
newtype TagLayoutError
    = -- | The tag does not exist ('WMonad.Core.Model.tagIds').
      LayoutNoTag TagId
    deriving stock (Eq, Show)

{- | Step a tag's layout through the config's list from its place there,
as the 'Stepping' picks; every layout counts as having a window. A step
that the stepping refuses changes nothing. The tag's tiling, every other
tag and every window stay as they are.
-}
stepTagLayout :: Stepping -> Direction -> NonEmpty Layout -> TagId -> Model -> Either TagLayoutError Model
stepTagLayout stepping direction layouts tag model = onTagLayout tag step model
  where
    places = [0 .. fromIntegral (length layouts) - 1] :: [Natural]
    current = layoutPlaceOn tag model
    at = if current < fromIntegral (length layouts) then current else 0
    (before, after) = (filter (< at) places, filter (> at) places)
    step stored = maybe stored (\place -> stored{tagLayoutPlace = place}) (steppingPick stepping (stepsFrom direction (const True) before after))

{- | Give a tag the config's first layout. Its tiling, every other tag and
every window stay as they are.
-}
firstTagLayout :: TagId -> Model -> Either TagLayoutError Model
firstTagLayout tag = onTagLayout tag (\stored -> stored{tagLayoutPlace = 0})

{- | Step a tag's master ratio by an amount, as the 'RatioEdge' says, from
the tag's own ratio, or from the config's 'Tiling' when the tag has none.
A step that changes nothing leaves the tag on the config's ratio. The
tag's layout and master count, every other tag and every window stay as
they are.
-}
resizeTagMaster :: RatioEdge -> Rational -> Tiling -> TagId -> Model -> Either TagLayoutError Model
resizeTagMaster edge by config tag model = onTagLayout tag resize model
  where
    resize stored
        | Resized to kept == Resized from held = stored
        | otherwise = stored{tagLayoutRatio = Just OwnRatio{ownRatio = to, ownHeld = kept}}
      where
        from = tilingRatio (tilingOn config tag model)
        held = tagLayoutRatio stored >>= ownHeld
        Resized to kept = ratioEdgeStep edge RatioStep{ratioStepFrom = from, ratioStepBy = by, ratioStepHeld = held}

{- | Add to a tag's master count, as the 'CountEdge' says, from the tag's
own count, or from the config's 'Tiling' when the tag has none. A step
that changes nothing leaves the tag on the config's count. The tag's
layout and master ratio, every other tag and every window stay as they
are.
-}
addTagMasters :: CountEdge -> Int -> Tiling -> TagId -> Model -> Either TagLayoutError Model
addTagMasters edge by config tag model = onTagLayout tag add model
  where
    from = tilingMasters (tilingOn config tag model)
    to = countEdgeStep edge CountStep{countStepFrom = from, countStepBy = by}
    add stored
        | to == from = stored
        | otherwise = stored{tagLayoutMasters = Just to}

-- | Change what a tag holds of its layout, keeping no entry that says nothing a tag without one does not.
onTagLayout :: TagId -> (TagLayout -> TagLayout) -> Model -> Either TagLayoutError Model
onTagLayout tag change model
    | isNothing (windowsOn tag model) = Left (LayoutNoTag tag)
    | otherwise = Right model{modelLayouts = Map.alter (keep . change . fromMaybe unchangedLayout) tag (modelLayouts model)}
  where
    keep stored
        | stored == unchangedLayout = Nothing
        | otherwise = Just stored

{- | The place of a tag's layout in the config's list, from 0. A tag
starts at the first, and only the layout commands move it.
-}
layoutPlaceOn :: TagId -> Model -> Natural
layoutPlaceOn tag = maybe 0 tagLayoutPlace . Map.lookup tag . modelLayouts

{- | A tag's layout from the config's list, at the tag's place there. A
place past the end of the list, as a shorter list in a new config would
leave, gives the first layout.
-}
layoutOn :: NonEmpty Layout -> TagId -> Model -> Layout
layoutOn layouts tag = snd . placedLayoutOn layouts tag

{- | A tag's layout from the config's list, as 'layoutOn' gives it, with
its place there, from 0: the first layout's place for a place past the
end of the list.
-}
placedLayoutOn :: NonEmpty Layout -> TagId -> Model -> (Natural, Layout)
placedLayoutOn layouts tag model = fromMaybe (0, NonEmpty.head layouts) (listToMaybe (drop (fromIntegral place) (zip [0 ..] (toList layouts))))
  where
    place = layoutPlaceOn tag model

{- | A tag's tiling: the master ratio and the master count that a command
set on it, and the config's 'Tiling' for each that no command set.
-}
tilingOn :: Tiling -> TagId -> Model -> Tiling
tilingOn config tag model =
    Tiling
        { tilingRatio = maybe (tilingRatio config) ownRatio (stored >>= tagLayoutRatio)
        , tilingMasters = fromMaybe (tilingMasters config) (stored >>= tagLayoutMasters)
        }
  where
    stored = Map.lookup tag (modelLayouts model)
