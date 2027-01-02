{- | What the rest of the model builds on: the empty model, the three
writes of its windows and its outputs, and the reads that more than one
part of the model uses.

Every change of a window's tags or of what an output shows goes through
'putWindow', 'putOutput' or 'deleteWindow'. Each of them forgets what the
layout commands set on a tag that no longer exists (ADR 0042), so no
operation has to remember it. No public module shows the three writes.

The `Model` constructor and its windows and outputs fields live in
`WMonad.Core.Model.Base.Internal`, which only this module imports. This
module exports the type without its constructor, the other fields, and
'modelWindows' and 'modelOutputs' to read the two fenced fields. No other
module writes those two fields except through the three writes.
-}
module WMonad.Core.Model.Base (
    -- * Building and writing it
    Model (modelTags, modelLayouts, modelViewedAt, modelNow, modelGen),
    pointerAt,
    emptyModel,
    putWindow,
    putOutput,
    deleteWindow,
    onSpot,
    focusSpot,
    stampTime,
    stampPointer,
    reseed,

    -- * Reading it
    modelWindows,
    modelOutputs,
    windowsOn,
    tagWindows,
    tiledOn,
    focusOn,
    nextFocus,
    unfocusedAt,
    viewedOn,
    pointedOn,
    aboveAll,
) where

import Data.Foldable (toList)
import Data.List (sortOn)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (isJust)
import Data.Set qualified as Set
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout (Point)
import WMonad.Core.Model.Base.Internal (
    Model (Model, modelGen, modelLayouts, modelNow, modelPointer, modelStoredOutputs, modelStoredWindows, modelTags, modelViewedAt),
 )
import WMonad.Core.Model.Spot (Spot (spotFocusedAt))
import WMonad.Core.Model.Stored (
    Home (homeOutput, homeSpots),
    Output (outputViews),
    Placement (Placed),
    Window (Window, windowPlacement),
    WindowGroup (ByFocus, ByRank, ByTile),
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput))
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.PointedMap qualified as PointedMap
import WMonad.Core.Random (Seed (Seed), Stream (LayoutStream), streamGen)
import WMonad.Core.Time (Time (Time))

-- | The model before the session starts: no output, no tag and no window.
emptyModel :: Model
emptyModel =
    Model
        { modelStoredWindows = IndexedMap.empty
        , modelTags = Set.empty
        , modelStoredOutputs = Map.empty
        , modelLayouts = Map.empty
        , modelViewedAt = Map.empty
        , modelNow = Time 0
        , modelPointer = Nothing
        , modelGen = streamGen (Seed 0) LayoutStream
        }

-- | Store a window, new or changed.
putWindow :: WindowId -> Window -> Model -> Model
putWindow window known model = settleLayouts model{modelStoredWindows = IndexedMap.insert window known (modelStoredWindows model)}

-- | Store an output, new or changed.
putOutput :: OutputId -> Output -> Model -> Model
putOutput output known model = settleLayouts model{modelStoredOutputs = Map.insert output known (modelStoredOutputs model)}

-- | Take a window out. An unknown window changes nothing.
deleteWindow :: WindowId -> Model -> Model
deleteWindow window model = settleLayouts model{modelStoredWindows = IndexedMap.delete window (modelStoredWindows model)}

-- | Every window. Only a window says which tags it is on.
modelWindows :: Model -> IndexedMap.IndexedMap WindowId Window
modelWindows = modelStoredWindows

-- | The connected outputs. The one that got the focus last has it.
modelOutputs :: Model -> Map.Map OutputId Output
modelOutputs = modelStoredOutputs

{- | Forget what the layout commands set on the tags that no longer exist,
so a tag that is made again starts with the first layout and the
config's tiling.
-}
settleLayouts :: Model -> Model
settleLayouts model = model{modelLayouts = Map.filterWithKey (\tag _ -> isJust (windowsOn tag model)) (modelLayouts model)}

-- | The windows on a tag, master first. Nothing if the tag does not exist.
windowsOn :: TagId -> Model -> Maybe [WindowId]
windowsOn tag model
    | tagExists || not (null windows) = Just windows
    | otherwise = Nothing
  where
    windows = tagWindows tag model
    tagExists = tag `Set.member` modelTags model || tag `elem` viewedOn (tagOutput tag) model

-- | The windows on a tag, master first, and none for a tag that does not exist.
tagWindows :: TagId -> Model -> [WindowId]
tagWindows tag = map snd . IndexedMap.group (ByRank tag) . modelWindows

{- | The windows on a tag that its layout places, master first: its order
without the floating windows. None for a tag that does not exist.
-}
tiledOn :: TagId -> Model -> [WindowId]
tiledOn tag = map snd . IndexedMap.group (ByTile tag) . modelWindows

-- | The tags an output shows, the one with the lowest rank first.
viewedOn :: OutputId -> Model -> [TagId]
viewedOn output = maybe [] (map (TagId output . fst) . sortOn snd . toList . PointedMap.toList . outputViews) . Map.lookup output . modelOutputs

{- | The tag an output points at: the one of the tags it shows that holds
its focus. Nothing if the output is not connected.
-}
pointedOn :: OutputId -> Model -> Maybe TagId
pointedOn output = fmap (TagId output . fst . PointedMap.pointed . outputViews) . Map.lookup output . modelOutputs

-- | A sequence number above every one of these.
aboveAll :: (Foldable f) => f Integer -> Integer
aboveAll = foldl' (\highest n -> max highest (n + 1)) 0

{- | A sequence number above every window's on each tag of the tag's
output: the window that takes it has the tag's focus. So the numbers of
one output's tags tell which window had the focus last on any of them.
-}
nextFocus :: TagId -> Model -> Integer
nextFocus tag model = aboveAll (map snd (focusRanges (tagOutput tag) model))

{- | A sequence number below every window's on each tag of the tag's
output: a window that takes it had the focus before all of them.
-}
unfocusedAt :: TagId -> Model -> Integer
unfocusedAt tag model = maybe 0 (subtract 1 . minimum) (NonEmpty.nonEmpty (map fst (focusRanges (tagOutput tag) model)))

-- | The lowest and the highest focus number of each tag of the output that has a window.
focusRanges :: OutputId -> Model -> [(Integer, Integer)]
focusRanges output model =
    [ (low, high)
    | ByFocus tag <- Set.toList (IndexedMap.groups windows)
    , tagOutput tag == output
    , Just (low, _) <- [IndexedMap.groupMin (ByFocus tag) windows]
    , Just (high, _) <- [IndexedMap.groupMax (ByFocus tag) windows]
    ]
  where
    windows = modelWindows model

-- | Change a window's spot on a tag. A window that is not on the tag stays as it is.
onSpot :: WindowId -> TagId -> (Spot -> Spot) -> Model -> Model
onSpot window tag change model = case IndexedMap.lookup window (modelWindows model) of
    Just known@Window{windowPlacement = Placed home}
        | homeOutput home == tagOutput tag ->
            putWindow window known{windowPlacement = Placed home{homeSpots = NonEmptyMap.adjust change (tagName tag) (homeSpots home)}} model
    _ -> model

-- | Give a tag's focus to a window on it. A window that is not on the tag changes nothing.
focusSpot :: WindowId -> TagId -> Model -> Model
focusSpot window tag model = onSpot window tag (\spot -> spot{spotFocusedAt = nextFocus tag model}) model

-- | Record the time of the event the model handles now.
stampTime :: Time -> Model -> Model
stampTime now model = model{modelNow = now}

-- | Record where the pointer is, as the compositor said when the cycle started.
stampPointer :: Point -> Model -> Model
stampPointer at model = model{modelPointer = Just at}

-- | Where the pointer is, as the compositor last said, if it said.
pointerAt :: Model -> Maybe Point
pointerAt = modelPointer

-- | Start the model's random streams again from a seed.
reseed :: Seed -> Model -> Model
reseed seed model = model{modelGen = streamGen seed LayoutStream}

-- | The focused window of a tag.
focusOn :: TagId -> Model -> Maybe WindowId
focusOn tag = fmap snd . IndexedMap.groupMax (ByFocus tag) . modelWindows
