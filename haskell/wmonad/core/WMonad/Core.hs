{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | The pure core of the window manager.

Every event goes through one pure function, 'update'. Time comes only from
the event, and randomness only from the seeded streams, so the same events
always give the same commands.
-}
module WMonad.Core (
    -- * Config
    Config (..),
    defaultConfig,
    configHoldsNoRawFunctions,

    -- * Stock code in the place of config code
    StandIn (..),
    standInFor,
    StandIns (..),
    standsIn,
    addStandIn,
    withStandIns,
    placeStandIns,

    -- * Events
    Time (..),
    Event (..),
    EventKind (..),

    -- * Effects
    Effect (..),

    -- * Running
    update,
    commands,
    focusOf,
    answerWarp,
    Shown (..),
    shownOn,
    hidingOf,
    savedState,
    run,

    -- * Floating windows
    FloatTiledError (..),
    floatTiled,
    focusRaise,
) where

import Data.Bifunctor (first)
import Data.ByteString (ByteString)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (isJust, listToMaybe)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Traversable (mapAccumM)
import GHC.Generics (Generic)
import WMonad.Core.Budget (FaultBudget, StepBudget, defaultFaultBudget, defaultStepBudget)
import WMonad.Core.ConfigCode (ChoiceKind (BordersChoice, CountEdgeChoice, DepartureChoice, FocusStyleChoice, LandingChoice, MoveChoice, NearnessChoice, OutputOrderChoice, OutputStartChoice, PlaceChoice, RatioEdgeChoice, RefocusChoice, SteppingChoice, ViewOrderChoice, WarpChoice), Slot (ChoiceSlot, LayoutSlot), Subject (ChoiceSubject, LayoutSubject), inLayoutSlot)
import WMonad.Core.Layout (
    Bordering (Bordering, borderingChoice, borderingFloats, borderingFullscreen, borderingOutputs),
    Borders,
    Frame (Frame, frameBorder, frameRect),
    Framing (Framing, framingAlone, framingFullscreen, framingOutputs),
    Layout,
    LayoutName,
    Point,
    Rect,
    Shape (Stacks),
    Tiling,
    activeShape,
    arrangeFramed,
    bordersName,
    bordersPick,
    defaultTiling,
    layoutNames,
    smartBorders,
    tall,
 )
import WMonad.Core.Log (Field (Field), Level (Debug, Warn), LogW, Value (TextValue, WindowValue), logWith, target)
import WMonad.Core.Model (
    Arrival (arrivalPlace),
    ChangePropsError (ChangePropsUnknownWindow),
    Connection (connectionFocus, connectionStart),
    Departure,
    FloatError (FloatFloats, FloatUnknownWindow, FloatWaiting),
    FocusOutputError (FocusNotConnected),
    Hiding (Hiding, hidingOrder, hidingPlacing, hidingRefocus),
    Landing,
    Model,
    OpenError (OpenWindowExists),
    OutputOrder (outputOrderPrimary),
    Placing (Placing, placingOn, placingOnTop),
    Refocus,
    ViewOrder,
    byListed,
    byShownOrder,
    changeProps,
    connectOutput,
    defaultArrival,
    defaultConnection,
    departureName,
    floatWindow,
    floatsIn,
    focusNeighbor,
    focusOutput,
    focusShown,
    focusedOutput,
    landPointed,
    landingName,
    openWindow,
    outputFocus,
    outputIds,
    outputOrderName,
    outputStartName,
    placeName,
    placeWaiting,
    placedLayoutOn,
    pointerAt,
    propsOf,
    raiseFocused,
    rectOf,
    refocusName,
    refocusUnder,
    removeWindow,
    reseed,
    stampTime,
    tiledIn,
    tilingOn,
    uncoverFocused,
    viewOrderName,
    viewedIn,
    visibleIn,
 )
import WMonad.Core.Model.Saved (SavedError (UnknownVersion, Unreadable), readSaved, restoreSaved, saveModel)
import WMonad.Core.Model.Stored (FloatPlace (floatRaisedAt, floatRect))
import WMonad.Core.Model.Tag (OutputId, TagName, defaultTagNames, outputIdText)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.Model.Windows (focusHistoryAcross)
import WMonad.Core.NoRawFunctions (noRawFunctions)
import WMonad.Core.Pointer (
    FocusClick (ClickPasses),
    FocusStyle,
    PointerKind (Clicked, Entered),
    Pointing (Pointing, pointingKind, pointingUnder),
    Under (UnderOutput, UnderWindow),
    Warp,
    Warping (Warping, warpingOutputChanged, warpingPointer, warpingTo),
    focusOnEnter,
    focusStyleFocuses,
    focusStyleName,
    noWarp,
    warpName,
    warpPick,
 )
import WMonad.Core.Random (Seed)
import WMonad.Core.Stacking (FloatOversize (OversizeFromMiddle), FocusRaise (KeepStacking, RaiseOnFocus), Layers (Layers, layersFloats, layersTiled, layersTop), fitFloat, floatRectIn, stackRaises)
import WMonad.Core.Time (Time (Time))

-- | The settings a config chooses.
type Config :: Type
data Config = Config
    { configTiling :: !Tiling
    {- ^ The master ratio and the master count of every tag on which no
    layout command set its own.
    -}
    , configLayouts :: !(NonEmpty Layout)
    {- ^ The layouts a tag can have, in the order the layout commands step
    through them. Every tag starts with the first.
    -}
    , configArrival :: !Arrival
    -- ^ Where a new window lands on its tag, and whether it takes the focus.
    , configDeparture :: !Departure
    -- ^ Which window gets a tag's focus when the window that has it leaves.
    , configLanding :: !Landing
    -- ^ Which of the focused output's viewed tags a new window opens on.
    , configRefocus :: !Refocus
    {- ^ Which window takes an output's focus when the tag the output points
    at leaves the view and takes the focused window off the screen.
    -}
    , configBorders :: !Borders
    -- ^ Which windows get a border, floating ones too.
    , configFloatOversize :: !FloatOversize
    {- ^ Where a floating window goes on an axis along which it is longer
    than its output, such as after it moves to a smaller output.
    -}
    , configFocusRaise :: !FocusRaise
    {- ^ Whether a floating window that takes an output's focus goes above
    every other floating window.
    -}
    , configConnection :: !Connection
    -- ^ Which tag an output shows when it first connects, and whether it takes the focus.
    , configOutputOrder :: !OutputOrder
    {- ^ The order of the outputs for the actions that step through them.
    The default lists none, so it is by position, until a config names
    its outputs.
    -}
    , configViewOrder :: !ViewOrder
    -- ^ Whose order comes first when an output shows several tags.
    , configTags :: !(NonEmpty TagName)
    -- ^ The tags every output gets, in the order the bar shows them.
    , configFocusStyle :: !FocusStyle
    -- ^ Which of the user's pointer moves and clicks give their window the focus.
    , configFocusClick :: !FocusClick
    -- ^ Whether a click on a window that does not have the focus reaches its program.
    , configWarp :: !Warp
    -- ^ Where the pointer goes when the focus moves without it.
    , configStepBudget :: !StepBudget
    {- ^ The longest one step of the WM may run before the WM stops it. The
    WM then runs the step once more with the stock config in the place of
    all config code. When that attempt runs longer too, the WM drops the
    step whole.
    -}
    , configFaultBudget :: !FaultBudget
    {- ^ How many throws of the code of one layout at its place on a tag,
    or of one kind of choice, and apart from them how many steps it runs
    past the step budget, may come within a window of time before the WM
    quarantines it and runs stock code in its place.
    -}
    , configStandIns :: !StandIns
    {- ^ The layouts whose code the WM does not run, as a 'Slot' gives each
    one: the stock tall layout places their windows instead. The step guard
    sets them for each attempt at a step. A config has none.
    -}
    }
    deriving stock (Show, Generic)

{- | The rule that a 'Config' holds its code only in config code, which its
layouts and named choices make, checked while the library builds: a
raw function in any of its types stops the build with an error that
names the field (@docs\/architecture.md@, section 5.1).
-}
configHoldsNoRawFunctions :: Text
configHoldsNoRawFunctions = noRawFunctions (Proxy @Config)

{- | The settings with no changes: the tall layout, smart borders, tags @1@
to @9@, a new window on the tag that holds the output's focus, a leaving
window's focus passed to its neighbor, the focus that leaves the
screen with its tag passed to the window now where it was, the focus
on the window the pointer enters or the user clicks, the click that
focuses a window passed to its program, no pointer warp, a floating
window longer than its output from the output's middle, a floating
window that takes the focus raised above the others, a step budget of
50 ms, and a fault budget of 10 failures of one kind in 60 s, for each
layout on each tag and for each choice.
-}
defaultConfig :: Config
defaultConfig =
    Config
        { configTiling = defaultTiling
        , configLayouts = tall :| []
        , configArrival = defaultArrival
        , configDeparture = focusNeighbor
        , configLanding = landPointed
        , configRefocus = refocusUnder
        , configBorders = smartBorders
        , configFloatOversize = OversizeFromMiddle
        , configFocusRaise = RaiseOnFocus
        , configConnection = defaultConnection
        , configOutputOrder = byListed []
        , configViewOrder = byShownOrder
        , configTags = defaultTagNames
        , configFocusStyle = focusOnEnter
        , configFocusClick = ClickPasses
        , configWarp = noWarp
        , configStepBudget = defaultStepBudget
        , configFaultBudget = defaultFaultBudget
        , configStandIns = StandInsFor []
        }

{- | Stock code that the WM runs in the place of config code, where that
code runs: the stock 'tall' layout for a layout, and the default
config's choice for a choice.
-}
type StandIn :: Type
data StandIn = StandIn
    { standInSubject :: !Subject
    -- ^ The stock code, as a user reads it.
    , standInPlaced :: Config -> Config
    -- ^ The config with this stock code in the place of the config code.
    }

-- | Shown as its subject, since it holds a function.
instance Show StandIn where
    showsPrec d standIn = showParen (d > 10) (showString "StandIn " . showsPrec 11 (standInSubject standIn))

{- | The stock code for the config code that runs there, if it has any. A choice that
a command takes, not the config, such as a 'WMonad.Core.Layout.RatioEdge',
has none, since no step runs a command before the bindings (#51).
-}
standInFor :: Slot -> Maybe StandIn
standInFor = \case
    LayoutSlot tag place -> Just StandIn{standInSubject = LayoutSubject (NonEmpty.head (layoutNames tall)), standInPlaced = \config -> config{configStandIns = addStandIn (LayoutSlot tag place) (configStandIns config)}}
    ChoiceSlot kind -> case kind of
        PlaceChoice -> held (placeName stockPlace) (\config -> config{configArrival = (configArrival config){arrivalPlace = stockPlace}})
        LandingChoice -> held (landingName (configLanding stock)) (\config -> config{configLanding = configLanding stock})
        DepartureChoice -> held (departureName (configDeparture stock)) (\config -> config{configDeparture = configDeparture stock})
        RefocusChoice -> held (refocusName (configRefocus stock)) (\config -> config{configRefocus = configRefocus stock})
        OutputStartChoice -> held (outputStartName stockStart) (\config -> config{configConnection = (configConnection config){connectionStart = stockStart}})
        BordersChoice -> held (bordersName (configBorders stock)) (\config -> config{configBorders = configBorders stock})
        FocusStyleChoice -> held (focusStyleName (configFocusStyle stock)) (\config -> config{configFocusStyle = configFocusStyle stock})
        WarpChoice -> held (warpName (configWarp stock)) (\config -> config{configWarp = configWarp stock})
        OutputOrderChoice -> held (outputOrderName (configOutputOrder stock)) (\config -> config{configOutputOrder = configOutputOrder stock})
        ViewOrderChoice -> held (viewOrderName (configViewOrder stock)) (\config -> config{configViewOrder = configViewOrder stock})
        RatioEdgeChoice -> Nothing
        CountEdgeChoice -> Nothing
        MoveChoice -> Nothing
        SteppingChoice -> Nothing
        NearnessChoice -> Nothing
      where
        held name placed = Just StandIn{standInSubject = ChoiceSubject kind name, standInPlaced = placed}
  where
    stock = defaultConfig
    stockPlace = arrivalPlace (configArrival stock)
    stockStart = connectionStart (configConnection stock)

{- | The config with stock code in the place of the config code that runs
where each of these says, for the code that has stock code, and in no
other place.
-}
withStandIns :: [Slot] -> Config -> Config
withStandIns slots config = foldr (maybe id standInPlaced . standInFor) config{configStandIns = StandInsFor []} slots

{- | The config code that the WM replaces with stock code ('standInFor')
in an attempt at a step.
-}
type StandIns :: Type
data StandIns
    = -- | The stock code replaces the config code that runs where these say, and no other code.
      StandInsFor ![Slot]
    | {- | The stock code replaces all config code that has stock code: the
      stock tall layout replaces each layout, on each tag, and the default
      config's choice replaces each choice of the config. A choice that a
      command takes has no stock code, so the WM runs it as it is (#51).
      -}
      EveryStandIn
    deriving stock (Eq, Show, Generic)

-- | Whether the stock code replaces the config code that runs there.
standsIn :: StandIns -> Slot -> Bool
standsIn = \case
    StandInsFor slots -> (`elem` slots)
    EveryStandIn -> isJust . standInFor

{- | The same, with the stock code in the place of the config code that
runs there too. Each place is added once.
-}
addStandIn :: Slot -> StandIns -> StandIns
addStandIn slot = \case
    StandInsFor slots
        | slot `elem` slots -> StandInsFor slots
        | otherwise -> StandInsFor (slot : slots)
    EveryStandIn -> EveryStandIn

-- | The config with the stock code in the places that these give, and in no other place.
placeStandIns :: StandIns -> Config -> Config
placeStandIns = \case
    StandInsFor slots -> withStandIns slots
    EveryStandIn -> \config -> (withStandIns [ChoiceSlot kind | kind <- [minBound .. maxBound]] config){configStandIns = EveryStandIn}

-- | One event from the compositor, with the time it happened.
type Event :: Type
data Event = Event
    { eventNow :: !Time
    -- ^ When the event happened.
    , eventKind :: !EventKind
    -- ^ What happened.
    }
    deriving stock (Eq, Show)

-- | What an event reports.
type EventKind :: Type
data EventKind
    = -- | The session started, with the random seed.
      Started !Seed
    | -- | An output was connected, or a connected output changed its rectangle.
      OutputConnected !OutputId !Rect
    | -- | A window opened.
      WindowOpened !WindowId !WindowProps
    | -- | A window closed.
      WindowClosed !WindowId
    | -- | A window's program reports new props for it: its title or app id changed.
      WindowChanged !WindowId !WindowProps
    | {- | The state the last WM saved, which the compositor handed on in
      this WM's first cycle, after the cycle's other events.
      -}
      StateRestored !ByteString
    | -- | The user moved the pointer into a window.
      PointerEntered !WindowId
    | -- | The user pressed a pointer button on a window.
      PointerClicked !WindowId
    | -- | The user moved the pointer onto an output's empty part: a part where no window is.
      PointerEnteredOutput !OutputId
    | -- | The user pressed a pointer button on an output's empty part.
      PointerClickedOutput !OutputId
    deriving stock (Eq, Show)

-- | A command for the compositor.
type Effect :: Type
data Effect
    = -- | Place a window in a rectangle.
      SetGeometry !WindowId !Rect
    | -- | Draw a window's border, or draw none.
      SetBorder !WindowId !Bool
    | {- | Put a window above every other window, of every output: the
      compositor keeps one stack for all outputs.
      -}
      Raise !WindowId
    | {- | Give the keyboard to a window, or to no window, and say what a
      click on another window does.
      -}
      Focus !(Maybe WindowId) !FocusClick
    | -- | Move the pointer to a point in the layout of the outputs.
      WarpPointer !Point
    deriving stock (Eq, Show)

{- | Apply one event. A new window opens on the focused output's viewed
tags that the config's 'Landing' picks, and lands on each as its
'Arrival' says. A window that opens while no output shows a tag waits,
and lands the same way once an output connects (ADR 0033). A window that
opens with the id of one the model holds changes nothing, and makes a
warning record under @wm.core@. A window's new props replace its old ones,
and a change to a window the model does not hold changes nothing, with a
warning record under @wm.core@. A pointer enter or click gives its
window the focus when the config's 'FocusStyle' says so; an enter or a
click on a window the model does not show changes nothing, with a debug
record. An enter or click on an output's empty part gives that output
the focus in the same way, unless it has the focus already; on an
output the model does not hold, it changes nothing, with a debug record.
A step asks for no warp: 'answerWarp' gives a whole answer's. The
records are made under the session's log filter, and the filter never
changes the model or the commands. A floating window that the event gives
the focus, or a focused one the event lets another floating window
cover, goes above every other floating window when the config's
'FocusRaise' says so ('focusRaise'). A restore keeps the stacking the
saved state has, and raises only a focused float that another float
covers.
-}
update :: Config -> Event -> Model -> LogW (Model, [Effect])
update config (Event now kind) model = do
    let stamped = stampTime now model
    model' <- raised <$> apply config kind stamped
    pure (model', commands config model')
  where
    -- A restore keeps the stacking the last WM saved, but for a focused float another one covers.
    raised = case kind of
        StateRestored _ -> case configFocusRaise config of
            RaiseOnFocus -> uncoverFocused (configViewOrder config)
            KeepStacking -> id
        _ -> focusRaise config (stampTime now model)

apply :: Config -> EventKind -> Model -> LogW Model
apply config kind model = case kind of
    Started seed -> pure (reseed seed model)
    OutputConnected output rect -> do
        connected <- connectOutput (primaryTakes output (configConnection config)) (configTags config) output rect model
        placeWaiting (configArrival config) (configLanding config) (configViewOrder config) connected
    WindowOpened window props -> do
        opened <- openWindow (configArrival config) (configLanding config) (configViewOrder config) window props model
        case opened of
            Right placed -> pure placed
            Left (OpenWindowExists known) -> do
                logWith Warn (target "wm.core") [Field "window" (WindowValue known)] "a window opened with an id the model already holds; the model keeps its window"
                pure model
    WindowClosed window -> removeWindow (configDeparture config) (configViewOrder config) window model
    StateRestored bytes -> case readSaved bytes of
        Right saved -> restoreSaved (configArrival config) (configLanding config) (configViewOrder config) (layoutNamesOf config) saved model
        Left err -> do
            logWith Warn (target "wm.core") [Field "why" (TextValue (savedErrorText err))] "the state the last WM saved cannot be read; the model is rebuilt from the windows"
            pure model
    WindowChanged window props -> case changeProps window props model of
        Right changed -> pure changed
        Left (ChangePropsUnknownWindow unknown) -> do
            logWith Warn (target "wm.core") [Field "window" (WindowValue unknown)] "a window the model does not hold changed its props; the model is unchanged"
            pure model
    PointerEntered window -> pointed Entered window
    PointerClicked window -> pointed Clicked window
    PointerEnteredOutput output -> pointedOutput Entered output
    PointerClickedOutput output -> pointedOutput Clicked output
  where
    focuses pointer under = focusStyleFocuses (configFocusStyle config) Pointing{pointingKind = pointer, pointingUnder = under}
    pointed pointer window = case propsOf window model of
        Nothing -> unshown window
        Just props
            | not (focuses pointer (UnderWindow props)) -> pure model
            | snd (focusOf config model) == Just window -> pure model
            | otherwise -> either (const (unshown window)) pure (focusShown (configViewOrder config) window model)
    unshown window = do
        logWith Debug (target "wm.core") [Field "window" (WindowValue window)] "the pointer met a window the model does not show; the focus stays"
        pure model
    pointedOutput pointer output
        | not (focuses pointer (UnderOutput output)) = pure model
        | focusedOutput model == Just output = pure model
        | otherwise = case focusOutput output model of
            Right focused -> pure focused
            Left (FocusNotConnected _) -> do
                logWith Debug (target "wm.core") [Field "output" (TextValue (outputIdText output))] "the pointer met an output the model does not hold; the focus stays"
                pure model
    -- The primary output takes the focus when it connects, whatever the connection says.
    primaryTakes output connection
        | outputOrderPrimary (configOutputOrder config) == Just output = connection{connectionFocus = True}
        | otherwise = connection

{- | The commands that place every window of the model, as each cycle's
answer gives them: absolute, so they say where everything is. After every
output's geometries and borders come the raises of all outputs, in the
one order 'stackRaises' gives, because a raise lifts a window above the
windows of every output. So the floating windows lie above every tiled
layer in the order they were raised, whatever order the compositor held,
a window that just opened included.
-}
commands :: Config -> Model -> [Effect]
commands config model =
    Focus (snd (focusOf config model)) (configFocusClick config)
        : concat [[SetGeometry window (frameRect frame), SetBorder window (frameBorder frame)] | shown <- shownAll, (window, frame) <- shownFrames shown]
            <> map Raise (stackRaises (map shownLayers shownAll))
  where
    shownAll = [shownOn config model output rect | output <- outputIds model, Just rect <- [rectOf output model]]

{- | The focused output, if an output is connected, and its focused window,
if it shows one.
-}
focusOf :: Config -> Model -> (Maybe OutputId, Maybe WindowId)
focusOf config model = (output, output >>= \focused -> outputFocus (configViewOrder config) focused model)
  where
    output = focusedOutput model

{- | The warp of a cycle's answer, if the config's 'Warp' picks one: from
the model the cycle started with, and each step that ran, in order, with
its event and the model after it. A warp is not absolute, so an answer
carries one at most.

The focus is measured from where it was when the cycle started to where
it is at its end, so a step that moves the focus to another output is
never undone by a later step on that output. A pointer enter or click
that moved the focus left the pointer where the user put it, so the
measure starts again after it. A cycle with a restored state, or with
the session's start, never warps. The warp sees where the pointer is,
the focused window's rectangle, or the focused output's when that shows
no window, and whether the focused output changed.
-}
answerWarp :: Config -> Model -> [(EventKind, Model)] -> Maybe Effect
answerWarp config start = go (Just start) start
  where
    go from end [] = from >>= \before -> warpOf config before end
    go from current ((kind, after) : rest) = go (measured kind current after from) after rest
    measured kind before after from = case kind of
        StateRestored _ -> Nothing
        Started _ -> Nothing
        PointerEntered _ -> pointerMoved
        PointerClicked _ -> pointerMoved
        PointerEnteredOutput _ -> pointerMoved
        PointerClickedOutput _ -> pointerMoved
        OutputConnected _ _ -> from
        WindowOpened _ _ -> from
        WindowClosed _ -> from
        WindowChanged _ _ -> from
      where
        pointerMoved
            | focusOf config before /= focusOf config after = after <$ from
            | otherwise = from

-- | The warp the config's 'Warp' picks for a focus that moved from the model before to the model after, if it moved.
warpOf :: Config -> Model -> Model -> Maybe Effect
warpOf config before after
    | focusOf config before == focusOf config after = Nothing
    | otherwise = do
        pointer <- pointerAt after
        output <- fst (focusOf config after)
        outputRect <- rectOf output after
        let to = maybe outputRect (windowRect output outputRect) (snd (focusOf config after))
        WarpPointer <$> warpPick (configWarp config) Warping{warpingPointer = pointer, warpingTo = to, warpingOutputChanged = fst (focusOf config before) /= Just output}
  where
    windowRect output outputRect window = maybe outputRect frameRect (lookup window (shownFrames (shownOn config after output outputRect)))

-- | What an output shows: where it places each window, and how they lie on each other.
type Shown :: Type
data Shown = Shown
    { shownFrames :: [(WindowId, Frame)]
    {- ^ Each window it shows, with its frame, in the order of its viewed
    tags: a floating window at its place in that order.
    -}
    , shownLayers :: Layers WindowId
    {- ^ Its windows by layer. In a layout that stacks, the tiled window on
    top is the output's focused window, or, while a floating window has
    the focus, the tiled window that had it last on any tag the output
    shows.
    -}
    }
    deriving stock (Eq, Show)

{- | What an output with this rectangle shows. It places its tiled windows
with the layout and the tiling of its first viewed tag in the config's
'ViewOrder', as if the other viewed tags lent it their windows. When the
config replaces that layout on that tag ('configStandIns'), 'tall'
places them. A throw in the layout's code names where it runs: its place
in the config's list, on that tag. Each floating window shows where it
floats, placed on the output as 'fitFloat' places it under the config's
'FloatOversize'. The config's border choice decides each window's
border, a floating window's too. A window is alone only when it is the
only window the output shows, tiled or floating (ADR 0030).
-}
shownOn :: Config -> Model -> OutputId -> Rect -> Shown
shownOn config model output rect =
    Shown
        { shownFrames = [(window, frame) | window <- visibleIn order output model, Just frame <- [Map.lookup window framed]]
        , shownLayers = Layers{layersTiled = tiled, layersTop = top, layersFloats = [(window, floatRaisedAt place) | (window, place) <- floats]}
        }
  where
    order = configViewOrder config
    tiled = tiledIn order output model
    floats = floatsIn order output model
    framed = Map.fromList (slotted (arrangeFramed bordering layout tiling rect tiled) <> map floatFrame floats)
    floatFrame (window, place) = (window, Frame{frameRect = fitFloat (configFloatOversize config) rect (floatRect place), frameBorder = bordersPick (configBorders config) Framing{framingAlone = null tiled && length floats == 1, framingOutputs = outputs, framingFullscreen = False}})
    outputs = length (outputIds model)
    -- No window can be fullscreen until the model has that state.
    bordering = Bordering{borderingChoice = configBorders config, borderingOutputs = outputs, borderingFullscreen = const False, borderingFloats = length floats}
    firstViewed = listToMaybe (viewedIn order output model)
    placed = fmap (\tag -> (tag, placedLayoutOn (configLayouts config) tag model)) firstViewed
    layout = case placed of
        Nothing -> NonEmpty.head (configLayouts config)
        Just (tag, (place, picked))
            | standsIn (configStandIns config) (LayoutSlot tag place) -> tall
            | otherwise -> picked
    -- The list's head holds the layout's rectangles, each forced.
    slotted = maybe id (\(tag, (place, _)) -> inLayoutSlot tag place) placed
    tiling = maybe (configTiling config) (\tag -> tilingOn (configTiling config) tag model) firstViewed
    top
        | activeShape rect layout /= Stacks = Nothing
        | otherwise = case outputFocus order output model of
            Just focused | focused `elem` tiled -> Just focused
            _ -> listToMaybe (filter (`elem` tiled) (focusHistoryAcross (viewedIn order output model) model) <> tiled)

{- | After a change from the model before to the model after, raise each
floating window that took the focus above every other floating window,
as 'raiseFocused' raises them, when the config's 'FocusRaise' is
'RaiseOnFocus'. With 'KeepStacking', the model after stays as it is.
-}
focusRaise :: Config -> Model -> Model -> Model
focusRaise config before after = case configFocusRaise config of
    RaiseOnFocus -> raiseFocused (configViewOrder config) before after
    KeepStacking -> after

-- | Why 'floatTiled' cannot make a window float.
type FloatTiledError :: Type
data FloatTiledError
    = -- | No output shows the window, so its layout gives it no rectangle.
      FloatTiledHidden !WindowId
    | -- | The window floats already.
      FloatTiledFloats !WindowId
    deriving stock (Eq, Show)

{- | Make a shown window float where its layout places it now, as
'floatWindow' makes it float: above every other floating window, with
the focus. The rectangle is the window's tiled one. The default is to be
the size the window's program last asked for, and the tiled rectangle
its other choice (issue #596). Until then, only the tiled rectangle is
built.
-}
floatTiled :: Config -> WindowId -> Model -> LogW (Either FloatTiledError Model)
floatTiled config window model = case [(outputRect, frameRect frame) | output <- outputIds model, Just outputRect <- [rectOf output model], (shown, frame) <- shownFrames (shownOn config model output outputRect), shown == window] of
    (outputRect, tile) : _ -> first refused <$> floatWindow (configViewOrder config) (floatRectIn outputRect tile) window model
    [] -> pure (Left (FloatTiledHidden window))
  where
    -- A shown window is placed, so the one refusal left is a window that floats already.
    refused = \case
        FloatFloats floating -> FloatTiledFloats floating
        FloatUnknownWindow unknown -> FloatTiledHidden unknown
        FloatWaiting waiting -> FloatTiledHidden waiting

{- | What a view toggle needs from the config: its view order, its
'Refocus', and where 'shownOn' places each output's windows.
-}
hidingOf :: Config -> Hiding
hidingOf config =
    Hiding
        { hidingOrder = configViewOrder config
        , hidingRefocus = configRefocus config
        , hidingPlacing = Placing{placingOn = \output -> maybe [] placed . shown output, placingOnTop = \output -> maybe [] onTop . shown output}
        }
  where
    shown output model = shownOn config model output <$> rectOf output model
    placed s = [(window, frameRect frame) | (window, frame) <- shownFrames s]
    onTop s = [(window, frameRect frame) | window <- reverse (stackRaises [shownLayers s]), Just frame <- [lookup window (shownFrames s)]]

{- | The state to save for the next WM after mod+q (@docs\/architecture.md@,
section 4.4): the same model under the same config gives the same bytes.
-}
savedState :: Config -> Model -> ByteString
savedState config = saveModel (layoutNamesOf config)

-- | The names of each layout in the config's list, in its order.
layoutNamesOf :: Config -> [NonEmpty LayoutName]
layoutNamesOf = map layoutNames . NonEmpty.toList . configLayouts

-- | Why a saved state could not be read, for the log.
savedErrorText :: SavedError -> Text
savedErrorText = \case
    UnknownVersion version -> "version " <> Text.pack (show version) <> ", which this WM does not read"
    Unreadable why -> why

-- | Run a list of events from a model, and collect each event's effects and records.
run :: Config -> Model -> [Event] -> LogW (Model, [[Effect]])
run config = mapAccumM (flip (update config))
