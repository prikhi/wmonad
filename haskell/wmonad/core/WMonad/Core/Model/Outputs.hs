{-# LANGUAGE OverloadedStrings #-}

{- | The model's outputs: connecting one, its focus, the tags it shows,
and their orders.

An output's focus and views are stored once (ADR 0028). The order of the
outputs and the order of an output's viewed tags are named choices
(ADR 0015). "WMonad.Core.Model" re-exports all of this.
-}
module WMonad.Core.Model.Outputs (
    -- * Connecting and focusing
    connectOutput,
    FocusOutputError (..),
    focusOutput,

    -- * Changing what an output shows
    ViewError (..),
    viewTag,
    ViewToggleError (..),
    Placing (..),
    Hiding (..),
    viewToggle,

    -- * An output's focus
    outputFocus,
    focusSource,
    keepFocus,
    holdFocus,
    focusShownOn,
    FocusShownError (..),
    focusShown,
    windowBesideOn,
    windowBesideAmong,

    -- * Reading them
    outputIds,
    rectOf,
    visibleOn,
    focusedOutput,

    -- * The order of an output's viewed tags
    ViewedTag (..),
    ViewOrder,
    viewOrder,
    viewOrderName,
    viewOrderCompare,
    byShownOrder,
    byLastViewed,
    viewedIn,
    visibleIn,
    windowsThrough,

    -- * The order of the outputs
    OutputPlace (..),
    OutputOrder,
    outputOrder,
    outputOrderName,
    outputOrderCompare,
    outputOrderPrimary,
    byPosition,
    byLeftEdge,
    byListed,
    outputsInOrder,
    outputBeside,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (elemIndex, find, nub, sortBy, sortOn)
import Data.List.NonEmpty (NonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Ord (Down (Down), comparing)
import Data.Set qualified as Set
import Data.Text qualified as Text
import GHC.Generics (Generic)
import GHC.Stack (HasCallStack, callStack, withFrozenCallStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (OutputOrderChoice, ViewOrderChoice), ConfigCode, Subject (ChoiceSubject), call, configCode, forcedEach)
import WMonad.Core.Layout (Rect (rectX, rectY))
import WMonad.Core.Log (Field (Field), Level (Debug), LogW, Value (TextValue), logWith, target)
import WMonad.Core.Model.Base (Model (modelTags, modelViewedAt), aboveAll, focusOn, focusSpot, modelOutputs, pointedOn, putOutput, tagWindows, viewedOn)
import WMonad.Core.Model.Choice (
    Connection (connectionFocus, connectionStart),
    NewOutput (NewOutput, newOutputId, newOutputTags),
    Refocus,
    Refocusing (Refocusing, refocusingFrom, refocusingOnTop, refocusingShown),
    outputStartPick,
    refocusPick,
 )
import WMonad.Core.Model.Step (Direction, Stepping, steppingPick, stepsFrom)
import WMonad.Core.Model.Stored (
    Output (Output, outputFocusedAt, outputRect, outputViews),
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName, outputIdText, tagNameText)
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.PointedMap qualified as PointedMap

{- | Connect an output, or change a connected output's rectangle. The
output gets a tag for each name it does not have yet. An output that
connects for the first time shows the tag that the 'Connection' picks,
which counts as viewing that tag, and takes the focus if the
'Connection' says so. An output that connects again keeps what it shows
and its focus. A first connection makes one debug record under
@wm.core@ with the output and the tag it shows first. A reconnect makes
none.
-}
connectOutput :: Connection -> NonEmpty TagName -> OutputId -> Rect -> Model -> LogW Model
connectOutput connection names output rect model = case Map.lookup output (modelOutputs model) of
    Just known -> pure (withTags (putOutput output known{outputRect = rect} model))
    Nothing -> do
        logWith Debug (target "wm.core") [Field "output" (TextValue (outputIdText output)), Field "tag" (TextValue (tagNameText start))] "an output connects and shows its first tag"
        pure (markViewed (TagId output start) (withTags (putOutput output new model)))
  where
    start = outputStartPick (connectionStart connection) NewOutput{newOutputTags = NonEmpty.nub names, newOutputId = output}
    withTags changed = changed{modelTags = modelTags changed <> Set.fromList (map (TagId output) (toList names))}
    new = Output{outputRect = rect, outputFocusedAt = focusedAt, outputViews = PointedMap.singleton start 0}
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
focusOutput output model
    | Map.member output (modelOutputs model) = Right (takeOutputFocus output model)
    | otherwise = Left (FocusNotConnected output)

-- | Give a connected output the focus. An output that is not connected changes nothing.
takeOutputFocus :: OutputId -> Model -> Model
takeOutputFocus output model = case Map.lookup output (modelOutputs model) of
    Nothing -> model
    Just known -> putOutput output known{outputFocusedAt = aboveAll (fmap outputFocusedAt (modelOutputs model))} model

-- | Record that a tag is viewed now: its number goes above every other tag's.
markViewed :: TagId -> Model -> Model
markViewed tag model = model{modelViewedAt = Map.insert tag (aboveAll (modelViewedAt model)) (modelViewedAt model)}

-- | Why an output cannot view a tag.
type ViewError :: Type
newtype ViewError
    = -- | The tag's output is not connected.
      ViewNotConnected OutputId
    deriving stock (Eq, Show)

{- | Make a tag's output show this tag alone, and point at it. A tag that
did not exist exists from now on, for as long as the output shows it.
The focus of the outputs does not move.
-}
viewTag :: TagId -> Model -> Either ViewError Model
viewTag tag model = case Map.lookup (tagOutput tag) (modelOutputs model) of
    Nothing -> Left (ViewNotConnected (tagOutput tag))
    Just known -> Right (markViewed tag (putOutput (tagOutput tag) known{outputViews = PointedMap.singleton (tagName tag) 0} model))

-- | Why an output cannot start or stop showing a tag beside its others.
type ViewToggleError :: Type
data ViewToggleError
    = -- | The tag's output is not connected.
      ViewToggleNotConnected !OutputId
    | -- | The output shows this tag alone, and it must show a tag.
      ViewToggleLastView !TagId
    deriving stock (Eq, Show)

{- | Where an output places each window it shows in a model, in the order
it shows them, and which of them lie over others: the layouts' answer
and the stacking, which the model cannot work out itself.
-}
type Placing :: Type
data Placing = Placing
    { placingOn :: OutputId -> Model -> [(WindowId, Rect)]
    -- ^ Each window the output shows, with its rectangle.
    , placingOnTop :: OutputId -> Model -> [(WindowId, Rect)]
    -- ^ The windows the output shows that lie over others, the topmost first, each with its rectangle.
    }

{- | What a view toggle needs to move an output's focus when the tag the
output points at leaves the view.
-}
type Hiding :: Type
data Hiding = Hiding
    { hidingOrder :: !ViewOrder
    -- ^ The order of the output's shown tags, which picks the tag to point at.
    , hidingRefocus :: !Refocus
    -- ^ Which window takes the focus when the focused window leaves the screen.
    , hidingPlacing :: !Placing
    -- ^ Where the output places its windows, before the tag leaves and after.
    }

{- | Show a tag beside the tags its output shows, or stop showing it. A
tag that joins is shown last, so the order of the tags before it wins for
a window on several, and the output keeps pointing where it did. A tag
that leaves and that the output does not point at keeps the output's
focused window while the output still shows it ('keepFocus'). If it took
that window off the screen, the 'Refocus' picks as below.
When the tag it points at leaves, the output points at the first of the
tags it still shows that holds its focused window, in the 'Hiding''s view
order. If no shown tag holds that window, the window that the 'Refocus'
picks among those the output still shows takes the focus, as
'focusShown' gives it. With no window shown, the output points at the
first of its shown tags. The tag that an output shows alone stays.
-}
viewToggle :: Hiding -> TagId -> Model -> Either ViewToggleError Model
viewToggle hiding tag model = case Map.lookup output (modelOutputs model) of
    Nothing -> Left (ViewToggleNotConnected output)
    Just known -> case PointedMap.lookup (tagName tag) (outputViews known) of
        Nothing -> Right (holdFocus order model (markViewed tag (showing known (PointedMap.insert (tagName tag) (aboveAll (fmap snd (PointedMap.toList (outputViews known)))) (outputViews known)))))
        Just _ -> case PointedMap.delete (tagName tag) (outputViews known) of
            Just rest -> Right (refocused (\w -> keepFocus order output w model) (showing known rest))
            Nothing -> maybe (Left (ViewToggleLastView tag)) Right (leavePointed known)
  where
    output = tagOutput tag
    order = hidingOrder hiding
    placed = placingOn (hidingPlacing hiding) output
    showing known views = putOutput output known{outputViews = views} model
    leavePointed known = do
        other <- listToMaybe [name | (name, _) <- toList (PointedMap.toList (outputViews known)), name /= tagName tag]
        hidden <- PointedMap.point other (outputViews known) >>= PointedMap.delete (tagName tag)
        let unpointed = showing known hidden
        first <- listToMaybe (viewedIn order output unpointed)
        views <- PointedMap.point (tagName first) hidden
        pure (refocused (\w after -> fromMaybe after (focusShownOn order output w after)) (showing known views))
    -- After a tag left: a focused window still shown is kept as the caller
    -- says, and one the tag took off the screen gives way to the window the
    -- 'Refocus' picks among those the output still shows.
    refocused keep after = case outputFocus order output model of
        Just w
            | w `elem` visibleIn order output after -> keep w after
            | Just from <- lookup w (placed model)
            , Just shown <- NonEmpty.nonEmpty (placed after) ->
                fromMaybe after (focusShownOn order output (refocusPick (hidingRefocus hiding) Refocusing{refocusingFrom = from, refocusingShown = shown, refocusingOnTop = placingOnTop (hidingPlacing hiding) output after}) after)
        _ -> after

{- | An output's focused window: the focus of the tag it points at, or,
when that tag has no window, the focus of the first of its shown tags in
the view order that has one. So an output that shows a window always
has a focused window. Nothing if the output shows no window or is not
connected.
-}
outputFocus :: ViewOrder -> OutputId -> Model -> Maybe WindowId
outputFocus order output model = focusSource order output model >>= (`focusOn` model)

{- | The tag whose focus is an output's focused window ('outputFocus'): the
tag it points at, or, when that tag has no window, the first of its shown
tags in the view order that has one.
-}
focusSource :: ViewOrder -> OutputId -> Model -> Maybe TagId
focusSource order output model = case pointedOn output model of
    Just tag | not (null (tagWindows tag model)) -> Just tag
    _ -> find (not . null . (`tagWindows` model)) (viewedIn order output model)

{- | Keep an output's focus on a window after a change, from the model
before to the model after, while the output still shows it. A window
that the output no longer shows changes nothing. While the pointed tag
was already empty before, the pointer stays there, and the window takes
the focus of the first shown tag with a window if that tag holds it.
Else the window takes the output's focus as 'focusShownOn' gives it, so
the output points at a tag that holds it.
-}
keepFocus :: ViewOrder -> OutputId -> WindowId -> Model -> Model -> Model
keepFocus order output window before model
    | window `notElem` visibleIn order output model = model
    | pointedWasEmpty && outputFocus order output model == Just window = model
    | pointedWasEmpty, Just tag <- focusSource order output model, window `elem` tagWindows tag model = focusSpot window tag model
    | otherwise = fromMaybe model (focusShownOn order output window model)
  where
    pointedWasEmpty = maybe True (null . (`tagWindows` before)) (pointedOn output before)

{- | After a change that gives no window the focus, from the model before
to the model after: each output whose focused window it still shows
keeps that focus, as 'keepFocus' keeps it. A change can move a focus
that no rule moves only while the output points at an empty tag: a tag
that comes first in the view order, or a window on the empty tag, puts
another window first.
-}
holdFocus :: ViewOrder -> Model -> Model -> Model
holdFocus order before after = foldr hold after (outputIds after)
  where
    hold output made = case outputFocus order output before of
        Just window
            | outputFocus order output made /= Just window -> keepFocus order output window before made
        _ -> made

{- | Give an output's focus to a window it shows. The output keeps pointing
at its tag if that tag holds the window, and else points at the first of
its shown tags in the view order that holds it. That tag's focus goes to
the window. Nothing if the output is not connected, or no tag it shows
holds the window. The focus of the outputs does not move.
-}
focusShownOn :: ViewOrder -> OutputId -> WindowId -> Model -> Maybe Model
focusShownOn order output window model = do
    known <- Map.lookup output (modelOutputs model)
    tag <- find (elem window . (`tagWindows` model)) (maybe id (:) (pointedOn output model) (viewedIn order output model))
    views <- PointedMap.point (tagName tag) (outputViews known)
    pure (focusSpot window tag (putOutput output known{outputViews = views} model))

-- | Why a window cannot take the focus of an output that shows it.
type FocusShownError :: Type
newtype FocusShownError
    = -- | No output shows the window.
      FocusShownHidden WindowId
    deriving stock (Eq, Show)

{- | Give the focus to a window that an output shows, and to that output,
as 'focusShownOn' gives an output's focus.
-}
focusShown :: ViewOrder -> WindowId -> Model -> Either FocusShownError Model
focusShown order window model = case [o | o <- outputIds model, window `elem` visibleIn order o model] of
    output : _ | Just focused <- focusShownOn order output window model -> Right (takeOutputFocus output focused)
    _ -> Left (FocusShownHidden window)

{- | The window one step from an output's focused window ('outputFocus'),
in the order the output shows its windows, as the 'Stepping' picks;
every window counts as having a window. Nothing if the output shows no
window, or if the stepping picks no window. A step never lands on the
focused window.
-}
windowBesideOn :: ViewOrder -> Stepping -> Direction -> OutputId -> Model -> Maybe WindowId
windowBesideOn = windowBesideAmong (const True)

{- | 'windowBesideOn' among the shown windows that the test keeps. The step
goes from the focused window's place in the order the output shows its
windows, whether or not the test keeps the focused window, and skips the
windows that the test does not keep. So it lands where a step through
every shown window would land after those windows are skipped.
-}
windowBesideAmong :: (WindowId -> Bool) -> ViewOrder -> Stepping -> Direction -> OutputId -> Model -> Maybe WindowId
windowBesideAmong keep order stepping direction output model = do
    focused <- outputFocus order output model
    let (before, after) = drop 1 <$> break (== focused) (visibleIn order output model)
    steppingPick stepping (stepsFrom direction (const True) (filter keep before) (filter keep after))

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
    , outputOrderCode :: !(ConfigCode (OutputPlace -> OutputPlace -> Ordering))
    , outputOrderPrimary :: !(Maybe OutputId)
    {- ^ The primary output, if the order names one: it takes the focus
    when it connects for the first time, whatever the config's connection
    says. A config's own order names its primary, or none. What a
    returning output gets is #91's.
    -}
    }
    deriving stock (Generic)

{- | The output order of this name, with its primary output, if any, whose
function says which of two outputs comes first.
-}
outputOrder :: (HasCallStack) => ChoiceName -> Maybe OutputId -> (OutputPlace -> OutputPlace -> Ordering) -> OutputOrder
outputOrder name primary compareOutputs = OutputOrder{outputOrderName = name, outputOrderCode = configCode callStack compareOutputs, outputOrderPrimary = primary}

-- | Which of two outputs comes first, as the order says.
outputOrderCompare :: OutputOrder -> OutputPlace -> OutputPlace -> Ordering
outputOrderCompare order first second = call (ChoiceSubject OutputOrderChoice (outputOrderName order)) (outputOrderCode order) (\compareOutputs -> compareOutputs first second)

-- | An output order shows as its name.
instance Show OutputOrder where
    showsPrec d order = showParen (d > 10) (showString "OutputOrder " . showsPrec 11 (outputOrderName order))

{- | By where the outputs are: the top edge first, then the left edge, as
xmonad-contrib's @PhysicalScreens@ orders screens by default.
-}
byPosition :: OutputOrder
byPosition = outputOrder (builtIn "position") Nothing (comparing (\place -> (rectY (placeRect place), rectX (placeRect place))))

{- | By the left edge first, then the top edge, as xmonad-contrib's
@horizontalScreenOrderer@ does: a row of outputs of different heights
still goes from left to right.
-}
byLeftEdge :: OutputOrder
byLeftEdge = outputOrder (builtIn "left edge") Nothing (comparing (\place -> (rectX (placeRect place), rectY (placeRect place))))

{- | The listed outputs first, in the list's order, then the others by
position. The first listed output is the primary one. Its name holds
the list.
-}
byListed :: (HasCallStack) => [OutputId] -> OutputOrder
byListed listed = withFrozenCallStack outputOrder (builtIn (Text.unwords ("listed" : map outputIdText listed))) (listToMaybe listed) (comparing rank <> outputOrderCompare byPosition)
  where
    -- An output not in the list ranks after every listed one.
    rank place = fromMaybe (length listed) (elemIndex (placeOutput place) listed)

{- | The connected outputs in the order's order. Outputs that the order
puts level keep the order of their ids.
-}
outputsInOrder :: OutputOrder -> Model -> [OutputId]
outputsInOrder order model = call (ChoiceSubject OutputOrderChoice (outputOrderName order)) (outputOrderCode order) (\compareOutputs -> forcedEach (map placeOutput (sortBy compareOutputs [OutputPlace{placeOutput = output, placeRect = outputRect known} | (output, known) <- Map.toList (modelOutputs model)])))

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
    , viewOrderCode :: !(ConfigCode (ViewedTag -> ViewedTag -> Ordering))
    }
    deriving stock (Generic)

-- | The view order of this name, whose function says which of two viewed tags comes first.
viewOrder :: (HasCallStack) => ChoiceName -> (ViewedTag -> ViewedTag -> Ordering) -> ViewOrder
viewOrder name compareTags = ViewOrder{viewOrderName = name, viewOrderCode = configCode callStack compareTags}

-- | Which of two viewed tags comes first, as the order says.
viewOrderCompare :: ViewOrder -> ViewedTag -> ViewedTag -> Ordering
viewOrderCompare order first second = call (ChoiceSubject ViewOrderChoice (viewOrderName order)) (viewOrderCode order) (\compareTags -> compareTags first second)

-- | A view order shows as its name.
instance Show ViewOrder where
    showsPrec d order = showParen (d > 10) (showString "ViewOrder " . showsPrec 11 (viewOrderName order))

-- | In the order the output shows the tags: a tag that joins comes last.
byShownOrder :: ViewOrder
byShownOrder = viewOrder (builtIn "shown order") (comparing viewedShownAt)

-- | The tag viewed last first: a tag that joins the view puts its windows first.
byLastViewed :: ViewOrder
byLastViewed = viewOrder (builtIn "last viewed") (comparing viewedRecency <> comparing viewedShownAt)

-- | The tags an output shows, in a 'ViewOrder'.
viewedIn :: ViewOrder -> OutputId -> Model -> [TagId]
viewedIn order output model = call (ChoiceSubject ViewOrderChoice (viewOrderName order)) (viewOrderCode order) (\compareTags -> forcedEach (map viewedTagId (sortBy compareTags (zipWith seen [0 ..] shown))))
  where
    shown = viewedOn output model
    byRecency = map snd (sortOn (Down . fst) [(Map.findWithDefault 0 tag (modelViewedAt model), tag) | tag <- shown])
    seen place tag = ViewedTag{viewedTagId = tag, viewedShownAt = place, viewedRecency = fromMaybe 0 (elemIndex tag byRecency)}

-- | The windows an output shows, its viewed tags taken in a 'ViewOrder'.
visibleIn :: ViewOrder -> OutputId -> Model -> [WindowId]
visibleIn = windowsThrough tagWindows

{- | The windows of an output's viewed tags, taken in a 'ViewOrder', that a
read of one tag's windows gives. A window on two viewed tags appears
once, at its place on the first.
-}
windowsThrough :: (TagId -> Model -> [WindowId]) -> ViewOrder -> OutputId -> Model -> [WindowId]
windowsThrough readTag order output model = nub (concatMap (`readTag` model) (viewedIn order output model))

{- | The output with the focus: the connected output that got it last.
There is none only while no output is connected.
-}
focusedOutput :: Model -> Maybe OutputId
focusedOutput = fmap snd . Set.lookupMax . Set.fromList . map (\(output, connected) -> (outputFocusedAt connected, output)) . Map.toList . modelOutputs
