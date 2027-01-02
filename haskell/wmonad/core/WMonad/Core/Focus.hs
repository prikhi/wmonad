{-# LANGUAGE OverloadedStrings #-}

{- | Focus actions. Directional focus gives the focus to the window that is
nearest in a direction, from where the windows show on every output. A
focus step gives it to the next window an output shows, in the order it
shows them. Each action comes in two sets: one goes through every shown
window, tiled and floating, and the other through the windows of one
layer alone.

Which window counts as nearest is a named choice (ADR 0015), a
'Nearness', which the binding passes to 'focusToward'. The library's
three follow the rules of xmonad-contrib's @Navigation2D@ strategies,
their ties and their edges included: 'byLine' (its default), 'byCenter'
and 'bySide'. None of them goes on from one edge of the screens to the
other. With no window focused, the focus steps to the output in the
direction, as @Navigation2D@ steps between screens.
-}
module WMonad.Core.Focus (
    -- * Headings
    Heading (..),

    -- * Which window is nearest
    Toward (..),
    Nearness,
    nearness,
    nearnessName,
    nearnessPick,
    byLine,
    byCenter,
    bySide,
    nearestToward,

    -- * The actions
    focusToward,
    focusTowardIn,
    focusBeside,
    focusBesideIn,
) where

import Data.Foldable (for_, minimumBy)
import Data.Kind (Type)
import Data.List (find, sortOn)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import Data.Ord (comparing)
import Data.Text (Text)
import Data.Text qualified as Text
import GHC.Stack (HasCallStack, callStack)
import WMonad.Core (Config (configOutputOrder, configViewOrder), Shown (shownFrames, shownLayers), shownOn)
import WMonad.Core.Act (Act, getConfig, getModel, putModel)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (NearnessChoice), ConfigCode, Subject (ChoiceSubject), call, configCode, forcedEach)
import WMonad.Core.Layout (Frame (frameRect), Point (Point, pointX, pointY), Rect (rectHeight, rectWidth, rectX, rectY), rectMiddle, spanHolds)
import WMonad.Core.Log (Field (Field), Level (Warn), Value (TextValue), logWith, target)
import WMonad.Core.Model (
    Direction,
    Layer,
    Model,
    Stepping,
    focusOutput,
    focusShown,
    focusedOutput,
    layerOf,
    outputFocus,
    outputsInOrder,
    rectOf,
    windowBesideIn,
    windowBesideOn,
 )
import WMonad.Core.Model.Tag (OutputId, outputIdText)
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Stacking (Layers (layersFloats, layersTop))

-- | A direction on the screens.
type Heading :: Type
data Heading
    = -- | Toward the left edge.
      Leftward
    | -- | Toward the right edge.
      Rightward
    | -- | Toward the top edge.
      Upward
    | -- | Toward the bottom edge.
      Downward
    deriving stock (Eq, Show, Enum, Bounded)

{- | What a 'Nearness' sees when the focus moves: the rectangle it moves
from, the heading, and what it may move to with their rectangles, split
where the focused one stands in their order. A pick returns one of them
or none, and its type lets it return no other.
-}
type Toward :: Type -> Type

type role Toward representational
data Toward w = Toward
    { towardFrom :: !Rect
    -- ^ The focused window's rectangle, or the focused output's when no window has the focus.
    , towardHeading :: !Heading
    -- ^ Where the focus moves.
    , towardBefore :: [(w, Rect)]
    {- ^ What comes before the focused one in the order, in that order. The
    order of the windows is the outputs in the config's output order, and
    on each its windows in the order it shows them. The order of the
    outputs is the config's output order.
    -}
    , towardAfter :: [(w, Rect)]
    -- ^ What comes after the focused one in the order, in that order.
    }

{- | Which window is nearest in a heading: a named choice (ADR 0015). Its
pick gets what the focus may move to and returns one of them, or none to
stay.
-}
type Nearness :: Type
data Nearness = Nearness
    { nearnessName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , nearnessCode :: !(ConfigCode NearnessPick)
    }

-- | A nearness's pick, as its config code holds it.
type NearnessPick :: Type
newtype NearnessPick = NearnessPick (forall w. Toward w -> Maybe w)

-- | A nearness shows as its name.
instance Show Nearness where
    showsPrec d choice = showParen (d > 10) (showString "Nearness " . showsPrec 11 (nearnessName choice))

-- | The nearness of this name, whose pick gives where the focus moves, if anywhere.
nearness :: (HasCallStack) => ChoiceName -> (forall w. Toward w -> Maybe w) -> Nearness
nearness name pick = Nearness{nearnessName = name, nearnessCode = configCode callStack (NearnessPick pick)}

-- | Where the focus moves, if anywhere, as the nearness picks.
nearnessPick :: Nearness -> Toward w -> Maybe w
nearnessPick choice toward = call (ChoiceSubject NearnessChoice (nearnessName choice)) (nearnessCode choice) (\(NearnessPick pick) -> forcedEach (pick toward))

{- | Pick what the focus moves to from a rectangle, as the 'Nearness' says,
with what comes before and after the focused one in the order.
-}
nearestToward :: Nearness -> Heading -> Rect -> [(w, Rect)] -> [(w, Rect)] -> Maybe w
nearestToward choice heading from before after =
    nearnessPick choice Toward{towardFrom = from, towardHeading = heading, towardBefore = before, towardAfter = after}

{- | Draw a line in the heading through the middle of the focused window.
Of the windows wholly ahead whose range across the heading holds the
line, edges included, take the one whose near edge is nearest, the first
in the order on a tie. This is @Navigation2D@'s @lineNavigation@ and its
default.
-}
byLine :: Nearness
byLine = nearness (builtIn "line") pick
  where
    pick :: Toward w -> Maybe w
    pick toward = nearest (score toward) (towardBefore toward <> towardAfter toward)
    score :: Toward w -> Rect -> Maybe Int
    score toward other =
        let from = towardFrom toward
            Point{pointX = middleX, pointY = middleY} = rectMiddle from
         in case towardHeading toward of
                Rightward | rectX from + rectWidth from <= rectX other && spanHolds (rectY other) (rectHeight other) middleY -> Just (rectX other - middleX)
                Leftward | rectX other + rectWidth other <= rectX from && spanHolds (rectY other) (rectHeight other) middleY -> Just (middleX - rectX other - rectWidth other)
                Downward | rectY from + rectHeight from <= rectY other && spanHolds (rectX other) (rectWidth other) middleX -> Just (rectY other - middleY)
                Upward | rectY other + rectHeight other <= rectY from && spanHolds (rectX other) (rectWidth other) middleX -> Just (middleY - rectY other - rectHeight other)
                _ -> Nothing

{- | Move to the next window whose middle is the focused window's own, in
the order going right or down and against it going left or up. Else
take the window whose middle is nearest, counting along and across the
heading, among those whose middle lies in the quarter of the plane ahead.
Of its two edges, that quarter holds the one toward the top going right,
the bottom going left, the left going down and the right going up. Of two
as near, take the one nearer that edge, and then the first in the order,
or the last going left or up. This is @Navigation2D@'s
@centerNavigation@.
-}
byCenter :: Nearness
byCenter = nearness (builtIn "center") pick
  where
    pick :: Toward w -> Maybe w
    pick toward = case filter (same . snd) next of
        (w, _) : _ -> Just w
        [] -> nearest score (filter (not . same . snd) ordered)
      where
        heading = towardHeading toward
        -- Going left or up, the order runs backward.
        backward = heading == Leftward || heading == Upward
        (next, ordered)
            | backward = (reverse (towardBefore toward), reverse (towardBefore toward <> towardAfter toward))
            | otherwise = (towardAfter toward, towardBefore toward <> towardAfter toward)
        same other = rectMiddle other == rectMiddle (towardFrom toward)
        -- The middle relative to the focused one's, turned so the heading points right.
        turned other =
            let Point{pointX = x, pointY = y} = rectMiddle other
                Point{pointX = fromX, pointY = fromY} = rectMiddle (towardFrom toward)
                (dx, dy) = (x - fromX, y - fromY)
             in case heading of
                    Rightward -> (dx, dy)
                    Leftward -> (negate dx, negate dy)
                    Downward -> (dy, dx)
                    Upward -> (negate dy, negate dx)
        score other =
            let (ahead, across) = turned other
             in if ahead > 0 && across < ahead && across >= negate ahead then Just (ahead + abs across, across) else Nothing

{- | Push the focused window's edge in the heading until it meets windows
that reach past it. Of those it meets first, take the one nearest to the
middle of the edge, the first in the order on a tie. The middle counts
one pixel toward the left of the heading, so that from one window, going
one way and then the other picks different windows of a split. This is
@Navigation2D@'s @sideNavigation@.
-}
bySide :: Nearness
bySide = nearness (builtIn "side") pick
  where
    pick :: Toward w -> Maybe w
    pick toward =
        let heading = towardHeading toward
            face = turnedSides heading (towardFrom toward) (towardFrom toward)
            sides = [(w, turnedSides heading (towardFrom toward) other) | (w, other) <- towardBefore toward <> towardAfter toward]
            reaching = [(w, s) | (w, s) <- sides, sideFar s > sideFar face, sideTop s > sideBottom face, sideBottom s < sideTop face]
            firstMet = case reaching of
                [] -> []
                (_, s) : rest -> let near = foldr (min . sideNear . snd) (sideNear s) rest in filter ((== near) . sideNear . snd) reaching
         in fmap fst (listToMaybe (sortOn (fromBias . snd) firstMet))
    -- How far a window's range across the heading is from one pixel to the left of the middle.
    fromBias s
        | sideBottom s <= 1 && 1 <= sideTop s = 0
        | otherwise = min (abs (sideBottom s - 1)) (abs (sideTop s - 1))

{- | A rectangle's sides, turned so that the heading points right and up is
the side to the left of the heading, measured from the focused window's
middle in whole pixels.
-}
type Sides :: Type
data Sides = Sides
    { sideNear :: !Int
    -- ^ The side toward the focused window.
    , sideFar :: !Int
    -- ^ The side away from it.
    , sideBottom :: !Int
    -- ^ The side to the right of the heading.
    , sideTop :: !Int
    -- ^ The side to the left of the heading.
    }

-- | The sides of @other@ seen from @from@'s middle, turned so the heading points right.
turnedSides :: Heading -> Rect -> Rect -> Sides
turnedSides heading from other = turn (upward other `less` middle)
  where
    -- Up is the larger number here, as on a plane.
    upward r = Sides{sideNear = rectX r, sideFar = rectX r + rectWidth r, sideBottom = negate (rectY r) - rectHeight r, sideTop = negate (rectY r)}
    middle = let s = upward from in (div (sideNear s + sideFar s) 2, div (sideBottom s + sideTop s) 2)
    less s (x, y) = Sides{sideNear = sideNear s - x, sideFar = sideFar s - x, sideBottom = sideBottom s - y, sideTop = sideTop s - y}
    -- A quarter turn to the left about the middle.
    quarter s = Sides{sideNear = negate (sideTop s), sideFar = negate (sideBottom s), sideBottom = sideNear s, sideTop = sideFar s}
    turn = case heading of
        Rightward -> id
        Downward -> quarter
        Leftward -> quarter . quarter
        Upward -> quarter . quarter . quarter

{- | The other with the lowest score, or the first of those with the lowest.
An other that scores nothing is not a candidate.
-}
nearest :: (Ord s) => (Rect -> Maybe s) -> [(w, Rect)] -> Maybe w
nearest score others = snd . minimumBy (comparing fst) <$> NonEmpty.nonEmpty [(s, w) | (w, rect) <- others, Just s <- [score rect]]

{- | Give the focus to the window that the 'Nearness' picks in the heading,
among the windows that every output shows, from the focused output's
focused window. A floating window counts by the rectangle it shows in.
In a layout that stacks, an output shows only its top tiled window and
its floating windows. The window takes the focus as 'focusShown' gives
it, so its output points at a shown tag that holds it and takes the
output focus. With no window focused, the focus steps to the output
that the 'Nearness' picks among the outputs instead. When it picks
nothing, nothing changes.
-}
focusToward :: Nearness -> Heading -> Act ()
focusToward = towardIn Nothing

{- | 'focusToward' among the windows of one layer alone: the tiled windows
or the floating ones. It starts from the focused window, which may be in
the other layer.
-}
focusTowardIn :: Layer -> Nearness -> Heading -> Act ()
focusTowardIn = towardIn . Just

-- | 'focusToward' among the windows of the layer, or of both layers.
towardIn :: Maybe Layer -> Nearness -> Heading -> Act ()
towardIn layer choice heading = do
    config <- getConfig
    model <- getModel
    for_ (focusedOutput model) $ \output -> do
        let shown = [(other, rect, visible (shownOn config model other rect)) | other <- outputsInOrder (configOutputOrder config) model, Just rect <- [rectOf other model]]
            windows = [((other, w), frameRect frame) | (other, _, frames) <- shown, (w, frame) <- frames]
            focused = do
                w <- outputFocus (configViewOrder config) output model
                find ((== (output, w)) . fst) windows
            inLayer ((_, w), _) = maybe True (\wanted -> layerOf w model == Just wanted) layer
        case focused of
            Just (current, rect) ->
                let (before, after) = drop 1 <$> break ((== current) . fst) windows
                 in for_ (nearestToward choice heading rect (filter inLayer before) (filter inLayer after)) (giveFocus "focusToward" config model . snd)
            Nothing -> for_ (rectOf output model) $ \rect -> do
                let outputs = [(other, otherRect) | (other, otherRect, _) <- shown]
                    (before, after) = drop 1 <$> break ((== output) . fst) outputs
                for_ (nearestToward choice heading rect before after) $ \other ->
                    onOutputs other (focusOutput other model)
  where
    visible shown = case layersTop (shownLayers shown) of
        Just top -> filter (\(w, _) -> w == top || w `elem` map fst (layersFloats (shownLayers shown))) (shownFrames shown)
        Nothing -> shownFrames shown

{- | Give the focus to a window that an output shows, and the output focus
to that output. The text names the action, for the log.
-}
giveFocus :: Text -> Config -> Model -> WindowId -> Act ()
giveFocus action config model w = either (refusedWindow . Text.pack . show) putModel (focusShown (configViewOrder config) w model)
  where
    refusedWindow why = for_ (focusedOutput model) (\output -> refused action output why)

{- | Give the focus to the window one step from the focused output's
focused window, in the order the output shows its windows, as the
'Stepping' picks: the cycling of xmonad's @focusDown@ and @focusUp@. The
step goes through every window the output shows, tiled and floating,
each floating window at its place in the order. The output points at a
shown tag that holds the window. When the output has no focused window,
or the stepping picks nothing, nothing changes.
-}
focusBeside :: Stepping -> Direction -> Act ()
focusBeside stepping direction = do
    config <- getConfig
    model <- getModel
    for_ (focusedOutput model >>= \output -> windowBesideOn (configViewOrder config) stepping direction output model) (giveFocus "focusBeside" config model)

{- | 'focusBeside' through the windows of one layer alone: the tiled
windows or the floating ones, in the order the output shows them. The
step goes from the focused window's place in that order, also from a
window of the other layer. So it lands where 'focusBeside' would land
after it skips the other layer's windows.
-}
focusBesideIn :: Layer -> Stepping -> Direction -> Act ()
focusBesideIn layer stepping direction = do
    config <- getConfig
    model <- getModel
    for_ (focusedOutput model >>= \output -> windowBesideIn layer (configViewOrder config) stepping direction output model) (giveFocus "focusBesideIn" config model)

-- | Keep the model that an output focus gave, or log why it refused.
onOutputs :: (Show e) => OutputId -> Either e Model -> Act ()
onOutputs output = either (refused "focusToward" output . Text.pack . show) putModel

{- | Log a refusal that cannot happen, since the focus moves only to what an
output shows, under the name of the action that refused. The model stays
as it is.
-}
refused :: Text -> OutputId -> Text -> Act ()
refused action output why =
    logWith Warn (target "wm.core") [Field "action" (TextValue action), Field "output" (TextValue (outputIdText output)), Field "why" (TextValue why)] "a focus action found a window or output the model would not focus; the model is unchanged"
