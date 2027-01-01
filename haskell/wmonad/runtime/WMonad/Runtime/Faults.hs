{- | The step guard's fault budget (@docs\/adr\/0044@): the steps that each
subject's config code dropped, by throwing, within a window of time. When
a subject's drops reach the budget, the WM drops the steps it throws in
without a diagnostic until the window ends. Pure: the time is the cycle's,
as the compositor reports it.
-}
module WMonad.Runtime.Faults (
    Faults,
    noFaults,
    Counted (..),
    countDrop,
    skips,
) where

import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Word (Word32)
import WMonad.Core.Budget (FaultBudget, faultBudgetDrops, faultBudgetWindow)
import WMonad.Core.ConfigCode (Subject)
import WMonad.Core.Time (Time (Time))

-- | The drops of each subject, each in the window its first drop started.
type Faults :: Type
newtype Faults = Faults (Map Subject Spell)
    deriving stock (Eq, Show)

-- | One subject's window: when its first drop came, and how many drops it holds.
type Spell :: Type
data Spell = Spell
    { spellStart :: !Time
    , spellDrops :: !Word32
    }
    deriving stock (Eq, Show)

-- | No drops yet.
noFaults :: Faults
noFaults = Faults Map.empty

-- | What one drop did to its subject's budget.
type Counted :: Type
data Counted
    = -- | The drop is counted, and the subject's steps still run.
      Counted
    | -- | The drop spent the budget, so the subject's throws drop their steps without a diagnostic until the window ends.
      Spent
    deriving stock (Eq, Show)

{- | Count one drop of the subject at the time. A drop after the subject's
window ended, or the subject's first, starts a new window at the time.
-}
countDrop :: FaultBudget -> Time -> Subject -> Faults -> (Faults, Counted)
countDrop budget now subject (Faults spells) =
    (Faults (Map.insert subject spell spells), if spellDrops spell == faultBudgetDrops budget then Spent else Counted)
  where
    spell = case Map.lookup subject spells of
        Just open | within budget now open -> open{spellDrops = spellDrops open + 1}
        _ -> Spell{spellStart = now, spellDrops = 1}

{- | Whether the subject's throws drop their steps without a diagnostic at
the time: its budget is spent, and its window has not ended.
-}
skips :: FaultBudget -> Time -> Subject -> Faults -> Bool
skips budget now subject (Faults spells) = case Map.lookup subject spells of
    Just spell -> spellDrops spell >= faultBudgetDrops budget && within budget now spell
    Nothing -> False

-- | Whether the time falls in the window.
within :: FaultBudget -> Time -> Spell -> Bool
within budget (Time now) Spell{spellStart = Time start} =
    now >= start && now - start < fromIntegral (faultBudgetWindow budget)
