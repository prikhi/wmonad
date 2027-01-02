{-# LANGUAGE OverloadedStrings #-}

{- | The model's windows on their tags: opening and closing them, moving
them between tags, a tag's focus, and the reads of windows and tags.

A window has one or more tags, and each tag has its own window order
(ADR 0010). Only a window stores which tags it is on, and a tag's order
and focus are read from its windows (ADR 0027). "WMonad.Core.Model"
re-exports all of this.
-}
module WMonad.Core.Model.Windows (
    FocusWindowError (..),
    focusWindow,
    InsertError (..),
    insertWindow,
    OpenError (..),
    openWindow,
    openWindowAs,
    placeWaiting,
    LandedAfter (..),
    floatLanded,
    logLanding,
    waitingWindows,
    ChangePropsError (..),
    changeProps,
    removeWindow,
    MoveError (..),
    moveToTag,
    ToggleTagError (..),
    toggleTag,
    CloseHereError (..),
    CloseHere (..),
    closeHere,
    windowIds,
    propsOf,
    tagsOf,
    tagIds,
    focusHistoryOn,
    focusHistoryAcross,
    numberedTags,
    tagBeside,
    windowBeside,
    previousTag,
) where

import Control.Monad (foldM, when)
import Data.Containers.ListUtils (nubOrd)
import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (sortOn)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust, isNothing, listToMaybe, mapMaybe)
import Data.Ord (Down (Down))
import Data.Set qualified as Set
import Data.Text (Text)
import Data.Text qualified as Text
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Log (Field (Field), Level (Debug), LogW, Value (TextValue, WindowValue), logWith, target)
import WMonad.Core.Model.Base (Model (modelTags, modelViewedAt), aboveAll, deleteWindow, focusOn, focusSpot, modelOutputs, modelWindows, nextFocus, onSpot, pointedOn, putWindow, tagWindows, unfocusedAt, viewedOn, windowsOn)
import WMonad.Core.Model.Choice (
    Arrival (arrivalFocus, arrivalPlace),
    Arriving (Arriving, arrivingAfter, arrivingBefore, arrivingFocus, arrivingProps, arrivingWindow),
    Departure,
    Landing,
    Leaving (Leaving, leavingAfter, leavingBefore, leavingProps, leavingRecent),
    NewWindow (NewWindow, newWindowPointed, newWindowProps, newWindowViewed),
    departurePick,
    landingPick,
    placePick,
 )
import WMonad.Core.Model.Outputs (ViewOrder, focusShownOn, focusedOutput, holdFocus, keepFocus, outputFocus, outputIds, visibleIn)
import WMonad.Core.Model.Spot (Spot (Spot, spotFocusedAt, spotRank))
import WMonad.Core.Model.Step (Direction, Stepping, steppingPick, stepsFrom)
import WMonad.Core.Model.Stored (
    FloatPlace,
    Home (Home, homeFloat, homeOutput, homeSpots),
    Placement (Placed, Waiting),
    Window (Window, windowPlacement, windowProps),
    WindowGroup (ByFocus, ByRank),
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName, outputIdText, tagNameText)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap

-- | Why a window cannot take a tag's focus.
type FocusWindowError :: Type
data FocusWindowError
    = -- | The tag does not exist ('WMonad.Core.Model.tagIds').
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
        | otherwise -> Right (focusSpot window tag model)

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
         in Right (putWindow window Window{windowProps = props, windowPlacement = Placed Home{homeOutput = tagOutput tag, homeSpots = NonEmptyMap.singleton (tagName tag) spot, homeFloat = Nothing}} made)

-- | Why a new window cannot be opened.
type OpenError :: Type
newtype OpenError
    = -- | The model holds this window already.
      OpenWindowExists WindowId
    deriving stock (Eq, Show)

{- | Open a new window on the tags of the focused output that the
'Landing' picks, arriving on each as the 'Arrival' says. A window whose
arrival takes the focus takes the output's focus too, as
'focusShownOn' gives it in the view order: the output keeps pointing at
its tag if the window landed there. With no output connected, the window
waits for one (ADR 0033): 'placeWaiting' lands it once one connects.
Each open that lands makes one debug record under @wm.core@ with the
window, the output and the tags it landed on. Each open that waits makes
one debug record under @wm.core@ with the window. A refusal makes none.
-}
openWindow :: Arrival -> Landing -> ViewOrder -> WindowId -> WindowProps -> Model -> LogW (Either OpenError Model)
openWindow = openWindowAs "a new window lands on an output"

{- | 'openWindow' with the message of its landing record. A window that
lands again after a restart lands with the message that says so, so its
record does not read as a new window's. Each open that lands makes one
debug record under @wm.core@ with the window, the output and the tags it
landed on, and each open that waits makes one with the window, as
'openWindow' does. A refusal makes none.
-}
openWindowAs :: Text -> Arrival -> Landing -> ViewOrder -> WindowId -> WindowProps -> Model -> LogW (Either OpenError Model)
openWindowAs message arrival landing order window props model
    | isJust (IndexedMap.lookup window (modelWindows model)) = pure (Left (OpenWindowExists window))
    | otherwise = case land arrival landing order window props model of
        Just (landed, picked) -> do
            logLanding window picked message
            pure (Right landed)
        Nothing -> do
            logWith Debug (target "wm.core") [Field "window" (WindowValue window)] "a new window waits for an output"
            pure (Right waiting)
  where
    waiting = putWindow window Window{windowProps = props, windowPlacement = Waiting (aboveAll (map waitOrder (waitingInOrder model))) Nothing} model

{- | Land the waiting windows, the one that opened first first, as
'openWindow' lands a new window. A window that floated before a restart
floats on the output it lands on, as 'floatLanded' places it. With no
output connected they wait on. Each window that lands without a float
place makes one debug record under @wm.core@, as 'openWindow' does. A
window that lands with a float place makes only 'floatLanded''s record.
A window that still has no output makes none.
-}
placeWaiting :: Arrival -> Landing -> ViewOrder -> Model -> LogW Model
placeWaiting arrival landing order model = foldM landOne model (waitingInOrder model)
  where
    landOne made Waits{waitWindow, waitProps, waitFloat} = case land arrival landing order waitWindow waitProps made of
        Nothing -> pure made
        Just (landed, picked) -> case waitFloat of
            Nothing -> do
                logLanding waitWindow picked "a waiting window lands on an output"
                pure landed
            Just place -> floatLanded Waited waitWindow place landed

{- | Make a window that landed on an output after a restart float there, as
it floated before. It keeps its middle at the same part of the output it
landed on, as a float moved to another output does, and its size. Each
makes one debug record under @wm.core@ with the window, the output and
the tags, that says why it landed. A window that is not placed stays as
it is.
-}
floatLanded :: LandedAfter -> WindowId -> FloatPlace -> Model -> LogW Model
floatLanded after window place model = case IndexedMap.lookup window (modelWindows model) of
    Just known@Window{windowPlacement = Placed landed} -> do
        logLanding window (fmap (TagId (homeOutput landed) . fst) (NonEmptyMap.toList (homeSpots landed))) (landedMessage after)
        pure (putWindow window known{windowPlacement = Placed landed{homeFloat = Just place}} model)
    _ -> pure model

-- | Why a window that floated before a restart lands on an output again.
type LandedAfter :: Type
data LandedAfter
    = -- | The output it floated on is gone.
      OutputGone
    | -- | It waited for an output, and may land on the one it floated on.
      Waited
    deriving stock (Eq, Show)

{- | Make the debug record of a window landing on the tags a pick made,
with the window, the output of the first tag and the tags in the
pick's order, under @wm.core@.
-}
logLanding :: WindowId -> NonEmpty TagId -> Text -> LogW ()
logLanding window picked = logWith Debug (target "wm.core") [Field "window" (WindowValue window), Field "output" (TextValue (outputIdText (tagOutput (NonEmpty.head picked)))), Field "tags" (TextValue (Text.intercalate ", " (map (tagNameText . tagName) (toList picked))))]

-- | The message of a landing's record.
landedMessage :: LandedAfter -> Text
landedMessage = \case
    OutputGone -> "a floating window whose output is gone lands on another output and keeps its middle at the same part of it"
    Waited -> "a floating window that waited for an output lands on one and keeps its middle at the same part of it"

-- | The windows that wait for an output, the one that opened first first.
waitingWindows :: Model -> [WindowId]
waitingWindows = map waitWindow . waitingInOrder

-- | What the model holds for a waiting window.
type Waits :: Type
data Waits = Waits
    { waitOrder :: !Integer
    -- ^ Its number among the waiting windows: the lowest opened first.
    , waitWindow :: !WindowId
    -- ^ The window.
    , waitProps :: !WindowProps
    -- ^ What its program reports.
    , waitFloat :: !(Maybe FloatPlace)
    -- ^ Where it floats, if it floated before a restart.
    }

-- | The waiting windows, lowest number first.
waitingInOrder :: Model -> [Waits]
waitingInOrder model = sortOn waitOrder [Waits{waitOrder = n, waitWindow = window, waitProps = windowProps known, waitFloat = floated} | (window, known@Window{windowPlacement = Waiting n floated}) <- Map.toList (IndexedMap.toMap (modelWindows model))]

{- | Put a window on the tags of the focused output that the 'Landing'
picks, whatever the model held for it, with the tags the pick made, in
the pick's order. Nothing when no output shows a tag.
-}
land :: Arrival -> Landing -> ViewOrder -> WindowId -> WindowProps -> Model -> Maybe (Model, NonEmpty TagId)
land arrival landing order window props model = do
    output <- focusedOutput model
    viewed <- NonEmpty.nonEmpty (viewedOn output model)
    pointed <- pointedOn output model
    let first :| rest = NonEmpty.nub (landingPick landing NewWindow{newWindowViewed = viewed, newWindowPointed = pointed, newWindowProps = props})
        cleared = deleteWindow window model
        (spot, made) = arrive arrival props first cleared
        home = Home{homeOutput = tagOutput first, homeSpots = NonEmptyMap.singleton (tagName first) spot, homeFloat = Nothing}
        -- Each other picked tag is a viewed tag of the same output, and the window is not on it yet.
        landed = foldl' (\changed tag -> addSpot arrival tag window changed) (putWindow window Window{windowProps = props, windowPlacement = Placed home} made) rest
    pure (arriveFocus arrival order first window model landed, first :| rest)

{- | After a window came to a tag, give it the output's focus when its
'Arrival' takes the focus and the tag's output shows the tag, as
'focusShownOn' gives it: the output keeps pointing at its tag if that
holds the window. Else each output keeps its focus as it had it in the
model before, as 'holdFocus' keeps it.
-}
arriveFocus :: Arrival -> ViewOrder -> TagId -> WindowId -> Model -> Model -> Model
arriveFocus arrival order tag window before model
    | arrivalFocus arrival && tag `elem` viewedOn (tagOutput tag) model = fromMaybe model (focusShownOn order (tagOutput tag) window model)
    | otherwise = holdFocus order before model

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
which window gets it. Where it was an output's focused window, the
'Departure' picks among every window the output shows, as if one tag held
them in the order the output shows them, and the window it picks takes
the output's focus, as 'focusShownOn' gives it. An unknown window changes
nothing. Each tag's focus that passes to a staying window makes one
debug record under @wm.core@, and each output's focus that passes to a
shown window makes one, as 'passFocus' and 'passOutputFocus' do.
-}
removeWindow :: Departure -> ViewOrder -> WindowId -> Model -> LogW Model
removeWindow departure order window model = do
    after <- foldM (flip (passFocus departure window)) model (maybe [] toList (tagsOf window model))
    passOutputFocus departure order window model (deleteWindow window after)

{- | After a window left tags, from the model before to the model after,
give the focus of each output whose focused window it was. A window that
an output still shows keeps the output's focus, and the output points at
the first of its shown tags in the view order that holds it. Else the
'Departure' picks among every window the output showed, as if one tag held
them in the order the output showed them and by when each last had the
focus on any of the output's shown tags. The window it picks takes the
output's focus, as 'focusShownOn' gives it. Where the 'Departure' picks
a window and it takes the output's focus, this makes one debug record
under @wm.core@ with the output, the leaving window and the picked one.
-}
passOutputFocus :: Departure -> ViewOrder -> WindowId -> Model -> Model -> LogW Model
passOutputFocus departure order window model changed = foldM passOutput changed (filter (\output -> outputFocus order output model == Just window) (outputIds model))
  where
    passOutput made output
        | window `elem` visibleIn order output made = pure (keepFocus order output window model made)
        | otherwise = case departing departure model window (visibleIn order output model) (focusHistoryAcross (viewedOn output model) model) of
            Just picked -> case focusShownOn order output picked made of
                Just focused -> do
                    logWith Debug (target "wm.core") [Field "output" (TextValue (outputIdText output)), Field "window" (WindowValue window), Field "to" (WindowValue picked)] "an output's focus passes to a shown window"
                    pure focused
                Nothing -> pure made
            Nothing -> pure made

{- | Before a window leaves a tag whose focus it has, give the focus to the
staying window that the 'Departure' picks. The picked window takes the
leaving window's focus number there, not a new one: the user did not
focus it, so it must not become the window focused last on the output's
tags (@docs\/architecture.md@, section 5.3). Where the 'Departure' picks
a staying window, this makes one debug record under @wm.core@ with the
leaving window, the tag and its output, and the picked window.
-}
passFocus :: Departure -> WindowId -> TagId -> Model -> LogW Model
passFocus departure window tag model = case IndexedMap.groupMax (ByFocus tag) (modelWindows model) of
    Just (focusedAt, focused)
        | focused == window -> case departing departure model window (tagWindows tag model) (fromMaybe [] (focusHistoryOn tag model)) of
            Just picked -> do
                logWith Debug (target "wm.core") [Field "window" (WindowValue window), Field "tag" (TextValue (tagNameText (tagName tag))), Field "output" (TextValue (outputIdText (tagOutput tag))), Field "to" (WindowValue picked)] "a tag's focus passes to a staying window"
                pure (onSpot picked tag (\spot -> spot{spotFocusedAt = focusedAt}) model)
            Nothing -> pure model
    _ -> pure model

{- | The window that the 'Departure' picks when a window leaves an order:
the order's windows, and the same windows by recent focus, most recent
first. Nothing when no other window of the model stays.
-}
departing :: Departure -> Model -> WindowId -> [WindowId] -> [WindowId] -> Maybe WindowId
departing departure model window order byRecent = do
    recent <- NonEmpty.nonEmpty (mapMaybe known (filter (/= window) byRecent))
    let (before, after) = break ((== window) . fst) (mapMaybe known order)
    pure (fst (departurePick departure Leaving{leavingBefore = before, leavingAfter = drop 1 after, leavingRecent = recent, leavingProps = snd}))
  where
    known other = (other,) . windowProps <$> IndexedMap.lookup other (modelWindows model)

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
        | otherwise = unfocusedAt tag model

-- | A window's spot on a tag, if the window is on the tag.
spotOn :: TagId -> Window -> Maybe Spot
spotOn tag known = case windowPlacement known of
    Placed home | homeOutput home == tagOutput tag -> NonEmptyMap.lookup (tagName tag) (homeSpots home)
    _ -> Nothing

{- | Take a placed window off one of its tags, and pass the tag's focus on
first. Nothing if the tag is the window's last. Where the tag's focus
passes to a staying window, or an output's focus to a shown one, this
makes one debug record under @wm.core@ each, as 'passFocus' and
'passOutputFocus' do.
-}
leaveTag :: Departure -> ViewOrder -> TagId -> WindowId -> Window -> Home -> Model -> LogW (Maybe Model)
leaveTag departure order tag window known home model = case NonEmptyMap.delete (tagName tag) (homeSpots home) of
    Nothing -> pure Nothing
    Just rest -> do
        afterTag <- passFocus departure window tag model
        Just <$> passOutputFocus departure order window model (putWindow window known{windowPlacement = Placed home{homeSpots = rest}} afterTag)

-- | Why a window cannot move to a tag.
type MoveError :: Type
data MoveError
    = -- | The model does not hold this window.
      MoveUnknownWindow !WindowId
    | -- | The tag's output is not connected, so no output could show the window there.
      MoveNotConnected !OutputId
    deriving stock (Eq, Show)

{- | Put a window on one tag alone. It leaves its other tags, and each tag
whose focus it had passes the focus on. Where it was an output's focused
window, that focus passes as 'removeWindow' passes it, unless the output
still shows the window. A window that comes to a shown tag and whose
'Arrival' takes the focus takes its output's focus. An output's focused
window takes the focus where it lands, whatever its 'Arrival' says: the
tag's, and the output's if the output shows the tag. The tag may be on another connected output, and
the window then changes its home output. A floating window keeps
floating, and so does a waiting window that floated before a restart. It keeps its middle at the same part of its home output, so it shows
on the new output as 'WMonad.Core.Stacking.fitFloat' places it; that
move makes one debug record under @wm.core@. Each tag's focus that
passes to a staying window makes one debug record under @wm.core@, and
each output's focus that passes to a shown window makes one, as
'passFocus' and 'passOutputFocus' do. A tag of an output that is
not connected is refused. A window that is on the tag already keeps its
place there, whatever its output.
-}
moveToTag :: Arrival -> Departure -> ViewOrder -> TagId -> WindowId -> Model -> LogW (Either MoveError Model)
moveToTag arrival departure order tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> pure (Left (MoveUnknownWindow window))
    Just known
        | isNothing (spotOn tag known) && tagOutput tag `Map.notMember` modelOutputs model -> pure (Left (MoveNotConnected (tagOutput tag)))
        | otherwise -> do
            -- An output's focused window keeps the focus where it lands, whatever the arrival says.
            let focused = any (\output -> outputFocus order output model == Just window) (outputIds model)
                landing = if focused then arrival{arrivalFocus = True} else arrival
            passed <- foldM (flip (passFocus departure window)) model (filter (/= tag) (windowTagIds known))
            let (spot, made) = maybe (arrive landing (windowProps known) tag passed) (,passed) (spotOn tag known)
                (floated, from) = case windowPlacement known of
                    Placed home -> (homeFloat home, Just (homeOutput home))
                    Waiting _ waited -> (waited, Nothing)
            moved <- passOutputFocus departure order window model (putWindow window known{windowPlacement = Placed Home{homeOutput = tagOutput tag, homeSpots = NonEmptyMap.singleton (tagName tag) spot, homeFloat = floated}} made)
            when (isJust floated && from /= Just (tagOutput tag)) $
                logWith Debug (target "wm.core") [Field "window" (WindowValue window), Field "output" (TextValue (outputIdText (tagOutput tag)))] "a floating window moves to another output and keeps its middle at the same part of it; each answer works out where it shows there from that part and the output's size"
            pure . Right $ case spotOn tag known of
                Nothing -> arriveFocus landing order tag window model moved
                -- On a tag it was on already, a focused window takes that tag's focus too.
                Just _ | focused -> arriveFocus landing order tag window model (focusSpot window tag moved)
                Just _ -> moved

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
window leaves passes its focus on, and so does an output that no longer
shows its focused window, as 'removeWindow' passes it. A window that
joins a shown tag with an 'Arrival' that takes the focus takes its
output's focus. The window's last
tag stays. Where a tag's focus passes to a staying window, or an
output's focus to a shown one, this makes one debug record under
@wm.core@ each, as 'passFocus' and 'passOutputFocus' do. Adding a tag
makes none.
-}
toggleTag :: Arrival -> Departure -> ViewOrder -> TagId -> WindowId -> Model -> LogW (Either ToggleTagError Model)
toggleTag arrival departure order tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> pure (Left (ToggleTagUnknownWindow window))
    Just Window{windowPlacement = Waiting _ _} -> pure (Left (ToggleTagWaiting window))
    Just known@Window{windowPlacement = Placed home}
        | homeOutput home /= tagOutput tag -> pure (Left (ToggleTagOtherOutput window (homeOutput home)))
        | otherwise -> case spotOn tag known of
            Nothing -> pure (Right (arriveFocus arrival order tag window model (addSpot arrival tag window model)))
            Just _ -> fmap (maybe (Left (ToggleTagLastTag window tag)) Right) (leaveTag departure order tag window known home model)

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
tag and stays open, and the focus passes as 'toggleTag' passes it. A
window on this tag alone must close. Where the tag's focus passes to a
staying window, or an output's focus to a shown one, this makes one
debug record under @wm.core@ each, as 'passFocus' and
'passOutputFocus' do. A window on this tag alone makes none here: its
pass comes later, through 'removeWindow'.
-}
closeHere :: Departure -> ViewOrder -> TagId -> WindowId -> Model -> LogW (Either CloseHereError CloseHere)
closeHere departure order tag window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> pure (Left (CloseHereUnknownWindow window))
    Just known -> case (spotOn tag known, windowPlacement known) of
        (Just _, Placed home) -> do
            after <- leaveTag departure order tag window known home model
            pure (Right (maybe ClosesWindow StaysOpen after))
        _ -> pure (Left (CloseHereNotOnTag window tag))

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

{- | A tag's windows, the one with the focus first and then each by when it
last had the focus, most recent first. Nothing if the tag does not exist.
-}
focusHistoryOn :: TagId -> Model -> Maybe [WindowId]
focusHistoryOn tag model = reverse (map snd (IndexedMap.group (ByFocus tag) (modelWindows model))) <$ windowsOn tag model

{- | The windows of these tags of one output, each once, by when each last
had the focus on any of them, most recent first.
-}
focusHistoryAcross :: [TagId] -> Model -> [WindowId]
focusHistoryAcross tags model = nubOrd (map snd (sortOn (Down . fst) [entry | tag <- tags, entry <- IndexedMap.group (ByFocus tag) (modelWindows model)]))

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
    Waiting _ _ -> []
