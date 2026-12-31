{-# LANGUAGE OverloadedStrings #-}

{- | The pointer and the keyboard focus (#47): which pointer events focus
their window, the focus command each answer gives, what a click that
focuses does, and where the pointer goes when the focus moves without it.
The runtime's part is served to a fake compositor, at the schema's minor
and at one too old for the focus command.
-}
module PointerTest (tests) where

import Control.Monad (when)
import Data.Foldable (for_)
import Data.Int (Int32)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (isNothing, mapMaybe)
import Data.Ratio ((%))
import Data.Text qualified as Text
import Data.Word (Word32)
import Hedgehog (Property, assert, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertContains, assertLength, assertNothing, assertRight)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.ChoiceName (choiceNameText, mkChoiceName)
import WMonad.Core.Layout (Point (Point), Rect (Rect, rectHeight, rectWidth, rectX, rectY), full)
import WMonad.Core.Model (Connection (connectionFocus), Model, defaultConnection, emptyModel, focusedOutput, outputFocus, outputIds, stampPointer, visibleIn)
import WMonad.Core.Model.Tag (OutputId)
import WMonad.Core.Model.Window (WindowId, WindowProps (WindowProps, propsAppId))
import WMonad.Core.Pointer hiding (warp)
import WMonad.Core.Pointer qualified as Pointer
import WMonad.Core.Random (Seed (Seed))
import WMonad.Protocol.Generated.Diagnostics qualified as D
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (since)
import WMonad.Runtime.Manage (wireCommand)
import WMonad.Test (genRect, outputNamed, plainProps, runUnlogged, updateUnlogged, window)
import WMonad.Test.FakeCompositor (Served (servedResult), logRecords, manageCycle, manageCyclePointer, setLogFilter, withFakeCompositor, withFakeCompositorAt)
import WMonad.Test.Model (genModel)
import WMonad.Test.Session (changed, connected, opened)

tests :: TestTree
tests =
    testGroup
        "Pointer"
        [ testGroup
            "focus style"
            [ testCase "an enter focuses its window on enter, and only a click does on click" styles
            , testProperty "a click focuses the window it names under both styles, and an enter under click changes nothing" clickFocusesProperty
            , testCase "a style of the config's own decides from the window's props" ownStyle
            , testCase "an enter or a click on a window the model does not hold changes nothing" unknownPointed
            , testCase "an enter on an output's empty part focuses that output on enter, and only a click does on click" outputStyles
            , testProperty "a pointer on an output's empty part focuses that output and moves no output's window focus" outputFocusProperty
            , testCase "an enter or a click on an output the model does not hold changes nothing" unknownOutputPointed
            ]
        , testGroup
            "focus command"
            [ testProperty "each answer gives the keyboard to the focused output's focused window, or to none" focusCommandProperty
            , testCase "the focus command carries the config's focus click" focusClickCarried
            ]
        , testGroup
            "warp"
            [ testCase "warpInto leaves a pointer inside, edges included, and moves one outside into the box" warpIntoCases
            , testProperty "warpInto moves a pointer only from outside the rectangle and its edges, and only to a point of it" warpIntoProperty
            , testProperty "onOutputChange warps only when the focus moved to another output" onOutputChangeProperty
            , testCase "noWarp never moves the pointer" noWarpNever
            , testCase "a focus that moves without the pointer warps, and a pointer's focus does not" warpOnlyWithoutPointer
            , testProperty "no pointer enter or click asks for a warp, whatever the config's warp" pointerNeverWarpsProperty
            , testCase "followOutputFocus warps to the middle of the focus, only when it moves to another output" followsOutput
            , testCase "a restored state and the session's start never warp" startNeverWarps
            , testCase "a later step on the output the focus moved to keeps the warp, and a move away and back has none" outputMoveStays
            , testCase "an enter that moves the focus measures the warp again from it" enterMeasuresAgain
            , testCase "a pointer's focus of an output asks for no warp" outputFocusNeverWarps
            , testCase "the library's pointer choices are named by the name rule" builtInNames
            ]
        , localOption (mkTimeout 10_000_000) $
            testGroup
                "runtime"
                [ testCase "a compositor too old for the focus command gets none, once logged, and the model still moves" focusWithheld
                , testCase "a cycle's answer warps once, from the focus it started with to the focus at its end" warpOfWholeCycle
                , testCase "a joining WM's first cycle never warps, whatever it replays" firstCycleNeverWarps
                , testCase "a warp that throws is dropped with an error record, and the rest of the answer goes out" throwingWarpDropped
                , testCase "an output's enter and click on the wire focus that output, and one with no name is dropped" outputEventsServed
                ]
        ]

-- | The core's events of a session with one output and windows 1 and 2, 2 focused.
twoWindows :: [Event]
twoWindows =
    at [Started (Seed 1), OutputConnected (outputNamed "DP-1") screen, WindowOpened (window 1) (plainProps "one"), WindowOpened (window 2) (plainProps "two")]

-- | The output's rectangle in these tests.
screen :: Rect
screen = Rect 0 0 1000 800

-- | Each event at the same time.
at :: [EventKind] -> [Event]
at = map (Event (Time 5))

-- | The focused window after the events, from an empty model.
focusAfter :: Config -> [Event] -> Maybe WindowId
focusAfter config events = snd (focusOf config (fst (runUnlogged config emptyModel events)))

styles :: Assertion
styles = do
    let onEnter = defaultConfig{configFocusStyle = focusOnEnter}
        onClick = defaultConfig{configFocusStyle = focusOnClick}
    -- Positive control: window 2, the newest, has the focus.
    focusAfter onEnter twoWindows @?= Just (window 2)
    focusAfter onEnter (twoWindows <> at [PointerEntered (window 1)]) @?= Just (window 1)
    focusAfter onClick (twoWindows <> at [PointerEntered (window 1)]) @?= Just (window 2)
    focusAfter onClick (twoWindows <> at [PointerClicked (window 1)]) @?= Just (window 1)
    focusAfter onEnter (twoWindows <> at [PointerClicked (window 1)]) @?= Just (window 1)
    -- The default is on enter.
    focusAfter defaultConfig (twoWindows <> at [PointerEntered (window 1)]) @?= Just (window 1)

{- | A model that 'genModel' built, which shows at least one window, and a
window it shows. It does not shrink: a model of up to 60 operations has too
many smaller ones to search before a test's deadline.
-}
genShownWindow :: H.Gen (Model, WindowId)
genShownWindow = Gen.prune . Gen.just $ do
    model <- genModel
    case concat [visibleIn (configViewOrder defaultConfig) output model | output <- outputIds model] of
        [] -> pure Nothing
        shown -> Just . (,) model <$> Gen.element shown

clickFocusesProperty :: Property
clickFocusesProperty = property $ do
    (model, w) <- forAll genShownWindow
    let config = defaultConfig
    for_ [focusOnEnter, focusOnClick] $ \style -> do
        let styled = config{configFocusStyle = style}
        snd (focusOf styled (fst (updateUnlogged styled (Event (Time 5) (PointerClicked w)) model))) === Just w
    let onClick = config{configFocusStyle = focusOnClick}
    focusOf onClick (fst (updateUnlogged onClick (Event (Time 5) (PointerEntered w)) model)) === focusOf onClick model

ownStyle :: Assertion
ownStyle = do
    let skipping = focusStyle (focusStyleName focusOnEnter) (skipsApp . pointingUnder)
        skipsApp = \case
            UnderWindow props -> propsAppId props /= "skip"
            UnderOutput _ -> True
        config = defaultConfig{configFocusStyle = skipping}
        skipped = at [Started (Seed 1), OutputConnected (outputNamed "DP-1") screen, WindowOpened (window 1) (WindowProps "one" "skip" Nothing), WindowOpened (window 2) (plainProps "two")]
    -- Positive control: the style focuses a window whose app id is another.
    focusAfter config (twoWindows <> at [PointerEntered (window 1)]) @?= Just (window 1)
    focusAfter config (skipped <> at [PointerEntered (window 1)]) @?= Just (window 2)

unknownPointed :: Assertion
unknownPointed = do
    let (model, _) = runUnlogged defaultConfig emptyModel twoWindows
        after kind = focusOf defaultConfig (fst (updateUnlogged defaultConfig (Event (Time 5) kind) model))
    after (PointerEntered (window 9)) @?= focusOf defaultConfig model
    after (PointerClicked (window 9)) @?= focusOf defaultConfig model
    -- Positive control: the same event for a window it holds moves the focus.
    after (PointerEntered (window 1)) @?= (Just (outputNamed "DP-1"), Just (window 1))

-- | 'twoWindows' with a second output right of the first, which shows no window and has no focus.
besideEmpty :: [Event]
besideEmpty = twoWindows <> at [OutputConnected (outputNamed "DP-2") right]

outputStyles :: Assertion
outputStyles = do
    let onEnter = defaultConfig{configFocusStyle = focusOnEnter}
        onClick = defaultConfig{configFocusStyle = focusOnClick}
        after config kind = focusOf config (fst (runUnlogged config emptyModel (besideEmpty <> at [kind])))
        first = outputNamed "DP-1"
        second = outputNamed "DP-2"
    -- Positive control: the first output keeps the focus as the second connects.
    focusOf onEnter (fst (runUnlogged onEnter emptyModel besideEmpty)) @?= (Just first, Just (window 2))
    after onEnter (PointerEnteredOutput second) @?= (Just second, Nothing)
    after onEnter (PointerClickedOutput second) @?= (Just second, Nothing)
    after onClick (PointerEnteredOutput second) @?= (Just first, Just (window 2))
    after onClick (PointerClickedOutput second) @?= (Just second, Nothing)
    -- The default is on enter.
    after defaultConfig (PointerEnteredOutput second) @?= (Just second, Nothing)

{- | A model that 'genModel' built, which holds at least one output, and an
output it holds. It does not shrink, as 'genShownWindow' does not.
-}
genHeldOutput :: H.Gen (Model, OutputId)
genHeldOutput = Gen.prune . Gen.just $ do
    model <- genModel
    case outputIds model of
        [] -> pure Nothing
        held -> Just . (,) model <$> Gen.element held

outputFocusProperty :: Property
outputFocusProperty = property $ do
    (model, output) <- forAll genHeldOutput
    kind <- forAll (Gen.element [PointerEnteredOutput output, PointerClickedOutput output])
    let config = defaultConfig
        onClick = config{configFocusStyle = focusOnClick}
        step styled event = fst (updateUnlogged styled (Event (Time 5) event) model)
        after = step config kind
        windowFocuses m = [outputFocus (configViewOrder config) held m | held <- outputIds m]
    fst (focusOf config after) === Just output
    windowFocuses after === windowFocuses model
    -- The focused output takes no new stamp, so the saved state stays.
    when (focusedOutput model == Just output) $ savedState config after === savedState config model
    -- On click, an enter changes nothing, and a click focuses the output.
    savedState onClick (step onClick (PointerEnteredOutput output)) === savedState onClick model
    fst (focusOf onClick (step onClick (PointerClickedOutput output))) === Just output

unknownOutputPointed :: Assertion
unknownOutputPointed = do
    let (model, _) = runUnlogged defaultConfig emptyModel besideEmpty
        after kind = focusOf defaultConfig (fst (updateUnlogged defaultConfig (Event (Time 5) kind) model))
    after (PointerEnteredOutput (outputNamed "DP-9")) @?= focusOf defaultConfig model
    after (PointerClickedOutput (outputNamed "DP-9")) @?= focusOf defaultConfig model
    -- Positive control: the same event for an output it holds moves the focus.
    after (PointerEnteredOutput (outputNamed "DP-2")) @?= (Just (outputNamed "DP-2"), Nothing)

-- | The focus command of a step's effects.
focusCommands :: [Effect] -> [(Maybe WindowId, FocusClick)]
focusCommands effects = [(w, click) | Focus w click <- effects]

focusCommandProperty :: Property
focusCommandProperty = property $ do
    model <- forAll genModel
    click <- forAll Gen.enumBounded
    let config = defaultConfig{configFocusClick = click}
        effects = commands config model
        placed = [w | SetGeometry w _ <- effects]
    case focusCommands effects of
        [(Just w, sent)] -> do
            assert (w `elem` placed)
            sent === click
            snd (focusOf config model) === Just w
        [(Nothing, sent)] -> do
            sent === click
            -- No output shows a window to give the keyboard to.
            assert (isNothing (snd (focusOf config model)))
        other -> do
            H.footnote ("not one focus command: " <> show other)
            H.failure

focusClickCarried :: Assertion
focusClickCarried = do
    let effects config = snd (updateUnlogged config (Event (Time 5) (PointerClicked (window 1))) (fst (runUnlogged config emptyModel twoWindows)))
    focusCommands (effects defaultConfig) @?= [(Just (window 1), ClickPasses)]
    focusCommands (effects defaultConfig{configFocusClick = ClickJustFocuses}) @?= [(Just (window 1), ClickJustFocuses)]
    -- On the wire, the flag says whether the click only focuses.
    wireCommand (Focus (Just (window 1)) ClickJustFocuses) @?= S.CommandFocus (I.Focus (Just 1) True)
    wireCommand (Focus Nothing ClickPasses) @?= S.CommandFocus (I.Focus Nothing False)

-- | A box a little below the middle: (0.5, 0.65) within (0.25, 0.25), as an xmonad config's @updatePointer@ takes them.
owners :: Warp
owners = warpInto (fractions (1 % 2) (13 % 20)) (fractions (1 % 4) (1 % 4))

-- | A warp to the middle of the rectangle.
middle :: Warp
middle = warpInto (fractions (1 % 2) (1 % 2)) (fractions 0 0)

-- | The fractions across and down.
fractions :: Rational -> Rational -> Fractions
fractions across down = Fractions{fractionAcross = across, fractionDown = down}

warpingFrom :: Point -> Warping
warpingFrom pointer = Warping{warpingPointer = pointer, warpingTo = screen, warpingOutputChanged = True}

warpIntoCases :: Assertion
warpIntoCases = do
    -- The reference point is 500, 520, and the box runs 375 to 625 across and 390 to 590 down.
    warpPick owners (warpingFrom (Point 1500 100)) @?= Just (Point 625 390)
    warpPick owners (warpingFrom (Point (-10) 1000)) @?= Just (Point 375 590)
    warpPick owners (warpingFrom (Point 500 900)) @?= Just (Point 500 590)
    -- A pointer on the far edges stays, as one on the near edges does.
    assertNothing "the warp of a pointer on the far edge" (warpPick owners (warpingFrom (Point 1000 100)))
    assertNothing "the warp of a pointer on the far corner" (warpPick owners (warpingFrom (Point 1000 800)))
    warpPick owners (warpingFrom (Point 1001 100)) @?= Just (Point 625 390)
    assertNothing "the warp of a pointer inside, by the far corner" (warpPick owners (warpingFrom (Point 999 799)))
    assertNothing "the warp of a pointer on the near corner" (warpPick owners (warpingFrom (Point 0 0)))
    -- Bounds of nothing put the pointer on the reference point.
    warpPick middle (warpingFrom (Point 1500 100)) @?= Just (Point 500 400)

-- | A point within 3000 of the origin each way.
genPoint :: H.Gen Point
genPoint = Point <$> Gen.int (Range.linear (-3000) 3000) <*> Gen.int (Range.linear (-3000) 3000)

-- | A point on one of the rectangle's edges, the far ones included.
genEdgePoint :: Rect -> H.Gen Point
genEdgePoint rect = do
    let far' = rectX rect + rectWidth rect
        bottom = rectY rect + rectHeight rect
    x <- Gen.int (Range.linear (rectX rect) far')
    y <- Gen.int (Range.linear (rectY rect) bottom)
    Gen.element [Point (rectX rect) y, Point far' y, Point x (rectY rect), Point x bottom]

warpIntoProperty :: Property
warpIntoProperty = property $ do
    rect <- forAll genRect
    pointer <- forAll (Gen.choice [genPoint, genEdgePoint rect])
    let fraction :: H.Gen Rational
        fraction = (% 100) <$> Gen.integral (Range.linear 0 100)
    reference <- forAll (fractions <$> fraction <*> fraction)
    bounds <- forAll (fractions <$> fraction <*> fraction)
    let holds (Point x y) = rectX rect <= x && x <= rectX rect + rectWidth rect && rectY rect <= y && y <= rectY rect + rectHeight rect
    case warpPick (warpInto reference bounds) Warping{warpingPointer = pointer, warpingTo = rect, warpingOutputChanged = False} of
        Nothing -> assert (holds pointer)
        Just to -> do
            assert (not (holds pointer))
            assert (holds to)

onOutputChangeProperty :: Property
onOutputChangeProperty = property $ do
    pointer <- forAll genPoint
    moved <- forAll Gen.bool
    let warping = (warpingFrom pointer){warpingOutputChanged = moved}
    warpPick (onOutputChange owners) warping === (if moved then warpPick owners warping else Nothing)

noWarpNever :: Assertion
noWarpNever = do
    assertNothing "the warp of no warp" (warpPick noWarp (warpingFrom (Point 1500 100)))
    -- Positive control: the same warping moves a pointer under a warp.
    warpPick owners (warpingFrom (Point 1500 100)) @?= Just (Point 625 390)

builtInNames :: Assertion
builtInNames = do
    for_ [focusOnEnter, focusOnClick] $ \style ->
        mkChoiceName (choiceNameText (focusStyleName style)) @?= Right (focusStyleName style)
    for_ [noWarp, middle, owners, onOutputChange middle, followOutputFocus] $ \warp ->
        mkChoiceName (choiceNameText (warpName warp)) @?= Right (warpName warp)

-- | The pointer's place far off every output.
far :: Point
far = Point 5000 5000

-- | The warp an answer asks for, if any, after a cycle of these events from the model.
answerFrom :: Config -> Model -> [EventKind] -> [Point]
answerFrom config start kinds = [to | Just (WarpPointer to) <- [answerWarp config start ran]]
  where
    ran = zip kinds (drop 1 (scanl (\model kind -> fst (updateUnlogged config (Event (Time 5) kind) model)) start kinds))

-- | 'answerFrom' the model after the events, with the pointer far off.
answerAfter :: Config -> [Event] -> [EventKind] -> [Point]
answerAfter config events = answerFrom config (stampPointer far (fst (runUnlogged config emptyModel events)))

warpOnlyWithoutPointer :: Assertion
warpOnlyWithoutPointer = do
    let config = defaultConfig{configWarp = middle}
        oneWindow = take 3 twoWindows
    -- Window 2 opens and takes the focus: the pointer goes to its middle.
    -- Tall gives window 2, the master, the left 660 of the 1000.
    answerAfter config oneWindow [WindowOpened (window 2) (plainProps "two")] @?= [Point 330 400]
    -- An enter that moves the focus asks for none, so the warp makes no loop.
    answerAfter config twoWindows [PointerEntered (window 1)] @?= []
    answerAfter config twoWindows [PointerClicked (window 1)] @?= []
    -- An event that leaves the focus where it is asks for none.
    answerAfter config twoWindows [WindowChanged (window 1) (plainProps "renamed")] @?= []
    -- With no pointer place, there is nowhere to warp from.
    answerFrom config (fst (runUnlogged config emptyModel oneWindow)) [WindowOpened (window 2) (plainProps "two")] @?= []
    -- The default never warps.
    answerAfter defaultConfig oneWindow [WindowOpened (window 2) (plainProps "two")] @?= []

pointerNeverWarpsProperty :: Property
pointerNeverWarpsProperty = property $ do
    (built, w) <- forAll genShownWindow
    warp <- forAll (Gen.element [middle, followOutputFocus])
    kind <- forAll (Gen.element [PointerEntered w, PointerClicked w])
    answerFrom defaultConfig{configWarp = warp} (stampPointer far built) [kind] === []

-- | A config that warps with the warp, and gives each output that connects the focus.
warpingWith :: Warp -> Config
warpingWith warp = defaultConfig{configWarp = warp, configConnection = defaultConnection{connectionFocus = True}}

-- | The rectangle of a second output, right of 'screen'.
right :: Rect
right = Rect 1000 0 1000 800

followsOutput :: Assertion
followsOutput = do
    let config = warpingWith followOutputFocus
    -- The second output takes the focus when it connects, and shows no
    -- window: the pointer goes to the output's middle.
    answerAfter config twoWindows [OutputConnected (outputNamed "DP-2") right] @?= [Point 1500 400]
    -- A window that takes the focus on the same output asks for none.
    answerAfter config twoWindows [WindowOpened (window 3) (plainProps "three")] @?= []

startNeverWarps :: Assertion
startNeverWarps = for_ [middle, followOutputFocus] $ \warp -> do
    let config = warpingWith warp
        toRight = OutputConnected (outputNamed "DP-2") right
    -- Positive control: the focus moves to the second output, and the warp follows it.
    assertLength "the warps of a cycle that moves the focus to another output" 1 (answerAfter config twoWindows [toRight])
    answerAfter config twoWindows [toRight, StateRestored "not a saved state"] @?= []
    answerAfter config twoWindows [StateRestored "not a saved state", toRight] @?= []
    answerAfter config twoWindows [Started (Seed 2), toRight] @?= []

outputMoveStays :: Assertion
outputMoveStays = do
    let config = warpingWith followOutputFocus
    -- The second output takes the focus, then window 3 opens on it and takes
    -- it: the answer warps to the middle of window 3, which fills the second output.
    answerAfter config twoWindows [OutputConnected (outputNamed "DP-2") right, WindowOpened (window 3) (plainProps "three")] @?= [Point 1500 400]
    -- A cycle that moves the focus away and back asks for none.
    answerAfter (warpingWith middle) twoWindows [WindowOpened (window 3) (plainProps "three"), WindowClosed (window 3)] @?= []

enterMeasuresAgain :: Assertion
enterMeasuresAgain = do
    let config = warpingWith middle
        opens = WindowOpened (window 3) (plainProps "three")
    -- An enter that moves the focus drops the warp of the step before it.
    answerAfter config twoWindows [opens, PointerEntered (window 1)] @?= []
    -- A step after the enter that moves the focus warps.
    answerAfter config twoWindows [PointerEntered (window 1), opens] @?= [Point 330 400]
    -- An enter that moves no focus, under focusOnClick, keeps the warp.
    answerAfter config{configFocusStyle = focusOnClick} twoWindows [opens, PointerEntered (window 1)] @?= [Point 330 400]

outputFocusNeverWarps :: Assertion
outputFocusNeverWarps = for_ [middle, followOutputFocus] $ \warp -> do
    let config = defaultConfig{configWarp = warp}
        second = outputNamed "DP-2"
        start = stampPointer far (fst (runUnlogged config emptyModel besideEmpty))
        entered = fst (updateUnlogged config (Event (Time 5) (PointerEnteredOutput second)) start)
    answerFrom config start [PointerEnteredOutput second] @?= []
    answerFrom config start [PointerClickedOutput second] @?= []
    -- Positive control: the same move of the focus, made by no pointer, warps to the empty output's middle.
    answerWarp config start [(WindowChanged (window 1) (plainProps "one"), entered)] @?= Just (WarpPointer (Point 1500 400))

-- | The since of the focus command.
focusSince :: Word32
focusSince = since (S.CommandFocus (I.Focus Nothing False))

focusWithheld :: Assertion
focusWithheld = do
    let config = defaultConfig{configLayouts = full :| []}
        focusesIn = mapMaybe (\case S.CommandFocus f -> Just (I.focusWindow f); _ -> Nothing)
        raisedIn = mapMaybe (\case S.CommandRaise r -> Just (W.raiseWindow r); _ -> Nothing)
    old <- withFakeCompositorAt (focusSince - 1) config $ \fake -> do
        setLogFilter fake (L.LogFilterSet 1 L.ThresholdWarn [])
        first <- assertRight "the first answer to an older compositor" =<< manageCycle fake [connected, opened 1]
        second <- assertRight "the second answer to an older compositor" =<< manageCycle fake [opened 2]
        pure (fake, first, second)
    let (fake, first, second) = servedResult old
    (focusesIn first, focusesIn second) @?= ([], [])
    -- The model moved as if the focus went out: full raises the window that took it.
    raisedIn second @?= [2]
    -- One warning for the whole session.
    logRecords fake >>= (@?= 1)
    -- Positive control: at the schema's minor the same cycles give the focus.
    current <- withFakeCompositor config $ \fake' -> do
        _ <- assertRight "the first answer" =<< manageCycle fake' [connected, opened 1]
        assertRight "the second answer" =<< manageCycle fake' [opened 2]
    focusesIn (servedResult current) @?= [Just 2]

-- | The warps among the wire commands, as points.
warpsIn :: [S.Command] -> [(Int32, Int32)]
warpsIn = mapMaybe (\case S.CommandWarpPointer (I.WarpPointer (I.Point x y)) -> Just (x, y); _ -> Nothing)

-- | The pointer's place far off every output, on the wire.
farOnWire :: I.Point
farOnWire = I.Point 5000 5000

warpOfWholeCycle :: Assertion
warpOfWholeCycle = do
    let entered w = S.EventPointerEntered (I.Entered w)
    served <- withFakeCompositor defaultConfig{configWarp = middle} $ \fake -> do
        placed <- assertRight "the answer that places window 1" =<< manageCyclePointer fake farOnWire [connected, opened 1]
        -- Window 2 takes the focus, then the user's enter moves it to 1.
        entering <- assertRight "the answer to an open, then an enter" =<< manageCyclePointer fake farOnWire [opened 2, entered 1]
        -- The enter moves the focus to 2, then window 3 takes it.
        opening <- assertRight "the answer to an enter, then an open" =<< manageCyclePointer fake farOnWire [entered 2, opened 3]
        quiet <- assertRight "the answer to a cycle that moves no focus" =<< manageCyclePointer fake farOnWire [changed 3 "renamed"]
        pure (placed, entering, opening, quiet)
    let (placed, entering, opening, quiet) = servedResult served
    -- The first cycle of a session never warps.
    warpsIn placed @?= []
    warpsIn entering @?= []
    -- Window 3 is the master now, on the left 660 of the 1000.
    warpsIn opening @?= [(330, 400)]
    warpsIn quiet @?= []

firstCycleNeverWarps :: Assertion
firstCycleNeverWarps = for_ [middle, followOutputFocus] $ \warp -> do
    let toRight = S.EventOutputConnected (O.Connected "DP-2" (O.Rect 1000 0 1000 800))
    served <- withFakeCompositor (warpingWith warp) $ \fake -> do
        -- A joining WM's first cycle replays the outputs and windows.
        first <- assertRight "the answer to the first cycle" =<< manageCyclePointer fake farOnWire [connected, opened 1, opened 2]
        later <- assertRight "the answer to a later cycle" =<< manageCyclePointer fake farOnWire [toRight]
        pure (first, later)
    let (first, later) = servedResult served
    warpsIn first @?= []
    -- Positive control: a later cycle that moves the focus to another output warps.
    assertLength "the warps of a later cycle that moves the focus to another output" 1 (warpsIn later)

throwingWarpDropped :: Assertion
throwingWarpDropped = do
    let throwing = Pointer.warp (warpName middle) (\_ -> error "the warp throws")
        answers warp = withFakeCompositor defaultConfig{configWarp = warp} $ \fake -> do
            setLogFilter fake (L.LogFilterSet 1 L.ThresholdError [])
            _ <- assertRight "the first answer" =<< manageCyclePointer fake farOnWire [connected, opened 1]
            second <- assertRight "the answer that warps" =<< manageCyclePointer fake farOnWire [opened 2]
            pure (fake, second)
    (fake, second) <- servedResult <$> answers throwing
    warpsIn second @?= []
    -- The rest of the answer goes out: the keyboard goes to window 2.
    [focus | S.CommandFocus focus <- second] @?= [I.Focus (Just 2) False]
    logRecords fake >>= (@?= 1)
    -- An error diagnostic names the warp's step, and blames the warp choice.
    [(D.diagnosticCode d, D.diagnosticSubject d) | S.CommandDiagnostic d <- second] @?= [(D.CodeStepThrew, Just "the pointer warp choice \"into (0.5, 0.5) within (0.0, 0.0)\"")]
    assertContains "the warp's diagnostic" "The WM's step for the pointer move that follows the focus threw" (concat [Text.unpack (D.diagnosticWhat d) | S.CommandDiagnostic d <- second])
    -- Positive control: a warp that does not throw goes out with the same
    -- answer, and no diagnostic.
    (_, warped) <- servedResult <$> answers middle
    warpsIn warped @?= [(330, 400)]
    [d | S.CommandDiagnostic d <- warped] @?= []

outputEventsServed :: Assertion
outputEventsServed = do
    let toRight = S.EventOutputConnected (O.Connected "DP-2" (O.Rect 1000 0 1000 800))
        focusesIn answer = [I.focusWindow focus | S.CommandFocus focus <- answer]
    served <- withFakeCompositor defaultConfig $ \fake -> do
        setLogFilter fake (L.LogFilterSet 1 L.ThresholdWarn [])
        first <- assertRight "the answer to the first cycle" =<< manageCycle fake [connected, opened 1, toRight]
        entered <- assertRight "the answer to an enter of the second output's empty part" =<< manageCycle fake [S.EventPointerEnteredOutput (I.OutputEntered "DP-2")]
        clicked <- assertRight "the answer to a click on the first output's empty part" =<< manageCycle fake [S.EventPointerClickedOutput (I.OutputClicked "DP-1")]
        nameless <- assertRight "the answer to an enter of an output with no name" =<< manageCycle fake [S.EventPointerEnteredOutput (I.OutputEntered "")]
        pure (fake, first, entered, clicked, nameless)
    let (fake, first, entered, clicked, nameless) = servedResult served
    -- Positive control: window 1 has the keyboard on the first output.
    focusesIn first @?= [Just 1]
    -- The second output shows no window, so no window has the keyboard.
    focusesIn entered @?= [Nothing]
    focusesIn clicked @?= [Just 1]
    -- The event with no name is dropped with one warning: the focus stays.
    focusesIn nameless @?= [Just 1]
    logRecords fake >>= (@?= 1)
