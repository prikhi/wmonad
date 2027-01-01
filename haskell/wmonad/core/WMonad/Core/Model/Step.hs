{-# LANGUAGE OverloadedStrings #-}

{- | Steps through an ordered list of tags, outputs or a tag's windows.

A step is a named choice (ADR 0015). Its pick sees the others in the
step's direction ('Steps'), and its type lets it name only those.
"WMonad.Core.Model" re-exports what a config uses.
-}
module WMonad.Core.Model.Step (
    -- * Steps
    Direction (..),
    Steps (..),
    stepsFrom,
    Stepping,
    stepping,
    steppingName,
    steppingPick,
    stepWrapping,
    stepStopping,
    stepNonEmpty,
) where

import Data.Kind (Type)
import Data.List (find)
import Data.Maybe (listToMaybe)
import GHC.Stack (HasCallStack, callStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (SteppingChoice), ConfigCode, Subject (ChoiceSubject), call, configCode, forcedEach)

-- | Which way to step through an ordered list.
type Direction :: Type
data Direction
    = -- | Toward the end.
      Forward
    | -- | Toward the start.
      Backward
    deriving stock (Eq, Show, Enum, Bounded)

{- | What a 'Stepping' sees when a step starts from a tag, an output or
a tag's focused window, and what a 'Move' sees of a tag's windows from the
focused one: the others, in the step's direction through their order. A
pick returns one of them or none, and its type lets it return no other,
nor the one the step starts from.
-}
type Steps :: Type -> Type

type role Steps representational
data Steps t = Steps
    { stepsAhead :: [t]
    -- ^ The ones past the start, nearest first, up to the end of the order.
    , stepsAround :: [t]
    -- ^ The ones reached by going on from the other end, nearest first, up to the start.
    , stepsHasWindows :: t -> Bool
    -- ^ Whether a window is on the tag, or shows on the output. True of every window.
    }

-- | Where a step between tags, outputs or a tag's windows lands: a named choice (ADR 0015). None means the step does not move.
type Stepping :: Type
data Stepping = Stepping
    { steppingName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , steppingCode :: !(ConfigCode SteppingPick)
    }

-- | A stepping's pick, as its config code holds it.
type SteppingPick :: Type
newtype SteppingPick = SteppingPick (forall t. Steps t -> Maybe t)

-- | The stepping of this name, whose pick gives the one the step lands on, if any.
stepping :: (HasCallStack) => ChoiceName -> (forall t. Steps t -> Maybe t) -> Stepping
stepping name pick = Stepping{steppingName = name, steppingCode = configCode callStack (SteppingPick pick)}

-- | The one the step lands on, if any, as the stepping picks.
steppingPick :: Stepping -> Steps t -> Maybe t
steppingPick choice steps = call (ChoiceSubject SteppingChoice (steppingName choice)) (steppingCode choice) (\(SteppingPick pick) -> forcedEach (pick steps))

{- | What a step in the direction sees from a start with @before@ the ones
before it in the order and @after@ the ones after it, and with what has a
window.
-}
stepsFrom :: Direction -> (t -> Bool) -> [t] -> [t] -> Steps t
stepsFrom direction hasWindows before after = case direction of
    Forward -> Steps{stepsAhead = after, stepsAround = before, stepsHasWindows = hasWindows}
    Backward -> Steps{stepsAhead = reverse before, stepsAround = reverse after, stepsHasWindows = hasWindows}

-- | A stepping shows as its name.
instance Show Stepping where
    showsPrec d choice = showParen (d > 10) (showString "Stepping " . showsPrec 11 (steppingName choice))

-- | The next one, and from the end on to the other end, visiting empty ones too, as xmonad's @moveTo@ and awesome's @viewnext@ step.
stepWrapping :: Stepping
stepWrapping = stepping (builtIn "wrapping") (\steps -> listToMaybe (stepsAhead steps <> stepsAround steps))

-- | The next one, and no step past the end.
stepStopping :: Stepping
stepStopping = stepping (builtIn "stopping") (listToMaybe . stepsAhead)

-- | The next one that has a window, wrapping around, as xmonad-contrib's @NonEmptyWS@ steps.
stepNonEmpty :: Stepping
stepNonEmpty = stepping (builtIn "non-empty") (\steps -> find (stepsHasWindows steps) (stepsAhead steps <> stepsAround steps))
