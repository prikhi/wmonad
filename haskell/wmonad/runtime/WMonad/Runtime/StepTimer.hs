{-# LANGUAGE TypeFamilies #-}

{- | The clock of the step guard's time budget (@docs\/adr\/0044@): a step
runs under the config's step budget, and one that runs past it is stopped.
The IO interpreter stops a step with a real timeout, and the test double
gives every step a fixed time, so a test waits for no clock.
-}
module WMonad.Runtime.StepTimer (
    StepTimer,
    withinBudget,
    runStepTimer,
    budgetMicros,
    runStepsTaking,
) where

import Data.Word (Word32)
import Effectful (Dispatch (Dynamic), DispatchOf, Eff, Effect, IOE, liftIO, (:>))
import Effectful.Dispatch.Dynamic (interpret_, send)
import System.Timeout (timeout)
import WMonad.Core.Budget (StepBudget, stepBudgetMillis)

-- | The step guard's clock: it runs a step under a time budget.
type StepTimer :: Effect

type role StepTimer phantom nominal
data StepTimer m a where
    WithinBudget :: StepBudget -> IO a -> StepTimer m (Maybe a)

type instance DispatchOf StepTimer = 'Dynamic

{- | The step's result, or 'Nothing' when the step runs past the budget.
A step past its budget is stopped and gives no result. An exception from
the step comes through.
-}
withinBudget :: (StepTimer :> es) => StepBudget -> IO a -> Eff es (Maybe a)
withinBudget budget = send . WithinBudget budget

{- | Run each step under a real timeout of its budget. A step stops only
where it allocates or yields, so the front door builds configs with
@-fno-omit-yields@.
-}
runStepTimer :: (IOE :> es) => Eff (StepTimer ': es) a -> Eff es a
runStepTimer = interpret_ $ \case
    WithinBudget budget step -> liftIO (timeout (budgetMicros budget) step)

-- | The budget in microseconds, as a timeout counts it.
budgetMicros :: StepBudget -> Int
budgetMicros budget = fromIntegral (stepBudgetMillis budget) * 1000

{- | Run each step as if it took this many milliseconds. A step that would
take longer than its budget is stopped before it runs. Any other step runs
and gives its result.
-}
runStepsTaking :: (IOE :> es) => Word32 -> Eff (StepTimer ': es) a -> Eff es a
runStepsTaking took = interpret_ $ \case
    WithinBudget budget step
        | took > stepBudgetMillis budget -> pure Nothing
        | otherwise -> Just <$> liftIO step
