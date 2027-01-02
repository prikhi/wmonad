{-# LANGUAGE TypeFamilies #-}

{- | The clock of the step guard's time budget (@docs\/adr\/0044@): a step
runs under the config's step budget, and one that runs past it is stopped.
It is the WM's one clock: the WM's times come from the compositor.

Each step gets a number, and the timer stops it by throwing it the step
budget's 'StepTimeout' with that number. Inside config code,
'WMonad.Core.ConfigCode.call' blames that exception on the code, so a step
stopped there names its layout or choice. Only the step's own number is
its passing of the budget: another is stale, and comes through as the
step's throw.

The IO interpreter throws it once the budget has passed on the real
clock, and is the one place the WM waits on real time. The test doubles
wait for no clock: one gives every step a fixed time, one runs every
step as the same step and never throws, so a test stops a step by
throwing it that step's 'StepTimeout' itself, and one gives each step in
turn the outcome that a script says.
-}
module WMonad.Runtime.StepTimer (
    StepTimer,
    Budgeted (..),
    withinBudget,
    runStepTimer,
    budgetMicros,
    runStepsTaking,
    runStepsAs,
    runStepsScripted,
) where

import Control.Exception (SomeException)
import Data.Kind (Type)
import Data.Word (Word32, Word64)
import Effectful (Dispatch (Dynamic), DispatchOf, Eff, Effect, IOE, liftIO, (:>))
import Effectful.Concurrent (Concurrent, forkIOWithUnmask, killThread, myThreadId, threadDelay, throwTo)
import Effectful.Dispatch.Dynamic (interpret_, reinterpret_, send)
import Effectful.Exception (bracket, handleJust, uninterruptibleMask_)
import Effectful.State.Static.Local (evalState, state)
import WMonad.Core.Budget (StepBudget, stepBudgetMillis)
import WMonad.Core.ConfigCode (Blame, StepTimeout (StepTimeout), timedOut)

-- | The step guard's clock: it runs a step under a time budget.
type StepTimer :: Effect

type role StepTimer phantom nominal
data StepTimer m a where
    WithinBudget :: StepBudget -> IO a -> StepTimer m (Budgeted a)

type instance DispatchOf StepTimer = 'Dynamic

-- | How a step under its budget came out.
type Budgeted :: Type -> Type

type role Budgeted representational
data Budgeted a
    = -- | The step ended within its budget, with its result.
      Ended a
    | {- | The step ran past its budget and was stopped. The 'Blame' is that
      of the innermost config code the step was in when it was stopped, if
      it was in any.
      -}
      PastBudget !(Maybe Blame)
    deriving stock (Eq, Show)

{- | The step's result, or how it passed the budget. A step past its
budget is stopped and gives no result. An exception from the step comes
through, the step budget exception of an earlier step included.
-}
withinBudget :: (StepTimer :> es) => StepBudget -> IO a -> Eff es (Budgeted a)
withinBudget budget = send . WithinBudget budget

{- | Run each step under a timer of its budget, numbering the steps from
1: a thread that throws the step its 'StepTimeout' once the budget has
passed, stopped when the step ends. A step stops only where it allocates
or yields, so the front door builds configs with @-fno-omit-yields@.
-}
runStepTimer :: (Concurrent :> es, IOE :> es) => Eff (StepTimer ': es) a -> Eff es a
runStepTimer = reinterpret_ (evalState (1 :: Word64)) $ \case
    WithinBudget budget step -> do
        number <- state (\n -> (n, n + 1))
        timed (AfterMicros (budgetMicros budget)) (StepTimeout number) (liftIO step)

{- | Run every step as step @number@, with no timer: a step stops only when
something throws it 'StepTimeout' @number@, as the IO interpreter's timer
would, and then it is past its budget. Any other 'StepTimeout' comes
through as a stale one.
-}
runStepsAs :: (Concurrent :> es, IOE :> es) => Word64 -> Eff (StepTimer ': es) a -> Eff es a
runStepsAs number = interpret_ $ \case
    WithinBudget _ step -> timed Never (StepTimeout number) (liftIO step)

-- | When a step's timer throws it its 'StepTimeout'.
type Expiry :: Type
data Expiry
    = -- | Once this many microseconds have passed on the real clock.
      AfterMicros Int
    | -- | Never: only what else throws it the exception stops the step.
      Never

{- | The step, under a timer that throws it @own@ at the expiry, stopped
when the step ends. Only @own@, as it came or blamed on config code, is
the step's passing of its budget.
-}
timed :: (Concurrent :> es) => Expiry -> StepTimeout -> Eff es a -> Eff es (Budgeted a)
timed expiry own step = handleJust (ownTimeout own) (pure . PastBudget) $ case expiry of
    Never -> Ended <$> step
    AfterMicros micros -> do
        stepThread <- myThreadId
        bracket
            (forkIOWithUnmask (\unmask -> unmask (threadDelay micros *> throwTo stepThread own)))
            (uninterruptibleMask_ . killThread)
            (const (Ended <$> step))

-- | The blame of the step's own timeout, if the exception is that timeout.
ownTimeout :: StepTimeout -> SomeException -> Maybe (Maybe Blame)
ownTimeout own err = case timedOut err of
    Just (stopped, by) | stopped == own -> Just by
    _ -> Nothing

-- | The budget in microseconds, as the timer counts it.
budgetMicros :: StepBudget -> Int
budgetMicros budget = fromIntegral (stepBudgetMillis budget) * 1000

{- | Run each step as if it took this many milliseconds. A step that would
take longer than its budget is stopped before it runs, in no config code,
so it blames none. Any other step runs and gives its result.
-}
runStepsTaking :: (IOE :> es) => Word32 -> Eff (StepTimer ': es) a -> Eff es a
runStepsTaking took = interpret_ $ \case
    WithinBudget budget step
        | took > stepBudgetMillis budget -> pure (PastBudget Nothing)
        | otherwise -> Ended <$> liftIO step

{- | Run the steps with the outcomes of the script, one for each step, in
order. 'Ended' runs the step and gives its result. 'PastBudget' stops the
step before it runs, with that blame, as if the timer stopped it in that
config code. When the script has no more outcomes, every step runs.
-}
runStepsScripted :: (IOE :> es) => [Budgeted ()] -> Eff (StepTimer ': es) a -> Eff es a
runStepsScripted script = reinterpret_ (evalState script) $ \case
    WithinBudget _ step -> do
        outcome <- state (\case [] -> (Ended (), []); next : rest -> (next, rest))
        case outcome of
            Ended () -> Ended <$> liftIO step
            PastBudget by -> pure (PastBudget by)
