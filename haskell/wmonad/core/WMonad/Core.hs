{- | The pure model of the window manager.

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
    WindowId (..),
    Event (..),
    EventKind (..),

    -- * The model
    Model,
    initialModel,
    modelWindows,

    -- * Effects
    Effect (..),

    -- * Running
    update,
    run,
) where

import Data.Kind (Type)
import Data.List (mapAccumL)
import Data.Word (Word64)
import WMonad.Core.Layout (MasterRatio, Rect (Rect), defaultMasterRatio, tall)
import WMonad.Core.Random (Gen, Seed (Seed), Stream (LayoutStream), streamGen)

-- | The settings a config chooses.
type Config :: Type
newtype Config = Config
    { configMasterRatio :: MasterRatio
    -- ^ The share of the screen the master window takes.
    }
    deriving stock (Eq, Show)

-- | The settings with no changes.
defaultConfig :: Config
defaultConfig = Config{configMasterRatio = defaultMasterRatio}

-- | A point in time, in milliseconds, as the compositor reports it.
type Time :: Type
newtype Time = Time Word64
    deriving stock (Eq, Ord, Show)

-- | A window, as the compositor names it. A name is never reused.
type WindowId :: Type
newtype WindowId = WindowId Word64
    deriving stock (Eq, Ord, Show)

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
    = -- | The session started, with the random seed and the screen.
      Started !Seed !Rect
    | -- | A window opened.
      WindowOpened !WindowId
    | -- | A window closed.
      WindowClosed !WindowId
    | -- | The screen changed size.
      ScreenResized !Rect
    deriving stock (Eq, Show)

-- | The window manager's state.
type Model :: Type
data Model = Model
    { modelWindows' :: ![WindowId]
    , modelScreen :: !Rect
    , modelNow :: !Time
    , modelGen :: !Gen
    }
    deriving stock (Show)

-- | The state before the session starts.
initialModel :: Model
initialModel =
    Model
        { modelWindows' = []
        , modelScreen = Rect 0 0 0 0
        , modelNow = Time 0
        , modelGen = streamGen (Seed 0) LayoutStream
        }

-- | The windows, master first.
modelWindows :: Model -> [WindowId]
modelWindows = modelWindows'

-- | A command for the compositor.
type Effect :: Type
data Effect
    = -- | Place a window in a rectangle.
      SetGeometry !WindowId !Rect
    deriving stock (Eq, Show)

-- | Apply one event. New windows become the master.
update :: Config -> Event -> Model -> (Model, [Effect])
update config (Event now kind) model =
    let model' = apply kind model{modelNow = now}
     in (model', layout config model')

apply :: EventKind -> Model -> Model
apply kind model = case kind of
    Started seed screen ->
        model{modelScreen = screen, modelGen = streamGen seed LayoutStream}
    WindowOpened w
        | w `elem` modelWindows' model -> model
        | otherwise -> model{modelWindows' = w : modelWindows' model}
    WindowClosed w -> model{modelWindows' = filter (/= w) (modelWindows' model)}
    ScreenResized screen -> model{modelScreen = screen}

layout :: Config -> Model -> [Effect]
layout config model =
    [ SetGeometry w r
    | (w, r) <- tall (configMasterRatio config) (modelScreen model) (modelWindows' model)
    ]

-- | Run a list of events from a model, and collect each event's effects.
run :: Config -> Model -> [Event] -> (Model, [[Effect]])
run config = mapAccumL (flip (update config))
