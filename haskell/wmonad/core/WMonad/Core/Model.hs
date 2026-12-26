{-# LANGUAGE OverloadedStrings #-}

{- | The window manager's model: windows, tags and outputs.

A window has one or more tags, and each tag has its own window order
(ADR 0010). A tag belongs to an output (ADR 0025). Only a window stores
which tags it is on, and a tag's order and focus are read from its windows
(ADR 0027), and an output's focus and views are stored once too
(ADR 0028). The functions here are the only way to build or change a
'Model'.

An operation that the model refuses says why in an error type of its own.
An operation that brings a window to a tag takes an 'Arrival', which says
where the window lands in the tag's order and whether it takes the focus.
An operation that takes a window off a tag takes a 'Departure', which
says which window gets the tag's focus if the leaving window had it.
-}
module WMonad.Core.Model (
    -- * The model
    Model,
    emptyModel,

    -- * How a window comes to a tag
    Arriving (..),
    Place (..),
    atMaster,
    aboveFocus,
    belowFocus,
    atEnd,
    Arrival (..),
    defaultArrival,

    -- * Which tags a new window opens on
    NewWindow (..),
    Landing (..),
    landFirstViewed,
    landAllViewed,

    -- * How a window leaves a tag
    Leaving (..),
    Departure (..),
    focusNeighbor,
    focusRecent,

    -- * How an output connects
    NewOutput (..),
    OutputStart (..),
    startOnFirst,
    Connection (..),
    defaultConnection,

    -- * Changing it
    connectOutput,
    FocusOutputError (..),
    focusOutput,
    InsertError (..),
    insertWindow,
    OpenError (..),
    openWindow,
    placeWaiting,
    waitingWindows,
    removeWindow,
    ChangePropsError (..),
    changeProps,
    stampTime,
    reseed,

    -- * Changing a tag's focus
    FocusWindowError (..),
    focusWindow,

    -- * Moving a tag's focused window through its order
    MoveTo (..),
    Move (..),
    pushing,
    swapping,
    stopping,
    MoveFocusedError (..),
    moveDown,
    moveUp,
    pushDown,
    pushUp,
    swapDown,
    swapUp,

    -- * Changing a tag's layout and tiling
    TagLayoutError (..),
    stepTagLayout,
    firstTagLayout,
    resizeTagMaster,
    addTagMasters,

    -- * Changing what an output shows
    ViewError (..),
    viewTag,
    ViewToggleError (..),
    viewToggle,

    -- * Changing a window's tags
    MoveError (..),
    moveToTag,
    ToggleTagError (..),
    toggleTag,
    CloseHereError (..),
    CloseHere (..),
    closeHere,

    -- * Reading it
    windowIds,
    propsOf,
    tagsOf,
    tagIds,
    windowsOn,
    focusOn,
    focusHistoryOn,
    layoutPlaceOn,
    layoutOn,
    tilingOn,
    outputIds,
    rectOf,
    viewedOn,
    visibleOn,
    ViewedTag (..),
    ViewOrder (..),
    byShownOrder,
    byLastViewed,
    viewedIn,
    visibleIn,
    focusedOutput,

    -- * The order of the outputs
    OutputPlace (..),
    OutputOrder (..),
    byPosition,
    byLeftEdge,
    byListed,
    outputsInOrder,
    outputBeside,

    -- * Reading tags by number and by last view
    numberedTags,
    Direction (..),
    Steps (..),
    Stepping (..),
    stepWrapping,
    stepStopping,
    stepNonEmpty,
    tagBeside,
    previousTag,
    windowBeside,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (elemIndex, find, nub, sortBy, sortOn)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust, isNothing, listToMaybe, mapMaybe)
import Data.Ord (Down (Down), comparing)
import Data.Set qualified as Set
import Data.Text qualified as Text
import Numeric.Natural (Natural)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout (
    CountEdge (countEdgeStep),
    CountStep (CountStep, countStepBy, countStepFrom),
    Layout,
    RatioEdge (ratioEdgeStep),
    RatioStep (RatioStep, ratioStepBy, ratioStepFrom, ratioStepHeld),
    Rect (rectX, rectY),
    Resized (Resized),
    Tiling (Tiling, tilingMasters, tilingRatio),
 )
import WMonad.Core.Model.Spot (Spot (Spot, spotFocusedAt, spotRank))
import WMonad.Core.Model.Stored (
    Home (Home, homeOutput, homeSpots),
    Model (Model, modelGen, modelLayouts, modelNow, modelOutputs, modelTags, modelViewedAt, modelWindows),
    Output (Output, outputFocusedAt, outputRect, outputViews),
    OwnRatio (OwnRatio, ownHeld, ownRatio),
    Placement (Placed, Waiting),
    TagLayout (tagLayoutMasters, tagLayoutPlace, tagLayoutRatio),
    Window (Window, windowPlacement, windowProps),
    WindowGroup (ByFocus, ByRank),
    unchangedLayout,
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName, outputIdText)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.Random (Seed (Seed), Stream (LayoutStream), streamGen)
import WMonad.Core.Time (Time (Time))

-- | The model before the session starts: no output, no tag and no window.
emptyModel :: Model
emptyModel =
    Model
        { modelWindows = IndexedMap.empty
        , modelTags = Set.empty
        , modelOutputs = Map.empty
        , modelLayouts = Map.empty
        , modelViewedAt = Map.empty
        , modelNow = Time 0
        , modelGen = streamGen (Seed 0) LayoutStream
        }

{- | What an 'OutputStart' sees when an output connects for the first
time: the config's tag names and the output. A pick returns one of the
names, and its type lets it return no other.
-}
type NewOutput :: Type -> Type

type role NewOutput representational
data NewOutput t = NewOutput
    { newOutputTags :: NonEmpty t
    -- ^ The config's tag names, in the config's order.
    , newOutputId :: OutputId
    -- ^ The output that connects.
    }

{- | Which tag an output shows when it connects for the first time: a
named choice (ADR 0015).
-}
type OutputStart :: Type
data OutputStart = OutputStart
    { outputStartName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , outputStartPick :: forall t. NewOutput t -> t
    -- ^ The tag the output shows first.
    }

-- | An output start shows as its name.
instance Show OutputStart where
    showsPrec d start = showParen (d > 10) (showString "OutputStart " . showsPrec 11 (outputStartName start))

{- | The config's first tag, as xmonad gives a new screen the first
workspace it has free and the owner's awesome tags select @term@.
-}
startOnFirst :: OutputStart
startOnFirst = OutputStart{outputStartName = builtIn "first", outputStartPick = NonEmpty.head . newOutputTags}

-- | How an output connects for the first time.
type Connection :: Type
data Connection = Connection
    { connectionStart :: !OutputStart
    -- ^ The tag it shows first.
    , connectionFocus :: !Bool
    {- ^ Whether it takes the focus from the output that has it. The first
    output of all has the focus either way.
    -}
    }
    deriving stock (Show)

-- | The first tag, without the focus: what xmonad and awesome do.
defaultConnection :: Connection
defaultConnection = Connection{connectionStart = startOnFirst, connectionFocus = False}

{- | Connect an output, or change a connected output's rectangle. The
output gets a tag for each name it does not have yet. An output that
connects for the first time shows the tag that the 'Connection' picks,
which counts as viewing that tag, and takes the focus if the
'Connection' says so. An output that connects again keeps what it shows
and its focus.
-}
connectOutput :: Connection -> NonEmpty TagName -> OutputId -> Rect -> Model -> Model
connectOutput connection names output rect model = case Map.lookup output (modelOutputs model) of
    Just known -> withTags (putOutput output known{outputRect = rect} model)
    Nothing -> markViewed (TagId output start) (withTags (putOutput output new model))
  where
    start = outputStartPick (connectionStart connection) NewOutput{newOutputTags = NonEmpty.nub names, newOutputId = output}
    withTags changed = changed{modelTags = modelTags changed <> Set.fromList (map (TagId output) (toList names))}
    new = Output{outputRect = rect, outputFocusedAt = focusedAt, outputViews = NonEmptyMap.singleton start 0}
    others = map outputFocusedAt (Map.elems (modelOutputs model))
    focusedAt
        | connectionFocus connection = aboveAll others
        | otherwise = maybe 0 (subtract 1) (Set.lookupMin (Set.fromList others))

-- | Why an output cannot get the focus.
type FocusOutputError :: Type
newtype FocusOutputError
    = -- | The output is not connected.
      FocusNotConnected OutputId
    deriving stock (Eq, Show)

-- | Give an output the focus. What it shows does not change.
focusOutput :: OutputId -> Model -> Either FocusOutputError Model
focusOutput output model = case Map.lookup output (modelOutputs model) of
    Nothing -> Left (FocusNotConnected output)
    Just known -> Right (putOutput output known{outputFocusedAt = aboveAll (fmap outputFocusedAt (modelOutputs model))} model)

-- | Why a window cannot take a tag's focus.
type FocusWindowError :: Type
data FocusWindowError
    = -- | The tag does not exist ('tagIds').
      FocusNoTag TagId
    | -- | The window is not on the tag.
      FocusNotOnTag WindowId TagId
    deriving stock (Eq, Show)

{- | Give a tag's focus to one of its windows. The tag's order, the
window's other tags and every other tag stay as they are.
-}
focusWindow :: TagId -> WindowId -> Model -> Either FocusWindowError Model
focusWindow tag window model = case windowsOn tag model of
    Nothing -> Left (FocusNoTag tag)
    Just windows
        | window `notElem` windows -> Left (FocusNotOnTag window tag)
        | otherwise -> Right (onSpot window tag (\spot -> spot{spotFocusedAt = nextFocus tag model}) model)

-- | Why a tag's layout or tiling cannot change.
type TagLayoutError :: Type
newtype TagLayoutError
    = -- | The tag does not exist ('tagIds').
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

-- | Why a window cannot be put into the model.
type InsertError :: Type
newtype InsertError
    = -- | The model holds this window already.
      WindowExists WindowId
    deriving stock (Eq, Show)

{- | Put a new window on one tag. A tag exists while a window is on it, so
any tag will do.
-}
insertWindow :: Arrival -> WindowId -> WindowProps -> TagId -> Model -> Either InsertError Model
insertWindow arrival window props tag model = case IndexedMap.lookup window (modelWindows model) of
    Just _ -> Left (WindowExists window)
    Nothing ->
        let (spot, made) = arrive arrival props tag model
         in Right (putWindow window Window{windowProps = props, windowPlacement = Placed Home{homeOutput = tagOutput tag, homeSpots = NonEmptyMap.singleton (tagName tag) spot}} made)

-- | Why a new window cannot be opened.
type OpenError :: Type
newtype OpenError
    = -- | The model holds this window already.
      OpenWindowExists WindowId
    deriving stock (Eq, Show)

{- | Open a new window on the tags of the focused output that the
'Landing' picks, arriving on each as the 'Arrival' says. With no output
connected, the window waits for one (ADR 0033): 'placeWaiting' lands it
once one connects.
-}
openWindow :: Arrival -> Landing -> WindowId -> WindowProps -> Model -> Either OpenError Model
openWindow arrival landing window props model
    | isJust (IndexedMap.lookup window (modelWindows model)) = Left (OpenWindowExists window)
    | otherwise = Right (fromMaybe waiting (land arrival landing window props model))
  where
    waiting = putWindow window Window{windowProps = props, windowPlacement = Waiting (aboveAll (map fst (waitingInOrder model)))} model

{- | Land the waiting windows, the one that opened first first, as
'openWindow' lands a new window. With no output connected they wait on.
-}
placeWaiting :: Arrival -> Landing -> Model -> Model
placeWaiting arrival landing model = foldl' landOne model (waitingInOrder model)
  where
    landOne made (_, (window, props)) = fromMaybe made (land arrival landing window props made)

-- | The windows that wait for an output, the one that opened first first.
waitingWindows :: Model -> [WindowId]
waitingWindows = map (fst . snd) . waitingInOrder

-- | The waiting windows with their numbers and props, lowest number first.
waitingInOrder :: Model -> [(Integer, (WindowId, WindowProps))]
waitingInOrder model = sortOn fst [(n, (window, windowProps known)) | (window, known@Window{windowPlacement = Waiting n}) <- Map.toList (IndexedMap.toMap (modelWindows model))]

{- | Put a window on the tags of the focused output that the 'Landing'
picks, whatever the model held for it. Nothing when no output shows a
tag.
-}
land :: Arrival -> Landing -> WindowId -> WindowProps -> Model -> Maybe Model
land arrival landing window props model = do
    viewed <- focusedOutput model >>= NonEmpty.nonEmpty . (`viewedOn` model)
    let first :| rest = NonEmpty.nub (landingPick landing NewWindow{newWindowViewed = viewed, newWindowProps = props})
        cleared = deleteWindow window model
        (spot, made) = arrive arrival props first cleared
        home = Home{homeOutput = tagOutput first, homeSpots = NonEmptyMap.singleton (tagName first) spot}
    -- Each other picked tag is a viewed tag of the same output, and the window is not on it yet.
    pure (foldl' (\changed tag -> addSpot arrival tag window changed) (putWindow window Window{windowProps = props, windowPlacement = Placed home} made) rest)

{- | Put a placed window on one more tag of its home output, arriving
there as the 'Arrival' says. Any other window stays as it is.
-}
addSpot :: Arrival -> TagId -> WindowId -> Model -> Model
addSpot arrival tag window model = case IndexedMap.lookup window (modelWindows model) of
    Just known@Window{windowPlacement = Placed home} ->
        let (spot, made) = arrive arrival (windowProps known) tag model
         in putWindow window known{windowPlacement = Placed home{homeSpots = NonEmptyMap.insert (tagName tag) spot (homeSpots home)}} made
    _ -> model

-- | Why a window's props cannot change.
type ChangePropsError :: Type
newtype ChangePropsError
    = -- | The model holds no such window.
      ChangePropsUnknownWindow WindowId
    deriving stock (Eq, Show)

{- | Give a window the props its program reports now. Its tags, its place
on each and every focus stay as they are.
-}
changeProps :: WindowId -> WindowProps -> Model -> Either ChangePropsError Model
changeProps window props model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> Left (ChangePropsUnknownWindow window)
    Just known -> Right (putWindow window known{windowProps = props} model)

{- | Take a window out of the model, and so out of every tag, or out of
the waiting windows. Where it had a tag's focus, the 'Departure' says
which window gets it. An unknown window changes nothing.
-}
removeWindow :: Departure -> WindowId -> Model -> Model
removeWindow departure window model =
    let passed = foldr (passFocus departure window) model (maybe [] toList (tagsOf window model))
     in deleteWindow window passed

{- | What a 'Departure' sees when the focused window leaves a tag: the
windows that stay on it, at least one. A pick returns one of them, and
its type lets it return nothing else: it cannot make a @w@ of its own.
-}
type Leaving :: Type -> Type

type role Leaving representational
data Leaving w = Leaving
    { leavingBefore :: [w]
    -- ^ The staying windows before the leaving one in the tag's order, in that order.
    , leavingAfter :: [w]
    -- ^ The staying windows after the leaving one in the tag's order, in that order.
    , leavingRecent :: NonEmpty w
    -- ^ The staying windows, the one that had the focus most recently first.
    , leavingProps :: w -> WindowProps
    -- ^ What a staying window's program reports about it.
    }

{- | Which window gets a tag's focus when the window that has it leaves the
tag: a named choice (ADR 0015).
-}
type Departure :: Type
data Departure = Departure
    { departureName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , departurePick :: forall w. Leaving w -> w
    -- ^ The staying window that gets the focus.
    }

-- | A departure shows as its name.
instance Show Departure where
    showsPrec d departure = showParen (d > 10) (showString "Departure " . showsPrec 11 (departureName departure))

{- | The window after the leaving one in the tag's order, or else the one
just before it, as xmonad's @delete@ does.
-}
focusNeighbor :: Departure
focusNeighbor = Departure{departureName = builtIn "neighbor", departurePick = pick}
  where
    pick :: Leaving w -> w
    pick leaving = NonEmpty.head (NonEmpty.prependList (leavingAfter leaving <> reverse (leavingBefore leaving)) (leavingRecent leaving))

-- | The window that had the focus most recently before the leaving one, as awesome's history does.
focusRecent :: Departure
focusRecent = Departure{departureName = builtIn "recent", departurePick = NonEmpty.head . leavingRecent}

{- | What a 'Landing' sees when a window opens: the tags that the focused
output shows, at least one. A pick returns some of them, and its type
lets it return no other tag.
-}
type NewWindow :: Type -> Type

type role NewWindow representational
data NewWindow t = NewWindow
    { newWindowViewed :: NonEmpty t
    -- ^ The tags the focused output shows, in the order it shows them.
    , newWindowProps :: WindowProps
    -- ^ What the new window's program reports about it.
    }

{- | Which of the focused output's viewed tags a new window opens on, when
no rule names its tags: a named choice (ADR 0015). A tag picked twice
counts once.
-}
type Landing :: Type
data Landing = Landing
    { landingName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , landingPick :: forall t. NewWindow t -> NonEmpty t
    -- ^ The tags the window opens on.
    }

-- | A landing shows as its name.
instance Show Landing where
    showsPrec d landing = showParen (d > 10) (showString "Landing " . showsPrec 11 (landingName landing))

{- | The first tag the focused output shows. With one tag shown, that is
the one, as xmonad puts a new window on the current workspace.
-}
landFirstViewed :: Landing
landFirstViewed = Landing{landingName = builtIn "first viewed", landingPick = pure . NonEmpty.head . newWindowViewed}

-- | Every tag the focused output shows, as awesome puts a new client on its screen's selected tags.
landAllViewed :: Landing
landAllViewed = Landing{landingName = builtIn "all viewed", landingPick = newWindowViewed}

{- | Before a window leaves a tag whose focus it has, give the focus to the
staying window that the 'Departure' picks.
-}
passFocus :: Departure -> WindowId -> TagId -> Model -> Model
passFocus departure window tag model
    | focusOn tag model /= Just window = model
    | otherwise = case NonEmpty.nonEmpty (mapMaybe known (filter (/= window) (fromMaybe [] (focusHistoryOn tag model)))) of
        Nothing -> model
        Just recent ->
            let (before, after) = break ((== window) . fst) (mapMaybe known (tagWindows tag model))
                picked = departurePick departure Leaving{leavingBefore = before, leavingAfter = drop 1 after, leavingRecent = recent, leavingProps = snd}
             in onSpot (fst picked) tag (\spot -> spot{spotFocusedAt = nextFocus tag model}) model
  where
    known other = (other,) . windowProps <$> IndexedMap.lookup other (modelWindows model)

-- | A sequence number above every window's on the tag: the window that takes it has the tag's focus.
nextFocus :: TagId -> Model -> Integer
nextFocus tag = maybe 0 ((+ 1) . fst) . IndexedMap.groupMax (ByFocus tag) . modelWindows

-- | Change a window's spot on a tag. A window that is not on the tag stays as it is.
onSpot :: WindowId -> TagId -> (Spot -> Spot) -> Model -> Model
onSpot window tag change model = case IndexedMap.lookup window (modelWindows model) of
    Just known@Window{windowPlacement = Placed home}
        | homeOutput home == tagOutput tag ->
            putWindow window known{windowPlacement = Placed home{homeSpots = NonEmptyMap.adjust change (tagName tag) (homeSpots home)}} model
    _ -> model

{- | What a 'Place' sees when a window comes to a tag: the tag's windows in
its order, split at its focus, and what each window's program reports.
A pick returns one of the tag's windows or none, and its type lets it
return no other.
-}
type Arriving :: Type -> Type

type role Arriving representational
data Arriving w = Arriving
    { arrivingBefore :: [w]
    -- ^ The tag's windows before its focus, in order. All of them when the tag has no focus, which is when it has no window.
    , arrivingFocus :: Maybe w
    -- ^ The tag's focused window, if it has a window.
    , arrivingAfter :: [w]
    -- ^ The tag's windows after its focus, in order.
    , arrivingProps :: w -> WindowProps
    -- ^ What a window of the tag reports about itself.
    , arrivingWindow :: WindowProps
    -- ^ What the arriving window reports about itself.
    }

{- | Where a window lands in a tag's order when it comes to the tag: a
named choice (ADR 0015). Its pick names the window the arriving one
lands just before, or none, to land last.
-}
type Place :: Type
data Place = Place
    { placeName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , placePick :: forall w. Arriving w -> Maybe w
    -- ^ The window to land just before, or none for the end.
    }

-- | A place shows as its name.
instance Show Place where
    showsPrec d place = showParen (d > 10) (showString "Place " . showsPrec 11 (placeName place))

-- | First: the master place.
atMaster :: Place
atMaster = Place{placeName = builtIn "master", placePick = \arriving -> listToMaybe (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving)}

-- | Just before the tag's focused window, as xmonad places a window.
aboveFocus :: Place
aboveFocus = Place{placeName = builtIn "above focus", placePick = arrivingFocus}

-- | Just after the tag's focused window.
belowFocus :: Place
belowFocus = Place{placeName = builtIn "below focus", placePick = listToMaybe . arrivingAfter}

-- | Last, as awesome's @setslave@ places a window.
atEnd :: Place
atEnd = Place{placeName = builtIn "end", placePick = const Nothing}

-- | How a window comes to a tag.
type Arrival :: Type
data Arrival = Arrival
    { arrivalPlace :: !Place
    -- ^ Where the window lands in the tag's order.
    , arrivalFocus :: !Bool
    {- ^ Whether the window takes the tag's focus. The first window of a
    tag has the focus either way.
    -}
    }
    deriving stock (Show)

-- | The master place, with the tag's focus.
defaultArrival :: Arrival
defaultArrival = Arrival{arrivalPlace = atMaster, arrivalFocus = True}

{- | Make room on a tag for a window that is not on it. This gives the
window's spot there, and the model with the tag's other windows moved to
keep their order around it.
-}
arrive :: Arrival -> WindowProps -> TagId -> Model -> (Spot, Model)
arrive arrival props tag model = (Spot{spotRank = rank, spotFocusedAt = focusedAt}, made)
  where
    ranked = IndexedMap.group (ByRank tag) (modelWindows model)
    order = [(other, windowProps known) | (_, other) <- ranked, Just known <- [IndexedMap.lookup other (modelWindows model)]]
    (before, rest) = break ((== focusOn tag model) . Just . fst) order
    picked =
        placePick
            (arrivalPlace arrival)
            Arriving
                { arrivingBefore = before
                , arrivingFocus = listToMaybe rest
                , arrivingAfter = drop 1 rest
                , arrivingProps = snd
                , arrivingWindow = props
                }
    -- The arriving window lands just before the picked one, or last.
    index = maybe (length ranked) (\(other, _) -> length (takeWhile ((/= other) . snd) ranked)) picked
    (rank, made)
        | index == 0 = (maybe 0 (subtract 1 . fst) (listToMaybe ranked), model)
        | index == length ranked = (aboveAll (map fst ranked), model)
        | otherwise = (toInteger index, foldl' renumber model (zip [0 ..] ranked))
    -- Between two windows there may be no free rank, so the tag's windows take new ranks around the new one.
    renumber changed (place, (_, other)) = onSpot other tag (\spot -> spot{spotRank = if place < index then toInteger place else toInteger place + 1}) changed
    focusedAt
        | arrivalFocus arrival = nextFocus tag model
        | otherwise = maybe 0 (subtract 1 . fst) (IndexedMap.groupMin (ByFocus tag) (modelWindows model))

-- | A window's spot on a tag, if the window is on the tag.
spotOn :: TagId -> Window -> Maybe Spot
spotOn tag known = case windowPlacement known of
    Placed home | homeOutput home == tagOutput tag -> NonEmptyMap.lookup (tagName tag) (homeSpots home)
    _ -> Nothing

{- | Take a placed window off one of its tags, and pass the tag's focus on
first. Nothing if the tag is the window's last.
-}
leaveTag :: Departure -> TagId -> WindowId -> Window -> Home -> Model -> Maybe Model
leaveTag departure tag window known home model = do
    rest <- NonEmptyMap.delete (tagName tag) (homeSpots home)
    pure (putWindow window known{windowPlacement = Placed home{homeSpots = rest}} (passFocus departure window tag model))

{- | Forget what the layout commands set on the tags that no longer exist,
so a tag that is made again starts with the first layout and the
config's tiling.
-}
settleLayouts :: Model -> Model
settleLayouts model = model{modelLayouts = Map.filterWithKey (\tag _ -> isJust (windowsOn tag model)) (modelLayouts model)}

{- | The writes of the windows and the outputs. Every change of a window's
tags or of what an output shows goes through one of these three, so each
of them forgets what the layout commands set on a tag that no longer
exists, and no operation has to remember it.
-}
putWindow :: WindowId -> Window -> Model -> Model
putWindow window known model = settleLayouts model{modelWindows = IndexedMap.insert window known (modelWindows model)}

putOutput :: OutputId -> Output -> Model -> Model
putOutput output known model = settleLayouts model{modelOutputs = Map.insert output known (modelOutputs model)}

deleteWindow :: WindowId -> Model -> Model
deleteWindow window model = settleLayouts model{modelWindows = IndexedMap.delete window (modelWindows model)}

-- | A sequence number above every one of these.
aboveAll :: (Foldable f) => f Integer -> Integer
aboveAll = foldl' (\highest n -> max highest (n + 1)) 0

-- | Record that a tag is viewed now: its number goes above every other tag's.
markViewed :: TagId -> Model -> Model
markViewed tag model = model{modelViewedAt = Map.insert tag (aboveAll (modelViewedAt model)) (modelViewedAt model)}

-- | Why an output cannot view a tag.
type ViewError :: Type
newtype ViewError
    = -- | The tag's output is not connected.
      ViewNotConnected OutputId
    deriving stock (Eq, Show)

{- | Make a tag's output show this tag alone. A tag that did not exist
exists from now on, for as long as the output shows it. The focus of the
outputs does not move.
-}
viewTag :: TagId -> Model -> Either ViewError Model
viewTag tag model = case Map.lookup (tagOutput tag) (modelOutputs model) of
    Nothing -> Left (ViewNotConnected (tagOutput tag))
    Just known -> Right (markViewed tag (putOutput (tagOutput tag) known{outputViews = NonEmptyMap.singleton (tagName tag) 0} model))

-- | Why an output cannot start or stop showing a tag beside its others.
type ViewToggleError :: Type
data ViewToggleError
    = -- | The tag's output is not connected.
      ViewToggleNotConnected !OutputId
    | -- | The output shows this tag alone, and it must show a tag.
      ViewToggleLastView !TagId
    deriving stock (Eq, Show)

{- | Show a tag beside the tags its output shows, or stop showing it. A
tag that joins is shown last, so the order of the tags before it wins for
a window on several. The tag that an output shows alone stays.
-}
viewToggle :: TagId -> Model -> Either ViewToggleError Model
viewToggle tag model = case Map.lookup (tagOutput tag) (modelOutputs model) of
    Nothing -> Left (ViewToggleNotConnected (tagOutput tag))
    Just known -> case NonEmptyMap.lookup (tagName tag) (outputViews known) of
        Nothing -> Right (markViewed tag (showing known (NonEmptyMap.insert (tagName tag) (aboveAll (fmap snd (NonEmptyMap.toList (outputViews known)))) (outputViews known))))
        Just _ -> maybe (Left (ViewToggleLastView tag)) (Right . showing known) (NonEmptyMap.delete (tagName tag) (outputViews known))
  where
    showing known views = putOutput (tagOutput tag) known{outputViews = views} model

-- | Why a window cannot move to a tag.
type MoveError :: Type
data MoveError
    = -- | The model does not hold this window.
      MoveUnknownWindow !WindowId
    | -- | The tag's output is not connected, so no output could show the window there.
      MoveNotConnected !OutputId
    deriving stock (Eq, Show)

{- | Put a window on one tag alone. It leaves its other tags, and each tag
whose focus it had passes the focus on. The tag may be on another
connected output, and the window then changes its home output. A tag of
an output that is not connected is refused. A window that is on the tag
already keeps its place there, whatever its output.
-}
moveToTag :: Arrival -> Departure -> TagId -> WindowId -> Model -> Either MoveError Model
moveToTag arrival departure tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> Left (MoveUnknownWindow window)
    Just known
        | isNothing (spotOn tag known) && tagOutput tag `Map.notMember` modelOutputs model -> Left (MoveNotConnected (tagOutput tag))
        | otherwise ->
            let passed = foldr (passFocus departure window) model (filter (/= tag) (windowTagIds known))
                (spot, made) = maybe (arrive arrival (windowProps known) tag passed) (,passed) (spotOn tag known)
             in Right (putWindow window known{windowPlacement = Placed Home{homeOutput = tagOutput tag, homeSpots = NonEmptyMap.singleton (tagName tag) spot}} made)

-- | Why a tag cannot be added to a window or taken from it.
type ToggleTagError :: Type
data ToggleTagError
    = -- | The model does not hold this window.
      ToggleTagUnknownWindow !WindowId
    | -- | The window's tags are on this output, and the tag is on another.
      ToggleTagOtherOutput !WindowId !OutputId
    | -- | The tag is the window's last, and a window must have a tag.
      ToggleTagLastTag !WindowId !TagId
    | {- | The window waits for an output, so it has no home output whose
      tags it could take. A move gives it a place.
      -}
      ToggleTagWaiting !WindowId
    deriving stock (Eq, Show)

{- | Add a tag of the window's home output to the window, or take the tag
away. The window's place on its other tags does not change. A tag the
window leaves passes its focus on. The window's last tag stays.
-}
toggleTag :: Arrival -> Departure -> TagId -> WindowId -> Model -> Either ToggleTagError Model
toggleTag arrival departure tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> Left (ToggleTagUnknownWindow window)
    Just Window{windowPlacement = Waiting _} -> Left (ToggleTagWaiting window)
    Just known@Window{windowPlacement = Placed home}
        | homeOutput home /= tagOutput tag -> Left (ToggleTagOtherOutput window (homeOutput home))
        | otherwise -> case spotOn tag known of
            Nothing -> Right (addSpot arrival tag window model)
            Just _ -> maybe (Left (ToggleTagLastTag window tag)) Right (leaveTag departure tag window known home model)

-- | Why a window cannot be closed on a tag.
type CloseHereError :: Type
data CloseHereError
    = -- | The model does not hold this window.
      CloseHereUnknownWindow !WindowId
    | -- | The window is not on this tag.
      CloseHereNotOnTag !WindowId !TagId
    deriving stock (Eq, Show)

-- | What closing a window on one tag comes to.
type CloseHere :: Type
data CloseHere
    = -- | The window left the tag and stays open on its other tags, in this model.
      StaysOpen !Model
    | {- | The tag is the window's last, so the window itself must close.
      The model keeps the window until the compositor reports that it closed.
      -}
      ClosesWindow
    deriving stock (Show)

{- | Close a window on one tag only. A window with other tags leaves the
tag and stays open. A window on this tag alone must close.
-}
closeHere :: Departure -> TagId -> WindowId -> Model -> Either CloseHereError CloseHere
closeHere departure tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> Left (CloseHereUnknownWindow window)
    Just known -> case (spotOn tag known, windowPlacement known) of
        (Just _, Placed home) -> Right (maybe ClosesWindow StaysOpen (leaveTag departure tag window known home model))
        _ -> Left (CloseHereNotOnTag window tag)

-- | Record the time of the event the model handles now.
stampTime :: Time -> Model -> Model
stampTime now model = model{modelNow = now}

-- | Start the model's random streams again from a seed.
reseed :: Seed -> Model -> Model
reseed seed model = model{modelGen = streamGen seed LayoutStream}

-- | Every window, in the order of the ids.
windowIds :: Model -> [WindowId]
windowIds = Map.keys . IndexedMap.toMap . modelWindows

-- | What a window's program reports about it.
propsOf :: WindowId -> Model -> Maybe WindowProps
propsOf window = fmap windowProps . IndexedMap.lookup window . modelWindows

{- | A window's tags, in the order of their names. They share one home
output. Nothing for a window the model does not hold, or one that waits
for an output.
-}
tagsOf :: WindowId -> Model -> Maybe (NonEmpty TagId)
tagsOf window model = IndexedMap.lookup window (modelWindows model) >>= NonEmpty.nonEmpty . windowTagIds

{- | Every tag, in the order of the ids. A tag exists when an output got
it on connecting, when an output shows it, or when a window is on it.
-}
tagIds :: Model -> [TagId]
tagIds model =
    Set.toAscList $
        modelTags model
            <> Set.fromList [tag | ByRank tag <- Set.toList (IndexedMap.groups (modelWindows model))]
            <> Set.fromList (concatMap (`viewedOn` model) (outputIds model))

-- | The windows on a tag, master first. Nothing if the tag does not exist.
windowsOn :: TagId -> Model -> Maybe [WindowId]
windowsOn tag model
    | tagExists || not (null windows) = Just windows
    | otherwise = Nothing
  where
    windows = tagWindows tag model
    tagExists = tag `Set.member` modelTags model || tag `elem` viewedOn (tagOutput tag) model

-- | The focused window of a tag.
focusOn :: TagId -> Model -> Maybe WindowId
focusOn tag = fmap snd . IndexedMap.groupMax (ByFocus tag) . modelWindows

{- | A tag's windows, the one with the focus first and then each by when it
last had the focus, most recent first. Nothing if the tag does not exist.
-}
focusHistoryOn :: TagId -> Model -> Maybe [WindowId]
focusHistoryOn tag model = reverse (map snd (IndexedMap.group (ByFocus tag) (modelWindows model))) <$ windowsOn tag model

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
layoutOn layouts tag model = fromMaybe (NonEmpty.head layouts) (listToMaybe (drop (fromIntegral (layoutPlaceOn tag model)) (toList layouts)))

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

-- | The connected outputs, in the order of the ids.
outputIds :: Model -> [OutputId]
outputIds = Map.keys . modelOutputs

-- | An output and where it is, for an 'OutputOrder' to compare.
type OutputPlace :: Type
data OutputPlace = OutputPlace
    { placeOutput :: !OutputId
    -- ^ The output.
    , placeRect :: !Rect
    -- ^ Its rectangle in the layout of all outputs.
    }
    deriving stock (Eq, Show)

{- | The order of the outputs for the actions that step through them or
pick one by its place: a named choice (ADR 0015) that compares two
outputs.
-}
type OutputOrder :: Type
data OutputOrder = OutputOrder
    { outputOrderName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , outputOrderCompare :: OutputPlace -> OutputPlace -> Ordering
    -- ^ Which of two outputs comes first.
    , outputOrderPrimary :: !(Maybe OutputId)
    {- ^ The primary output, if the order names one: it takes the focus
    when it connects for the first time, whatever the config's connection
    says. A config's own order names its primary, or none. What a
    returning output gets is #91's.
    -}
    }

-- | An output order shows as its name.
instance Show OutputOrder where
    showsPrec d order = showParen (d > 10) (showString "OutputOrder " . showsPrec 11 (outputOrderName order))

{- | By where the outputs are: the top edge first, then the left edge, as
xmonad-contrib's @PhysicalScreens@ orders screens by default.
-}
byPosition :: OutputOrder
byPosition = OutputOrder{outputOrderName = builtIn "position", outputOrderPrimary = Nothing, outputOrderCompare = comparing (\place -> (rectY (placeRect place), rectX (placeRect place)))}

{- | By the left edge first, then the top edge, as xmonad-contrib's
@horizontalScreenOrderer@ does: a row of outputs of different heights
still goes from left to right.
-}
byLeftEdge :: OutputOrder
byLeftEdge = OutputOrder{outputOrderName = builtIn "left edge", outputOrderPrimary = Nothing, outputOrderCompare = comparing (\place -> (rectX (placeRect place), rectY (placeRect place)))}

{- | The listed outputs first, in the list's order, then the others by
position. The first listed output is the primary one. Its name holds
the list.
-}
byListed :: [OutputId] -> OutputOrder
byListed listed = OutputOrder{outputOrderName = builtIn (Text.unwords ("listed" : map outputIdText listed)), outputOrderPrimary = listToMaybe listed, outputOrderCompare = comparing rank <> outputOrderCompare byPosition}
  where
    -- An output not in the list ranks after every listed one.
    rank place = fromMaybe (length listed) (elemIndex (placeOutput place) listed)

{- | The connected outputs in the order's order. Outputs that the order
puts level keep the order of their ids.
-}
outputsInOrder :: OutputOrder -> Model -> [OutputId]
outputsInOrder order model = map placeOutput (sortBy (outputOrderCompare order) [OutputPlace{placeOutput = output, placeRect = outputRect known} | (output, known) <- Map.toList (modelOutputs model)])

{- | The output one step from this one in the order, as the 'Stepping'
picks, as a step between tags does. An output has a window when it shows
one. Nothing if the output is not connected, or if the stepping picks no
output; a step never lands on the output it starts from.
-}
outputBeside :: Stepping -> OutputOrder -> Direction -> OutputId -> Model -> Maybe OutputId
outputBeside stepping order direction output model = case break (== output) (outputsInOrder order model) of
    (_, []) -> Nothing
    (before, _ : after) -> steppingPick stepping (stepsFrom direction showsWindow before after)
  where
    showsWindow other = not (null (visibleOn other model))

-- | A connected output's rectangle.
rectOf :: OutputId -> Model -> Maybe Rect
rectOf output = fmap outputRect . Map.lookup output . modelOutputs

-- | The tags an output shows, the one with the lowest rank first.
viewedOn :: OutputId -> Model -> [TagId]
viewedOn output = maybe [] (map (TagId output . fst) . sortOn snd . toList . NonEmptyMap.toList . outputViews) . Map.lookup output . modelOutputs

{- | The windows an output shows, in the order of its viewed tags. A window
on two viewed tags appears once, at its place on the first of those tags.
-}
visibleOn :: OutputId -> Model -> [WindowId]
visibleOn = visibleIn byShownOrder

{- | One of an output's viewed tags, for a 'ViewOrder' to compare: where the
output shows it, and how recently it was viewed.
-}
type ViewedTag :: Type
data ViewedTag = ViewedTag
    { viewedTagId :: !TagId
    -- ^ The tag.
    , viewedShownAt :: !Int
    -- ^ Its place among the tags the output shows, from 0.
    , viewedRecency :: !Int
    -- ^ How many of the output's viewed tags were viewed since: 0 for the one viewed last.
    }
    deriving stock (Eq, Show)

{- | Whose order comes first when an output shows several tags, so whose
master is the output's master: a named choice (ADR 0015) that compares
two viewed tags. A window on several viewed tags shows once, at its place
on the first.
-}
type ViewOrder :: Type
data ViewOrder = ViewOrder
    { viewOrderName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , viewOrderCompare :: ViewedTag -> ViewedTag -> Ordering
    -- ^ Which of two viewed tags comes first.
    }

-- | A view order shows as its name.
instance Show ViewOrder where
    showsPrec d order = showParen (d > 10) (showString "ViewOrder " . showsPrec 11 (viewOrderName order))

-- | In the order the output shows the tags: a tag that joins comes last.
byShownOrder :: ViewOrder
byShownOrder = ViewOrder{viewOrderName = builtIn "shown order", viewOrderCompare = comparing viewedShownAt}

-- | The tag viewed last first: a tag that joins the view puts its windows first.
byLastViewed :: ViewOrder
byLastViewed = ViewOrder{viewOrderName = builtIn "last viewed", viewOrderCompare = comparing viewedRecency <> comparing viewedShownAt}

-- | The tags an output shows, in a 'ViewOrder'.
viewedIn :: ViewOrder -> OutputId -> Model -> [TagId]
viewedIn order output model = map viewedTagId (sortBy (viewOrderCompare order) (zipWith seen [0 ..] shown))
  where
    shown = viewedOn output model
    byRecency = map snd (sortOn (Down . fst) [(Map.findWithDefault 0 tag (modelViewedAt model), tag) | tag <- shown])
    seen place tag = ViewedTag{viewedTagId = tag, viewedShownAt = place, viewedRecency = fromMaybe 0 (elemIndex tag byRecency)}

-- | The windows an output shows, its viewed tags taken in a 'ViewOrder'.
visibleIn :: ViewOrder -> OutputId -> Model -> [WindowId]
visibleIn order output model = nub (concatMap (`tagWindows` model) (viewedIn order output model))

{- | The output with the focus: the connected output that got it last.
There is none only while no output is connected.
-}
focusedOutput :: Model -> Maybe OutputId
focusedOutput = fmap snd . Set.lookupMax . Set.fromList . map (\(output, connected) -> (outputFocusedAt connected, output)) . Map.toList . modelOutputs

{- | An output's tags in the order of their numbers, so that tag 1 is the
first. The names of the config's spec come first, in the spec's order.
A name the spec gives twice counts at its first place. A spec name is
listed whether its tag exists or not, because viewing it makes it exist.
The output's other tags follow, in the order of their names.
-}
numberedTags :: NonEmpty TagName -> OutputId -> Model -> NonEmpty TagId
numberedTags spec output model =
    fmap (TagId output) (NonEmpty.nub spec)
        `NonEmpty.appendList` [tag | tag <- tagIds model, tagOutput tag == output, tagName tag `notElem` spec]

-- | Which way to step through an ordered list.
type Direction :: Type
data Direction
    = -- | Toward the end.
      Forward
    | -- | Toward the start.
      Backward
    deriving stock (Eq, Show, Enum, Bounded)

{- | What a 'Stepping' sees when a step starts from a tag, an output or
a tag's focused window, and what a 'Move' sees of a tag's windows from the
focused one: the others, in the step's direction through their order. A
pick returns one of them or none, and its type lets it return no other,
nor the one the step starts from.
-}
type Steps :: Type -> Type

type role Steps representational
data Steps t = Steps
    { stepsAhead :: [t]
    -- ^ The ones past the start, nearest first, up to the end of the order.
    , stepsAround :: [t]
    -- ^ The ones reached by going on from the other end, nearest first, up to the start.
    , stepsHasWindows :: t -> Bool
    -- ^ Whether a window is on the tag, or shows on the output. True of every window.
    }

-- | Where a step between tags, outputs or a tag's windows lands: a named choice (ADR 0015). None means the step does not move.
type Stepping :: Type
data Stepping = Stepping
    { steppingName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , steppingPick :: forall t. Steps t -> Maybe t
    -- ^ The tag the step lands on, if any.
    }

{- | What a step in the direction sees from a start with @before@ the ones
before it in the order and @after@ the ones after it, and with what has a
window.
-}
stepsFrom :: Direction -> (t -> Bool) -> [t] -> [t] -> Steps t
stepsFrom direction hasWindows before after = case direction of
    Forward -> Steps{stepsAhead = after, stepsAround = before, stepsHasWindows = hasWindows}
    Backward -> Steps{stepsAhead = reverse before, stepsAround = reverse after, stepsHasWindows = hasWindows}

-- | A stepping shows as its name.
instance Show Stepping where
    showsPrec d stepping = showParen (d > 10) (showString "Stepping " . showsPrec 11 (steppingName stepping))

-- | The next one, and from the end on to the other end, visiting empty ones too, as xmonad's @moveTo@ and awesome's @viewnext@ step.
stepWrapping :: Stepping
stepWrapping = Stepping{steppingName = builtIn "wrapping", steppingPick = \steps -> listToMaybe (stepsAhead steps <> stepsAround steps)}

-- | The next one, and no step past the end.
stepStopping :: Stepping
stepStopping = Stepping{steppingName = builtIn "stopping", steppingPick = listToMaybe . stepsAhead}

-- | The next one that has a window, wrapping around, as xmonad-contrib's @NonEmptyWS@ steps.
stepNonEmpty :: Stepping
stepNonEmpty = Stepping{steppingName = builtIn "non-empty", steppingPick = \steps -> find (stepsHasWindows steps) (stepsAhead steps <> stepsAround steps)}

{- | The tag one step from the tag an output shows first, in the order of
'numberedTags', as the 'Stepping' picks. Nothing if the output is not
connected, or if the stepping picks no tag. A step never lands on the
tag it starts from: viewing that tag would make the output show it
alone.
-}
tagBeside :: Stepping -> Direction -> NonEmpty TagName -> OutputId -> Model -> Maybe TagId
tagBeside stepping direction spec output model = do
    shown <- listToMaybe (viewedOn output model)
    let tags = toList (numberedTags spec output model)
        (before, after) = drop 1 <$> break (== shown) tags
    steppingPick stepping (stepsFrom direction hasWindows before after)
  where
    hasWindows tag = maybe False (not . null) (windowsOn tag model)

{- | The window one step from a tag's focus in the tag's order, master
first, as the 'Stepping' picks; every window counts as having a window.
Nothing if the tag has no window, and so no focus, or if the stepping
picks no window. A step never lands on the focused window.
-}
windowBeside :: Stepping -> Direction -> TagId -> Model -> Maybe WindowId
windowBeside stepping direction tag model = do
    focused <- focusOn tag model
    let (before, after) = drop 1 <$> break (== focused) (tagWindows tag model)
    steppingPick stepping (stepsFrom direction (const True) before after)

{- | Where a tag's focused window goes when it moves through the tag's
order, as a 'Move' picks.
-}
type MoveTo :: Type -> Type

type role MoveTo representational
data MoveTo w
    = {- | Leave its place and land next to this window, on the side the
      move comes from: just before it in the tag's order when the move goes
      forward, just after it when the move goes back.
      -}
      LandBefore w
    | -- | Trade places with this window.
      TradeWith w
    | -- | Stay where it is.
      Stay
    deriving stock (Eq, Show)

{- | How a tag's focused window moves one place through the tag's order:
a named choice (ADR 0015), which a binding passes to 'moveDown' or
'moveUp'. Its pick sees the tag's other windows from the focused one, in
the move's direction ('Steps'), and its type lets it name only those.
'Stay' is how a move stops at the end of the order.
-}
type Move :: Type
data Move = Move
    { moveName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , movePick :: forall w. Steps w -> MoveTo w
    -- ^ Where the focused window goes.
    }

-- | A move shows as its name.
instance Show Move where
    showsPrec d move = showParen (d > 10) (showString "Move " . showsPrec 11 (moveName move))

{- | Trade places with the next window, and from the end go around to
the other end, the others moving one place, as xmonad's @swapDown@ and
@swapUp@ do.
-}
pushing :: Move
pushing = Move{moveName = builtIn "pushing", movePick = \steps -> maybe (maybe Stay LandBefore (listToMaybe (stepsAround steps))) TradeWith (listToMaybe (stepsAhead steps))}

{- | Trade places with the next window, and at the end with the window
at the other end.
-}
swapping :: Move
swapping = Move{moveName = builtIn "swapping", movePick = \steps -> maybe Stay TradeWith (listToMaybe (stepsAhead steps <> stepsAround steps))}

-- | Trade places with the next window, and stay at the end.
stopping :: Move
stopping = Move{moveName = builtIn "stopping", movePick = maybe Stay TradeWith . listToMaybe . stepsAhead}

-- | Why a tag's focused window cannot move.
type MoveFocusedError :: Type
data MoveFocusedError
    = -- | The tag does not exist ('tagIds').
      MoveNoTag TagId
    | -- | The tag has no window, so no focus.
      MoveNoFocus TagId
    deriving stock (Eq, Show)

{- | Move a tag's focused window one place toward the end of the tag's
order, as the 'Move' picks. The window keeps the tag's focus; its other
tags and every other tag stay as they are.
-}
moveDown :: Move -> TagId -> Model -> Either MoveFocusedError Model
moveDown = moveFocused Forward

-- | 'moveDown' toward the master.
moveUp :: Move -> TagId -> Model -> Either MoveFocusedError Model
moveUp = moveFocused Backward

-- | 'moveDown' 'pushing', as xmonad's @swapDown@.
pushDown :: TagId -> Model -> Either MoveFocusedError Model
pushDown = moveDown pushing

-- | 'moveUp' 'pushing', as xmonad's @swapUp@.
pushUp :: TagId -> Model -> Either MoveFocusedError Model
pushUp = moveUp pushing

-- | 'moveDown' 'swapping'.
swapDown :: TagId -> Model -> Either MoveFocusedError Model
swapDown = moveDown swapping

-- | 'moveUp' 'swapping'.
swapUp :: TagId -> Model -> Either MoveFocusedError Model
swapUp = moveUp swapping

-- | Move a tag's focused window one place in the direction, as the 'Move' picks.
moveFocused :: Direction -> Move -> TagId -> Model -> Either MoveFocusedError Model
moveFocused direction move tag model = case (windowsOn tag model, focusOn tag model) of
    (Nothing, _) -> Left (MoveNoTag tag)
    (Just _, Nothing) -> Left (MoveNoFocus tag)
    (Just windows, Just focused) ->
        let (before, after) = drop 1 <$> break (== focused) windows
         in Right $ case movePick move (stepsFrom direction (const True) before after) of
                Stay -> model
                TradeWith other -> reorder tag (map (\w -> if w == focused then other else if w == other then focused else w) windows) model
                LandBefore other -> reorder tag (landNextTo direction other focused (filter (/= focused) windows)) model

{- | Put @moving@ into @order@ next to @other@, on the side a move in the
direction comes from.
-}
landNextTo :: (Eq w) => Direction -> w -> w -> [w] -> [w]
landNextTo direction other moving order = case direction of
    Forward -> ahead <> (moving : from)
    Backward -> ahead <> take 1 from <> (moving : drop 1 from)
  where
    (ahead, from) = break (== other) order

-- | Give a tag's windows their places in @order@, master first.
reorder :: TagId -> [WindowId] -> Model -> Model
reorder tag order model = foldl' (\changed (rank, w) -> onSpot w tag (\spot -> spot{spotRank = rank}) changed) model (zip [0 ..] order)

{- | The tag that an output viewed last, among its tags that exist and
that it does not show now. Nothing if the output has viewed no other tag.
-}
previousTag :: OutputId -> Model -> Maybe TagId
previousTag output model = fmap snd (Set.lookupMax (Set.fromList viewedBefore))
  where
    shown = viewedOn output model
    viewedBefore = [(at, tag) | tag <- tagIds model, tagOutput tag == output, tag `notElem` shown, Just at <- [Map.lookup tag (modelViewedAt model)]]

-- | A window's tags, none for a waiting window.
windowTagIds :: Window -> [TagId]
windowTagIds known = case windowPlacement known of
    Placed home -> map (TagId (homeOutput home) . fst) (toList (NonEmptyMap.toList (homeSpots home)))
    Waiting _ -> []

tagWindows :: TagId -> Model -> [WindowId]
tagWindows tag = map snd . IndexedMap.group (ByRank tag) . modelWindows
