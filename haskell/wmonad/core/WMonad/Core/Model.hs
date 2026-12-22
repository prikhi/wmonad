{- | The window manager's model: windows, tags and outputs.

A window has one or more tags, and each tag keeps its own window order
(ADR 0010). A tag belongs to an output (ADR 0025). The functions here are
the only way to build or change a 'Model', and each one keeps 'validModel'
empty.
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
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import WMonad.Core.Layout (Rect)
import WMonad.Core.Model.Order (emptyOrder, insertMaster, orderFocus, orderList, orderMember, orderRemove)
import WMonad.Core.Model.Tag (OutputId, TagId (TagId, tagName, tagOutput), TagName)
import WMonad.Core.Model.Unstable (
    Model (Model, modelFocus, modelGen, modelNow, modelOutputs, modelTags, modelWindows),
    Output (Output, outputRect, outputViews),
    Slot (Single),
    Tag (Tag, tagOrder),
    Window (Window, windowOutput, windowProps, windowTagNames),
 )
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.Random (Seed (Seed), Stream (LayoutStream), streamGen)
import WMonad.Core.Time (Time (Time))

-- | The model before the session starts: no output, no tag and no window.
emptyModel :: Model
emptyModel =
    Model
        { modelWindows = Map.empty
        , modelTags = Map.empty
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
        , modelTags = foldr addTag (modelTags model) names
        , modelFocus = modelFocus model <|> Just output
        }
  where
    connected = case Map.lookup output (modelOutputs model) of
        Just known -> known{outputRect = rect}
        Nothing -> Output{outputRect = rect, outputViews = take 1 names}
    addTag name = Map.insertWith (\_new old -> old) (TagId output name) (Tag emptyOrder)

-- | Why a window cannot be put into the model.
type InsertError :: Type
data InsertError
    = -- | The model holds this window already.
      WindowExists !WindowId
    | -- | The model has no such tag.
      TagMissing !TagId
    deriving stock (Eq, Show)

-- | Put a new window on one tag, in the master place, with the tag's focus.
insertWindow :: WindowId -> WindowProps -> TagId -> Model -> Either InsertError Model
insertWindow window props tag model
    | Map.member window (modelWindows model) = Left (WindowExists window)
    | not (Map.member tag (modelTags model)) = Left (TagMissing tag)
    | otherwise =
        Right
            model
                { modelWindows = Map.insert window placed (modelWindows model)
                , modelTags = Map.adjust (overOrder (insertMaster (Single window))) tag (modelTags model)
                }
  where
    placed = Window{windowProps = props, windowOutput = tagOutput tag, windowTagNames = tagName tag :| []}
    overOrder change (Tag order) = Tag (change order)

-- | Take a window out of the model and out of every tag. An unknown window changes nothing.
removeWindow :: WindowId -> Model -> Model
removeWindow window model = case Map.lookup window (modelWindows model) of
    Nothing -> model
    Just known ->
        model
            { modelWindows = Map.delete window (modelWindows model)
            , modelTags = foldr (Map.adjust leave) (modelTags model) (windowTagIds known)
            }
  where
    leave (Tag order) = Tag (orderRemove (Single window) order)

-- | Record the time of the event the model handles now.
stampTime :: Time -> Model -> Model
stampTime now model = model{modelNow = now}

-- | Start the model's random streams again from a seed.
reseed :: Seed -> Model -> Model
reseed seed model = model{modelGen = streamGen seed LayoutStream}

-- | Every window, in the order of the ids.
windowIds :: Model -> [WindowId]
windowIds = Map.keys . modelWindows

-- | What a window's program reports about it.
propsOf :: WindowId -> Model -> Maybe WindowProps
propsOf window = fmap windowProps . Map.lookup window . modelWindows

-- | A window's tags, the primary tag first. They share one home output.
tagsOf :: WindowId -> Model -> Maybe (NonEmpty TagId)
tagsOf window = fmap windowTagIds . Map.lookup window . modelWindows

-- | Every tag, in the order of the ids.
tagIds :: Model -> [TagId]
tagIds = Map.keys . modelTags

-- | The windows on a tag, master first.
windowsOn :: TagId -> Model -> Maybe [WindowId]
windowsOn tag = fmap tagWindows . Map.lookup tag . modelTags

-- | The focused window of a tag.
focusOn :: TagId -> Model -> Maybe WindowId
focusOn tag model = do
    Single window <- orderFocus . tagOrder =<< Map.lookup tag (modelTags model)
    pure window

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
visibleOn output model = nub (concatMap (maybe [] tagWindows . (`Map.lookup` modelTags model)) (viewedOn output model))

-- | The output with the focus. There is none only while no output is connected.
focusedOutput :: Model -> Maybe OutputId
focusedOutput = modelFocus

-- | One way a model is broken.
type Violation :: Type
data Violation
    = -- | A window lists a tag that does not exist.
      WindowTagMissing !WindowId !TagId
    | -- | A window lists a tag twice.
      WindowTagTwice !WindowId !TagId
    | -- | A window lists a tag whose order does not hold the window.
      WindowNotInOrder !WindowId !TagId
    | -- | A tag's order holds a window that does not list the tag.
      OrderWindowUnlisted !TagId !WindowId
    | -- | An output shows a tag that does not exist.
      ViewMissing !TagId
    | -- | An output shows a tag twice.
      ViewTwice !TagId
    | -- | The focus names an output that is not connected.
      FocusNotConnected !OutputId
    | -- | An output is connected, and no output has the focus.
      NoFocus
    deriving stock (Eq, Show)

{- | Every way the model is broken. A model that this module built gives
none. Tests check that after every step, and so does
'WMonad.Core.update' when the config asks for it.
-}
validModel :: Model -> [Violation]
validModel model =
    concatMap windowViolations (Map.toList (modelWindows model))
        <> [ OrderWindowUnlisted tag window
           | (tag, known) <- Map.toList (modelTags model)
           , window <- tagWindows known
           , not (lists window tag)
           ]
        <> concatMap viewViolations (Map.toList (modelOutputs model))
        <> focusViolations
  where
    lists window tag = maybe False (elem tag . windowTagIds) (Map.lookup window (modelWindows model))
    windowViolations (window, known) =
        let tags = NonEmpty.toList (windowTagIds known)
         in map (WindowTagTwice window) (repeated tags)
                <> concatMap (tagViolations window) (nub tags)
    tagViolations window tag = case Map.lookup tag (modelTags model) of
        Nothing -> [WindowTagMissing window tag]
        Just (Tag order) -> [WindowNotInOrder window tag | not (orderMember (Single window) order)]
    viewViolations (output, connected) =
        let views = map (TagId output) (outputViews connected)
         in map ViewTwice (repeated views)
                <> [ViewMissing tag | tag <- nub views, not (Map.member tag (modelTags model))]
    focusViolations = case modelFocus model of
        Just output -> [FocusNotConnected output | not (Map.member output (modelOutputs model))]
        Nothing -> [NoFocus | not (Map.null (modelOutputs model))]

-- | The elements a list holds more than once, each named once.
repeated :: (Eq a) => [a] -> [a]
repeated xs = nub (xs \\ nub xs)

windowTagIds :: Window -> NonEmpty TagId
windowTagIds known = fmap (TagId (windowOutput known)) (windowTagNames known)

tagWindows :: Tag -> [WindowId]
tagWindows (Tag order) = [window | Single window <- orderList order]
