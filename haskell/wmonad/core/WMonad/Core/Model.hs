{- | The window manager's model: windows, tags and outputs.

A window has one or more tags, and each tag has its own window order
(ADR 0010). A tag belongs to an output (ADR 0025). Only a window stores
which tags it is on, and a tag's order and focus are read from its windows
(ADR 0027). The functions here are the only way to build or change a
'Model', and each one keeps 'validModel' empty.
-}
module WMonad.Core.Model (
    -- * The model
    Model,
    emptyModel,

    -- * Changing it
    connectOutput,
    InsertError (..),
    insertWindow,
    removeWindow,
    stampTime,
    reseed,

    -- * Reading it
    windowIds,
    propsOf,
    tagsOf,
    tagIds,
    windowsOn,
    focusOn,
    outputIds,
    rectOf,
    viewedOn,
    visibleOn,
    focusedOutput,

    -- * Checking it
    Violation (..),
    validModel,
) where

import Control.Applicative ((<|>))
import Data.Kind (Type)
import Data.List (nub, (\\))
import Data.List.NonEmpty (NonEmpty)
import Data.Map.Strict qualified as Map
import Data.Maybe (listToMaybe)
import Data.Set qualified as Set
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout (Rect)
import WMonad.Core.Model.Spot (Spot (Spot, spotFocus, spotRank))
import WMonad.Core.Model.Stored (
    Model (Model, modelFocus, modelGen, modelNow, modelOutputs, modelTags, modelWindows),
    Output (Output, outputRect, outputViews),
    Window (Window, windowOutput, windowProps, windowSpots),
    WindowGroup (ByFocus, ByRank),
 )
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName)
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
        , modelFocus = Nothing
        , modelNow = Time 0
        , modelGen = streamGen (Seed 0) LayoutStream
        }

{- | Connect an output, or change a connected output's rectangle. The
output gets a tag for each name it does not have yet. A new output shows
the first of the names. The first output of all gets the focus.
-}
connectOutput :: [TagName] -> OutputId -> Rect -> Model -> Model
connectOutput names output rect model =
    model
        { modelOutputs = Map.insert output connected (modelOutputs model)
        , modelTags = modelTags model <> Set.fromList (map (TagId output) names)
        , modelFocus = modelFocus model <|> Just output
        }
  where
    connected = case Map.lookup output (modelOutputs model) of
        Just known -> known{outputRect = rect}
        Nothing -> Output{outputRect = rect, outputViews = take 1 names}

-- | Why a window cannot be put into the model.
type InsertError :: Type
newtype InsertError
    = -- | The model holds this window already.
      WindowExists WindowId
    deriving stock (Eq, Show)

{- | Put a new window on one tag, in the master place, with the tag's
focus. A tag exists while a window is on it, so any tag will do.
-}
insertWindow :: WindowId -> WindowProps -> TagId -> Model -> Either InsertError Model
insertWindow window props tag model = case IndexedMap.lookup window (modelWindows model) of
    Just _ -> Left (WindowExists window)
    Nothing -> Right model{modelWindows = IndexedMap.insert window placed (modelWindows model)}
  where
    placed = Window{windowProps = props, windowOutput = tagOutput tag, windowSpots = NonEmptyMap.singleton (tagName tag) spot}
    spot = Spot{spotRank = maybe 0 (subtract 1 . fst) (IndexedMap.groupMin (ByRank tag) (modelWindows model)), spotFocus = nextFocus tag model}

{- | Take a window out of the model, and so out of every tag. Where it had
a tag's focus, the window after it gets the focus, or else the window
before it. An unknown window changes nothing.
-}
removeWindow :: WindowId -> Model -> Model
removeWindow window model = case tagsOf window model of
    Nothing -> model
    Just tags ->
        let passed = foldr (passFocus window) model tags
         in passed{modelWindows = IndexedMap.delete window (modelWindows passed)}

-- | Before a window leaves a tag whose focus it has, give the focus to its neighbor.
passFocus :: WindowId -> TagId -> Model -> Model
passFocus window tag model
    | focusOn tag model /= Just window = model
    | otherwise = case break (== window) (tagWindows tag model) of
        (_, _ : next : _) -> focusTo next
        (before, _) -> maybe model focusTo (listToMaybe (reverse before))
  where
    focusTo other = onSpot other tag (\spot -> spot{spotFocus = nextFocus tag model}) model

-- | A focus stamp above every stamp on the tag.
nextFocus :: TagId -> Model -> Integer
nextFocus tag = maybe 0 ((+ 1) . fst) . IndexedMap.groupMax (ByFocus tag) . modelWindows

-- | Change a window's spot on a tag. A window that is not on the tag stays as it is.
onSpot :: WindowId -> TagId -> (Spot -> Spot) -> Model -> Model
onSpot window tag change model = case IndexedMap.lookup window (modelWindows model) of
    Just known
        | windowOutput known == tagOutput tag ->
            model{modelWindows = IndexedMap.insert window known{windowSpots = NonEmptyMap.adjust change (tagName tag) (windowSpots known)} (modelWindows model)}
    _ -> model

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

-- | A window's tags, in the order of their names. They share one home output.
tagsOf :: WindowId -> Model -> Maybe (NonEmpty TagId)
tagsOf window = fmap windowTagIds . IndexedMap.lookup window . modelWindows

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

-- | The connected outputs, in the order of the ids.
outputIds :: Model -> [OutputId]
outputIds = Map.keys . modelOutputs

-- | A connected output's rectangle.
rectOf :: OutputId -> Model -> Maybe Rect
rectOf output = fmap outputRect . Map.lookup output . modelOutputs

-- | The tags an output shows, the one viewed first at the head.
viewedOn :: OutputId -> Model -> [TagId]
viewedOn output = maybe [] (map (TagId output) . outputViews) . Map.lookup output . modelOutputs

{- | The windows an output shows, in the order of its viewed tags. A window
on two viewed tags appears once, at its place on the tag viewed first.
-}
visibleOn :: OutputId -> Model -> [WindowId]
visibleOn output model = nub (concatMap (`tagWindows` model) (viewedOn output model))

-- | The output with the focus. There is none only while no output is connected.
focusedOutput :: Model -> Maybe OutputId
focusedOutput = modelFocus

-- | One way a model is broken.
type Violation :: Type
data Violation
    = -- | An output shows a tag twice.
      ViewTwice !TagId
    | -- | The focus names an output that is not connected.
      FocusNotConnected !OutputId
    | -- | An output is connected, and no output has the focus.
      NoFocus
    deriving stock (Eq, Show)

{- | Every way the model is broken. A model that this module built gives
none. Tests check that after every step, and so does 'WMonad.Core.step'
when the config asks for it. Nothing about windows and tags can be broken:
only a window stores where it is.
-}
validModel :: Model -> [Violation]
validModel model = concatMap viewViolations (Map.toList (modelOutputs model)) <> focusViolations
  where
    viewViolations (output, connected) = map (ViewTwice . TagId output) (repeated (outputViews connected))
    focusViolations = case modelFocus model of
        Just output -> [FocusNotConnected output | not (Map.member output (modelOutputs model))]
        Nothing -> [NoFocus | not (Map.null (modelOutputs model))]

-- | The elements a list holds more than once, each named once.
repeated :: (Eq a) => [a] -> [a]
repeated xs = nub (xs \\ nub xs)

windowTagIds :: Window -> NonEmpty TagId
windowTagIds known = fmap (TagId (windowOutput known) . fst) (NonEmptyMap.toList (windowSpots known))

tagWindows :: TagId -> Model -> [WindowId]
tagWindows tag = map snd . IndexedMap.group (ByRank tag) . modelWindows
