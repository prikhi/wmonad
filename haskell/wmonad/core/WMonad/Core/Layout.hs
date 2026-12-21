{- | The Tall layout: one master window on the left, the others stacked on
the right. It works in whole pixels, so the tiles cover the screen exactly.
-}
module WMonad.Core.Layout (
    Rect (..),
    MasterRatio,
    masterRatio,
    defaultMasterRatio,
    ratioValue,
    tall,
) where

import Data.Kind (Type)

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

-- | The share of the screen width the master window takes, above 0 and below 1.
type MasterRatio :: Type
newtype MasterRatio = MasterRatio Rational
    deriving stock (Eq, Show)

-- | A master ratio, if the value is above 0 and below 1.
masterRatio :: Rational -> Maybe MasterRatio
masterRatio r
    | r > 0 && r < 1 = Just (MasterRatio r)
    | otherwise = Nothing

-- | Half the screen for the master window.
defaultMasterRatio :: MasterRatio
defaultMasterRatio = MasterRatio 0.5

-- | The ratio as a number.
ratioValue :: MasterRatio -> Rational
ratioValue (MasterRatio r) = r

{- | Tile the windows in a rectangle. The first window is the master. With
one window it takes the whole rectangle.
-}
tall :: MasterRatio -> Rect -> [w] -> [(w, Rect)]
tall _ _ [] = []
tall _ screen [w] = [(w, screen)]
tall (MasterRatio r) (Rect x y width height) (master : stack) =
    (master, Rect x y masterWidth height) : zip stack rows
  where
    masterWidth = floor (fromIntegral width * r)
    stackWidth = width - masterWidth
    rows =
        [ Rect (x + masterWidth) top stackWidth h
        | (top, h) <- zip (scanl (+) y heights) heights
        ]
    heights = split height (length stack)

{- | Split a length into @n@ parts that differ by at most one and add up to the
length. The first parts take the remainder.
-}
split :: Int -> Int -> [Int]
split total n =
    let (base, extra) = total `divMod` n
     in [base + (if i < extra then 1 else 0) | i <- [0 .. n - 1]]
