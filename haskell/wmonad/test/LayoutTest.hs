{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the layouts: the rules every layout keeps, the shipped layouts, and how layouts combine.
module LayoutTest (tests) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (nub, sort, tails)
import Data.Text qualified as Text
import Hedgehog (Property, annotateShow, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import Text.Read (readMaybe)
import WMonad.Core.Layout
import WMonad.Core.Name
import WMonad.Test
import WMonad.Test.Golden (typedGolden)

tests :: TestTree
tests =
    testGroup
        "Layout"
        [ testGroup
            "rules"
            [ testProperty "a layout gives each window one rectangle" oneEach
            , testProperty "every rectangle is inside the screen" allInside
            , testProperty "the rectangles cover the screen" coversScreen
            , testProperty "a layout that tiles lets no two rectangles overlap" noOverlap
            ]
        , testGroup
            "parameters"
            [ testCase "a ratio must lie between 0 and 1" ratioBounds
            , testCase "a master count must not be negative" countBounds
            , testCase "a layout name follows the rule for names" layoutNames
            ]
        , testGroup
            "shipped"
            [ testCase "tall puts the masters left, by the ratio and the count" tallCases
            , testCase "tall with no master, or with masters alone, is one column" tallOneColumn
            , testCase "a mirrored tall puts the masters on top" mirrorCases
            , testCase "full gives every window the screen" fullCases
            , testCase "the shipped layouts are tall, mirror tall and full" shippedNames
            , testGroup "goldens at four resolutions with 0 to 10 windows" (map golden (toList shippedLayouts))
            ]
        , testGroup
            "combining"
            [ testProperty "a layout mirrored twice places the windows as before" mirrorTwice
            , testCase "ifWider takes the first layout above the width only" widthPicks
            , testCase "a name given to a layout names each of its branches" naming
            , testCase "a layout shows as the expression that builds it" showsExpression
            ]
        ]

-- Rules ------------------------------------------------------------------

-- | What every rule is checked on: the rectangles a layout gives, with the screen and the layout's shape.
arranged :: H.PropertyT IO (Rect, Shape, Int, [Rect])
arranged = do
    layout <- forAll genLayout
    params <- forAll genTiling
    output <- forAll genRect
    n <- forAll (Gen.int (Range.linear 0 30))
    cover 20 "the layout tiles" (activeShape output layout == Tiles)
    pure (output, activeShape output layout, n, map snd (arrange layout params output [1 .. n]))

oneEach :: Property
oneEach = property $ do
    (_, _, n, rects) <- arranged
    length rects === n

allInside :: Property
allInside = property $ do
    (output, _, _, rects) <- arranged
    mapM_ (\r -> annotateShow r >> H.assert (inside output r)) rects

coversScreen :: Property
coversScreen = property $ do
    (output, _, n, rects) <- arranged
    if n == 0 then H.success else H.assert (covers output rects)

noOverlap :: Property
noOverlap = property $ do
    (output, shape, _, rects) <- arranged
    case shape of
        Stacks -> H.success
        Tiles -> do
            H.assert (and [not (overlap a b) | (a : rest) <- tails rects, b <- rest])
            -- With no overlap and a full cover, the areas add up to the screen's.
            if null rects then H.success else sum (map area rects) === area output

area :: Rect -> Int
area r = rectWidth r * rectHeight r

overlap :: Rect -> Rect -> Bool
overlap a b =
    rectX a < rectX b + rectWidth b
        && rectX b < rectX a + rectWidth a
        && rectY a < rectY b + rectHeight b
        && rectY b < rectY a + rectHeight a

{- | The rectangles leave no part of the screen bare. The edges of the
rectangles cut the screen into cells, and each cell with an area must lie
inside one of the rectangles.
-}
covers :: Rect -> [Rect] -> Bool
covers output rects = and [any (`inside` cell) rects | cell <- cells, area cell > 0]
  where
    xs = cuts (rectX output) (rectWidth output) [(rectX r, rectWidth r) | r <- rects]
    ys = cuts (rectY output) (rectHeight output) [(rectY r, rectHeight r) | r <- rects]
    cells = [Rect x y (x' - x) (y' - y) | (x, x') <- zip xs (drop 1 xs), (y, y') <- zip ys (drop 1 ys)]

-- | Where the spans' ends cut a span, with the span's own ends, in order.
cuts :: Int -> Int -> [(Int, Int)] -> [Int]
cuts from size spans = sort (nub (from : from + size : [v | (start, extent) <- spans, v <- [start, start + extent], v > from, v < from + size]))

-- Parameters -------------------------------------------------------------

ratioBounds :: IO ()
ratioBounds = map (fmap ratioValue . masterRatio) [0, 1, 0.25] @?= [Nothing, Nothing, Just 0.25]

countBounds :: IO ()
countBounds = do
    map (fmap countValue . masterCount) [-1, 0, 3] @?= [Nothing, Just 0, Just 3]
    (ratioValue (tilingRatio defaultTiling), countValue (tilingMasters defaultTiling)) @?= (0.5, 1)

layoutNames :: IO ()
layoutNames = do
    fmap layoutNameText (mkLayoutName "grid") @?= Right "grid"
    mkLayoutName "" @?= Left EmptyName
    mkLayoutName "a\nb" @?= Left (ControlCharacter '\n')

-- Shipped ----------------------------------------------------------------

-- | The tiling parameters with this ratio and this many masters.
tiling :: Rational -> Int -> Tiling
tiling ratio count = case (masterRatio ratio, masterCount count) of
    (Just r, Just c) -> Tiling r c
    _ -> error "not a tiling parameter"

-- | A screen that is not at the origin, so that an offset that is dropped shows.
screen :: Rect
screen = Rect 100 50 1000 600

rectsOf :: Layout -> Tiling -> Int -> [Rect]
rectsOf layout params n = map snd (arrange layout params screen [1 .. n])

tallCases :: IO ()
tallCases = do
    rectsOf tall defaultTiling 0 @?= []
    rectsOf tall defaultTiling 1 @?= [screen]
    rectsOf tall defaultTiling 3 @?= [Rect 100 50 500 600, Rect 600 50 500 300, Rect 600 350 500 300]
    rectsOf tall (tiling 0.6 1) 2 @?= [Rect 100 50 600 600, Rect 700 50 400 600]
    -- Two masters share the left column, and three others the right one.
    rectsOf tall (tiling 0.6 2) 5 @?= [Rect 100 50 600 300, Rect 100 350 600 300, Rect 700 50 400 200, Rect 700 250 400 200, Rect 700 450 400 200]
    -- A width and a height that do not divide: the master column rounds down, and the first rows take the rest.
    map snd (arrange tall (tiling (1 / 3) 1) (Rect 0 0 1000 100) "abcd") @?= [Rect 0 0 333 100, Rect 333 0 667 34, Rect 333 34 667 33, Rect 333 67 667 33]
    -- The windows keep their order: the first is the master.
    map fst (arrange tall defaultTiling screen "abc") @?= "abc"

tallOneColumn :: IO ()
tallOneColumn = do
    let rows = [Rect 100 50 1000 200, Rect 100 250 1000 200, Rect 100 450 1000 200]
    rectsOf tall (tiling 0.6 0) 3 @?= rows
    rectsOf tall (tiling 0.6 3) 3 @?= rows
    rectsOf tall (tiling 0.6 5) 3 @?= rows
    -- One window fewer than the masters would fill is still two columns.
    rectsOf tall (tiling 0.6 2) 3 @?= [Rect 100 50 600 300, Rect 100 350 600 300, Rect 700 50 400 600]

mirrorCases :: IO ()
mirrorCases = do
    rectsOf (mirror tall) defaultTiling 1 @?= [screen]
    rectsOf (mirror tall) (tiling 0.6 1) 3 @?= [Rect 100 50 1000 360, Rect 100 410 500 240, Rect 600 410 500 240]
    rectsOf (mirror tall) (tiling 0.5 2) 3 @?= [Rect 100 50 500 300, Rect 600 50 500 300, Rect 100 350 1000 300]

fullCases :: IO ()
fullCases = do
    rectsOf full (tiling 0.6 2) 3 @?= [screen, screen, screen]
    rectsOf full defaultTiling 0 @?= []
    activeShape screen full @?= Stacks
    activeShape screen tall @?= Tiles
    activeShape screen (mirror tall) @?= Tiles

shippedNames :: IO ()
shippedNames = map (layoutNameText . activeName screen) (toList shippedLayouts) @?= ["tall", "mirror tall", "full"]

-- | The resolutions of the goldens: 4K, 1440p, 1080p and a small laptop panel.
resolutions :: [Rect]
resolutions = [Rect 0 0 3840 2160, Rect 0 0 2560 1440, Rect 0 0 1920 1080, Rect 0 0 1366 768]

-- | One golden entry: a screen, a number of windows, and the rectangles the layout gives.
type Entry :: Type
type Entry = (Rect, Int, [Rect])

{- | The golden of one shipped layout with the default parameters. Its file
has a line @# width height windows@ for each entry, then a line
@x y width height@ for each rectangle.
-}
golden :: Layout -> TestTree
golden layout = typedGolden (Text.unpack name) file parseEntries renderEntries entries
  where
    name = layoutNameText (activeName screen layout)
    file = "test/golden/layout/" <> map (\c -> if c == ' ' then '-' else c) (Text.unpack name) <> ".txt"
    entries = [(res, n, map snd (arrange layout defaultTiling res [1 .. n])) | res <- resolutions, n <- [0 .. 10]]

renderEntries :: [Entry] -> String
renderEntries = unlines . concatMap entry
  where
    entry :: Entry -> [String]
    entry (res, n, rects) = unwords ["#", show (rectWidth res), show (rectHeight res), show n] : map rect rects
    rect (Rect x y w h) = unwords (map show [x, y, w, h])

parseEntries :: String -> Maybe [Entry]
parseEntries = fmap reverse . foldl line (Just []) . lines
  where
    line :: Maybe [Entry] -> String -> Maybe [Entry]
    line acc text = do
        done <- acc
        case (words text, done) of
            (["#", w, h, n], _) -> do
                res <- Rect 0 0 <$> readMaybe w <*> readMaybe h
                count <- readMaybe n
                pure ((res, count, []) : done)
            ([x, y, w, h], (res, n, rects) : rest) -> do
                rect <- Rect <$> readMaybe x <*> readMaybe y <*> readMaybe w <*> readMaybe h
                pure ((res, n, rects <> [rect]) : rest)
            _ -> Nothing

-- Combining --------------------------------------------------------------

mirrorTwice :: Property
mirrorTwice = property $ do
    layout <- forAll genLayout
    params <- forAll genTiling
    area' <- forAll genRect
    n <- forAll (Gen.int (Range.linear 0 12))
    map snd (arrange (mirror (mirror layout)) params area' [1 .. n]) === map snd (arrange layout params area' [1 .. n])

widthPicks :: IO ()
widthPicks = do
    let pick width = layoutNameText (activeName (Rect 0 0 width 500) (ifWider 1000 tall (ifWider 500 (mirror tall) full)))
    map pick [1001, 1000, 501, 500, 0] @?= ["tall", "mirror tall", "mirror tall", "full", "full"]
    -- The rectangles come from the layout the width picks.
    map snd (arrange (ifWider 1000 tall full) defaultTiling (Rect 0 0 1200 500) "ab") @?= [Rect 0 0 600 500, Rect 600 0 600 500]
    map snd (arrange (ifWider 1000 tall full) defaultTiling (Rect 0 0 800 500) "ab") @?= [Rect 0 0 800 500, Rect 0 0 800 500]
    -- A mirror turns the layouts and not the choice: the screen's own width still picks.
    activeName (Rect 0 0 1200 500) (mirror (ifWider 1000 tall full)) @?= activeName screen (mirror tall)
    map snd (arrange (mirror (ifWider 1000 tall full)) defaultTiling (Rect 0 0 1200 500) "ab") @?= [Rect 0 0 1200 250, Rect 0 250 1200 250]

naming :: IO ()
naming = do
    let grid = either (error . show) id (mkLayoutName "grid")
        both = named grid (ifWider 1000 tall full)
    activeName (Rect 0 0 1200 500) both @?= grid
    activeName (Rect 0 0 800 500) both @?= grid
    -- The name changes nothing else.
    map snd (arrange both defaultTiling (Rect 0 0 1200 500) "ab") @?= map snd (arrange tall defaultTiling (Rect 0 0 1200 500) "ab")
    activeShape (Rect 0 0 800 500) both @?= Stacks
    layoutNameText (activeName screen (mirror (named grid tall))) @?= "mirror grid"

showsExpression :: IO ()
showsExpression = do
    show tall @?= "layout \"tall\""
    show (ifWider 1000 tall (mirror full)) @?= "ifWider 1000 (layout \"tall\") (layout \"mirror full\")"
    show (Just full) @?= "Just (layout \"full\")"
