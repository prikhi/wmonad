{- | The pure core of the window manager.

Every event goes through one pure function, 'update'. Time comes only from
the event, and randomness only from the seeded streams, so the same events
always give the same commands.
-}
module WMonad.Core (
    -- * Config
    Config (..),
    defaultConfig,
    ModelChecks (..),

    -- * Events
    Time (..),
    Event (..),
    EventKind (..),

    -- * Effects
    Effect (..),

    -- * Running
    update,
    run,
    step,
    InvalidModel (..),
) where

import Data.Either (fromRight)
import Data.Kind (Type)
import Data.List (mapAccumL)
import Data.List.NonEmpty (NonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import WMonad.Core.Layout (MasterRatio, Rect, defaultMasterRatio, tall)
import WMonad.Core.Model (
    Model,
    Violation,
    connectOutput,
    focusedOutput,
    insertWindow,
    outputIds,
    rectOf,
    removeWindow,
    reseed,
    stampTime,
    validModel,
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
    { configMasterRatio :: !MasterRatio
    -- ^ The share of the screen the master window takes.
    , configTags :: !(NonEmpty TagName)
    -- ^ The tags every output gets, in the order the bar shows them.
    , configModelChecks :: !ModelChecks
    -- ^ Whether 'step' checks the model after each event.
    }
    deriving stock (Eq, Show)

-- | The settings with no changes: tags @1@ to @9@, and no model checks.
defaultConfig :: Config
defaultConfig =
    Config
        { configMasterRatio = defaultMasterRatio
        , configTags = defaultTagNames
        , configModelChecks = NoModelChecks
        }

-- | Whether 'step' checks the model's invariants.
type ModelChecks :: Type
data ModelChecks
    = -- | Trust the model. This is the default.
      NoModelChecks
    | -- | Run 'validModel' after each event, and refuse a step that leaves the model broken.
      CheckEveryStep
    deriving stock (Eq, Show)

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

-- | Why 'step' refuses an event: what the event left broken in the model.
type InvalidModel :: Type
newtype InvalidModel = InvalidModel (NonEmpty Violation)
    deriving stock (Eq, Show)

{- | Apply one event. A new window becomes the master of the tag that the
focused output shows first. A window that opens while no output shows a
tag is ignored.
-}
update :: Config -> Event -> Model -> (Model, [Effect])
update config (Event now kind) model =
    let model' = apply config kind (stampTime now model)
     in (model', layout config model')

{- | Apply one event as 'update' does, then check the model if the config
asks for 'CheckEveryStep'. A step that leaves the model broken is refused
with what is broken, and the caller keeps the model it had.
-}
step :: Config -> Event -> Model -> Either InvalidModel (Model, [Effect])
step config event model = case configModelChecks config of
    NoModelChecks -> Right result
    CheckEveryStep -> maybe (Right result) (Left . InvalidModel) (NonEmpty.nonEmpty (validModel (fst result)))
  where
    result = update config event model

apply :: Config -> EventKind -> Model -> Model
apply config kind model = case kind of
    Started seed -> reseed seed model
    OutputConnected output rect -> connectOutput (NonEmpty.toList (configTags config)) output rect model
    WindowOpened window props -> case focusedOutput model >>= \output -> listToMaybe (viewedOn output model) of
        Nothing -> model
        Just tag -> fromRight model (insertWindow window props tag model)
    WindowClosed window -> removeWindow window model

layout :: Config -> Model -> [Effect]
layout config model =
    [ SetGeometry window tile
    | output <- outputIds model
    , Just rect <- [rectOf output model]
    , (window, tile) <- tall (configMasterRatio config) rect (visibleOn output model)
    ]

-- | Run a list of events from a model, and collect each event's effects.
run :: Config -> Model -> [Event] -> (Model, [[Effect]])
run config = mapAccumL (flip (update config))
