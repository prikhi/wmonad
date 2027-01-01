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
    Under (..),
    Pointing (..),
    FocusStyle,
    focusStyle,
    focusStyleName,
    focusStyleFocuses,
    focusOnEnter,
    focusOnClick,

    -- * What the click that focuses a window does
    FocusClick (..),

    -- * Where the pointer goes when the focus moves without it
    Warping (..),
    Warp,
    warp,
    warpName,
    warpPick,
    Fractions (..),
    noWarp,
    warpInto,
    onOutputChange,
    followOutputFocus,
) where

import Data.Kind (Type)
import Data.Ord (clamp)
import Data.Ratio ((%))
import Data.Text qualified as Text
import GHC.Generics (Generic)
import GHC.Stack (HasCallStack, callStack, withFrozenCallStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn, choiceNameText)
import WMonad.Core.ConfigCode (ChoiceKind (FocusStyleChoice, WarpChoice), ConfigCode, Subject (ChoiceSubject), call, configCode, forcedEach)
import WMonad.Core.Layout (Point (Point, pointX, pointY), Rect (Rect, rectHeight, rectWidth, rectX, rectY), rectHolds)
import WMonad.Core.Model.Tag (OutputId)
import WMonad.Core.Model.Window (WindowProps)

-- | What the user did with the pointer on a window or on an output's empty part.
type PointerKind :: Type
data PointerKind
    = -- | Moved the pointer into it.
      Entered
    | -- | Pressed a pointer button on it.
      Clicked
    deriving stock (Eq, Show, Enum, Bounded)

-- | What was under the pointer.
type Under :: Type
data Under
    = -- | A window, with what its program reports about it.
      UnderWindow !WindowProps
    | -- | The empty part of an output: a part where no window is.
      UnderOutput !OutputId
    deriving stock (Eq, Show)

{- | What a 'FocusStyle' sees when the user moves the pointer into a window
or onto an output's empty part, or clicks one: what the user did, and
what was under the pointer.
-}
type Pointing :: Type
data Pointing = Pointing
    { pointingKind :: !PointerKind
    -- ^ What the user did.
    , pointingUnder :: !Under
    -- ^ What was under the pointer.
    }
    deriving stock (Eq, Show)

{- | Which pointer events give their window, or their output, the focus: a
named choice (ADR 0015). Its pick says whether the event focuses what
the pointer was on.
-}
type FocusStyle :: Type
data FocusStyle = FocusStyle
    { focusStyleName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , focusStyleCode :: !(ConfigCode (Pointing -> Bool))
    }
    deriving stock (Generic)

-- | A focus style shows as its name.
instance Show FocusStyle where
    showsPrec d style = showParen (d > 10) (showString "FocusStyle " . showsPrec 11 (focusStyleName style))

{- | The focus style of this name, whose function says whether an event
gives its window, or its output, the focus.
-}
focusStyle :: (HasCallStack) => ChoiceName -> (Pointing -> Bool) -> FocusStyle
focusStyle name focuses = FocusStyle{focusStyleName = name, focusStyleCode = configCode callStack focuses}

-- | Whether the event gives its window, or its output, the focus, as the style says.
focusStyleFocuses :: FocusStyle -> Pointing -> Bool
focusStyleFocuses style pointing = call (ChoiceSubject FocusStyleChoice (focusStyleName style)) (focusStyleCode style) (\focuses -> focuses pointing)

{- | The window the pointer enters takes the focus, and so does a window
the user clicks: xmonad's @focusFollowsMouse = True@, and awesome's
sloppy focus. An output whose empty part the pointer enters, or the user
clicks, takes the focus too, as xmonad's focus of its root window does.
-}
focusOnEnter :: FocusStyle
focusOnEnter = focusStyle (builtIn "enter") (const True)

-- | Only a window, or an output's empty part, that the user clicks takes the focus.
focusOnClick :: FocusStyle
focusOnClick = focusStyle (builtIn "click") ((== Clicked) . pointingKind)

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
    deriving stock (Eq, Show, Enum, Bounded, Generic)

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
    , warpCode :: !(ConfigCode (Warping -> Maybe Point))
    }
    deriving stock (Generic)

-- | A warp shows as its name.
instance Show Warp where
    showsPrec d choice = showParen (d > 10) (showString "Warp " . showsPrec 11 (warpName choice))

-- | The warp of this name, whose function gives where the pointer goes, if anywhere.
warp :: (HasCallStack) => ChoiceName -> (Warping -> Maybe Point) -> Warp
warp name pick = Warp{warpName = name, warpCode = configCode callStack pick}

-- | Where the pointer goes, if anywhere, as the warp says.
warpPick :: Warp -> Warping -> Maybe Point
warpPick choice warping = call (ChoiceSubject WarpChoice (warpName choice)) (warpCode choice) (\pick -> forcedEach (pick warping))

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
noWarp = warp (builtIn "none") (const Nothing)

{- | A pointer already in the rectangle, its edges included, stays. Else it
moves to the nearest point of a box around a reference point, as
xmonad-contrib's @updatePointer@ does. The reference places that point:
@Fractions 0 0@ is the rectangle's top-left corner and @Fractions 1 1@
its bottom-right one. The bounds say how far the box reaches from the
point toward each edge, as a part of the way there: @Fractions 0 0@ is
the point alone and @Fractions 1 1@ the whole rectangle.
-}
warpInto :: (HasCallStack) => Fractions -> Fractions -> Warp
warpInto reference bounds = withFrozenCallStack warp (builtIn name) pick
  where
    name = "into " <> pair reference <> " within " <> pair bounds
    pair Fractions{fractionAcross, fractionDown} = "(" <> decimal fractionAcross <> ", " <> decimal fractionDown <> ")"
    decimal r = Text.pack (show (fromRational r :: Double))
    pick Warping{warpingPointer = pointer@Point{pointX, pointY}, warpingTo = rect@Rect{rectX, rectY, rectWidth, rectHeight}}
        | rectHolds pointer rect = Nothing
        | otherwise =
            Just
                Point
                    { pointX = partWay (fractionAcross reference) (fractionAcross bounds) rectX rectWidth pointX
                    , pointY = partWay (fractionDown reference) (fractionDown bounds) rectY rectHeight pointY
                    }

{- | The warp along one side of the rectangle, which starts at @start@ and
is @size@ long. The reference point is @toward@ of the way along it, and
the box reaches @bound@ of the way from that point to each end. The
pointer at @at@ goes to the nearest place in the box, rounded to a whole
pixel.
-}
partWay :: Rational -> Rational -> Int -> Int -> Int -> Int
partWay toward bound start size at =
    let low = toRational start
        high = toRational (start + size)
        spot = low + toward * (high - low)
     in round (clamp (spot - bound * (spot - low), spot + bound * (high - spot)) (toRational at))

-- | The warp, only when the focus moves to another output.
onOutputChange :: (HasCallStack) => Warp -> Warp
onOutputChange inner =
    withFrozenCallStack warp (builtIn (choiceNameText (warpName inner) <> " on output change")) $ \warping ->
        if warpingOutputChanged warping then warpPick inner warping else Nothing

{- | When the focus moves to another output, the pointer goes to the middle
of the window that has the focus now, or of the output when it shows no
window. A pointer already in that rectangle stays.
-}
followOutputFocus :: Warp
followOutputFocus = onOutputChange (warpInto Fractions{fractionAcross = 1 % 2, fractionDown = 1 % 2} Fractions{fractionAcross = 0, fractionDown = 0})
