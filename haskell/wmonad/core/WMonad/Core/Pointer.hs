{-# LANGUAGE OverloadedStrings #-}

{- | The named choices (ADR 0015) of how the pointer and the keyboard focus
follow each other: which pointer events focus their window, whether the
click that focuses a window reaches its program, and where the pointer
goes when the focus moves without it.

None of them reads the model. Each pick sees only what its record shows.
-}
module WMonad.Core.Pointer (
    -- * What focuses the window under the pointer
    PointerKind (..),
    Pointing (..),
    FocusStyle (..),
    focusOnEnter,
    focusOnClick,

    -- * What the click that focuses a window does
    FocusClick (..),

    -- * Where the pointer goes when the focus moves without it
    Warping (..),
    Warp (..),
    Fractions (..),
    noWarp,
    warpInto,
    onOutputChange,
    followOutputFocus,
) where

import Data.Kind (Type)
import Data.Ratio ((%))
import Data.Text qualified as Text
import WMonad.Core.ChoiceName (ChoiceName, builtIn, choiceNameText)
import WMonad.Core.Layout (Point (Point, pointX, pointY), Rect (Rect, rectHeight, rectWidth, rectX, rectY))
import WMonad.Core.Model.Window (WindowProps)

-- | What the user did with the pointer on a window.
type PointerKind :: Type
data PointerKind
    = -- | Moved the pointer into it.
      Entered
    | -- | Pressed a pointer button on it.
      Clicked
    deriving stock (Eq, Show, Enum, Bounded)

{- | What a 'FocusStyle' sees when the user moves the pointer into a window
or clicks one: what the user did, and what the window's program reports
about it.
-}
type Pointing :: Type
data Pointing = Pointing
    { pointingKind :: !PointerKind
    -- ^ What the user did.
    , pointingProps :: !WindowProps
    -- ^ What the window's program reports about it.
    }
    deriving stock (Eq, Show)

{- | Which pointer events give their window the focus: a named choice
(ADR 0015). Its pick says whether the event focuses its window.
-}
type FocusStyle :: Type
data FocusStyle = FocusStyle
    { focusStyleName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , focusStyleFocuses :: Pointing -> Bool
    -- ^ Whether the event gives its window the focus.
    }

-- | A focus style shows as its name.
instance Show FocusStyle where
    showsPrec d style = showParen (d > 10) (showString "FocusStyle " . showsPrec 11 (focusStyleName style))

{- | The window the pointer enters takes the focus, and so does a window
the user clicks: xmonad's @focusFollowsMouse = True@, and awesome's
sloppy focus.
-}
focusOnEnter :: FocusStyle
focusOnEnter = FocusStyle{focusStyleName = builtIn "enter", focusStyleFocuses = const True}

-- | Only a window the user clicks takes the focus.
focusOnClick :: FocusStyle
focusOnClick = FocusStyle{focusStyleName = builtIn "click", focusStyleFocuses = (== Clicked) . pointingKind}

{- | What a click on a window that does not have the focus does, besides
telling the WM. The compositor decides it as the click comes, so it is
plain data that the WM sends each cycle.
-}
type FocusClick :: Type
data FocusClick
    = -- | The click reaches the window's program too, as KDE's KWin does by default.
      ClickPasses
    | -- | The click stays from the window's program, as xmonad's @clickJustFocuses = True@ does.
      ClickJustFocuses
    deriving stock (Eq, Show, Enum, Bounded)

{- | What a 'Warp' sees when the focus moves without the pointer: where the
pointer is, the rectangle of the window that has the focus now, and
whether the focus moved to another output.
-}
type Warping :: Type
data Warping = Warping
    { warpingPointer :: !Point
    -- ^ Where the pointer is, in the layout of the outputs.
    , warpingTo :: !Rect
    -- ^ The focused window's rectangle, or the focused output's when it shows no window.
    , warpingOutputChanged :: !Bool
    -- ^ Whether the focus moved to another output.
    }
    deriving stock (Eq, Show)

{- | Where the pointer goes when the focus moves without it: a named choice
(ADR 0015). Its pick gives the point to warp the pointer to, or none to
leave it.
-}
type Warp :: Type
data Warp = Warp
    { warpName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , warpPick :: Warping -> Maybe Point
    -- ^ Where the pointer goes, if anywhere.
    }

-- | A warp shows as its name.
instance Show Warp where
    showsPrec d warp = showParen (d > 10) (showString "Warp " . showsPrec 11 (warpName warp))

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

-- | The pointer never moves: xmonad's and awesome's default.
noWarp :: Warp
noWarp = Warp{warpName = builtIn "none", warpPick = const Nothing}

{- | xmonad-contrib's @updatePointer reference bounds@. A pointer already in
the rectangle stays. Else it moves to the nearest point of a box around
the reference point, which @Fractions 0 0@ puts at the top-left corner
and @Fractions 1 1@ at the bottom-right one. The bounds stretch the box
from that point toward the edges: @Fractions 0 0@ is the point alone,
@Fractions 1 1@ the whole rectangle.
-}
warpInto :: Fractions -> Fractions -> Warp
warpInto reference bounds = Warp{warpName = builtIn name, warpPick = pick}
  where
    name = "into " <> pair reference <> " within " <> pair bounds
    pair Fractions{fractionAcross, fractionDown} = "(" <> decimal fractionAcross <> ", " <> decimal fractionDown <> ")"
    decimal r = Text.pack (show (fromRational r :: Double))
    pick Warping{warpingPointer = pointer@Point{pointX, pointY}, warpingTo = rect@Rect{rectX, rectY, rectWidth, rectHeight}}
        | within pointer rect = Nothing
        | otherwise =
            Just
                Point
                    { pointX = along (fractionAcross reference) (fractionAcross bounds) rectX rectWidth pointX
                    , pointY = along (fractionDown reference) (fractionDown bounds) rectY rectHeight pointY
                    }
    -- The pointer's place along one axis: clipped to the box, then rounded.
    along :: Rational -> Rational -> Int -> Int -> Int -> Int
    along toward bound start size at =
        let far = start + size
            point = lerp toward (toRational start) (toRational far)
         in round (clip (lerp bound point (toRational start)) (lerp bound point (toRational far)) (toRational at))
    lerp :: Rational -> Rational -> Rational -> Rational
    lerp r a b = (1 - r) * a + r * b
    clip :: Rational -> Rational -> Rational -> Rational
    clip lower upper at
        | at < lower = lower
        | at > upper = upper
        | otherwise = at
    -- As xmonad's pointWithin: the far edges are outside.
    within Point{pointX = x, pointY = y} Rect{rectX, rectY, rectWidth, rectHeight} = rectX <= x && x < rectX + rectWidth && rectY <= y && y < rectY + rectHeight

-- | The warp, only when the focus moves to another output.
onOutputChange :: Warp -> Warp
onOutputChange warp =
    Warp
        { warpName = builtIn (choiceNameText (warpName warp) <> " on output change")
        , warpPick = \warping -> if warpingOutputChanged warping then warpPick warp warping else Nothing
        }

{- | @warpInto (Fractions 0.5 0.65) (Fractions 0.25 0.25)@ when the focus
moves to another output, as an xmonad config does that runs
@updatePointer (0.5, 0.65) (0.25, 0.25)@ after each key that moves to
another screen.
-}
followOutputFocus :: Warp
followOutputFocus = onOutputChange (warpInto Fractions{fractionAcross = 1 % 2, fractionDown = 13 % 20} Fractions{fractionAcross = 1 % 4, fractionDown = 1 % 4})
