{- | The step guard's budgets (@docs\/adr\/0044@): how long one step may
run, and how many steps one subject's config code may drop by throwing
or running past the time budget in a window of time before the WM drops
such steps without a diagnostic until the window ends.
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
    faultBudgetDrops,
    faultBudgetWindow,
    defaultFaultBudget,
) where

import Data.Kind (Type)
import Data.Word (Word32)
import GHC.Generics (Generic)

{- | The longest one step may run, in milliseconds. A step that runs
longer is stopped and dropped whole.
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

{- | How many steps one subject's config code may drop by throwing, or by
running past the time budget, within a window of time. The window
starts at the first drop. From the last drop the budget allows until the
window ends, the WM drops each step the subject throws in or runs past
the budget in without a diagnostic. Every other step runs. The WM skips
no step before it runs, because it knows a step's subject only when the
step throws or the budget stops it. The first drop after the window starts a new one.
-}
type FaultBudget :: Type
data FaultBudget = FaultBudget
    { budgetDrops :: !Word32
    , budgetWindow :: !Word32
    }
    deriving stock (Eq, Show, Generic)

-- | Why two numbers are no fault budget.
type FaultBudgetError :: Type
data FaultBudgetError
    = -- | A budget of no drops would drop a subject's first throw without a diagnostic.
      FaultBudgetNoDrops
    | -- | A window of no time never counts two drops together.
      FaultBudgetNoWindow
    deriving stock (Eq, Show)

{- | The fault budget of this many drops of one subject within a window of
this many milliseconds. Both must be one or more.
-}
faultBudget :: Word32 -> Word32 -> Either FaultBudgetError FaultBudget
faultBudget drops window
    | drops == 0 = Left FaultBudgetNoDrops
    | window == 0 = Left FaultBudgetNoWindow
    | otherwise = Right (FaultBudget drops window)

-- | How many drops of one subject the window allows.
faultBudgetDrops :: FaultBudget -> Word32
faultBudgetDrops = budgetDrops

-- | How long the window lasts, in milliseconds.
faultBudgetWindow :: FaultBudget -> Word32
faultBudgetWindow = budgetWindow

-- | The fault budget a config gets unless it sets one: 10 drops in 60 s.
defaultFaultBudget :: FaultBudget
defaultFaultBudget = FaultBudget 10 60000
