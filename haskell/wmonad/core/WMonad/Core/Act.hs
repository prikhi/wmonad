{-# LANGUAGE RoleAnnotations #-}

{- | 'Act', what config actions run in (@docs\/adr\/0009-pure-config-actions.md@).

An action is pure: it reads and changes the model, queues commands for the
compositor and makes log records, and does no IO. Running it gives back
its result, the changed model, its commands in order and its records in
order. Nothing an action logs changes what else it does.
-}
module WMonad.Core.Act (
    -- * Actions
    Act,
    runAct,
    Acted (..),

    -- * What an action can do
    getModel,
    putModel,
    queue,
) where

import Data.Kind (Type)
import WMonad.Core (Effect)
import WMonad.Core.Log (Filter, LogRecord, Logs (emit, thresholdOf), thresholdFor)
import WMonad.Core.Model (Model)

{- | A config action that gives @a@. It sees the log filter, and keeps the
model, the commands it queued and its records, newest first.
-}
type Act :: Type -> Type

type role Act representational
newtype Act a = Act (Filter -> Done -> (Done, a))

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
    fmap f (Act run) = Act (\logFilter done -> fmap f (run logFilter done))

instance Applicative Act where
    pure x = Act (\_ done -> (done, x))
    Act runF <*> Act runX = Act $ \logFilter done ->
        let (afterF, f) = runF logFilter done
            (afterX, x) = runX logFilter afterF
         in (afterX, f x)

instance Monad Act where
    Act run >>= next = Act $ \logFilter done ->
        let (after, x) = run logFilter done
            Act runNext = next x
         in runNext logFilter after

instance Logs Act where
    thresholdOf from = Act (\logFilter done -> (done, thresholdFor logFilter from))
    emit record = Act (\_ done -> (done{doneRecords = record : doneRecords done}, ()))

-- | What running an action gave.
type Acted :: Type -> Type

type role Acted representational
data Acted a = Acted
    { actedResult :: a
    -- ^ Its result.
    , actedModel :: Model
    -- ^ The model after it.
    , actedEffects :: [Effect]
    -- ^ The commands it queued, in order.
    , actedRecords :: [LogRecord]
    -- ^ The records it made, in order.
    }

-- | Run an action on a model, under a log filter.
runAct :: Filter -> Model -> Act a -> Acted a
runAct logFilter model (Act run) =
    let (Done{doneModel, doneEffects, doneRecords}, x) = run logFilter (Done model [] [])
     in Acted x doneModel (reverse doneEffects) (reverse doneRecords)

-- | The model as the action has left it so far.
getModel :: Act Model
getModel = Act (\_ done -> (done, doneModel done))

-- | Replace the model.
putModel :: Model -> Act ()
putModel model = Act (\_ done -> (done{doneModel = model}, ()))

-- | Queue a command for the compositor, after those queued before it.
queue :: Effect -> Act ()
queue effect = Act (\_ done -> (done{doneEffects = effect : doneEffects done}, ()))
