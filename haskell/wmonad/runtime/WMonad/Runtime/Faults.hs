{- | The step guard's fault budget and quarantine (@docs\/adr\/0044@):
the failures of config code within a window of time, counted by where
the code runs ('Slot'). That is a layout at its place on a tag, or the
choice of a kind. Throws and runs past the step budget count apart. When
one kind of failure there reaches the budget, the code is quarantined:
the WM runs stock code in its place. A quarantine for throws lasts until the WM
restarts, since pure code throws again on the same input, or until the
user picks that layout on that tag again ('layoutPicked'). A quarantine
for runs past the budget, which load can cause, also ends with the
window. Pure: the time is the cycle's, as the compositor reports it.
-}
module WMonad.Runtime.Faults (
    -- * Counting failures
    Faults,
    noFaults,
    Failure (..),
    Counted (..),
    countFailure,

    -- * The quarantine
    quarantined,
    layoutPicked,

    -- * What a failure blames
    Verdict (..),
    verdict,
) where

import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Word (Word32)
import Numeric.Natural (Natural)
import WMonad.Core (StandIn, StandIns, standInFor, standsIn)
import WMonad.Core.Budget (FaultBudget, faultBudgetFailures, faultBudgetWindow)
import WMonad.Core.ConfigCode (Blame (blameSlot), Slot (LayoutSlot))
import WMonad.Core.Model.Tag (TagId)
import WMonad.Core.Time (Time (Time))

-- | The failures of config code where it runs, of each kind, each in the window its first failure started.
type Faults :: Type
newtype Faults = Faults (Map (Slot, Failure) Spell)
    deriving stock (Eq, Show)

-- | How config code failed in a step. The fault budget counts each kind apart.
type Failure :: Type
data Failure
    = -- | It threw.
      Threw
    | -- | It ran past the step budget.
      RanOver
    deriving stock (Eq, Ord, Show, Enum, Bounded)

-- | One window of the failures of one kind where config code runs: when its first came, and how many it holds.
type Spell :: Type
data Spell = Spell
    { spellStart :: !Time
    , spellFailures :: !Word32
    }
    deriving stock (Eq, Show)

-- | No failures yet, as a WM that starts has.
noFaults :: Faults
noFaults = Faults Map.empty

-- | What one failure did to the fault budget where its code runs.
type Counted :: Type
data Counted
    = -- | The failure is counted, and the code still runs.
      Counted
    | -- | The failure spent the budget, so the code is quarantined from now on.
      Spent
    deriving stock (Eq, Show)

{- | Count one failure, at the time, of the config code that runs there.
A failure after its kind's window ended, or the first of its kind there,
starts a new window at the time.
-}
countFailure :: FaultBudget -> Time -> Slot -> Failure -> Faults -> (Faults, Counted)
countFailure budget now slot failure (Faults spells) =
    (Faults (Map.insert (slot, failure) spell spells), if spellFailures spell == faultBudgetFailures budget then Spent else Counted)
  where
    spell = case Map.lookup (slot, failure) spells of
        Just open | within budget now open -> open{spellFailures = spellFailures open + 1}
        _ -> Spell{spellStart = now, spellFailures = 1}

{- | Where config code is quarantined at the time, each place once: where
its throws spent the budget, and where its runs past the step budget
spent it in a window that has not ended.
-}
quarantined :: FaultBudget -> Time -> Faults -> [Slot]
quarantined budget now (Faults spells) = Map.keys (Map.filter id (Map.fromListWith (||) [(slot, holds failure spell) | ((slot, failure), spell) <- Map.toList spells]))
  where
    holds failure spell =
        spellFailures spell >= faultBudgetFailures budget && case failure of
            Threw -> True
            RanOver -> within budget now spell

{- | The faults once the user picked the layout at this place, from 0, of
the config's list on this tag again: its quarantine ends, and its
failures so far count no more.
-}
layoutPicked :: TagId -> Natural -> Faults -> Faults
layoutPicked tag place (Faults spells) = Faults (Map.filterWithKey (\(slot, _) _ -> slot /= LayoutSlot tag place) spells)

-- | Whether the time falls in the spell's window.
within :: FaultBudget -> Time -> Spell -> Bool
within budget (Time now) Spell{spellStart = Time start} =
    now >= start && now - start < fromIntegral (faultBudgetWindow budget)

-- | What a failed attempt at a step blames, and so what the guard does with it.
type Verdict :: Type
data Verdict
    = {- | No config code, or the stock code that replaced config code:
      nothing counts. A throw drops the step. The step's first run past the
      budget tries the step once more with the stock config.
      -}
      Unblamed
    | {- | Config code with no stock code, such as a choice a command takes:
      nothing counts, and the guard does as for 'Unblamed', but names the
      code.
      -}
      Uncounted !Blame
    | {- | Config code that has stock code, with where it runs: the failure
      counts there, and the step may run again with the stock code in the
      place of that code.
      -}
      Slotted !Blame !Slot !StandIn
    deriving stock (Show)

{- | What a failure with this blame, if any, blames in an attempt at a
step with the stock code in these places. A failure in one of those
places is the stock code's own, so it blames none.
-}
verdict :: StandIns -> Maybe Blame -> Verdict
verdict standing = \case
    Nothing -> Unblamed
    Just by -> case blameSlot by of
        Just slot
            | standsIn standing slot -> Unblamed
            | Just standIn <- standInFor slot -> Slotted by slot standIn
        _ -> Uncounted by
