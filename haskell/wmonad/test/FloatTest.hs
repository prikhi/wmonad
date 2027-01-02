{-# LANGUAGE OverloadedStrings #-}

{- | Floating windows (#48): a floating window keeps its place in each
tag's order and sinks back to it, floating windows lie above the tiled
layer in the order they were raised, floating a window focuses it and
puts it on top, the focus steps through every shown window or through
one layer, a floating window shows wholly on its output where it fits,
and each float, sink and move to another output makes its record.
-}
module FloatTest (tests) where

import Control.Monad (when)
import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.List (nub, sort, sortOn)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (fromMaybe, isJust, listToMaybe)
import Data.Text (Text)
import Data.Word (Word64)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, PropertyT, assert, cover, forAll, property, withTests, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertJust, assertJust_, assertLeft, assertRight, assertRight_)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, assertBool, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.Act (getModel, putModel)
import WMonad.Core.Focus (Heading (Rightward), byLine, focusBeside, focusBesideIn, focusToward, focusTowardIn)
import WMonad.Core.Layout
import WMonad.Core.Log (Field (Field), Filter (Filter), Level (Debug), LogW, Threshold (Through), Value (TextValue, WindowValue), runLogW)
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Stacking
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "Float"
        [ testProperty "float then sink gives back every tag's order, and a floating window keeps its place there" floatAndSink
        , testProperty "the raises put every float above every tiled window of every output, the one raised last on top" stackingOrder
        , testProperty "the cycle's raises put every output's floats above every tiled window" modelStacking
        , testProperty "floating a shown window gives it the focus, puts it on top, and keeps its rectangle" floatFocusesAndRaises
        , testProperty "a step through all shown windows visits each once a cycle, a float at its place" stepVisitsAll
        , testProperty "a step through one layer visits only that layer's windows, each once a cycle" stepVisitsLayer
        , testProperty "a step through one layer lands where a step through all shown windows lands after skipping the other layer" stepSkipsOtherLayer
        , testProperty "a float shows wholly on its output where it fits, moved the least distance" fitsWhole
        , testProperty "along an axis where a float is longer than its output, its near edge goes to the middle or the edge" oversizeAxis
        , testProperty "a float in the middle of one output is in the middle of another of any size it fits" centeredStaysCentered
        , testProperty "an output's frames hold every window it shows, floats included, in its order" framesHoldFloats
        , testCase "a float moved to a smaller output keeps its size and shows wholly on it" movedToSmaller
        , testCase "a step into the other layer goes from the focused window's place in the shown order" stepIntoLayer
        , testCase "a focus step and the pointer raise the float that takes the focus, unless the config keeps the stacking" focusRaises
        , testCase "a float that moves to another output with the focus goes above its floats, unless the config keeps the stacking" arrivalRaises
        , testCase "when floats take the focus of two outputs at once, the focused output's goes on top" twoOutputsRaise
        , testCase "raising a float puts it above the other floats in the cycle's raises" raiseReorders
        , testCase "a float has a border by the config's choice, and a window is alone only when it is the only one shown" floatBorders
        , testCase "directional focus reaches a float by its rectangle, and the tiled layer's does not" towardFloat
        , testCase "each float, sink and move of a float to another output makes one debug record" floatRecords
        , testCase "a float of a hidden, a floating, an unknown or a waiting window is refused, and so is a sink of a tiled one" refusals
        , testCase "a window opened on a stacked output under a float stays below it" stackedUnderFloat
        , testCase "a float spilling onto a stacked output lies above its top, and floats of two outputs lie by raise number" raisesAcrossOutputs
        , testCase "the pointer going from a float of one output to a float that spills from another output raises it" pointerRaisesSpilled
        , testCase "under a focused float, the tiled window on top of a stacked output is the one focused last on any tag it shows" stackedTopAcrossTags
        , testCase "under a focused float, a window leaving a shown tag it is not the output's focus on keeps the tiled window on top" leavingKeepsStackedTop
        , testCase "a move or a swap trades places with a float beside it in the tag's order" movesCrossFloats
        , testCase "when another output's float takes that output's focus, the focused float stays on top" otherOutputKeepsFocusedOnTop
        , testCase "a view toggle that shows a float raised later keeps the focused float on top" toggleKeepsFocusedOnTop
        , testCase "an event that moves no focus leaves a focused float that another float covered where it lies" unmovedFocusKeepsStacking
        , testCase "a restart through the state the last WM saved keeps every output's floats in the order they lay" restoreKeepsStacking
        , testCase "a view toggle's refocus under the focused window's middle takes the float that lies on top there" refocusTakesTopFloat
        , testCase "a restart that lands a float whose output is gone puts the focused float on top" restoreUncoversFocused
        , testCase "a restart after the focused window closed puts the float that takes the focus on top" restoreAfterCloseUncovers
        , testProperty "no sequence of events and changes leaves the focus on a float that another float covers" focusedNeverCovered
        ]

-- | The config of the generated models: 'testLayouts', in the default view order.
config :: Config
config = defaultConfig{configLayouts = testLayouts}

-- | Each tag's windows, its floating windows included.
orders :: Model -> [(TagId, Maybe [WindowId])]
orders model = [(tag, windowsOn tag model) | tag <- tagIds model]

-- | What each connected output shows.
shownEach :: Config -> Model -> [(OutputId, Rect, Shown)]
shownEach with model = [(output, rect, shownOn with model output rect) | output <- outputIds model, Just rect <- [rectOf output model]]

{- | A model that 'genModel' built, most often with two more windows
opened and then one or two of its shown tiled windows floated where they
were, and half the time the focus given back to a shown tiled window.
Few generated models show a float beside a tiled window.
-}
genWithFloats :: Gen Model
genWithFloats = do
    built <- genModel
    more <- Gen.frequency [(1, pure []), (4, pure [window 90, window 91])]
    let model = foldl (\m w -> fromRight m (openWindow defaultArrival landPointed byShownOrder w (plainProps "more") m)) built more
    count <- Gen.frequency [(1, pure 0), (4, Gen.int (Range.linear 1 2))]
    picks <- Gen.shuffle (shownTiled model)
    -- Each output keeps a tiled window, where it has one.
    let floated = foldl (\m w -> if length (shownTiled m) > 1 then fromRight m (unlogged (floatTiled config w m)) else m) model (take count picks)
    back <- Gen.bool
    again <- if back && not (null (shownTiled floated)) then Just <$> Gen.element (shownTiled floated) else pure Nothing
    pure (maybe floated (\w -> fromRight floated (focusShown (configViewOrder config) w floated)) again)
  where
    shownTiled m = [w | (_, _, s) <- shownEach config m, w <- layersTiled (shownLayers s)]

floatAndSink :: Property
floatAndSink = property $ do
    model <- forAll genModel
    let tiled = [w | w <- windowIds model, layerOf w model == Just TiledLayer]
    cover 30 "a tiled window" (not (null tiled))
    for_ (take 1 tiled) $ \first -> do
        w <- forAll (Gen.element (first : drop 1 tiled))
        rect <- forAll genFloatRect
        floated <- assertRight "the model after the window floats" (unlogged (floatWindow byShownOrder rect w model))
        orders floated === orders model
        layerOf w floated === Just FloatLayer
        [o | o <- outputIds floated, w `elem` tiledIn byShownOrder o floated] === []
        sunk <- assertRight "the model after the window sinks" (unlogged (sinkWindow w floated))
        orders sunk === orders model
        layerOf w sunk === Just TiledLayer
        [tiledIn byShownOrder o sunk | o <- outputIds sunk] === [tiledIn byShownOrder o model | o <- outputIds model]

{- | One output's layers of these windows: some of them tiled, maybe one of
those on top, and the rest floating, each raised at a small number, so
that two floats often share one.
-}
genLayers :: [Int] -> Gen (Layers Int)
genLayers ids = do
    count <- Gen.int (Range.linear 0 (length ids))
    let (tiled, floating) = splitAt count ids
    top <- if null tiled then pure Nothing else Gen.maybe (Gen.element tiled)
    floats <- traverse (\w -> (w,) <$> Gen.integral (Range.linear (0 :: Integer) 4)) floating
    pure Layers{layersTiled = tiled, layersTop = top, layersFloats = floats}

-- | A list cut into pieces where the cuts say, each cut a place in the whole list.
piecesAt :: [Int] -> [a] -> [[a]]
piecesAt cuts = go 0 (sort cuts)
  where
    go :: Int -> [Int] -> [b] -> [[b]]
    go at (cut : rest) xs = let (piece, after) = splitAt (cut - at) xs in piece : go cut rest after
    go _ [] xs = [xs]

{- | How the windows lie after a cycle's raises: every float above every
tiled window, of every output, each output's top tiled window above its
other tiled windows, and the floats of all outputs by raise number.
-}
assertLying :: (HasCallStack, Monad m, Eq w, Show w) => [Layers w] -> [w] -> PropertyT m ()
assertLying outputs held = do
    let placeOf w = length (takeWhile (/= w) held)
        floats = concatMap layersFloats outputs
        tiled = concatMap layersTiled outputs
        -- Of two floats raised at the same number, the one given first lies lower.
        byRaise = map fst (sortOn (\(w, raisedAt) -> (raisedAt, length (takeWhile ((/= w) . fst) floats))) floats)
    for_ floats $ \(f, _) -> for_ tiled $ \t -> assert (placeOf t < placeOf f)
    for_ outputs $ \layers -> for_ (layersTop layers) $ \top -> for_ (filter (/= top) (layersTiled layers)) $ \t -> assert (placeOf t < placeOf top)
    filter (`elem` byRaise) held === byRaise

stackingOrder :: Property
stackingOrder = property $ do
    ids <- forAll (Gen.shuffle [1 .. 12 :: Int])
    cuts <- forAll (Gen.list (Range.linear 0 3) (Gen.int (Range.linear 0 12)))
    outputs <- forAll (traverse genLayers (piecesAt cuts ids))
    start <- forAll (Gen.shuffle ids)
    let floats = concatMap layersFloats outputs
        raises = stackRaises outputs
    cover 18 "floats on two outputs" (length (filter (not . null . layersFloats) outputs) >= 2)
    cover 20 "two floats raised at the same number" (length floats /= length (nub (map snd floats)))
    assertLying outputs (afterRaises start raises)
    -- Only the tops of the tiled layers and the floats are raised.
    sort raises === sort (concatMap (toList . layersTop) outputs <> map fst floats)

modelStacking :: Property
modelStacking = property $ do
    model <- forAll genWithFloats
    start <- forAll (Gen.shuffle (windowIds model))
    let shown = shownEach config model
        raises = [w | Raise w <- commands config model]
    cover 20 "an output shows a float beside a tiled window" (or [not (null (layersFloats (shownLayers s))) && not (null (layersTiled (shownLayers s))) | (_, _, s) <- shown])
    for_ shown $ \(output, _, s) -> do
        let layers = shownLayers s
            visible = visibleIn (configViewOrder config) output model
            floating = [w | w <- visible, layerOf w model == Just FloatLayer]
        sort (map fst (layersFloats layers)) === sort floating
        sort (layersTiled layers) === sort [w | w <- visible, w `notElem` floating]
    assertLying [shownLayers s | (_, _, s) <- shown] (afterRaises start raises)
    raises === stackRaises [shownLayers s | (_, _, s) <- shown]

floatFocusesAndRaises :: Property
floatFocusesAndRaises = property $ do
    model <- forAll genModel
    let tiled = [(output, rect, w, frameRect frame) | (output, rect, s) <- shownEach config model, (w, frame) <- shownFrames s, w `elem` layersTiled (shownLayers s)]
    cover 10 "a shown tiled window" (not (null tiled))
    for_ (take 1 tiled) $ \first -> do
        (output, rect, w, tile) <- forAll (Gen.element (first : drop 1 tiled))
        floated <- assertRight "the model after the window floats" (unlogged (floatTiled config w model))
        let after = shownOn config floated output rect
            raises = [v | Raise v <- commands config floated]
        focusedOutput floated === Just output
        outputFocus (configViewOrder config) output floated === Just w
        drop (length raises - 1) raises === [w]
        fmap frameRect (lookup w (shownFrames after)) === Just tile

{- | Run a check from the model with one of its outputs focused, an output
that has a focused window, picked by the generator. The check gets that
model, the output and its focused window. Nothing runs when no output has
a focused window.
-}
fromFocusedOutput :: (HasCallStack) => Model -> (Model -> OutputId -> WindowId -> PropertyT IO ()) -> PropertyT IO ()
fromFocusedOutput model check = do
    let order = configViewOrder config
        focusing = [output | output <- outputIds model, isJust (outputFocus order output model)]
    for_ (take 1 focusing) $ \first -> do
        output <- forAll (Gen.element (first : drop 1 focusing))
        start <- assertRight "the model with the output focused" (focusOutput output model)
        focused <- assertJust "the output's focused window" (outputFocus order output start)
        check start output focused

stepVisitsAll :: Property
stepVisitsAll = property $ do
    model <- forAll genWithFloats
    let order = configViewOrder config
    cover 20 "an output shows a float" (any (\output -> any ((== Just FloatLayer) . (`layerOf` model)) (visibleIn order output model)) (outputIds model))
    fromFocusedOutput model $ \start output focused -> do
        let shown = visibleIn order output start
            (before, rest) = break (== focused) shown
            visited = map (outputFocus order output) (take (length shown) (drop 1 (iterate (\m -> acting config m (focusBeside stepWrapping Forward)) start)))
        visited === map Just (drop 1 rest <> before <> take 1 rest)

stepVisitsLayer :: Property
stepVisitsLayer = property $ do
    model <- forAll genWithFloats
    layer <- forAll Gen.enumBounded
    let order = configViewOrder config
    fromFocusedOutput model $ \start output focused -> do
        let inLayer = [w | w <- visibleIn order output start, layerOf w start == Just layer]
            visited = map (outputFocus order output) (take (length inLayer) (drop 1 (iterate (\m -> acting config m (focusBesideIn layer stepWrapping Forward)) start)))
            (before, rest) = break (== focused) (visibleIn order output start)
            -- From the focused window's place in the shown order, back to it if it is in the layer.
            expected = filter (`elem` inLayer) (drop 1 rest <> before <> take 1 rest)
        cover 8 "the focus is in the other layer" (not (null inLayer) && focused `notElem` inLayer)
        cover 10 "the focus is in the layer" (focused `elem` inLayer)
        visited === map Just expected

stepSkipsOtherLayer :: Property
stepSkipsOtherLayer = property $ do
    model <- forAll genWithFloats
    layer <- forAll Gen.enumBounded
    direction <- forAll Gen.enumBounded
    choice <- forAll (Gen.element [stepWrapping, stepStopping])
    let order = configViewOrder config
    fromFocusedOutput model $ \start output focused -> do
        let shown = visibleIn order output start
            -- The focus after each step through all shown windows, from the start, once around.
            trail = map (outputFocus order output) (take (length shown + 1) (iterate (\m -> acting config m (focusBeside choice direction)) start))
            -- The first window of the layer that trail reaches, before it stops or comes back to the start.
            landsOn = \case
                Just at : rest@(Just next : _)
                    | next == at || next == focused -> Nothing
                    | layerOf next start == Just layer -> Just next
                    | otherwise -> landsOn rest
                _ -> Nothing
            expected = landsOn trail
        cover 5 "the focus is in the other layer and the step lands" (layerOf focused start /= Just layer && isJust expected)
        outputFocus order output (acting config start (focusBesideIn layer choice direction)) === Just (fromMaybe focused expected)

-- | The axes of a rectangle: where it starts and how long it is, across and then down.
axes :: Rect -> [(Int, Int)]
axes r = [(rectX r, rectWidth r), (rectY r, rectHeight r)]

-- | The axes of a floating window: where its middle is, as a part of its output, and how long it is, across and then down.
floatAxes :: FloatRect -> [(Rational, Int)]
floatAxes FloatRect{floatCenter = Fractions{fractionAcross, fractionDown}, floatWidth, floatHeight} = [(fractionAcross, floatWidth), (fractionDown, floatHeight)]

fitsWhole :: Property
fitsWhole = property $ do
    output <- forAll genRect
    floating <- forAll genFloatRect
    oversize <- forAll Gen.enumBounded
    let shown = fitFloat oversize output floating
        -- Where it starts on an axis with its middle at its part of the output.
        ideal :: Int -> (Rational, Int) -> Int
        ideal room (part, size) = floor (part * fromIntegral room - fromIntegral size / 2 :: Rational)
    (rectWidth shown, rectHeight shown) === (floatWidth floating, floatHeight floating)
    cover 20 "an axis it fits on and whose middle at its part puts it off the output" (or [size <= room && (ideal room (part, size) < 0 || ideal room (part, size) + size > room) | ((_, room), (part, size)) <- zip (axes output) (floatAxes floating)])
    for_ (zip3 (axes output) (floatAxes floating) (axes shown)) $ \((edge, room), (part, size), (at, _)) ->
        when (size <= room) $ do
            -- Wholly on the output on this axis.
            assert (edge <= at && at + size <= edge + room)
            -- And no farther from its middle at its part than it must be: wholly on the output there, it stays.
            at === max edge (min (edge + room - size) (edge + ideal room (part, size)))

oversizeAxis :: Property
oversizeAxis = property $ do
    output <- forAll genRect
    floating <- forAll genFloatRect
    oversize <- forAll Gen.enumBounded
    let shown = fitFloat oversize output floating
    cover 20 "an axis it does not fit on" (or [size > room | ((_, room), (_, size)) <- zip (axes output) (floatAxes floating)])
    for_ (zip3 (axes output) (floatAxes floating) (axes shown)) $ \((edge, room), (_, size), (at, _)) ->
        when (size > room) $
            at === (if oversize == OversizeFromMiddle then edge + div room 2 else edge)

centeredStaysCentered :: Property
centeredStaysCentered = property $ do
    from <- forAll genRect
    to <- forAll genRect
    oversize <- forAll Gen.enumBounded
    -- A size that fits both outputs and leaves an even room on the first, so the window is exactly in its middle.
    let fitting :: Int -> Int -> Gen Int
        fitting room other = Gen.filter (even . (room -)) (Gen.int (Range.linear 0 (min room other)))
    width <- forAll (fitting (rectWidth from) (rectWidth to))
    height <- forAll (fitting (rectHeight from) (rectHeight to))
    let centered = Rect (rectX from + div (rectWidth from - width) 2) (rectY from + div (rectHeight from - height) 2) width height
        shown = fitFloat oversize to (floatRectIn from centered)
    cover 20 "outputs of other sizes" (rectWidth from /= rectWidth to && rectHeight from /= rectHeight to)
    shown === Rect (rectX to + div (rectWidth to - width) 2) (rectY to + div (rectHeight to - height) 2) width height

framesHoldFloats :: Property
framesHoldFloats = property $ do
    model <- forAll genWithFloats
    for_ (shownEach config model) $ \(output, _, s) ->
        map fst (shownFrames s) === visibleIn (configViewOrder config) output model

-- | Two outputs, the left one 1920 by 1080 and the right one beside it 800 by 600, with window 1 on the left output's @term@.
twoSizes :: Model
twoSizes = valid (insertWindow defaultArrival (window 1) (plainProps "one") termTag (connectOutput defaultConnection spec right (Rect 1920 0 800 600) (connectOutput defaultConnection spec left screen emptyModel)))

-- | Where a window shows on an output.
frameOf :: (HasCallStack) => Config -> OutputId -> WindowId -> Model -> IO Rect
frameOf with output w model = do
    rect <- assertJust "the output's rectangle" (rectOf output model)
    frameRect <$> assertJust "the window's frame" (lookup w (shownFrames (shownOn with model output rect)))

{- | Where a window floats that has this rectangle on an output with this
one, its corner measured from the output's top-left corner.
-}
onOutput :: Rect -> Rect -> FloatRect
onOutput output at = floatRectIn output at{rectX = rectX output + rectX at, rectY = rectY output + rectY at}

movedToSmaller :: Assertion
movedToSmaller = do
    let floatingAt rect = valid (unlogged (floatWindow byShownOrder (onOutput screen rect) (window 1) twoSizes))
        moved m = valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) m))
    -- Near the far corner of the large output: its middle at the same part of the small one puts it
    -- past the far edges, so it moves the least distance onto it.
    frameOf config left (window 1) (floatingAt (Rect 1500 800 400 200)) >>= (@?= Rect 1500 800 400 200)
    frameOf config right (window 1) (moved (floatingAt (Rect 1500 800 400 200))) >>= (@?= Rect (1920 + 400) 400 400 200)
    -- In the middle of the large output: it is in the middle of the small one.
    frameOf config right (window 1) (moved (floatingAt (Rect 760 440 400 200))) >>= (@?= Rect (1920 + 200) 200 400 200)
    -- Its middle at the same part of the small output, not its corner at the same offset.
    frameOf config right (window 1) (moved (floatingAt (Rect 860 50 400 200))) >>= (@?= Rect (1920 + 241) 0 400 200)
    -- Wider than the small output: it keeps its size, and its left edge goes to the middle, or to the edge.
    frameOf config right (window 1) (moved (floatingAt (Rect 100 50 1000 200))) >>= (@?= Rect (1920 + 400) 0 1000 200)
    frameOf config{configFloatOversize = OversizeFromEdge} right (window 1) (moved (floatingAt (Rect 100 50 1000 200))) >>= (@?= Rect 1920 0 1000 200)
    layerOf (window 1) (moved (floatingAt (Rect 100 50 1000 200))) @?= Just FloatLayer

twoOutputsRaise :: Assertion
twoOutputsRaise = do
    let opened = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) twoSizes [(2, TagId right term), (3, termTag), (4, TagId right term)]
        floated = foldl (\m n -> valid (unlogged (floatWindow byShownOrder (onOutput (if n == 1 then screen else Rect 1920 0 800 600) (Rect 0 0 300 200)) (window n) m))) opened [1, 2]
        -- Each output's focus on its tiled window, and the right output focused.
        start = foldl (\m n -> valid (focusShown byShownOrder (window n) m)) floated [3, 4]
        both = acting config start (getModel >>= \m -> putModel (foldl (\changed n -> valid (focusShown byShownOrder (window n) changed)) m [2, 1]))
    floatsLying start @?= [window 1, window 2]
    (focusedOutput both, outputFocus byShownOrder right both) @?= (Just left, Just (window 2))
    -- The left output has the focus, so its window 1 goes above window 2.
    floatsLying both @?= [window 2, window 1]

-- | The fixed model with windows 2 and 3 on @term@ too, all three tiled.
threeOnTerm :: Model
threeOnTerm = foldl (\m n -> valid (insertWindow defaultArrival (window n) (plainProps "w") termTag m)) base [2, 3]

stepIntoLayer :: Assertion
stepIntoLayer = do
    let floated = foldl (\m n -> valid (unlogged (floatTiled config (window n) m))) threeOnTerm [1, 3]
        focusAfter w step = outputFocus byShownOrder left (acting config (valid (focusShown byShownOrder w floated)) step)
    -- The order on term is 3, 2, 1, and windows 3 and 1 float on either side of window 2.
    visibleIn byShownOrder left floated @?= [window 3, window 2, window 1]
    -- From window 2, the next float is the one after it in the shown order, and the one before it going back.
    focusAfter (window 2) (focusBesideIn FloatLayer stepStopping Forward) @?= Just (window 1)
    focusAfter (window 2) (focusBesideIn FloatLayer stepStopping Backward) @?= Just (window 3)
    focusAfter (window 2) (focusBesideIn FloatLayer stepWrapping Forward) @?= Just (window 1)
    -- From the last window, a stepping that stops finds no float after it, and one that wraps goes on to the first.
    focusAfter (window 1) (focusBesideIn TiledLayer stepStopping Forward) @?= Just (window 1)
    focusAfter (window 1) (focusBesideIn TiledLayer stepWrapping Forward) @?= Just (window 2)
    -- Within the layer, it stops at the end.
    focusAfter (window 1) (focusBesideIn FloatLayer stepStopping Forward) @?= Just (window 1)

focusRaises :: Assertion
focusRaises = do
    let floated = foldl (\m n -> valid (unlogged (floatTiled config (window n) m))) threeOnTerm [1, 3]
        start = valid (focusShown byShownOrder (window 2) floated)
        stepped = acting config start (focusBeside stepWrapping Forward)
    -- Window 3 floated last, so it lies on top, and the focus on the tiled window 2 raises nothing.
    floatsLying start @?= [window 1, window 3]
    -- A step from window 2 gives the focus to window 1, which goes on top.
    outputFocus byShownOrder left stepped @?= Just (window 1)
    floatsLying stepped @?= [window 3, window 1]
    -- The pointer entering window 1 does the same, and entering the tiled window 2 raises nothing.
    floatsLying (fst (updateUnlogged config (Event (Time 5) (PointerEntered (window 1))) start)) @?= [window 3, window 1]
    floatsLying (fst (updateUnlogged config (Event (Time 5) (PointerEntered (window 2))) (valid (focusShown byShownOrder (window 1) floated)))) @?= [window 1, window 3]
    -- A config that keeps the stacking leaves window 3 on top after either.
    let keeping = config{configFocusRaise = KeepStacking}
    floatsLying (acting keeping start (focusBeside stepWrapping Forward)) @?= [window 1, window 3]
    floatsLying (fst (updateUnlogged keeping (Event (Time 5) (PointerEntered (window 1))) start)) @?= [window 1, window 3]

-- | The floating windows in the cycle's raises, the lowest first.
floatsLying :: Model -> [WindowId]
floatsLying m = [w | Raise w <- commands config m, layerOf w m == Just FloatLayer]

arrivalRaises :: Assertion
arrivalRaises = do
    -- Window 1 floats on the left output and window 2 on the right, raised after it. The focused
    -- window 1 moves to the right output, takes the focus there, and goes on top.
    let withTwo = valid (insertWindow defaultArrival (window 2) (plainProps "two") (TagId right term) twoSizes)
        lower = valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window 1) withTwo))
        arrived = valid (focusShown byShownOrder (window 1) (valid (unlogged (floatWindow byShownOrder (onOutput (Rect 1920 0 800 600) (Rect 0 0 300 200)) (window 2) lower))))
        moved = acting config arrived (getModel >>= \m -> putModel (valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) m))))
    floatsLying arrived @?= [window 1, window 2]
    outputFocus byShownOrder right moved @?= Just (window 1)
    floatsLying moved @?= [window 2, window 1]
    -- With the focus following it to the right output, the focused window stays window 1, and it goes on top too.
    let followed = acting config arrived (getModel >>= \m -> putModel (valid (focusOutput right (valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) m))))))
    (focusedOutput followed, outputFocus byShownOrder right followed) @?= (Just right, Just (window 1))
    floatsLying followed @?= [window 2, window 1]
    -- A config that keeps the stacking leaves window 2 on top.
    let keeping = config{configFocusRaise = KeepStacking}
    floatsLying (acting keeping arrived (getModel >>= \m -> putModel (valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) m))))) @?= [window 1, window 2]

raiseReorders :: Assertion
raiseReorders = do
    let floated = foldl (\m n -> valid (unlogged (floatTiled config (window n) m))) threeOnTerm [1, 2]
        raises m = [w | Raise w <- commands config m]
    -- Positive control: with no float and a layout that tiles, nothing is raised.
    raises threeOnTerm @?= []
    raises floated @?= [window 1, window 2]
    raises (raiseWindow (window 1) floated) @?= [window 2, window 1]
    -- A window that does not float is not raised.
    raises (raiseWindow (window 3) floated) @?= [window 1, window 2]

floatBorders :: Assertion
floatBorders = do
    let two = valid (insertWindow defaultArrival (window 2) (plainProps "two") termTag base)
        floated with = valid (unlogged (floatTiled with (window 2) two))
        bordersOf with m = [(w, shown) | SetBorder w shown <- commands with m]
    -- Positive control: two tiled windows, neither alone, both have a border.
    bordersOf config two @?= [(window 2, True), (window 1, True)]
    -- The float shows above the tiled window, so neither is alone and both keep their borders.
    bordersOf config (floated config) @?= [(window 2, True), (window 1, True)]
    bordersOf config{configBorders = noBorderWhenAlone} (floated config) @?= [(window 2, True), (window 1, True)]
    -- Under a layout that stacks, the top tiled window under a float keeps its border too.
    let stacking = config{configLayouts = full :| []}
    bordersOf stacking (floated stacking) @?= [(window 2, True), (window 1, True)]
    -- A float that is the only window the output shows is alone, and loses its border.
    bordersOf config (valid (unlogged (floatTiled config (window 1) base))) @?= [(window 1, False)]
    -- A layout under noBorders turns off its own windows' borders, not a float's.
    let unbordered = config{configLayouts = noBorders tall :| []}
    bordersOf unbordered (floated unbordered) @?= [(window 2, True), (window 1, False)]

towardFloat :: Assertion
towardFloat = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        opened = valid (insertWindow defaultArrival (window 2) (plainProps "two") (TagId right term) (valid (insertWindow defaultArrival (window 1) (plainProps "one") termTag outputs)))
        floated = valid (unlogged (floatTiled config (window 2) opened))
        start = valid (focusShown byShownOrder (window 1) floated)
        focusOf' m = (focusedOutput m, focusedOutput m >>= \o -> outputFocus byShownOrder o m)
    focusOf' start @?= (Just left, Just (window 1))
    focusOf' (acting config start (focusToward byLine Rightward)) @?= (Just right, Just (window 2))
    -- The tiled layer alone has nothing to the right, so the focus stays.
    focusOf' (acting config start (focusTowardIn TiledLayer byLine Rightward)) @?= (Just left, Just (window 1))
    focusOf' (acting config start (focusTowardIn FloatLayer byLine Rightward)) @?= (Just right, Just (window 2))
    -- On an output whose layout stacks, the floats show beside the top tiled window. Window 2 floats
    -- over window 3 at the output's left edge, as near as window 3, and comes first in the order.
    let onFull = valid (stepTagLayout stepWrapping Backward testLayouts (TagId right term) outputs)
        stacked = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) onFull [(3, TagId right term), (2, TagId right term), (1, termTag)]
        floatedOver = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 1000 0 1000 800) (Rect 0 0 300 800)) (window 2) stacked))
        startStacked = valid (focusShown byShownOrder (window 1) floatedOver)
    layersTop (shownLayers (shownOn config startStacked right (Rect 1000 0 1000 800))) @?= Just (window 3)
    focusOf' (acting config startStacked (focusToward byLine Rightward)) @?= (Just right, Just (window 2))
    focusOf' (acting config startStacked (focusTowardIn TiledLayer byLine Rightward)) @?= (Just right, Just (window 3))

-- | The records pure code makes at the debug level, each as its level, target and fields.
records :: LogW a -> [(Level, Text, [Field])]
records logged = map recordFacts (snd (runLogW (Filter (Through Debug) []) logged))

-- | The one record of a decision about window 1 on the output of this name.
about :: Text -> [(Level, Text, [Field])]
about output = [(Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue output)])]

floatRecords :: Assertion
floatRecords = do
    floated <- assertRight "the floating window" (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 10 10)) (window 1) twoSizes))
    records (floatWindow byShownOrder (onOutput screen (Rect 0 0 10 10)) (window 1) twoSizes) @?= about "left"
    records (sinkWindow (window 1) floated) @?= about "left"
    records (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) floated) @?= about "right"
    -- Positive controls: a tiled window's move, and a float's move on its own output, make none.
    records (moveToTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 1) twoSizes) @?= []
    records (moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) floated) @?= []

refusals :: Assertion
refusals = do
    let hidden = valid (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
        waiting = valid (openWindow defaultArrival landPointed byShownOrder (window 5) (plainProps "five") emptyModel)
    floated <- assertRight "window 1 floating" (unlogged (floatTiled config (window 1) hidden))
    assertLeft "the float of a window on a hidden tag" (unlogged (floatTiled config (window 2) hidden)) >>= (@?= FloatTiledHidden (window 2))
    assertLeft "the float of a floating window" (unlogged (floatTiled config (window 1) floated)) >>= (@?= FloatTiledFloats (window 1))
    assertLeft "the float of an unknown window" (unlogged (floatWindow byShownOrder (onOutput screen screen) (window 9) hidden)) >>= (@?= FloatUnknownWindow (window 9))
    assertLeft "the float of a waiting window" (unlogged (floatWindow byShownOrder (onOutput screen screen) (window 5) waiting)) >>= (@?= FloatWaiting (window 5))
    assertLeft "the sink of a tiled window" (unlogged (sinkWindow (window 2) floated)) >>= (@?= SinkNotFloating (window 2))
    assertLeft "the sink of an unknown window" (unlogged (sinkWindow (window 9) floated)) >>= (@?= SinkUnknownWindow (window 9))
    -- Positive control: the floating window sinks.
    assertRight_ "the sink of the floating window" (unlogged (sinkWindow (window 1) floated))

stackedUnderFloat :: Assertion
stackedUnderFloat = do
    let full' = config{configLayouts = full :| []}
        floated = valid (unlogged (floatTiled full' (window 1) base))
        opened = valid (openWindow defaultArrival landPointed byShownOrder (window 2) (plainProps "two") floated)
        raises m = [w | Raise w <- commands full' m]
    -- Positive control: the float alone is raised.
    raises floated @?= [window 1]
    -- Window 2 opens with the focus and tops the tiled layer, and the float is raised after it.
    raises opened @?= [window 2, window 1]

{- | The order the compositor holds after these raises, the bottom window
first. Each raise puts its window above every other window, of every
output, as Smithay's `raise_element` does for the compositor's one space.
-}
afterRaises :: (Eq w) => [w] -> [w] -> [w]
afterRaises = foldl (\held w -> filter (/= w) held <> [w])

raisesAcrossOutputs :: Assertion
raisesAcrossOutputs = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        onFull = valid (stepTagLayout stepWrapping Backward testLayouts (TagId right term) outputs)
        opened = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) onFull [(1, termTag), (2, TagId right term), (3, TagId right term), (4, TagId right term)]
        -- Wider than the left output, window 1 floats from that output's middle onto the right one.
        spilled = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 0 0 1000 800) (Rect 0 0 1200 400)) (window 1) opened))
        both = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 1000 0 1000 800) (Rect 0 0 300 300)) (window 4) spilled))
        held m = afterRaises (windowIds m) [w | Raise w <- commands config m]
        lying :: [WindowId] -> Model -> [WindowId]
        lying ws m = filter (`elem` ws) (held m)
    frameOf config left (window 1) spilled >>= (@?= Rect 500 0 1200 400)
    top <- assertJust "the right output's top tiled window" (layersTop (shownLayers (shownOn config spilled right (Rect 1000 0 1000 800))))
    lying [top, window 1] spilled @?= [top, window 1]
    -- Window 4 floated last, so it lies on top. Raised again, window 1 lies above it, whatever its output.
    bothTop <- assertJust "the right output's top tiled window with two floats" (layersTop (shownLayers (shownOn config both right (Rect 1000 0 1000 800))))
    lying [bothTop, window 1, window 4] both @?= [bothTop, window 1, window 4]
    lying [bothTop, window 1, window 4] (raiseWindow (window 1) both) @?= [bothTop, window 4, window 1]

pointerRaisesSpilled :: Assertion
pointerRaisesSpilled = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        opened = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) outputs [(1, termTag), (2, TagId right term)]
        -- Wider than the left output, window 1 floats from that output's middle onto the right one.
        spilled = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 0 0 1000 800) (Rect 0 0 1200 400)) (window 1) opened))
        start = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 1000 0 1000 800) (Rect 0 0 300 300)) (window 2) spilled))
        entered with = fst (updateUnlogged with (Event (Time 5) (PointerEntered (window 1))) start)
    -- The right output has the focus, on window 2, which floated last and lies on top. The left output's focus is on window 1.
    (focusedOutput start, outputFocus byShownOrder left start, floatsLying start) @?= (Just right, Just (window 1), [window 1, window 2])
    -- The pointer enters window 1. The left output takes the focus, its focused window stays window 1, and window 1 goes on top.
    (focusedOutput (entered config), outputFocus byShownOrder left (entered config)) @?= (Just left, Just (window 1))
    floatsLying (entered config) @?= [window 2, window 1]
    -- A config that keeps the stacking leaves window 2 on top.
    floatsLying (entered config{configFocusRaise = KeepStacking}) @?= [window 1, window 2]

stackedTopAcrossTags :: Assertion
stackedTopAcrossTags = do
    let stacking = config{configLayouts = full :| []}
        -- The left output shows term and www: window 1 on term, and on www window 2 tiled and window 3 floating.
        opened = foldl (\m n -> valid (insertWindow defaultArrival (window n) (plainProps "w") wwwTag m)) baseShowingWww [2, 3]
        floated = valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window 3) opened))
        focusedInTurn :: [Word64] -> Model
        focusedInTurn = foldl (\m n -> valid (focusShown byShownOrder (window n) m)) floated
        top m = layersTop (shownLayers (shownOn stacking m left screen))
    -- Window 1 on term had the focus last of the tiled windows before the float on www took it.
    (outputFocus byShownOrder left (focusedInTurn [2, 1, 3]), pointedOn left (focusedInTurn [2, 1, 3])) @?= (Just (window 3), Just wwwTag)
    top (focusedInTurn [2, 1, 3]) @?= Just (window 1)
    -- Positive control: with window 2 focused last, window 2 is on top.
    top (focusedInTurn [1, 2, 3]) @?= Just (window 2)
    -- Window 2 on www had the focus last before the float on term took it. Window 4 opens on term
    -- without the focus, below every focus number of the output's tags, so it does not go on top.
    let floatOnTerm = valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window 1) (valid (insertWindow defaultArrival (window 2) (plainProps "w") wwwTag baseShowingWww))))
        unfocused = valid (insertWindow defaultArrival{arrivalFocus = False} (window 4) (plainProps "w") termTag (foldl (\m n -> valid (focusShown byShownOrder (window n) m)) floatOnTerm [2, 1]))
    (outputFocus byShownOrder left unfocused, top unfocused) @?= (Just (window 1), Just (window 2))

{- | The left output shows term, with windows 1 and 2, and www, with
windows 5, 4 and 3 in that order; window 4 is on ghost too. Focused in
turn 3, 5, 4 and 1, then window 2 floats with the focus, so window 1 is
on top of the tiled layer. Window 4, www's focus but not the output's,
leaves www by a close, a move or a toggle. Window 3, the next in www's
order, takes www's focus, but the user never focused it, so window 1
stays on top.
-}
leavingKeepsStackedTop :: Assertion
leavingKeepsStackedTop = do
    let stacking = config{configLayouts = full :| []}
        opened = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) baseShowingWww [(2, termTag), (3, wwwTag), (4, wwwTag), (5, wwwTag)]
        onGhost = valid (toggleTag defaultArrival{arrivalFocus = False} focusNeighbor byShownOrder ghostTag (window 4) opened)
        floated = valid (unlogged (floatTiled stacking (window 2) (foldl (\m n -> valid (focusShown byShownOrder (window n) m)) onGhost [3, 5, 4, 1])))
        seen m = (outputFocus byShownOrder left m, focusOn wwwTag m, layersTop (shownLayers (shownOn stacking m left screen)))
    windowsOn wwwTag floated @?= Just [window 5, window 4, window 3]
    seen floated @?= (Just (window 2), Just (window 4), Just (window 1))
    seen (removeWindow focusNeighbor byShownOrder (window 4) floated) @?= (Just (window 2), Just (window 3), Just (window 1))
    seen (valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder ghostTag (window 4) floated))) @?= (Just (window 2), Just (window 3), Just (window 1))
    seen (valid (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 4) floated)) @?= (Just (window 2), Just (window 3), Just (window 1))

movesCrossFloats :: Assertion
movesCrossFloats = do
    -- The order on term is 3, 2, 1, and window 2 floats between the tiled windows 3 and 1.
    let floated = valid (unlogged (floatTiled config (window 2) threeOnTerm))
        moved :: Word64 -> (TagId -> Model -> Either MoveFocusedError Model) -> Model
        moved from change = valid (change termTag (valid (focusShown byShownOrder (window from) floated)))
    windowsOn termTag floated @?= Just [window 3, window 2, window 1]
    windowsOn termTag (moved 3 swapDown) @?= Just [window 2, window 3, window 1]
    windowsOn termTag (moved 1 swapUp) @?= Just [window 3, window 1, window 2]
    windowsOn termTag (moved 3 pushDown) @?= Just [window 2, window 3, window 1]
    -- The float trades places and still floats.
    layerOf (window 2) (moved 3 swapDown) @?= Just FloatLayer

otherOutputKeepsFocusedOnTop :: Assertion
otherOutputKeepsFocusedOnTop = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        withOne = valid (insertWindow defaultArrival (window 1) (plainProps "w") termTag outputs)
        -- Wider than the left output, window 1 floats from that output's middle onto the right one.
        spilled = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 0 0 1000 800) (Rect 0 0 1200 400)) (window 1) withOne))
        -- Window 3 is tiled on the left output with its focus; window 2 floats on the right one, focused.
        withThree = valid (focusShown byShownOrder (window 3) (valid (insertWindow defaultArrival (window 3) (plainProps "w") termTag spilled)))
        withTwo = valid (insertWindow defaultArrival (window 2) (plainProps "w") (TagId right term) withThree)
        start = valid (unlogged (floatWindow byShownOrder (onOutput (Rect 1000 0 1000 800) (Rect 0 0 300 300)) (window 2) withTwo))
        closed with = fst (updateUnlogged with (Event (Time 5) (WindowClosed (window 3))) start)
    (focusedOutput start, outputFocus byShownOrder left start, floatsLying start) @?= (Just right, Just (window 3), [window 1, window 2])
    -- Window 3 closes: the left output's focus passes to window 1, and the right output keeps the focus on window 2.
    (focusedOutput (closed config), outputFocus byShownOrder left (closed config)) @?= (Just right, Just (window 1))
    floatsLying (closed config) @?= [window 1, window 2]

toggleKeepsFocusedOnTop :: Assertion
toggleKeepsFocusedOnTop = do
    let floated = valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window 1) base))
        withTwo = valid (insertWindow defaultArrival{arrivalFocus = False} (window 2) (plainProps "w") wwwTag floated)
        -- Window 2 floats on the hidden www, raised above window 1 without the focus.
        hiddenFloat = valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window 2) withTwo))
        toggled = valid (viewToggle testHiding wwwTag hiddenFloat)
    outputFocus byShownOrder left toggled @?= Just (window 1)
    floatsLying (focusRaise config hiddenFloat toggled) @?= [window 2, window 1]
    -- Positive control: a config that keeps the stacking leaves window 2, floated last, on top.
    floatsLying (focusRaise config{configFocusRaise = KeepStacking} hiddenFloat toggled) @?= [window 1, window 2]

unmovedFocusKeepsStacking :: Assertion
unmovedFocusKeepsStacking = do
    let withTwo = valid (insertWindow defaultArrival (window 2) (plainProps "w") termTag base)
        floatedBoth = foldl (\m n -> valid (unlogged (floatWindow byShownOrder (onOutput screen (Rect 0 0 300 200)) (window n) m))) withTwo [1, 2]
        -- Window 1 takes the focus back with no raise, as under a config that keeps the stacking, so window 2 covers it.
        covering = valid (focusShown byShownOrder (window 1) floatedBoth)
        entered with = fst (updateUnlogged with (Event (Time 5) (PointerEnteredOutput left)) covering)
    (outputFocus byShownOrder left covering, floatsLying covering) @?= (Just (window 1), [window 1, window 2])
    -- The pointer enters the output that has the focus: no focus moves, so the floats lie as they did.
    (outputFocus byShownOrder left (entered config), floatsLying (entered config)) @?= (Just (window 1), [window 1, window 2])

restoreKeepsStacking :: Assertion
restoreKeepsStacking = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        floatOn output tag n m = valid (unlogged (floatWindow byShownOrder (onOutput (Rect (if output == left then 0 else 1000) 0 1000 800) (Rect 0 0 300 300)) (window n) (valid (insertWindow defaultArrival (window n) (plainProps "w") tag m))))
        -- Window 1 floats on the left output, then windows 3 and 2 on the right one, which keeps the focus.
        live = floatOn right (TagId right term) 2 (floatOn right (TagId right term) 3 (floatOn left termTag 1 outputs))
        -- The next WM's snapshot: both outputs and the three windows, all tiled, opened in id order.
        snapshot = foldl (\m n -> valid (openWindow defaultArrival landPointed byShownOrder (window n) (plainProps "w") m)) outputs [1, 2, 3]
        restored = fst (updateUnlogged config (Event (Time 9) (StateRestored (savedState config live))) snapshot)
    floatsLying live @?= [window 1, window 3, window 2]
    (floatsLying restored, focusedOutput restored, outputFocus byShownOrder right restored) @?= ([window 1, window 3, window 2], Just right, Just (window 2))
    -- A second restart that changes nothing saves the same state again.
    let again = fst (updateUnlogged config (Event (Time 9) (StateRestored (savedState config restored))) snapshot)
    savedState config again @?= savedState config restored

refocusTakesTopFloat :: Assertion
refocusTakesTopFloat = do
    let withTwo = valid (insertWindow defaultArrival (window 2) (plainProps "w") termTag base)
        -- Windows 4 and then 1 float over the whole output, window 2 tiled under them.
        withFour = valid (insertWindow defaultArrival (window 4) (plainProps "w") termTag withTwo)
        floated = foldl (\m n -> valid (unlogged (floatWindow byShownOrder (onOutput screen screen) (window n) m))) withFour [4, 1]
        -- Window 3 on www has the focus.
        onWww = valid (focusShown byShownOrder (window 3) (valid (insertWindow defaultArrival (window 3) (plainProps "w") wwwTag (valid (viewToggle testHiding wwwTag floated)))))
        hidden = valid (viewToggle testHiding wwwTag onWww)
    (outputFocus byShownOrder left onWww, floatsLying floated) @?= (Just (window 3), [window 4, window 1])
    assertBool "window 2 comes before window 1 in the shown order" (take 1 (filter (`elem` [window 2, window 1]) (visibleIn byShownOrder left floated)) == [window 2])
    -- www leaves the view: all three hold the middle of where window 3 was, and window 1 lies on top there.
    outputFocus byShownOrder left hidden @?= Just (window 1)

restoreUncoversFocused :: Assertion
restoreUncoversFocused = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        floatOn rect tag n m = valid (unlogged (floatWindow byShownOrder (onOutput rect (Rect 0 0 300 300)) (window n) (valid (insertWindow defaultArrival (window n) (plainProps "w") tag m))))
        -- Window 2 floats on the right output, then window 1 on the left one, which has the focus.
        live = floatOn (Rect 0 0 1000 800) termTag 1 (floatOn (Rect 1000 0 1000 800) (TagId right term) 2 outputs)
        -- The right output is gone after the restart: window 2 lands on the left one.
        snapshot = foldl (\m n -> valid (openWindow defaultArrival landPointed byShownOrder (window n) (plainProps "w") m)) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel) [1, 2]
        restored with = fst (updateUnlogged with (Event (Time 9) (StateRestored (savedState with live))) snapshot)
        focused m = focusedOutput m >>= \o -> outputFocus byShownOrder o m
        onTop m = listToMaybe (reverse (floatsLying m))
    (focused live, floatsLying live) @?= (Just (window 1), [window 2, window 1])
    -- Whichever float has the focus after the restart lies on top.
    assertJust_ "the focus after the restart" (focused (restored config))
    onTop (restored config) @?= focused (restored config)
    -- Positive control: a config that keeps the stacking leaves window 1, raised last, on top.
    (focused (restored config{configFocusRaise = KeepStacking}), onTop (restored config{configFocusRaise = KeepStacking})) @?= (Just (window 2), Just (window 1))

restoreAfterCloseUncovers :: Assertion
restoreAfterCloseUncovers = do
    let outputs = connectOutput defaultConnection spec right (Rect 1000 0 1000 800) (connectOutput defaultConnection spec left (Rect 0 0 1000 800) emptyModel)
        floatOn rect tag n m = valid (unlogged (floatWindow byShownOrder (onOutput rect (Rect 0 0 300 300)) (window n) (valid (insertWindow defaultArrival (window n) (plainProps "w") tag m))))
        -- Window 1 floats on the left output, window 3 on the right raised after it, and window 2 is tiled on the left with the focus.
        floated = floatOn (Rect 1000 0 1000 800) (TagId right term) 3 (floatOn (Rect 0 0 1000 800) termTag 1 outputs)
        live = valid (focusShown byShownOrder (window 2) (valid (insertWindow defaultArrival (window 2) (plainProps "w") termTag floated)))
        -- Window 2 closes while no WM runs: the next WM's snapshot holds both outputs and windows 1 and 3.
        snapshot = foldl (\m n -> valid (openWindow defaultArrival landPointed byShownOrder (window n) (plainProps "w") m)) outputs [1, 3]
        restored = fst (updateUnlogged config (Event (Time 9) (StateRestored (savedState config live))) snapshot)
        focused m = focusedOutput m >>= \o -> outputFocus byShownOrder o m
    (focused live, floatsLying live) @?= (Just (window 2), [window 1, window 3])
    (focused restored, floatsLying restored) @?= (Just (window 1), [window 3, window 1])

focusedNeverCovered :: Property
focusedNeverCovered = withTests 1000 . property $ do
    start <- forAll genWithFloats
    ops <- forAll (Gen.list (Range.linear 1 30) genOp)
    let order = configViewOrder config
        -- Each operation as an action's change, which the WM follows with its focus raise.
        step m op = focusRaise config m (applyOp m op)
        focused m = focusedOutput m >>= \o -> outputFocus order o m
        models = scanl step (uncoverFocused order start) ops
    cover 20 "a focused float" (any (\m -> maybe False (\w -> layerOf w m == Just FloatLayer) (focused m)) models)
    for_ models $ \m -> case focused m of
        Just w | layerOf w m == Just FloatLayer -> listToMaybe (reverse (floatsLying m)) === Just w
        _ -> pure ()
