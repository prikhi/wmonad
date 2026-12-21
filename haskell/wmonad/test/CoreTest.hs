{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the pure core: the seeded streams, the Tall layout and update.
module CoreTest (tests) where

import Data.List (tails)
import Data.List.NonEmpty (NonEmpty ((:|)))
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
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Unstable (Model (modelFocus, modelGen, modelNow))
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Random (Seed (..), Stream (..), streamGen, take64)
import WMonad.Test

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
            , testProperty "the model is valid after every event" validAfterEveryEvent
            , testProperty "every visible window is placed once, inside its output" visiblePlaced
            , testCase "a new window is the master of the focused output's first tag" opensOnFocusedTag
            , testCase "each output gets the config's tags" tagsFromConfig
            , testCase "a closed window is no longer placed" closedWindowGone
            , testCase "a window that opens with no output is ignored" noOutput
            , testCase "step refuses a broken model when the config checks every step" checksRefuse
            , testCase "step passes a broken model when the config checks nothing" noChecksPass
            , testProperty "step gives what update gives for every event" stepIsUpdate
            , testCase "the model keeps the last event's time and the seed's layout stream" timeAndSeed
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

left :: OutputId
left = outputNamed "left"

at :: [EventKind] -> [Event]
at kinds = [Event (Time t) k | (t, k) <- zip [0, 16 ..] kinds]

{- | Two windows on a 1000-pixel output: the newest one is the master, and
its width follows the config's ratio.
-}
ratioFromConfig :: IO ()
ratioFromConfig = do
    let events =
            at
                [ Started (Seed 1)
                , OutputConnected left (Rect 0 0 1000 800)
                , WindowOpened (window 1) (plainProps "one")
                , WindowOpened (window 2) (plainProps "two")
                ]
        masterWidth r = case masterRatio r of
            Just ratio ->
                [ rectWidth rect
                | SetGeometry w rect <- concat (snd (run defaultConfig{configMasterRatio = ratio} emptyModel events))
                , w == window 2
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
    rest <- Gen.list (Range.linear 0 60) genKind
    pure (at (Started seed : rest))
  where
    genKind :: Gen EventKind
    genKind =
        Gen.frequency
            [ (5, WindowOpened <$> genWindowId <*> genProps)
            , (3, WindowClosed <$> genWindowId)
            , (2, OutputConnected <$> genOutputId <*> genRect)
            ]

genConfig :: Gen Config
genConfig = do
    ratio <- genRatio
    tags <- Gen.nonEmpty (Range.linear 1 4) genTagName
    pure defaultConfig{configMasterRatio = ratio, configTags = tags, configModelChecks = CheckEveryStep}

deterministic :: Property
deterministic = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    snd (run config emptyModel events) === snd (run config emptyModel events)

validAfterEveryEvent :: Property
validAfterEveryEvent = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let models = scanl (\model event -> fst (update config event model)) emptyModel events
    concatMap validModel models === []

visiblePlaced :: Property
visiblePlaced = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let (model, effects) = run config emptyModel events
        placed = case reverse effects of
            [] -> []
            lastEffects : _ -> [(w, r) | SetGeometry w r <- lastEffects]
    map fst placed === concatMap (`visibleOn` model) (outputIds model)
    H.assert
        ( and
            [ maybe False (`inside` r) (rectOf output model)
            | output <- outputIds model
            , w <- visibleOn output model
            , (placedWindow, r) <- placed
            , placedWindow == w
            ]
        )

opensOnFocusedTag :: IO ()
opensOnFocusedTag = do
    let events =
            at
                [ OutputConnected left (Rect 0 0 1000 800)
                , OutputConnected (outputNamed "right") (Rect 1000 0 1000 800)
                , WindowOpened (window 1) (plainProps "one")
                , WindowOpened (window 2) (plainProps "two")
                , WindowOpened (window 2) (plainProps "again")
                ]
        model = fst (run defaultConfig emptyModel events)
        one = TagId left (tagNamed "1")
    focusedOutput model @?= Just left
    windowsOn one model @?= Just [window 2, window 1]
    tagsOf (window 2) model @?= Just (one :| [])
    propsOf (window 2) model @?= Just (plainProps "two")
    visibleOn (outputNamed "right") model @?= []

tagsFromConfig :: IO ()
tagsFromConfig = do
    let config = defaultConfig{configTags = tagNamed "term" :| [tagNamed "www"]}
        model = fst (run config emptyModel (at [OutputConnected left (Rect 0 0 1000 800)]))
    tagIds model @?= [TagId left (tagNamed "term"), TagId left (tagNamed "www")]
    viewedOn left model @?= [TagId left (tagNamed "term")]
    length (tagIds (fst (run defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800)])))) @?= 9

closedWindowGone :: IO ()
closedWindowGone = do
    let screen = Rect 0 0 1000 800
        events =
            at
                [ Started (Seed 1)
                , OutputConnected left screen
                , WindowOpened (window 1) (plainProps "one")
                , WindowOpened (window 2) (plainProps "two")
                , WindowClosed (window 1)
                ]
        effects = snd (run defaultConfig emptyModel events)
    drop 4 effects @?= [[SetGeometry (window 2) screen]]

noOutput :: IO ()
noOutput = do
    let (model, effects) = run defaultConfig emptyModel (at [WindowOpened (window 1) (plainProps "one")])
    windowIds model @?= []
    effects @?= [[]]

-- | A model that no event can produce: an output is connected and none has the focus.
brokenModel :: Model
brokenModel = (fst (run defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800)]))){modelFocus = Nothing}

stepBroken :: ModelChecks -> Either InvalidModel [WindowId]
stepBroken checks =
    windowIds . fst <$> step defaultConfig{configModelChecks = checks} (Event (Time 1) (WindowClosed (window 1))) brokenModel

checksRefuse :: IO ()
checksRefuse = do
    validModel brokenModel @?= [NoFocus]
    stepBroken CheckEveryStep @?= Left (InvalidModel (NoFocus :| []))
    -- The same config passes a step on an unbroken model.
    let checking = defaultConfig{configModelChecks = CheckEveryStep}
        sound = step checking (Event (Time 1) (OutputConnected left (Rect 0 0 1000 800))) emptyModel
    fmap (outputIds . fst) sound @?= Right [left]
    -- The check reads the model after the event: this event repairs the broken model.
    let repaired = step checking (Event (Time 1) (OutputConnected left (Rect 0 0 1000 800))) brokenModel
    fmap (focusedOutput . fst) repaired @?= Right (Just left)

timeAndSeed :: IO ()
timeAndSeed = do
    let model = fst (run defaultConfig emptyModel [Event (Time 5) (Started (Seed 42)), Event (Time 9) (WindowClosed (window 1))])
    modelNow model @?= Time 9
    take64 4 (modelGen model) @?= take64 4 (streamGen (Seed 42) LayoutStream)
    (take64 4 (modelGen emptyModel) == take64 4 (modelGen model)) @?= False

noChecksPass :: IO ()
noChecksPass = stepBroken NoModelChecks @?= Right []

{- | No event breaks the model. So a checking step refuses none, and gives
the model and the effects that update gives.
-}
stepIsUpdate :: Property
stepIsUpdate = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let stepped = scanl (\state event -> state >>= step config event . fst) (Right (emptyModel, [])) events
        updated = scanl (\(model, _) event -> update config event model) (emptyModel, []) events
        observed :: (Model, [Effect]) -> (String, [Effect])
        observed (model, effects) = (show model, effects)
    map (fmap observed) stepped === map (Right . observed) updated
