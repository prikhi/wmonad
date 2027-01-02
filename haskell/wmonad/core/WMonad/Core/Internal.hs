{-# LANGUAGE RoleAnnotations #-}

{- | The types at the root of the core, in one module so that they can
name each other: the config, the commands for the compositor, and the
monad that config actions run in ("WMonad.Core.Act"). "WMonad.Core" and
"WMonad.Core.Act" re-export them. Only the core's own modules import
this one.
-}
module WMonad.Core.Internal (
    -- * Config
    Config (..),
    StandIns (..),
    Binding (..),

    -- * Effects
    Effect (..),

    -- * Actions
    Act (..),
    Seen (..),
    Done (..),
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty)
import Data.Text (Text)
import GHC.Generics (Generic)
import WMonad.Core.Budget (FaultBudget, StepBudget)
import WMonad.Core.ConfigCode (ConfigCode, Slot, codePlace)
import WMonad.Core.Key (Key)
import WMonad.Core.Layout (Borders, Layout, Point, Rect, Tiling)
import WMonad.Core.Log (Filter, LogRecord, Logs (emit, thresholdOf), thresholdFor)
import WMonad.Core.Model (Arrival, Connection, Departure, Landing, Model, OutputOrder, Refocus, ViewOrder)
import WMonad.Core.Model.Tag (TagName)
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Pointer (FocusClick, FocusStyle, Warp)
import WMonad.Core.Stacking (FloatOversize, FocusRaise)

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
    , configKeys :: [Binding]
    {- ^ The keys the config binds, in its order. The WM checks them when
    it loads the config, and a keymap that fails the check is a config
    that fails to load. Lazy, so a binding whose key is a plain string
    that is no key fails in that check, which names it.
    -}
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

{- | A key that the config binds: the key, what it does, and how a list
of the bindings shows it. Each field is lazy, so a value that throws
throws when the WM's load forces it, which names the binding by the
place the config made it. Make one with 'WMonad.Core.Keymap.bind'.
-}
type Binding :: Type
data Binding = Binding
    { bindingKey :: Key
    -- ^ The key, as the config wrote it.
    , bindingDescription :: Text
    -- ^ What the binding does, in the user's words, such as @shrink the master@.
    , bindingGroup :: Text
    -- ^ The group a list of the bindings shows it in, such as @layout@.
    , bindingAction :: ConfigCode (Act ())
    -- ^ What the binding does, as config code, with the place the config made the binding.
    }
    deriving stock (Generic)

-- | Shown as its place in the config, since its fields may throw and its action is code.
instance Show Binding where
    showsPrec d binding = showParen (d > 10) (showString "Binding at " . showsPrec 11 (codePlace (bindingAction binding)))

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

{- | A config action that gives @a@. It sees the config and the log
filter, and keeps the model, the commands it queued and its records,
newest first.
-}
type Act :: Type -> Type

type role Act representational
newtype Act a = Act (Seen -> Done -> (Done, a))

-- | What an action sees and never changes.
type Seen :: Type
data Seen = Seen
    { seenConfig :: Config
    -- ^ The config the WM runs.
    , seenFilter :: !Filter
    -- ^ The session's log filter.
    }

-- | What an action has done so far.
type Done :: Type
data Done = Done
    { doneModel :: Model
    -- ^ Lazy, so reading only the commands or the records forces no model.
    , doneEffects :: [Effect]
    -- ^ Newest first.
    , doneRecords :: [LogRecord]
    -- ^ Newest first.
    }

instance Functor Act where
    fmap f (Act run) = Act (\seen done -> fmap f (run seen done))

instance Applicative Act where
    pure x = Act (\_ done -> (done, x))
    Act runF <*> Act runX = Act $ \seen done ->
        let (afterF, f) = runF seen done
            (afterX, x) = runX seen afterF
         in (afterX, f x)

instance Monad Act where
    Act run >>= next = Act $ \seen done ->
        let (after, x) = run seen done
            Act runNext = next x
         in runNext seen after

instance Logs Act where
    thresholdOf from = Act (\seen done -> (done, thresholdFor (seenFilter seen) from))
    emit record = Act (\_ done -> (done{doneRecords = record : doneRecords done}, ()))
