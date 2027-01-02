{- | How the windows lie on each other where they overlap, and where a
floating window shows on its output.

An output shows two layers: the tiled layer, which its layout places, and
the floating windows above it, always (@docs\/architecture.md@, section
5.3). The compositor keeps one stack for all outputs, so 'stackRaises'
gives the raise commands of all outputs in one order. 'fitFloat' places a
floating window so that all of it shows on its output where it fits.
-}
module WMonad.Core.Stacking (
    -- * The order of an output's windows
    Layers (..),
    stackRaises,

    -- * Which floating window lies on top
    FocusRaise (..),

    -- * Where a floating window shows
    FloatOversize (..),
    fitFloat,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (sortOn)
import Data.Ord (clamp)
import GHC.Generics (Generic)
import WMonad.Core.Layout (Point (Point, pointX, pointY), Rect (Rect, rectHeight, rectWidth, rectX, rectY), rectMiddle)

-- | The windows one output shows, by layer.
type Layers :: Type -> Type

type role Layers representational
data Layers w = Layers
    { layersTiled :: [w]
    -- ^ The windows the layout places, in the order the output shows them.
    , layersTop :: Maybe w
    {- ^ In a layout that stacks, the tiled window on top, the only one of
    them that shows. Nothing in a layout that tiles.
    -}
    , layersFloats :: [(w, Integer)]
    {- ^ The floating windows, in the order the output shows them, each with
    when it was last raised.
    -}
    }
    deriving stock (Eq, Show)

{- | The windows to raise, in this order, so that the windows of these
outputs lie as the layers say, whatever order the compositor held. A
raise puts a window above every other window, of every output. So each
output's top tiled window comes first, and then every floating window of
every output, the one raised longest ago first. A float that reaches
onto another output so lies above that output's tiled windows too. Of
two floats raised at the same number, the one given first lies lower.
The other tiled windows need no raise: in a layout that tiles they do
not overlap, and in one that stacks the top window hides them.
-}
stackRaises :: [Layers w] -> [w]
stackRaises outputs = concatMap (toList . layersTop) outputs <> map fst (sortOn snd (concatMap layersFloats outputs))

{- | Whether a floating window that takes an output's focus goes above
every other floating window: a config value (ADR 0015). It holds for
every way the focus reaches a floating window, a move of one to another
output included.
-}
type FocusRaise :: Type
data FocusRaise
    = {- | It goes above every other floating window, so the focus is never
      on a window that another floating window covers. The default.
      -}
      RaiseOnFocus
    | {- | The floating windows keep how they lie, so floating toolbars stay
      above a floating canvas that has the focus.
      -}
      KeepStacking
    deriving stock (Eq, Show, Enum, Bounded, Generic)

{- | Where a floating window goes on an axis along which it is longer than
its output: a config value (ADR 0015). The window keeps its size, because
a program with a minimum or a fixed size can break when it shrinks. On an
axis where the window fits, it keeps its place relative to its output and
moves the least distance that shows all of it, whatever this value says.
-}
type FloatOversize :: Type
data FloatOversize
    = {- | Its near edge, the left or the top one, goes to the output's
      middle, so the window does not cover the whole tiled layer. The
      default.
      -}
      OversizeFromMiddle
    | -- | Its near edge goes to the output's near edge.
      OversizeFromEdge
    deriving stock (Eq, Show, Enum, Bounded, Generic)

{- | Where a floating window shows on its output. The first rectangle is
the output's, and the second is the window's, its corner measured from
the output's top-left corner. On each axis along which the window fits,
it keeps that place and moves the least distance that puts all of it on
the output. On an axis along which it is longer, it goes where the
'FloatOversize' says. The window keeps its size.
-}
fitFloat :: FloatOversize -> Rect -> Rect -> Rect
fitFloat oversize output place =
    Rect
        { rectX = along (rectX output) middleX (rectWidth output) (rectX place) (rectWidth place)
        , rectY = along (rectY output) middleY (rectHeight output) (rectY place) (rectHeight place)
        , rectWidth = rectWidth place
        , rectHeight = rectHeight place
        }
  where
    Point{pointX = middleX, pointY = middleY} = rectMiddle output
    along edge middle room start size
        | size <= room = edge + clamp (0, room - size) start
        | otherwise = case oversize of
            OversizeFromMiddle -> middle
            OversizeFromEdge -> edge
