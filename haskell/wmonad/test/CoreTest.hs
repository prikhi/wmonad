-- | Tests of the pure core: the seeded streams, the Tall layout and update.
module CoreTest (tests) where

import Data.List (tails)
import Data.Maybe (fromMaybe)
import Data.Word (Word64)
import Hedgehog (Gen, Property, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.Golden.Advanced (goldenTest)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import Text.Read (readMaybe)
import WMonad.Core
import WMonad.Core.Layout
import WMonad.Core.Random (Seed (..), Stream (..), streamGen, take64)

tests :: TestTree
tests =
    testGroup
        "Core"
        [ testGroup "Random" [streamsGolden, testProperty "streams differ" streamsDiffer]
        , testGroup
            "Layout"
            [ testProperty "tall tiles the screen exactly" tallTiles
            , testCase "the master ratio comes from the config" ratioFromConfig
            , testCase "a ratio must lie between 0 and 1" ratioBounds
            ]
        , testGroup
            "update"
            [ testProperty "the same events give the same commands" deterministic
            , testProperty "every open window is placed" everyWindowPlaced
            , testCase "a closed window is no longer placed" closedWindowGone
            ]
        ]

-- Seeded streams ---------------------------------------------------------

goldenFile :: FilePath
goldenFile = "test/golden/splitmix-seed-42.txt"

goldenSeed :: Seed
goldenSeed = Seed 42

-- | The first 1000 numbers of each stream for seed 42, as typed values.
streamsGolden :: TestTree
streamsGolden =
    goldenTest
        "the first 1000 numbers of each stream are pinned"
        (parseGolden <$> readFile goldenFile)
        (pure (Just actual))
        compareStreams
        (writeFile goldenFile . renderGolden . fromMaybe [])
  where
    actual = [(s, take64 1000 (streamGen goldenSeed s)) | s <- [minBound .. maxBound]]

compareStreams :: Maybe [(Stream, [Word64])] -> Maybe [(Stream, [Word64])] -> IO (Maybe String)
compareStreams golden actual
    | golden == actual = pure Nothing
    | otherwise = pure (Just "a stream's numbers differ from the golden file")

renderGolden :: [(Stream, [Word64])] -> String
renderGolden = unlines . concatMap section
  where
    section :: (Stream, [Word64]) -> [String]
    section (s, xs) = ("# " <> show s) : map show xs

parseGolden :: String -> Maybe [(Stream, [Word64])]
parseGolden = go Nothing [] . lines
  where
    go :: Maybe (Stream, [Word64]) -> [(Stream, [Word64])] -> [String] -> Maybe [(Stream, [Word64])]
    go current acc [] =
        Just (reverse (close current acc))
    go current acc (l : ls) = case l of
        '#' : ' ' : name -> do
            s <- streamNamed name
            go (Just (s, [])) (close current acc) ls
        _ -> case (current, readMaybe l) of
            (Just (s, xs), Just x) -> go (Just (s, x : xs)) acc ls
            _ -> Nothing
    close :: Maybe (Stream, [Word64]) -> [(Stream, [Word64])] -> [(Stream, [Word64])]
    close Nothing acc = acc
    close (Just (s, xs)) acc = (s, reverse xs) : acc
    streamNamed name = lookup name [(show s, s) | s <- [minBound .. maxBound :: Stream]]

streamsDiffer :: Property
streamsDiffer = property $ do
    seed <- forAll (Seed <$> Gen.word64 Range.linearBounded)
    H.assert (take64 8 (streamGen seed LayoutStream) /= take64 8 (streamGen seed UserStream))

-- Layout -----------------------------------------------------------------

genRect :: Gen Rect
genRect =
    Rect
        <$> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear 0 8000)
        <*> Gen.int (Range.linear 0 8000)

genRatio :: Gen MasterRatio
genRatio = Gen.mapMaybe masterRatio (toRational <$> Gen.double (Range.linearFrac 0 1))

area :: Rect -> Int
area r = rectWidth r * rectHeight r

inside :: Rect -> Rect -> Bool
inside outer r =
    rectX r >= rectX outer
        && rectY r >= rectY outer
        && rectX r + rectWidth r <= rectX outer + rectWidth outer
        && rectY r + rectHeight r <= rectY outer + rectHeight outer

overlap :: Rect -> Rect -> Bool
overlap a b =
    rectX a < rectX b + rectWidth b
        && rectX b < rectX a + rectWidth a
        && rectY a < rectY b + rectHeight b
        && rectY b < rectY a + rectHeight a

tallTiles :: Property
tallTiles = property $ do
    ratio <- forAll genRatio
    screen <- forAll genRect
    n <- forAll (Gen.int (Range.linear 1 30))
    let tiles = map snd (tall ratio screen [1 .. n :: Int])
    length tiles === n
    H.assert (all (inside screen) tiles)
    sum (map area tiles) === area screen
    H.assert (and [not (overlap a b) | (a : rest) <- tails tiles, b <- rest])

{- | Two windows on a 1000-pixel screen: the newest one is the master, and
its width follows the config's ratio.
-}
ratioFromConfig :: IO ()
ratioFromConfig = do
    let events =
            [ Event (Time 0) (Started (Seed 1) (Rect 0 0 1000 800))
            , Event (Time 1) (WindowOpened (WindowId 1))
            , Event (Time 2) (WindowOpened (WindowId 2))
            ]
        masterWidth r = case masterRatio r of
            Just ratio ->
                [ rectWidth rect
                | SetGeometry (WindowId 2) rect <- concat (snd (run (Config ratio) initialModel events))
                ]
            Nothing -> []
    masterWidth 0.5 @?= [500]
    masterWidth 0.6 @?= [600]

ratioBounds :: IO ()
ratioBounds = map (fmap ratioValue . masterRatio) [0, 1, 0.25] @?= [Nothing, Nothing, Just 0.25]

-- update -----------------------------------------------------------------

genEvents :: Gen [Event]
genEvents = do
    seed <- Seed <$> Gen.word64 Range.linearBounded
    screen <- genRect
    rest <- Gen.list (Range.linear 0 60) genKind
    let kinds = Started seed screen : rest
    pure [Event (Time t) k | (t, k) <- zip [0, 16 ..] kinds]
  where
    window :: Gen WindowId
    window = WindowId <$> Gen.word64 (Range.linear 1 12)
    genKind :: Gen EventKind
    genKind =
        Gen.frequency
            [ (5, WindowOpened <$> window)
            , (3, WindowClosed <$> window)
            , (1, ScreenResized <$> genRect)
            ]

genConfig :: Gen Config
genConfig = Config <$> genRatio

deterministic :: Property
deterministic = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    snd (run config initialModel events) === snd (run config initialModel events)

everyWindowPlaced :: Property
everyWindowPlaced = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let (model, effects) = run config initialModel events
        placed = case reverse effects of
            [] -> []
            lastEffects : _ -> [w | SetGeometry w _ <- lastEffects]
    placed === modelWindows model

closedWindowGone :: IO ()
closedWindowGone = do
    let screen = Rect 0 0 1000 800
        events =
            [ Event (Time 0) (Started (Seed 1) screen)
            , Event (Time 1) (WindowOpened (WindowId 1))
            , Event (Time 2) (WindowOpened (WindowId 2))
            , Event (Time 3) (WindowClosed (WindowId 1))
            ]
        effects = snd (run defaultConfig initialModel events)
    drop 3 effects @?= [[SetGeometry (WindowId 2) screen]]
