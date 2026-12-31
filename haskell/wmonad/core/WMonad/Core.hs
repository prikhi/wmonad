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

    -- * Events
    Time (..),
    Event (..),
    EventKind (..),

    -- * Effects
    Effect (..),

    -- * Running
    update,
    commands,
    Shown (..),
    shownOn,
    hidingOf,
    savedState,
    run,
) where

import Control.Applicative ((<|>))
import Data.ByteString (ByteString)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Traversable (mapAccumM)
import WMonad.Core.Layout (
    Bordering (Bordering, borderingChoice, borderingFullscreen, borderingOutputs),
    Borders,
    Frame (frameBorder, frameRect),
    Layout,
    LayoutName,
    Rect,
    Shape (Stacks),
    Tiling,
    activeShape,
    arrangeFramed,
    defaultTiling,
    layoutNames,
    smartBorders,
    tall,
 )
import WMonad.Core.Log (Field (Field), Level (Warn), LogW, Value (TextValue, WindowValue), logWith, target)
import WMonad.Core.Model (
    Arrival,
    ChangePropsError (ChangePropsUnknownWindow),
    Connection (connectionFocus),
    Departure,
    Hiding (Hiding, hidingOrder, hidingPlacing, hidingRefocus),
    Landing,
    Model,
    OpenError (OpenWindowExists),
    OutputOrder (outputOrderPrimary),
    Placing (Placing),
    Refocus,
    ViewOrder,
    byListed,
    byShownOrder,
    changeProps,
    connectOutput,
    defaultArrival,
    defaultConnection,
    focusNeighbor,
    landPointed,
    layoutOn,
    openWindow,
    outputFocus,
    outputIds,
    placeWaiting,
    rectOf,
    refocusUnder,
    removeWindow,
    reseed,
    stampTime,
    tilingOn,
    viewedIn,
    visibleIn,
 )
import WMonad.Core.Model.Saved (SavedError (UnknownVersion, Unreadable), readSaved, restoreSaved, saveModel)
import WMonad.Core.Model.Tag (OutputId, TagName, defaultTagNames)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.Random (Seed)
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
    -- ^ Which windows get a border.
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
    }
    deriving stock (Show)

{- | The settings with no changes: the tall layout, smart borders, tags @1@
to @9@, a new window on the tag that holds the output's focus, a leaving
window's focus passed to its neighbor, and the focus that leaves the
screen with its tag passed to the window now where it was.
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
        , configConnection = defaultConnection
        , configOutputOrder = byListed []
        , configViewOrder = byShownOrder
        , configTags = defaultTagNames
        }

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
    deriving stock (Eq, Show)

-- | A command for the compositor.
type Effect :: Type
data Effect
    = -- | Place a window in a rectangle.
      SetGeometry !WindowId !Rect
    | -- | Draw a window's border, or draw none.
      SetBorder !WindowId !Bool
    | -- | Put a window above the other windows of its output.
      Raise !WindowId
    deriving stock (Eq, Show)

{- | Apply one event. A new window opens on the focused output's viewed
tags that the config's 'Landing' picks, and lands on each as its
'Arrival' says. A window that opens while no output shows a tag waits,
and lands the same way once an output connects (ADR 0033). A window that
opens with the id of one the model holds changes nothing, and makes a
warning record under @wm.core@. A window's new props replace its old ones,
and a change to a window the model does not hold changes nothing, with a
warning record under @wm.core@. The records are made under the session's
log filter, and the filter never changes the model or the commands.
-}
update :: Config -> Event -> Model -> LogW (Model, [Effect])
update config (Event now kind) model = do
    model' <- apply config kind (stampTime now model)
    pure (model', commands config model')

apply :: Config -> EventKind -> Model -> LogW Model
apply config kind model = case kind of
    Started seed -> pure (reseed seed model)
    OutputConnected output rect -> pure (placeWaiting (configArrival config) (configLanding config) (configViewOrder config) (connectOutput (primaryTakes output (configConnection config)) (configTags config) output rect model))
    WindowOpened window props -> case openWindow (configArrival config) (configLanding config) (configViewOrder config) window props model of
        Right opened -> pure opened
        Left (OpenWindowExists known) -> do
            logWith Warn (target "wm.core") [Field "window" (WindowValue known)] "a window opened with an id the model already holds; the model keeps its window"
            pure model
    WindowClosed window -> pure (removeWindow (configDeparture config) (configViewOrder config) window model)
    StateRestored bytes -> case readSaved bytes of
        Right saved -> pure (restoreSaved (configArrival config) (configLanding config) (configViewOrder config) (layoutNamesOf config) saved model)
        Left err -> do
            logWith Warn (target "wm.core") [Field "why" (TextValue (savedErrorText err))] "the state the last WM saved cannot be read; the model is rebuilt from the windows"
            pure model
    WindowChanged window props -> case changeProps window props model of
        Right changed -> pure changed
        Left (ChangePropsUnknownWindow unknown) -> do
            logWith Warn (target "wm.core") [Field "window" (WindowValue unknown)] "a window the model does not hold changed its props; the model is unchanged"
            pure model
  where
    -- The primary output takes the focus when it connects, whatever the connection says.
    primaryTakes output connection
        | outputOrderPrimary (configOutputOrder config) == Just output = connection{connectionFocus = True}
        | otherwise = connection

{- | The commands that place every window of the model, as each cycle's
answer gives them: absolute, so they say where everything is.
-}
commands :: Config -> Model -> [Effect]
commands config model = concat [onOutput (shownOn config model output rect) | output <- outputIds model, Just rect <- [rectOf output model]]
  where
    onOutput shown =
        concat [[SetGeometry window (frameRect frame), SetBorder window (frameBorder frame)] | (window, frame) <- shownFrames shown]
            <> [Raise top | Just top <- [shownRaised shown]]

-- | What an output shows: where it places each window, and which one is on top.
type Shown :: Type
data Shown = Shown
    { shownFrames :: [(WindowId, Frame)]
    -- ^ Each window it shows, with its frame, in the order of its viewed tags.
    , shownRaised :: Maybe WindowId
    {- ^ In a layout that stacks, the output's focused window, which goes on
    top, so it is the only window that shows. An output with no focused
    window puts its first shown window on top, the one a focus step
    forward would take. Nothing in a layout that tiles, or with no window.
    -}
    }
    deriving stock (Eq, Show)

{- | What an output with this rectangle shows. It places its windows with
the layout and the tiling of its first viewed tag in the config's
'ViewOrder', as if the other viewed tags lent it their windows.
-}
shownOn :: Config -> Model -> OutputId -> Rect -> Shown
shownOn config model output rect =
    Shown
        { shownFrames = arrangeFramed bordering layout tiling rect visible
        , shownRaised = if activeShape rect layout == Stacks then outputFocus output model <|> listToMaybe visible else Nothing
        }
  where
    visible = visibleIn (configViewOrder config) output model
    -- No window can be fullscreen until the model has that state.
    bordering = Bordering{borderingChoice = configBorders config, borderingOutputs = length (outputIds model), borderingFullscreen = const False}
    firstViewed = listToMaybe (viewedIn (configViewOrder config) output model)
    layout = maybe (NonEmpty.head (configLayouts config)) (\tag -> layoutOn (configLayouts config) tag model) firstViewed
    tiling = maybe (configTiling config) (\tag -> tilingOn (configTiling config) tag model) firstViewed

{- | What a view toggle needs from the config: its view order, its
'Refocus', and where 'shownOn' places each output's windows.
-}
hidingOf :: Config -> Hiding
hidingOf config =
    Hiding
        { hidingOrder = configViewOrder config
        , hidingRefocus = configRefocus config
        , hidingPlacing = Placing (\output model -> maybe [] (\rect -> [(window, frameRect frame) | (window, frame) <- shownFrames (shownOn config model output rect)]) (rectOf output model))
        }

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
