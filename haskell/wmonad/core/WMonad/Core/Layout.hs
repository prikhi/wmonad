{-# LANGUAGE OverloadedStrings #-}

{- | Layouts: pure functions from a rectangle and a number of windows to
one rectangle for each window, in whole physical pixels.

A layout is a value, and layouts combine with plain functions: 'mirror',
'ifWider', 'named' and 'noBorders'. The tiling parameters, the master
ratio and the master count, are not part of a layout. The caller passes
them in, so that they stay the same when the layout changes.

Which windows get a border is decided here too, by the config's 'Borders'
choice and by 'noBorders' on a layout.
-}
module WMonad.Core.Layout (
    -- * Rectangles
    Rect (..),
    Point (..),
    rectMiddle,
    spanHolds,
    rectHolds,
    Fractions (..),

    -- * Tiling parameters
    MasterRatio,
    masterRatio,
    defaultMasterRatio,
    ratioValue,
    MasterCount,
    masterCount,
    defaultMasterCount,
    countValue,
    Tiling (..),
    defaultTiling,

    -- * Stepping the master ratio
    RatioStep (..),
    Resized (..),
    RatioEdge,
    ratioEdge,
    ratioEdgeName,
    ratioEdgeStep,
    stayPut,
    RatioRange,
    ratioRange,
    rangeLow,
    rangeHigh,
    clampWithin,
    clampAndReturn,

    -- * Stepping the master count
    CountStep (..),
    CountEdge,
    countEdge,
    countEdgeName,
    countEdgeStep,
    countStaysPut,
    countClampsAtZero,

    -- * Layouts
    LayoutName,
    mkLayoutName,
    layoutNameText,
    Shape (..),
    Layout,
    layout,
    arrange,
    activeName,
    activeShape,
    layoutNames,

    -- * Combining layouts
    named,
    mirror,
    ifWider,
    noBorders,

    -- * Borders
    Borders,
    borders,
    bordersName,
    bordersPick,
    Framing (..),
    alwaysBorders,
    smartBorders,
    noBorderWhenAlone,
    Frame (..),
    Bordering (..),
    arrangeFramed,

    -- * The layouts wmonad ships
    tall,
    full,
    shippedLayouts,
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (fromMaybe)
import GHC.Generics (Generic)
import GHC.Stack (HasCallStack, callStack, withFrozenCallStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (BordersChoice, CountEdgeChoice, RatioEdgeChoice), ConfigCode, Subject (ChoiceSubject, LayoutSubject), call, configCode, forcedEach)
import WMonad.Core.LayoutName (LayoutName, builtInLayoutName, layoutNameText, mkLayoutName)

-- | A rectangle in physical pixels.
type Rect :: Type
data Rect = Rect
    { rectX :: !Int
    -- ^ The left edge.
    , rectY :: !Int
    -- ^ The top edge.
    , rectWidth :: !Int
    -- ^ The width, zero or more.
    , rectHeight :: !Int
    -- ^ The height, zero or more.
    }
    deriving stock (Eq, Show)

-- | A point in physical pixels.
type Point :: Type
data Point = Point
    { pointX :: !Int
    -- ^ How far right it is.
    , pointY :: !Int
    -- ^ How far down it is.
    }
    deriving stock (Eq, Show)

-- | A rectangle's middle in whole pixels, rounded toward the top left.
rectMiddle :: Rect -> Point
rectMiddle Rect{rectX, rectY, rectWidth, rectHeight} = Point{pointX = rectX + div rectWidth 2, pointY = rectY + div rectHeight 2}

-- | Whether a span that starts at @lo@ and is @size@ long holds a point, its ends included.
spanHolds :: Int -> Int -> Int -> Bool
spanHolds lo size at = lo <= at && at <= lo + size

-- | Whether a rectangle holds a point, its edges included.
rectHolds :: Point -> Rect -> Bool
rectHolds Point{pointX, pointY} Rect{rectX, rectY, rectWidth, rectHeight} = spanHolds rectX rectWidth pointX && spanHolds rectY rectHeight pointY

{- | A part of a rectangle's width and a part of its height, each from 0
to 1.
-}
type Fractions :: Type
data Fractions = Fractions
    { fractionAcross :: !Rational
    -- ^ The part of the width.
    , fractionDown :: !Rational
    -- ^ The part of the height.
    }
    deriving stock (Eq, Show)

-- | The share of the screen the master windows take, above 0 and below 1.
type MasterRatio :: Type
newtype MasterRatio = MasterRatio Rational
    deriving stock (Eq, Show, Generic)

-- | A master ratio, if the value is above 0 and below 1.
masterRatio :: Rational -> Maybe MasterRatio
masterRatio r
    | r > 0 && r < 1 = Just (MasterRatio r)
    | otherwise = Nothing

-- | 66% of the screen for the master windows.
defaultMasterRatio :: MasterRatio
defaultMasterRatio = MasterRatio 0.66

-- | The ratio as a number.
ratioValue :: MasterRatio -> Rational
ratioValue (MasterRatio r) = r

-- | How many windows are masters: zero or more.
type MasterCount :: Type
newtype MasterCount = MasterCount Int
    deriving stock (Eq, Show, Generic)

-- | A master count, if the number is not negative.
masterCount :: Int -> Maybe MasterCount
masterCount n
    | n >= 0 = Just (MasterCount n)
    | otherwise = Nothing

-- | One master window.
defaultMasterCount :: MasterCount
defaultMasterCount = MasterCount 1

-- | The count as a number.
countValue :: MasterCount -> Int
countValue (MasterCount n) = n

{- | The tiling parameters. They belong to a tag and not to a layout, so a
change of layout keeps them. A layout that has no masters ignores them.
-}
type Tiling :: Type
data Tiling = Tiling
    { tilingRatio :: !MasterRatio
    -- ^ The share of the screen for the masters.
    , tilingMasters :: !MasterCount
    -- ^ How many windows are masters.
    }
    deriving stock (Eq, Show, Generic)

-- | 66% of the screen for one master.
defaultTiling :: Tiling
defaultTiling = Tiling{tilingRatio = defaultMasterRatio, tilingMasters = defaultMasterCount}

-- | What a 'RatioEdge' sees when a step changes a tag's master ratio.
type RatioStep :: Type
data RatioStep = RatioStep
    { ratioStepFrom :: !MasterRatio
    -- ^ The ratio before the step.
    , ratioStepBy :: !Rational
    -- ^ What the step adds: above 0 it grows the masters' share, below 0 it shrinks it.
    , ratioStepHeld :: !(Maybe MasterRatio)
    -- ^ The ratio that the tag's last step kept for this one, if it kept one.
    }
    deriving stock (Eq, Show)

-- | Where a step of the master ratio lands, and the ratio it keeps for the tag's next step.
type Resized :: Type
data Resized = Resized
    { resizedRatio :: !MasterRatio
    -- ^ The ratio after the step.
    , resizedHeld :: !(Maybe MasterRatio)
    -- ^ The ratio the next step sees as 'ratioStepHeld'.
    }
    deriving stock (Eq, Show)

{- | What a step of the master ratio does, above all at the edge of the
range: a named choice (ADR 0015). The command that steps the ratio takes
it beside the step's size.
-}
type RatioEdge :: Type
data RatioEdge = RatioEdge
    { ratioEdgeName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , ratioEdgeCode :: !(ConfigCode (RatioStep -> Resized))
    }

-- | The edge choice of this name, whose function gives where a step lands.
ratioEdge :: (HasCallStack) => ChoiceName -> (RatioStep -> Resized) -> RatioEdge
ratioEdge name step = RatioEdge{ratioEdgeName = name, ratioEdgeCode = configCode callStack step}

-- | Where the step lands, as the choice says.
ratioEdgeStep :: RatioEdge -> RatioStep -> Resized
ratioEdgeStep edge step = call (ChoiceSubject RatioEdgeChoice (ratioEdgeName edge)) (ratioEdgeCode edge) (\land -> let resized = land step in foldr seq () (resizedHeld resized) `seq` resized)

-- | An edge choice shows as its name.
instance Show RatioEdge where
    showsPrec d edge = showParen (d > 10) (showString "RatioEdge " . showsPrec 11 (ratioEdgeName edge))

{- | A step that would reach or pass 0 or 1 does not move the ratio. So
every ratio a tag reaches is the one it started from plus whole steps,
and stepping back always returns to it. The choice the stock bindings
are to take (#51).
-}
stayPut :: RatioEdge
stayPut =
    ratioEdge (builtIn "stay put") $ \step ->
        Resized
            { resizedRatio = fromMaybe (ratioStepFrom step) (masterRatio (ratioValue (ratioStepFrom step) + ratioStepBy step))
            , resizedHeld = Nothing
            }

-- | The least and the greatest master ratio that a clamp keeps to.
type RatioRange :: Type
data RatioRange = RatioRange !MasterRatio !MasterRatio
    deriving stock (Eq, Show)

-- | The ratios from the first to the second, if the first is not above the second.
ratioRange :: MasterRatio -> MasterRatio -> Maybe RatioRange
ratioRange low high
    | ratioValue low <= ratioValue high = Just (RatioRange low high)
    | otherwise = Nothing

-- | The least ratio of the range.
rangeLow :: RatioRange -> MasterRatio
rangeLow (RatioRange low _) = low

-- | The greatest ratio of the range.
rangeHigh :: RatioRange -> MasterRatio
rangeHigh (RatioRange _ high) = high

-- | What a 'CountEdge' sees when a step changes a tag's master count.
type CountStep :: Type
data CountStep = CountStep
    { countStepFrom :: !MasterCount
    -- ^ The count before the step.
    , countStepBy :: !Int
    -- ^ What the step adds: above 0 more masters, below 0 fewer.
    }
    deriving stock (Eq, Show)

{- | What a step of the master count does when it would go below 0: a
named choice (ADR 0015). The command that steps the count takes it beside
the step's size.
-}
type CountEdge :: Type
data CountEdge = CountEdge
    { countEdgeName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , countEdgeCode :: !(ConfigCode (CountStep -> MasterCount))
    }

-- | The edge choice of this name, whose function gives the count after a step.
countEdge :: (HasCallStack) => ChoiceName -> (CountStep -> MasterCount) -> CountEdge
countEdge name step = CountEdge{countEdgeName = name, countEdgeCode = configCode callStack step}

-- | The count after the step, as the choice says.
countEdgeStep :: CountEdge -> CountStep -> MasterCount
countEdgeStep edge step = call (ChoiceSubject CountEdgeChoice (countEdgeName edge)) (countEdgeCode edge) (\count -> count step)

-- | An edge choice shows as its name.
instance Show CountEdge where
    showsPrec d edge = showParen (d > 10) (showString "CountEdge " . showsPrec 11 (countEdgeName edge))

{- | A step that would go below 0 does not move the count. So every count a
tag reaches is the one it started from plus whole steps, and stepping
back always returns to it. The choice the stock bindings are to take
(#51).
-}
countStaysPut :: CountEdge
countStaysPut = countEdge (builtIn "stay put") (\step -> fromMaybe (countStepFrom step) (masterCount (countValue (countStepFrom step) + countStepBy step)))

-- | A step that would go below 0 lands on 0, as xmonad's @IncMasterN@ does.
countClampsAtZero :: CountEdge
countClampsAtZero = countEdge (builtIn "clamp at zero") (\step -> MasterCount (max 0 (countValue (countStepFrom step) + countStepBy step)))

-- | The ratio nearest to a number inside the range.
clampTo :: RatioRange -> Rational -> MasterRatio
clampTo (RatioRange low high) r
    | r < ratioValue low = low
    | r > ratioValue high = high
    | otherwise = MasterRatio r

{- | A step that would leave the range lands on its edge, as xmonad's
@Tall@ clamps. Stepping back from the edge may then miss every ratio
reached before.
-}
clampWithin :: (HasCallStack) => RatioRange -> RatioEdge
clampWithin range =
    withFrozenCallStack ratioEdge (builtIn "clamp") $ \step ->
        Resized{resizedRatio = clampTo range (ratioValue (ratioStepFrom step) + ratioStepBy step), resizedHeld = Nothing}

{- | As 'clampWithin', but a step that the clamp cuts short keeps the
ratio from before it, and the next step back returns to that ratio. A
step on toward the edge stays there and keeps it. A step from a ratio
outside the range, such as a config's ratio, only brings it inside, and
a kept ratio outside the range, as another range's clamp may keep, comes
back clamped.
-}
clampAndReturn :: (HasCallStack) => RatioRange -> RatioEdge
clampAndReturn range = withFrozenCallStack ratioEdge (builtIn "clamp and return") step
  where
    step RatioStep{ratioStepFrom = from, ratioStepBy = by, ratioStepHeld = held} = case held of
        Just before
            | by /= 0 && signum by == signum (ratioValue before - ratioValue from) -> Resized{resizedRatio = clampTo range (ratioValue before), resizedHeld = Nothing}
            | otherwise -> Resized{resizedRatio = landed, resizedHeld = held}
        Nothing
            | ratioValue landed == ratioValue from + by || landed == from || not inside -> Resized{resizedRatio = landed, resizedHeld = Nothing}
            | otherwise -> Resized{resizedRatio = landed, resizedHeld = Just from}
      where
        landed = clampTo range (ratioValue from + by)
        -- A ratio from outside the range, as the config's may be, is only brought inside: no step returns to it.
        inside = clampTo range (ratioValue from) == from

-- | Whether a layout's rectangles may lie on top of each other.
type Shape :: Type
data Shape
    = -- | The rectangles tile the screen: no two of them overlap.
      Tiles
    | -- | The rectangles may overlap, as when every window fills the screen.
      Stacks
    deriving stock (Eq, Show, Generic)

{- | A layout. Build one from the layouts wmonad ships and the functions
that combine them. Each layout gives one rectangle for each window, inside
the screen, and together the rectangles cover the screen.
-}
type Layout :: Type
data Layout
    = -- | One way to place the windows.
      Single !Leaf
    | -- | One layout for a wide screen and another for a narrow one.
      ByWidth !Split
    deriving stock (Generic)

{- | Shown as the expression that builds it, with each layout as its name,
and 'noBorders' on each layout it applies to, because a layout holds a
function.
-}
instance Show Layout where
    showsPrec d = \case
        Single leaf
            | leafBordered leaf -> showParen (d > 10) (showString "layout " . showsPrec 11 (layoutNameText (leafName leaf)))
            | otherwise -> showParen (d > 10) (showString "noBorders " . showsPrec 11 (Single leaf{leafBordered = True}))
        ByWidth split ->
            showParen (d > 10) $
                showString "ifWider " . showsPrec 11 (splitWidth split) . showString " " . showsPrec 11 (splitWider split) . showString " " . showsPrec 11 (splitNarrower split)

type Leaf :: Type
data Leaf = Leaf
    { leafName :: !LayoutName
    , leafShape :: !Shape
    , leafBordered :: !Bool
    -- ^ Whether the layout's windows may have a border.
    , leafRects :: !(ConfigCode (Tiling -> Rect -> Int -> [Rect]))
    -- ^ The rectangles for this many windows, the master's first.
    }
    deriving stock (Generic)

type Split :: Type
data Split = Split
    { splitWidth :: !Int
    , splitWider :: !Layout
    , splitNarrower :: !Layout
    }
    deriving stock (Generic)

{- | The layout of this name and shape, which places the windows as its
function says: the tiling, the screen and how many windows to place give
one rectangle for each window, the master's first. Its windows may have
a border.
-}
layout :: (HasCallStack) => LayoutName -> Shape -> (Tiling -> Rect -> Int -> [Rect]) -> Layout
layout name shape rects = Single Leaf{leafName = name, leafShape = shape, leafBordered = True, leafRects = configCode callStack rects}

-- | The leaf's rectangles for this many windows, each forced.
leafRectsFor :: Leaf -> Tiling -> Rect -> Int -> [Rect]
leafRectsFor leaf tiling screen n = call (LayoutSubject (leafName leaf)) (leafRects leaf) (\rects -> forcedEach (rects tiling screen n))

{- | Place the windows in a rectangle. The first window is the master. Each
window gets one rectangle.
-}
arrange :: Layout -> Tiling -> Rect -> [w] -> [(w, Rect)]
arrange placing tiling screen = map (fmap frameRect) . arrangeFramed Bordering{borderingChoice = alwaysBorders, borderingOutputs = 1, borderingFullscreen = const False, borderingFloats = 0} placing tiling screen

{- | What a 'Borders' choice sees about one window: a tiled window as its
layout places it, or a floating window.
-}
type Framing :: Type
data Framing = Framing
    { framingAlone :: !Bool
    {- ^ Whether the window is alone on its output: the only window the
    output shows, tiled or floating. A tiled window whose layout stacks
    counts as the only tiled window, because only the top one shows.
    -}
    , framingOutputs :: !Int
    -- ^ How many outputs are connected.
    , framingFullscreen :: !Bool
    -- ^ Whether the window is fullscreen.
    }
    deriving stock (Eq, Show, Generic)

{- | Which windows get a border, the tiled and the floating ones: a named
choice (ADR 0015). The compositor draws the border. A layout under
'noBorders' gives none of its own windows a border, whatever the choice.
A floating window is not its layout's, so the choice decides its border.
-}
type Borders :: Type
data Borders = Borders
    { bordersChoiceName :: !ChoiceName
    {- ^ The name 'bordersName' reads. No public module exports a field
    of this record, so no config can change the name apart from the
    blame in 'bordersCode'.
    -}
    , bordersCode :: !(ConfigCode (Framing -> Bool))
    }
    deriving stock (Generic)

-- | A border choice shows as its name.
instance Show Borders where
    showsPrec d choice = showParen (d > 10) (showString "Borders " . showsPrec 11 (bordersName choice))

-- | What a config check and the docs call the choice.
bordersName :: Borders -> ChoiceName
bordersName = bordersChoiceName

{- | The border choice of this name, whose function says whether a window
has a border.
-}
borders :: (HasCallStack) => ChoiceName -> (Framing -> Bool) -> Borders
borders name pick = Borders{bordersChoiceName = name, bordersCode = configCode callStack pick}

-- | Whether the window has a border, as the choice says.
bordersPick :: Borders -> Framing -> Bool
bordersPick choice framing = call (ChoiceSubject BordersChoice (bordersChoiceName choice)) (bordersCode choice) (\pick -> pick framing)

-- | Every window has a border, a fullscreen one too.
alwaysBorders :: Borders
alwaysBorders = borders (builtIn "always") (const True)

{- | A fullscreen window has no border. A window that is alone on its
output has none when its output is the only one connected; alone on one
of two outputs, it keeps its border, which shows where the focus is.
This is the default, and what xmonad's @smartBorders@ does.
-}
smartBorders :: Borders
smartBorders = borders (builtIn "smart") (\framing -> not (framingFullscreen framing) && not (framingAlone framing && framingOutputs framing == 1))

{- | A fullscreen window has no border, and neither has a window that is
alone on its output, however many outputs are connected.
-}
noBorderWhenAlone :: Borders
noBorderWhenAlone = borders (builtIn "none when alone") (\framing -> not (framingFullscreen framing) && not (framingAlone framing))

-- | Where a window goes, and whether it has a border.
type Frame :: Type
data Frame = Frame
    { frameRect :: !Rect
    -- ^ The window's rectangle.
    , frameBorder :: !Bool
    -- ^ Whether the window has a border.
    }
    deriving stock (Eq, Show)

-- | What decides the borders on one output, beside its layout.
type Bordering :: Type -> Type

type role Bordering representational
data Bordering w = Bordering
    { borderingChoice :: !Borders
    -- ^ The config's choice.
    , borderingOutputs :: !Int
    -- ^ How many outputs are connected.
    , borderingFullscreen :: !(w -> Bool)
    -- ^ Whether a window is fullscreen.
    , borderingFloats :: !Int
    -- ^ How many floating windows the output shows above its layout's.
    }

{- | Place the windows in a rectangle, as 'arrange' does, and decide each
window's border. A window is alone when the output shows no floating
window and the layout placed no other window, or stacks its windows,
because then only the one on top shows.
-}
arrangeFramed :: Bordering w -> Layout -> Tiling -> Rect -> [w] -> [(w, Frame)]
arrangeFramed bordering placing tiling screen windows =
    [(window, Frame{frameRect = rect, frameBorder = bordered window}) | (window, rect) <- zip windows (leafRectsFor leaf tiling screen (length windows))]
  where
    leaf = active screen placing
    alone = borderingFloats bordering == 0 && (length windows == 1 || leafShape leaf == Stacks)
    bordered window =
        leafBordered leaf
            && bordersPick (borderingChoice bordering) Framing{framingAlone = alone, framingOutputs = borderingOutputs bordering, framingFullscreen = borderingFullscreen bordering window}

-- | The name of the layout that places the windows in this rectangle.
activeName :: Rect -> Layout -> LayoutName
activeName screen = leafName . active screen

{- | Every name the layout can show, for each width it splits at the wider
screen's first: one name for a layout that does not split.
-}
layoutNames :: Layout -> NonEmpty LayoutName
layoutNames = \case
    Single leaf -> pure (leafName leaf)
    ByWidth split -> layoutNames (splitWider split) <> layoutNames (splitNarrower split)

-- | Whether the layout that places the windows in this rectangle lets them overlap.
activeShape :: Rect -> Layout -> Shape
activeShape screen = leafShape . active screen

active :: Rect -> Layout -> Leaf
active screen = \case
    Single leaf -> leaf
    ByWidth split
        | rectWidth screen > splitWidth split -> active screen (splitWider split)
        | otherwise -> active screen (splitNarrower split)

-- | The same layout under another name. Every branch of an 'ifWider' takes the name.
named :: LayoutName -> Layout -> Layout
named name = onLeaves (\leaf -> leaf{leafName = name})

{- | The layout turned by a quarter: what was left and right is top and
bottom. A mirrored 'tall' has its masters on top. The name gets the prefix
@mirror@ and a space. A throw in the layout it turns still names that
layout.
-}
mirror :: (HasCallStack) => Layout -> Layout
mirror = onLeaves $ \leaf ->
    let name = builtInLayoutName ("mirror " <> layoutNameText (leafName leaf))
     in leaf
            { leafName = name
            , leafRects = configCode callStack (\tiling screen -> map transpose . leafRectsFor leaf tiling (transpose screen))
            }
  where
    transpose (Rect x y width height) = Rect y x height width

{- | The layout with no border on any of its windows, whatever the
config's choice of borders. A fullscreen layout is the usual case, as
in @noBorders full@.
-}
noBorders :: Layout -> Layout
noBorders = onLeaves (\leaf -> leaf{leafBordered = False})

{- | The first layout on a screen wider than this many physical pixels, and
the second on any other. A portrait output can so take a mirrored layout.
-}
ifWider :: Int -> Layout -> Layout -> Layout
ifWider width wider narrower = ByWidth Split{splitWidth = width, splitWider = wider, splitNarrower = narrower}

onLeaves :: (Leaf -> Leaf) -> Layout -> Layout
onLeaves change = \case
    Single leaf -> Single (change leaf)
    ByWidth split -> ByWidth split{splitWider = onLeaves change (splitWider split), splitNarrower = onLeaves change (splitNarrower split)}

{- | The masters in a column on the left, and the other windows in a column
on the right. The master ratio is the left column's share of the width.
With no window on one side, the other side takes the whole screen.
-}
tall :: Layout
tall = layout (builtInLayoutName "tall") Tiles tallRects

tallRects :: Tiling -> Rect -> Int -> [Rect]
tallRects (Tiling (MasterRatio ratio) (MasterCount count)) screen@(Rect x y width height) n
    | masters == 0 || others == 0 = column screen n
    | otherwise = column (Rect x y masterWidth height) masters <> column (Rect (x + masterWidth) y (width - masterWidth) height) others
  where
    masters = min count n
    others = n - masters
    masterWidth = floor (fromIntegral width * ratio)

-- | Split a rectangle into this many rows, top to bottom.
column :: Rect -> Int -> [Rect]
column (Rect x y width height) n = [Rect x top width h | (top, h) <- zip (scanl (+) y heights) heights]
  where
    heights = shares height n

{- | Split a length into @n@ parts that differ by at most one and add up to the
length. The first parts take the remainder. No part for no window.
-}
shares :: Int -> Int -> [Int]
shares total n =
    let (base, extra) = total `divMod` n
     in [base + (if i < extra then 1 else 0) | i <- [0 .. n - 1]]

-- | Every window fills the screen, so only the one on top shows.
full :: Layout
full = layout (builtInLayoutName "full") Stacks (\_ screen n -> replicate n screen)

{- | Every layout wmonad ships. The tests hold each of them to the rules
that the documentation of 'Layout' states.
-}
shippedLayouts :: NonEmpty Layout
shippedLayouts = tall :| [mirror tall, full]
