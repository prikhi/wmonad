{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the pure core: the seeded streams, the Tall layout and update.
module CoreTest (tests) where

import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Word (Word64)
import Hedgehog (Gen, Property, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertAll, assertElem, assertLength, assertNonEmpty, assertNothing, assertPredicate, assertRight, satisfying)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import Text.Read (readMaybe)
import WMonad.Core
import WMonad.Core.Layout hiding (borders)
import WMonad.Core.Log (Field (Field), Filter (Filter), Level (Trace, Warn), LogRecord (recordFields, recordLevel, recordTarget), Threshold (Off, Through), Value (WindowValue), runLogW, targetText)
import WMonad.Core.Model hiding (departure, landing, viewOrder)
import WMonad.Core.Model.Base (Model (modelGen, modelNow))
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId, WindowProps (WindowProps, propsAppId, propsTitle, propsX11))
import WMonad.Core.Pointer (FocusClick (ClickPasses))
import WMonad.Core.Random (Seed (..), Stream (..), streamGen, take64)
import WMonad.Test
import WMonad.Test.Golden (typedGolden)
import WMonad.Test.Model (genArrival, genConnection, genDeparture, genLanding)

tests :: TestTree
tests =
    testGroup
        "Core"
        [ testGroup "Random" [streamsGolden, testProperty "streams differ" streamsDiffer]
        , testGroup
            "update"
            [ testProperty "the same events give the same commands" deterministic
            , testProperty "the log filter all on or all off gives the same model and commands" filterChangesNothing
            , testCase "the master ratio and the master count come from the config" tilingFromConfig
            , testCase "the config's first layout places the windows" layoutFromConfig
            , testCase "the config says where a new window lands" arrivalFromConfig
            , testCase "the config says who gets the focus when the focused window closes" departureFromConfig
            , testCase "a layout that stacks raises the focused window" focusRaised
            , testProperty "a window is raised only where the layout stacks, one for each output, and it is visible there" raisesOnlyStacked
            , testCase "the config's border policy and the number of outputs decide each border" bordersFromConfig
            , testProperty "an output has the focus once one is connected" focusAfterEveryEvent
            , testProperty "every visible window is placed once, inside its output" visiblePlaced
            , testCase "a new window is the master of the focused output's first tag" opensOnFocusedTag
            , testCase "the config says which viewed tags a new window opens on" landingFromConfig
            , testCase "the config says whether a new output takes the focus" connectionFromConfig
            , testCase "the primary output, the first the config lists, takes the focus when it connects" primaryFromConfig
            , testCase "the config's output order is by place unless it lists outputs" outputOrderFromConfig
            , testCase "the config's view order says whose master leads an output that shows two tags" viewOrderFromConfig
            , testCase "each output gets the config's tags" tagsFromConfig
            , testCase "a closed window is no longer placed" closedWindowGone
            , testCase "a window id that opens again keeps its window, with a warning record" openedTwice
            , testCase "a window's new props replace its old ones, and it keeps its place" propsChanged
            , testCase "a change to a window the model does not hold changes nothing, with a warning record" unknownChanged
            , testCase "a window that opens with no output waits, and lands when one connects" noOutput
            , testCase "a waiting window lands by the config's landing and arrival, and only once" waitingByConfig
            , testProperty "once an output is connected, no window waits" nothingWaitsWithAnOutput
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
    typedGolden "the first 1000 numbers of each stream are pinned" goldenFile parseGolden renderGolden actual
  where
    actual = [(s, take64 1000 (streamGen goldenSeed s)) | s <- [minBound .. maxBound]]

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
    seed <- forAll genSeed
    take64 8 (streamGen seed LayoutStream) H./== take64 8 (streamGen seed UserStream)

at :: [EventKind] -> [Event]
at kinds = [Event (Time t) k | (t, k) <- zip [0, 16 ..] kinds]

-- | Three windows that open on a 1000-pixel output: window 3 is the master.
threeWindows :: [Event]
threeWindows =
    at
        [ Started (Seed 1)
        , OutputConnected left (Rect 0 0 1000 800)
        , WindowOpened (window 1) (plainProps "one")
        , WindowOpened (window 2) (plainProps "two")
        , WindowOpened (window 3) (plainProps "three")
        ]

-- | Where the last event of 'threeWindows' places each window.
placedBy :: Config -> [(WindowId, Rect)]
placedBy config = [(w, rect) | SetGeometry w rect <- concat (drop 4 (snd (runUnlogged config emptyModel threeWindows)))]

tilingFromConfig :: IO ()
tilingFromConfig = do
    let with ratio count = defaultConfig{configTiling = tiling ratio count}
    -- The default is 66% of the width for one master.
    placedBy defaultConfig @?= [(window 3, Rect 0 0 660 800), (window 2, Rect 660 0 340 400), (window 1, Rect 660 400 340 400)]
    placedBy (with 0.6 1) @?= [(window 3, Rect 0 0 600 800), (window 2, Rect 600 0 400 400), (window 1, Rect 600 400 400 400)]
    placedBy (with 0.5 2) @?= [(window 3, Rect 0 0 500 400), (window 2, Rect 0 400 500 400), (window 1, Rect 500 0 500 800)]

arrivalFromConfig :: IO ()
arrivalFromConfig = do
    map fst (placedBy defaultConfig) @?= [window 3, window 2, window 1]
    map fst (placedBy defaultConfig{configArrival = Arrival atEnd True}) @?= [window 1, window 2, window 3]
    -- The first window has the focus, and each later one lands just after it.
    map fst (placedBy defaultConfig{configArrival = Arrival belowFocus False}) @?= [window 1, window 3, window 2]

{- | Each new window lands below the focus without taking it, so the order
is 1, 3, 2, window 1 keeps the focus, and window 2 had it more recently
than window 3. When window 1 closes, its neighbor is window 3 and the
window focused before it is window 2. The layout stacks, so the focused
window is raised.
-}
departureFromConfig :: IO ()
departureFromConfig = do
    let raisedAfterClose departure =
            [ w
            | Raise w <-
                last
                    ( snd
                        ( runUnlogged
                            defaultConfig{configLayouts = full :| [], configArrival = Arrival belowFocus False, configDeparture = departure}
                            emptyModel
                            (threeWindows <> at [WindowClosed (window 1)])
                        )
                    )
            ]
    raisedAfterClose focusNeighbor @?= [window 3]
    raisedAfterClose focusRecent @?= [window 2]
    -- The default is the neighbor.
    raisedAfterClose (configDeparture defaultConfig) @?= [window 3]

{- | With each new window at the end, the order is 1, 2, 3. A layout that
stacks raises the focused window after it places the windows, and a
layout that tiles raises none.
-}
focusRaised :: IO ()
focusRaised = do
    let raised layouts focus = [w | Raise w <- concat (drop 4 (snd (runUnlogged defaultConfig{configLayouts = layouts, configArrival = Arrival atEnd focus} emptyModel threeWindows)))]
    -- Each new window takes the focus: window 3 has it.
    raised (full :| []) True @?= [window 3]
    raised (tall :| []) True @?= []
    -- No new window takes the focus: window 1 keeps it.
    raised (full :| []) False @?= [window 1]
    -- A layout chosen by width stacks or tiles as its branch does.
    raised (ifWider 999 full tall :| []) True @?= [window 3]
    raised (ifWider 1000 full tall :| []) True @?= []
    -- The raise comes after every window of the output is placed, and the windows keep the tag's order.
    let effects = concat (drop 4 (snd (runUnlogged defaultConfig{configLayouts = full :| [], configArrival = Arrival atEnd True} emptyModel threeWindows)))
    [w | SetGeometry w _ <- effects] @?= [window 1, window 2, window 3]
    drop (length effects - 1) effects @?= [Raise (window 3)]
    -- With no window there is none to raise.
    [() | Raise _ <- concat (snd (runUnlogged defaultConfig{configLayouts = full :| []} emptyModel (take 2 threeWindows)))] @?= []

raisesOnlyStacked :: Property
raisesOnlyStacked = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let (model, effects) = runUnlogged config emptyModel events
        raised = case reverse effects of
            [] -> []
            lastEffects : _ -> [w | Raise w <- lastEffects]
        first :| _ = configLayouts config
        stacked = [output | output <- outputIds model, Just rect <- [rectOf output model], activeShape rect first == Stacks, not (null (visibleIn (configViewOrder config) output model))]
    H.cover 4 "an output stacks its windows" (not (null stacked))
    length raised === length stacked
    for_ (zip stacked raised) $ \(output, w) -> assertElem "the windows visible on the raised window's output" w (visibleIn (configViewOrder config) output model)

layoutFromConfig :: IO ()
layoutFromConfig = do
    placedBy defaultConfig{configLayouts = full :| [tall]} @?= [(w, Rect 0 0 1000 800) | w <- [window 3, window 2, window 1]]
    map snd (placedBy defaultConfig{configLayouts = mirror tall :| [full]}) @?= [Rect 0 0 1000 528, Rect 0 528 500 272, Rect 500 528 500 272]
    -- A layout chosen by width follows the output: this one is 1000 pixels wide.
    map snd (placedBy defaultConfig{configLayouts = ifWider 999 full tall :| []}) @?= replicate 3 (Rect 0 0 1000 800)
    map snd (placedBy defaultConfig{configLayouts = ifWider 1000 full tall :| []}) @?= map snd (placedBy defaultConfig)

-- | One window, then a second output: the lone window gets a border only once it could be unfocused.
bordersFromConfig :: IO ()
bordersFromConfig = do
    let events = at [Started (Seed 1), OutputConnected left (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "one"), OutputConnected right (Rect 1000 0 1000 800)]
        flags config = [[flag | SetBorder _ flag <- effects] | effects <- drop 2 (snd (runUnlogged config emptyModel events))]
    flags defaultConfig @?= [[False], [True]]
    flags defaultConfig{configBorders = alwaysBorders} @?= [[True], [True]]
    flags defaultConfig{configBorders = noBorderWhenAlone} @?= [[False], [False]]
    flags defaultConfig{configLayouts = noBorders tall :| []} @?= [[False], [False]]
    -- Every placed window gets its geometry and then its border command.
    map (concatMap command) (drop 4 (snd (runUnlogged defaultConfig emptyModel threeWindows))) @?= [concat [[(window n, "geometry"), (window n, "border")] | n <- [3, 2, 1]]]
  where
    command :: Effect -> [(WindowId, String)]
    command = \case
        SetGeometry w _ -> [(w, "geometry")]
        SetBorder w _ -> [(w, "border")]
        Raise w -> [(w, "raise")]
        Focus _ _ -> []
        WarpPointer _ -> []

-- update -----------------------------------------------------------------

-- | Any seed.
genSeed :: Gen Seed
genSeed = Seed <$> Gen.word64 Range.linearBounded

genEvents :: Gen [Event]
genEvents = do
    seed <- genSeed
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
    params <- genTiling
    layouts <- Gen.nonEmpty (Range.linear 1 3) genLayout
    tags <- Gen.nonEmpty (Range.linear 1 4) genTagName
    borders <- Gen.element [alwaysBorders, smartBorders, noBorderWhenAlone]
    arrival <- genArrival
    departure <- genDeparture
    landing <- genLanding
    connection <- genConnection
    viewOrder <- Gen.element [byShownOrder, byLastViewed]
    pure defaultConfig{configTiling = params, configLayouts = layouts, configBorders = borders, configArrival = arrival, configDeparture = departure, configLanding = landing, configConnection = connection, configViewOrder = viewOrder, configTags = tags}

deterministic :: Property
deterministic = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    snd (runUnlogged config emptyModel events) === snd (runUnlogged config emptyModel events)

filterChangesNothing :: Property
filterChangesNothing = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let ((allOn, onEffects), records) = runLogW (Filter (Through Trace) []) (run config emptyModel events)
        ((allOff, offEffects), held) = runLogW (Filter Off []) (run config emptyModel events)
    H.cover 5 "a step made a record" (not (null records))
    held === []
    onEffects === offEffects
    -- The model has no Eq; its Show shows every part of it.
    show allOn === show allOff

nothingWaitsWithAnOutput :: Property
nothingWaitsWithAnOutput = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let models = scanl (\model event -> fst (updateUnlogged config event model)) emptyModel events
    H.cover 5 "a window waited at some point" (not (all (null . waitingWindows) models))
    for_ models $ \model -> case outputIds model of
        [] -> H.success
        _ -> waitingWindows model === []

focusAfterEveryEvent :: Property
focusAfterEveryEvent = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let models = scanl (\model event -> fst (updateUnlogged config event model)) emptyModel events
    for_ models $ \model -> case focusedOutput model of
        Nothing -> outputIds model === []
        Just output -> assertElem "the connected outputs" output (outputIds model)

visiblePlaced :: Property
visiblePlaced = property $ do
    config <- forAll genConfig
    events <- forAll genEvents
    let (model, effects) = runUnlogged config emptyModel events
        placed = case reverse effects of
            [] -> []
            lastEffects : _ -> [(w, r) | SetGeometry w r <- lastEffects]
    map fst placed === concatMap (\output -> visibleIn (configViewOrder config) output model) (outputIds model)
    assertAll
        "the placed windows, each with its output and rectangle"
        ( satisfying
            "every window inside its output"
            (\(output, _, r) -> maybe False (`inside` r) (rectOf output model))
        )
        [ (output, w, r)
        | output <- outputIds model
        , w <- visibleIn (configViewOrder config) output model
        , (placedWindow, r) <- placed
        , placedWindow == w
        ]

opensOnFocusedTag :: IO ()
opensOnFocusedTag = do
    let events =
            at
                [ OutputConnected left (Rect 0 0 1000 800)
                , OutputConnected right (Rect 1000 0 1000 800)
                , WindowOpened (window 1) (plainProps "one")
                , WindowOpened (window 2) (plainProps "two")
                , WindowOpened (window 2) (plainProps "again")
                ]
        model = fst (runUnlogged defaultConfig emptyModel events)
        one = TagId left (tagNamed "1")
    focusedOutput model @?= Just left
    windowsOn one model @?= Just [window 2, window 1]
    tagsOf (window 2) model @?= Just (one :| [])
    propsOf (window 2) model @?= Just (plainProps "two")
    visibleOn right model @?= []

{- | The output shows tags 1 and 2. By default a new window opens on the
tag the output points at alone, tag 1 and then tag 2; with
'landAllViewed' it opens on both.
-}
landingFromConfig :: IO ()
landingFromConfig = do
    let one = TagId left (tagNamed "1")
        two = TagId left (tagNamed "2")
    shown <- assertRight "the model that shows tag 2 beside tag 1" (viewToggle (hidingOf defaultConfig) two (fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800)]))))
    let opened config = fst (updateUnlogged config (Event (Time 99) (WindowOpened (window 1) (plainProps "one"))) shown)
    viewedOn left shown @?= [one, two]
    tagsOf (window 1) (opened defaultConfig) @?= Just (one :| [])
    tagsOf (window 1) (opened defaultConfig{configLanding = landAllViewed}) @?= Just (one :| [two])
    withFive <- assertRight "the model with window 5 on tag 2" (insertWindow defaultArrival (window 5) (plainProps "five") two shown)
    onTwo <- assertRight "the model with the focus on window 5" (focusShown byShownOrder (window 5) withFive)
    let openedOnTwo config = fst (updateUnlogged config (Event (Time 99) (WindowOpened (window 1) (plainProps "one"))) onTwo)
    pointedOn left onTwo @?= Just two
    tagsOf (window 1) (openedOnTwo defaultConfig) @?= Just (two :| [])
    tagsOf (window 1) (openedOnTwo defaultConfig{configLanding = landFirstViewed}) @?= Just (one :| [])

-- | By default the outputs are in order of their places, as a config that names none lists them.
outputOrderFromConfig :: IO ()
outputOrderFromConfig = do
    let model = fst (runUnlogged defaultConfig emptyModel (at [OutputConnected right (Rect 1000 0 1000 800), OutputConnected left (Rect 0 0 1000 800)]))
    outputsInOrder (configOutputOrder defaultConfig) model @?= [left, right]
    outputsInOrder (configOutputOrder defaultConfig{configOutputOrder = byListed [right]}) model @?= [right, left]

{- | The output shows tags 1 and then 2, each with one window. By default
tag 1's window is the master; with 'byLastViewed', tag 2's.
-}
viewOrderFromConfig :: IO ()
viewOrderFromConfig = do
    let two = TagId left (tagNamed "2")
        started = fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "one")]))
    bothViewed <- assertRight "the model that shows tag 2 beside tag 1" (viewToggle (hidingOf defaultConfig) two started)
    shown <- assertRight "the model after window 2 opens on tag 2" (insertWindow defaultArrival (window 2) (plainProps "two") two bothViewed)
    let master config = take 1 [w | SetGeometry w _ <- snd (updateUnlogged config (Event (Time 99) (WindowClosed (window 9))) shown)]
    master defaultConfig @?= [window 1]
    master defaultConfig{configViewOrder = byLastViewed} @?= [window 2]
    -- In a layout that stacks, the output's focused window goes on top, whichever tag comes first.
    let raised config model = [w | Raise w <- snd (updateUnlogged config{configLayouts = full :| []} (Event (Time 99) (WindowClosed (window 9))) model)]
    pointedOn left shown @?= Just (TagId left (tagNamed "1"))
    raised defaultConfig shown @?= [window 1]
    raised defaultConfig{configViewOrder = byLastViewed} shown @?= [window 1]
    onTwo <- assertRight "the model after window 2 takes the output's focus" (focusShown byShownOrder (window 2) shown)
    raised defaultConfig onTwo @?= [window 2]
    raised defaultConfig{configViewOrder = byLastViewed} onTwo @?= [window 2]

primaryFromConfig :: IO ()
primaryFromConfig = do
    let focusAfter config outputs = focusedOutput (fst (runUnlogged config emptyModel (at [OutputConnected output rect | (output, rect) <- outputs])))
        leftFirst = [(left, Rect 0 0 1000 800), (right, Rect 1000 0 1000 800)]
        listed = defaultConfig{configOutputOrder = byListed [right, left]}
    -- Without a list there is no primary: the first output keeps the focus.
    focusAfter defaultConfig leftFirst @?= Just left
    -- The primary takes the focus when it connects, after another or before.
    focusAfter listed leftFirst @?= Just right
    focusAfter listed (reverse leftFirst) @?= Just right
    outputOrderPrimary (configOutputOrder listed) @?= Just right
    assertNothing "the primary output of the default output order" (outputOrderPrimary (configOutputOrder defaultConfig))
    assertNothing "the primary output of an empty listed order" (outputOrderPrimary (byListed []))
    -- An output connected later whose connection takes the focus takes it from the primary.
    focusAfter listed{configConnection = defaultConnection{connectionFocus = True}} (reverse leftFirst) @?= Just left

connectionFromConfig :: IO ()
connectionFromConfig = do
    let twoOutputs config = fst (runUnlogged config emptyModel (at [OutputConnected left (Rect 0 0 1000 800), OutputConnected right (Rect 1000 0 1000 800)]))
    focusedOutput (twoOutputs defaultConfig) @?= Just left
    focusedOutput (twoOutputs defaultConfig{configConnection = defaultConnection{connectionFocus = True}}) @?= Just right

tagsFromConfig :: IO ()
tagsFromConfig = do
    let config = defaultConfig{configTags = tagNamed "term" :| [tagNamed "www"]}
        model = fst (runUnlogged config emptyModel (at [OutputConnected left (Rect 0 0 1000 800)]))
    tagIds model @?= [TagId left (tagNamed "term"), TagId left (tagNamed "www")]
    viewedOn left model @?= [TagId left (tagNamed "term")]
    assertLength "the tags of the default config on one output" 9 (tagIds (fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800)]))))

openedTwice :: IO ()
openedTwice = do
    let first = fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "one")]))
        ((again, effects), records) = runLogW (Filter (Through Trace) []) (update defaultConfig (Event (Time 99) (WindowOpened (window 1) (plainProps "two"))) first)
    -- The model has no Eq; its Show shows every part of it.
    (show again, effects) @?= (show (stampTime (Time 99) first), commands defaultConfig first)
    [(recordLevel record, targetText (recordTarget record), recordFields record) | record <- records]
        @?= [(Warn, "wm.core", [Field "window" (WindowValue (window 1))])]

propsChanged :: IO ()
propsChanged = do
    let opened = fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "one"), WindowOpened (window 2) (plainProps "two")]))
        renamed = WindowProps{propsTitle = "renamed", propsAppId = "org.example", propsX11 = Nothing}
        (changed, effects) = updateUnlogged defaultConfig (Event (Time 99) (WindowChanged (window 1) renamed)) opened
    (propsOf (window 1) changed, propsOf (window 2) changed) @?= (Just renamed, Just (plainProps "two"))
    -- Positive control: the props differ before the change.
    propsOf (window 1) opened @?= Just (plainProps "one")
    -- Its tags and its place stay, so the commands are those before.
    (tagsOf (window 1) changed, effects) @?= (tagsOf (window 1) opened, commands defaultConfig opened)

unknownChanged :: IO ()
unknownChanged = do
    let opened = fst (runUnlogged defaultConfig emptyModel (at [OutputConnected left (Rect 0 0 1000 800), WindowOpened (window 1) (plainProps "one")]))
        ((after, _), records) = runLogW (Filter (Through Trace) []) (update defaultConfig (Event (Time 99) (WindowChanged (window 7) (plainProps "seven"))) opened)
    show after @?= show (stampTime (Time 99) opened)
    [(recordLevel record, targetText (recordTarget record), recordFields record) | record <- records]
        @?= [(Warn, "wm.core", [Field "window" (WindowValue (window 7))])]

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
        effects = snd (runUnlogged defaultConfig emptyModel events)
    drop 4 effects @?= [[Focus (Just (window 2)) ClickPasses, SetGeometry (window 2) screen, SetBorder (window 2) False]]

{- | Two windows open before any output, as after a KVM switch takes every
output away. Neither is lost: each waits, and both land, in the order
they opened, once an output connects.
-}
noOutput :: IO ()
noOutput = do
    let events = at [Started (Seed 1), WindowOpened (window 1) (plainProps "one"), WindowOpened (window 2) (plainProps "two"), OutputConnected left (Rect 0 0 1000 800)]
        (model, effects) = runUnlogged defaultConfig emptyModel events
        waited = fst (runUnlogged defaultConfig emptyModel (take 3 events))
    windowIds waited @?= [window 1, window 2]
    assertNothing "the tags of a window that waits for an output" (tagsOf (window 1) waited)
    -- No window is placed yet, so none gets the keyboard.
    take 3 effects @?= replicate 3 [Focus Nothing ClickPasses]
    -- Both land on the output's first tag, as if they had opened there: the later one is the master.
    windowsOn (TagId left (tagNamed "1")) model @?= Just [window 2, window 1]
    [w | SetGeometry w _ <- concat (drop 3 effects)] @?= [window 2, window 1]
    -- A waiting window that closes is gone, and lands nowhere.
    let closed = at [Started (Seed 1), WindowOpened (window 1) (plainProps "one"), WindowClosed (window 1), OutputConnected left (Rect 0 0 1000 800)]
    windowIds (fst (runUnlogged defaultConfig emptyModel closed)) @?= []

timeAndSeed :: IO ()
timeAndSeed = do
    let model = fst (runUnlogged defaultConfig emptyModel [Event (Time 5) (Started (Seed 42)), Event (Time 9) (WindowClosed (window 1))])
    modelNow model @?= Time 9
    take64 4 (modelGen model) @?= take64 4 (streamGen (Seed 42) LayoutStream)
    assertPredicate "the numbers from a seeded model" (satisfying "numbers unlike an empty model's" (/= take64 4 (modelGen emptyModel))) (take64 4 (modelGen model))

{- | Windows 1 and 2 wait. Output @left@ connects with tags 1 and 2, and
the config lands a new window on every viewed tag, below the focus,
without taking the focus. A second output that connects later finds no
window waiting.
-}
waitingByConfig :: IO ()
waitingByConfig = do
    let one = TagId left (tagNamed "1")
        config = defaultConfig{configLanding = landAllViewed, configArrival = defaultArrival{arrivalPlace = belowFocus, arrivalFocus = False}}
        events = at [Started (Seed 1), WindowOpened (window 1) (plainProps "one"), WindowOpened (window 2) (plainProps "two"), OutputConnected left (Rect 0 0 1000 800), OutputConnected right (Rect 1000 0 1000 800)]
        (model, effects) = runUnlogged config emptyModel events
    -- Window 1 lands first and takes the tag's focus, as a first window does; window 2 lands below it without the focus.
    windowsOn one model @?= Just [window 1, window 2]
    focusOn one model @?= Just (window 1)
    -- The default config's master place would put window 2 first: the config decided.
    windowsOn one (fst (runUnlogged defaultConfig emptyModel events)) @?= Just [window 2, window 1]
    -- The second output places no window.
    afterEach <- assertNonEmpty "the effects of each event" effects
    [w | SetGeometry w _ <- NonEmpty.last afterEach, w `elem` [window 1, window 2]] @?= [window 1, window 2]
    windowsOn (TagId right (tagNamed "1")) model @?= Just []
