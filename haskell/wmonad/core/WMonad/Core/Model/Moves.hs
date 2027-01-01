{-# LANGUAGE OverloadedStrings #-}

{- | Moves of a tag's focused window one place through the tag's order.

How a window moves is a named choice (ADR 0015), a 'Move'. Its pick sees
the tag's other windows from the focused one, as a step does ('Steps').
"WMonad.Core.Model" re-exports all of this.
-}
module WMonad.Core.Model.Moves (
    MoveTo (..),
    Move,
    move,
    moveName,
    movePick,
    pushing,
    swapping,
    stopping,
    MoveFocusedError (..),
    moveDown,
    moveUp,
    pushDown,
    pushUp,
    swapDown,
    swapUp,
) where

import Data.Kind (Type)
import Data.Maybe (listToMaybe)
import GHC.Stack (HasCallStack, callStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (MoveChoice), ConfigCode, Subject (ChoiceSubject), call, configCode)
import WMonad.Core.Model.Base (Model, focusOn, onSpot, windowsOn)
import WMonad.Core.Model.Spot (Spot (spotRank))
import WMonad.Core.Model.Step (Direction (Backward, Forward), Steps (stepsAhead, stepsAround), stepsFrom)
import WMonad.Core.Model.Tag (TagId)
import WMonad.Core.Model.Window (WindowId)

{- | Where a tag's focused window goes when it moves through the tag's
order, as a 'Move' picks.
-}
type MoveTo :: Type -> Type

type role MoveTo representational
data MoveTo w
    = {- | Leave its place and land next to this window, on the side the
      move comes from: just before it in the tag's order when the move goes
      forward, just after it when the move goes back.
      -}
      LandBefore w
    | -- | Trade places with this window.
      TradeWith w
    | -- | Stay where it is.
      Stay
    deriving stock (Eq, Show)

{- | How a tag's focused window moves one place through the tag's order:
a named choice (ADR 0015), which a binding passes to 'moveDown' or
'moveUp'. Its pick sees the tag's other windows from the focused one, in
the move's direction ('Steps'), and its type lets it name only those.
'Stay' is how a move stops at the end of the order.
-}
type Move :: Type
data Move = Move
    { moveName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , moveCode :: !(ConfigCode MovePick)
    }

-- | A move's pick, as its config code holds it.
type MovePick :: Type
newtype MovePick = MovePick (forall w. Steps w -> MoveTo w)

-- | A move shows as its name.
instance Show Move where
    showsPrec d choice = showParen (d > 10) (showString "Move " . showsPrec 11 (moveName choice))

-- | The move of this name, whose pick gives where the focused window goes.
move :: (HasCallStack) => ChoiceName -> (forall w. Steps w -> MoveTo w) -> Move
move name pick = Move{moveName = name, moveCode = configCode callStack (MovePick pick)}

-- | Where the focused window goes, as the move picks.
movePick :: Move -> Steps w -> MoveTo w
movePick choice steps = call (ChoiceSubject MoveChoice (moveName choice)) (moveCode choice) (\(MovePick pick) -> forcedTo (pick steps))
  where
    forcedTo :: MoveTo w -> MoveTo w
    forcedTo to = case to of
        LandBefore w -> w `seq` to
        TradeWith w -> w `seq` to
        Stay -> to

{- | Trade places with the next window, and from the end go around to
the other end, the others moving one place, as xmonad's @swapDown@ and
@swapUp@ do.
-}
pushing :: Move
pushing = move (builtIn "pushing") (\steps -> maybe (maybe Stay LandBefore (listToMaybe (stepsAround steps))) TradeWith (listToMaybe (stepsAhead steps)))

{- | Trade places with the next window, and at the end with the window
at the other end.
-}
swapping :: Move
swapping = move (builtIn "swapping") (\steps -> maybe Stay TradeWith (listToMaybe (stepsAhead steps <> stepsAround steps)))

-- | Trade places with the next window, and stay at the end.
stopping :: Move
stopping = move (builtIn "stopping") (maybe Stay TradeWith . listToMaybe . stepsAhead)

{- | Put @moving@ into @order@ next to @other@, on the side a move in the
direction comes from.
-}
landNextTo :: (Eq w) => Direction -> w -> w -> [w] -> [w]
landNextTo direction other moving order = case direction of
    Forward -> ahead <> (moving : from)
    Backward -> ahead <> take 1 from <> (moving : drop 1 from)
  where
    (ahead, from) = break (== other) order

-- | Why a tag's focused window cannot move.
type MoveFocusedError :: Type
data MoveFocusedError
    = -- | The tag does not exist ('WMonad.Core.Model.tagIds').
      MoveNoTag TagId
    | -- | The tag has no window, so no focus.
      MoveNoFocus TagId
    deriving stock (Eq, Show)

{- | Move a tag's focused window one place toward the end of the tag's
order, as the 'Move' picks. The window keeps the tag's focus; its other
tags and every other tag stay as they are.
-}
moveDown :: Move -> TagId -> Model -> Either MoveFocusedError Model
moveDown = moveFocused Forward

-- | 'moveDown' toward the master.
moveUp :: Move -> TagId -> Model -> Either MoveFocusedError Model
moveUp = moveFocused Backward

-- | 'moveDown' 'pushing', as xmonad's @swapDown@.
pushDown :: TagId -> Model -> Either MoveFocusedError Model
pushDown = moveDown pushing

-- | 'moveUp' 'pushing', as xmonad's @swapUp@.
pushUp :: TagId -> Model -> Either MoveFocusedError Model
pushUp = moveUp pushing

-- | 'moveDown' 'swapping'.
swapDown :: TagId -> Model -> Either MoveFocusedError Model
swapDown = moveDown swapping

-- | 'moveUp' 'swapping'.
swapUp :: TagId -> Model -> Either MoveFocusedError Model
swapUp = moveUp swapping

-- | Move a tag's focused window one place in the direction, as the 'Move' picks.
moveFocused :: Direction -> Move -> TagId -> Model -> Either MoveFocusedError Model
moveFocused direction choice tag model = case (windowsOn tag model, focusOn tag model) of
    (Nothing, _) -> Left (MoveNoTag tag)
    (Just _, Nothing) -> Left (MoveNoFocus tag)
    (Just windows, Just focused) ->
        let (before, after) = drop 1 <$> break (== focused) windows
         in Right $ case movePick choice (stepsFrom direction (const True) before after) of
                Stay -> model
                TradeWith other -> reorder tag (map (\w -> if w == focused then other else if w == other then focused else w) windows) model
                LandBefore other -> reorder tag (landNextTo direction other focused (filter (/= focused) windows)) model

-- | Give a tag's windows their places in @order@, master first.
reorder :: TagId -> [WindowId] -> Model -> Model
reorder tag order model = foldl' (\changed (rank, w) -> onSpot w tag (\spot -> spot{spotRank = rank}) changed) model (zip [0 ..] order)
