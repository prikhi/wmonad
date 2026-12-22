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
    run,
) where

import Data.Either (fromRight)
import Data.Kind (Type)
import Data.List (mapAccumL)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (listToMaybe)
import WMonad.Core.Layout (Layout, Rect, Tiling, arrange, defaultTiling, tall)
import WMonad.Core.Model (
    Model,
    connectOutput,
    focusedOutput,
    insertWindow,
    outputIds,
    rectOf,
    removeWindow,
    reseed,
    stampTime,
    viewedOn,
    visibleOn,
 )
import WMonad.Core.Model.Tag (OutputId, TagName, defaultTagNames)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.Random (Seed)
import WMonad.Core.Time (Time (Time))

-- | The settings a config chooses.
type Config :: Type
data Config = Config
    { configTiling :: !Tiling
    -- ^ The master ratio and the master count every tag starts with.
    , configLayouts :: !(NonEmpty Layout)
    -- ^ The layouts a tag can have. Every tag starts with the first.
    , configTags :: !(NonEmpty TagName)
    -- ^ The tags every output gets, in the order the bar shows them.
    }
    deriving stock (Show)

-- | The settings with no changes: the tall layout, and tags @1@ to @9@.
defaultConfig :: Config
defaultConfig =
    Config
        { configTiling = defaultTiling
        , configLayouts = tall :| []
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
    deriving stock (Eq, Show)

-- | A command for the compositor.
type Effect :: Type
data Effect
    = -- | Place a window in a rectangle.
      SetGeometry !WindowId !Rect
    deriving stock (Eq, Show)

{- | Apply one event. A new window becomes the master of the tag that the
focused output shows first. A window that opens while no output shows a
tag is ignored.
-}
update :: Config -> Event -> Model -> (Model, [Effect])
update config (Event now kind) model =
    let model' = apply config kind (stampTime now model)
     in (model', layout config model')

apply :: Config -> EventKind -> Model -> Model
apply config kind model = case kind of
    Started seed -> reseed seed model
    OutputConnected output rect -> connectOutput (configTags config) output rect model
    WindowOpened window props -> case focusedOutput model >>= \output -> listToMaybe (viewedOn output model) of
        Nothing -> model
        Just tag -> fromRight model (insertWindow window props tag model)
    WindowClosed window -> removeWindow window model

layout :: Config -> Model -> [Effect]
layout config model =
    [ SetGeometry window tile
    | output <- outputIds model
    , Just rect <- [rectOf output model]
    , (window, tile) <- arrange first (configTiling config) rect (visibleOn output model)
    ]
  where
    first :| _ = configLayouts config

-- | Run a list of events from a model, and collect each event's effects.
run :: Config -> Model -> [Event] -> (Model, [[Effect]])
run config = mapAccumL (flip (update config))
