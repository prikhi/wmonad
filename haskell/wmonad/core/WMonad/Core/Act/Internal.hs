{-# LANGUAGE RoleAnnotations #-}

{- | The inside of the monad that config actions run in
("WMonad.Core.Act"): its constructor, what an action sees, and what it
has done. Only "WMonad.Core.Act" and its own modules import this one, so
no other code can build or run an action past what "WMonad.Core.Act"
keeps, such as 'WMonad.Core.Act.putModel' raising a floating window that
takes the focus.

The config and the commands are parameters here, so that
"WMonad.Core.Internal" can name the action type in the config's key
bindings, as 'WMonad.Core.Internal.Act', with no import loop. It
imports the type from "WMonad.Core.Act.Type", which hides the
constructor.
-}
module WMonad.Core.Act.Internal (
    ActOf (..),
    Seen (..),
    Done (..),
) where

import Data.Kind (Type)
import WMonad.Core.Log (Filter, LogRecord, Logs (emit, thresholdOf), thresholdFor)
import WMonad.Core.Model (Model)

{- | A config action that gives @a@, for a config of type @config@ and
commands of type @effect@. It sees the config and the log filter, and
keeps the model, the commands it queued and its records, newest first.
-}
type ActOf :: Type -> Type -> Type -> Type

type role ActOf representational representational representational
newtype ActOf config effect a = Act (Seen config -> Done effect -> (Done effect, a))

-- | What an action sees and never changes.
type Seen :: Type -> Type

type role Seen representational
data Seen config = Seen
    { seenConfig :: config
    -- ^ The config the WM runs.
    , seenFilter :: !Filter
    -- ^ The session's log filter.
    }

-- | What an action has done so far.
type Done :: Type -> Type

type role Done representational
data Done effect = Done
    { doneModel :: Model
    -- ^ Lazy, so reading only the commands or the records forces no model.
    , doneEffects :: [effect]
    -- ^ Newest first.
    , doneRecords :: [LogRecord]
    -- ^ Newest first.
    }

instance Functor (ActOf config effect) where
    fmap f (Act run) = Act (\seen done -> fmap f (run seen done))

instance Applicative (ActOf config effect) where
    pure x = Act (\_ done -> (done, x))
    Act runF <*> Act runX = Act $ \seen done ->
        let (afterF, f) = runF seen done
            (afterX, x) = runX seen afterF
         in (afterX, f x)

instance Monad (ActOf config effect) where
    Act run >>= next = Act $ \seen done ->
        let (after, x) = run seen done
            Act runNext = next x
         in runNext seen after

instance Logs (ActOf config effect) where
    thresholdOf from = Act (\seen done -> (done, thresholdFor (seenFilter seen) from))
    emit record = Act (\_ done -> (done{doneRecords = record : doneRecords done}, ()))
