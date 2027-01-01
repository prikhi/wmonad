{- | The step guard's budgets (@docs\/adr\/0044@): how long one step may
run, and how many times config code may throw, or run past the time
budget, in a window of time. The count is for each layout on each tag,
and for each choice. Once the code spends it, the WM quarantines the
code: it runs stock code in its place.
-}
module WMonad.Core.Budget (
    -- * The time budget
    StepBudget,
    StepBudgetError (..),
    stepBudget,
    stepBudgetMillis,
    defaultStepBudget,

    -- * The fault budget
    FaultBudget,
    FaultBudgetError (..),
    faultBudget,
    faultBudgetFailures,
    faultBudgetWindow,
    defaultFaultBudget,
) where

import Data.Kind (Type)
import Data.Word (Word32)
import GHC.Generics (Generic)

{- | The longest one step may run, in milliseconds. A step that runs
longer is stopped, and runs once more with the stock config in the place
of all config code. When the attempt with the stock config runs longer
too, the WM drops the step whole.
-}
type StepBudget :: Type
newtype StepBudget = StepBudget Word32
    deriving stock (Eq, Show, Generic)

-- | Why a number is no step budget.
type StepBudgetError :: Type
data StepBudgetError
    = -- | A budget of no time drops every step.
      StepBudgetZero
    deriving stock (Eq, Show)

-- | The step budget of this many milliseconds, which must be one or more.
stepBudget :: Word32 -> Either StepBudgetError StepBudget
stepBudget millis
    | millis == 0 = Left StepBudgetZero
    | otherwise = Right (StepBudget millis)

-- | The milliseconds a step may run.
stepBudgetMillis :: StepBudget -> Word32
stepBudgetMillis (StepBudget millis) = millis

-- | The step budget a config gets unless it sets one: 50 ms.
defaultStepBudget :: StepBudget
defaultStepBudget = StepBudget 50

{- | How many times the config code of one layout at its place on a tag,
or of the choice of one kind, may throw, or run past the time budget,
within a window of time: throws and runs past the budget count apart.
The window starts at the first failure, and the first failure after it
ends starts a new one. The failure the budget allows last quarantines
that code: the WM runs stock code in its place. A quarantine for throws
lasts until the WM restarts, and one for runs past the budget until the
window ends too.
-}
type FaultBudget :: Type
data FaultBudget = FaultBudget
    { budgetFailures :: !Word32
    , budgetWindow :: !Word32
    }
    deriving stock (Eq, Show, Generic)

-- | Why two numbers are no fault budget.
type FaultBudgetError :: Type
data FaultBudgetError
    = -- | A budget of no failures would quarantine config code before it first fails.
      FaultBudgetNoFailures
    | -- | A window of no time never counts two failures together.
      FaultBudgetNoWindow
    deriving stock (Eq, Show)

{- | The fault budget of this many failures of the config code of one
layout on a tag, or of one choice, within a window of this many
milliseconds. Both must be one or more.
-}
faultBudget :: Word32 -> Word32 -> Either FaultBudgetError FaultBudget
faultBudget failures window
    | failures == 0 = Left FaultBudgetNoFailures
    | window == 0 = Left FaultBudgetNoWindow
    | otherwise = Right (FaultBudget failures window)

-- | How many failures of one kind the window allows the config code of one layout on a tag, or of one choice.
faultBudgetFailures :: FaultBudget -> Word32
faultBudgetFailures = budgetFailures

-- | How long the window lasts, in milliseconds.
faultBudgetWindow :: FaultBudget -> Word32
faultBudgetWindow = budgetWindow

-- | The fault budget a config gets unless it sets one: 10 failures in 60 s.
defaultFaultBudget :: FaultBudget
defaultFaultBudget = FaultBudget 10 60000
