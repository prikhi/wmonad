{-# LANGUAGE OverloadedStrings #-}

{- | The pointer and the keyboard focus (#47): which pointer events focus
their window, the focus command each answer gives, what a click that
focuses does, and where the pointer goes when the focus moves without it.
The runtime's part is served to a fake compositor, at the schema's minor
and at one too old for the focus command.
-}
module PointerTest (tests) where

import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (isNothing, mapMaybe)
import Data.Ratio ((%))
import Data.Word (Word32)
import Hedgehog (Property, assert, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertNothing, assertRight)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.Layout (Rect (Rect, rectHeight, rectWidth, rectX, rectY), full)
import WMonad.Core.Model (Connection (connectionFocus), Model, defaultConnection, emptyModel, outputIds, stampPointer, visibleIn)
import WMonad.Core.Model.Window (WindowId, WindowProps (WindowProps, propsAppId))
import WMonad.Core.Pointer
import WMonad.Core.Random (Seed (Seed))
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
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
            ]
        , testGroup
            "focus command"
            [ testProperty "each answer gives the keyboard to the focused output's focused window, or to none" focusCommandProperty
            , testCase "the focus command carries the config's focus click" focusClickCarried
            ]
        , testGroup
            "warp"
            [ testCase "warpInto leaves a pointer inside and moves one outside into the box" warpIntoCases
            , testProperty "warpInto moves a pointer only from outside, and only to a point of the rectangle" warpIntoProperty
            , testProperty "onOutputChange warps only when the focus moved to another output" onOutputChangeProperty
            , testCase "noWarp never moves the pointer" noWarpNever
            , testCase "a focus that moves without the pointer warps, and a pointer's focus does not" warpOnlyWithoutPointer
            , testProperty "no pointer enter or click asks for a warp, whatever the config's warp" pointerNeverWarpsProperty
            , testCase "followOutputFocus warps only when the focus moves to another output" followsOutput
            ]
        , localOption (mkTimeout 10_000_000) $
            testGroup
                "runtime"
                [ testCase "a compositor too old for the focus command gets none, once logged, and the model still moves" focusWithheld
                , testCase "a cycle's answer warps once, as its last step that moved the focus says" warpOfLastFocusMove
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
    let skipping = FocusStyle{focusStyleName = focusStyleName focusOnEnter, focusStyleFocuses = \pointing -> propsAppId (pointingProps pointing) /= "skip"}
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

-- | xmonad-contrib's documented use, and the one of an xmonad config: (0.5, 0.65) within (0.25, 0.25).
owners :: Warp
owners = warpInto (1 % 2, 13 % 20) (1 % 4, 1 % 4)

warpingFrom :: (Int, Int) -> Warping
warpingFrom pointer = Warping{warpingPointer = pointer, warpingTo = screen, warpingOutputChanged = True}

warpIntoCases :: Assertion
warpIntoCases = do
    -- The reference point is 500, 520, and the box runs 375 to 625 across and 390 to 590 down.
    warpPick owners (warpingFrom (1500, 100)) @?= Just (625, 390)
    warpPick owners (warpingFrom (-10, 1000)) @?= Just (375, 590)
    warpPick owners (warpingFrom (500, 900)) @?= Just (500, 590)
    -- The far edges are outside, as in xmonad's pointWithin.
    warpPick owners (warpingFrom (1000, 100)) @?= Just (625, 390)
    assertNothing "the warp of a pointer inside, by the far corner" (warpPick owners (warpingFrom (999, 799)))
    assertNothing "the warp of a pointer on the near corner" (warpPick owners (warpingFrom (0, 0)))
    -- Bounds of nothing put the pointer on the reference point.
    warpPick (warpInto (1 % 2, 1 % 2) (0, 0)) (warpingFrom (1500, 100)) @?= Just (500, 400)

warpIntoProperty :: Property
warpIntoProperty = property $ do
    rect <- forAll genRect
    pointer <- forAll ((,) <$> Gen.int (Range.linear (-3000) 3000) <*> Gen.int (Range.linear (-3000) 3000))
    let fraction :: H.Gen Rational
        fraction = (% 100) <$> Gen.integral (Range.linear 0 100)
    reference <- forAll ((,) <$> fraction <*> fraction)
    bounds <- forAll ((,) <$> fraction <*> fraction)
    let inside (x, y) = rectX rect <= x && x < rectX rect + rectWidth rect && rectY rect <= y && y < rectY rect + rectHeight rect
        holds (x, y) = rectX rect <= x && x <= rectX rect + rectWidth rect && rectY rect <= y && y <= rectY rect + rectHeight rect
    case warpPick (warpInto reference bounds) Warping{warpingPointer = pointer, warpingTo = rect, warpingOutputChanged = False} of
        Nothing -> assert (inside pointer)
        Just to -> do
            assert (not (inside pointer))
            assert (holds to)

onOutputChangeProperty :: Property
onOutputChangeProperty = property $ do
    pointer <- forAll ((,) <$> Gen.int (Range.linear (-3000) 3000) <*> Gen.int (Range.linear (-3000) 3000))
    moved <- forAll Gen.bool
    let warping = (warpingFrom pointer){warpingOutputChanged = moved}
    warpPick (onOutputChange owners) warping === (if moved then warpPick owners warping else Nothing)

noWarpNever :: Assertion
noWarpNever = do
    assertNothing "the warp of no warp" (warpPick noWarp (warpingFrom (1500, 100)))
    -- Positive control: the same warping moves a pointer under a warp.
    warpPick owners (warpingFrom (1500, 100)) @?= Just (625, 390)

-- | Every warp a step's effects ask for.
warps :: [Effect] -> [(Int, Int)]
warps effects = [to | WarpPointer to <- effects]

-- | The step's effects for an event, from the model after the events, with the pointer far off.
stepAfter :: Config -> [Event] -> EventKind -> [Effect]
stepAfter config events kind = snd (updateUnlogged config (Event (Time 5) kind) (stampPointer (5000, 5000) (fst (runUnlogged config emptyModel events))))

warpOnlyWithoutPointer :: Assertion
warpOnlyWithoutPointer = do
    let config = defaultConfig{configWarp = warpInto (1 % 2, 1 % 2) (0, 0)}
        oneWindow = take 3 twoWindows
    -- Window 2 opens and takes the focus: the pointer goes to its middle.
    -- Tall gives window 2, the master, the left 660 of the 1000.
    warps (stepAfter config oneWindow (WindowOpened (window 2) (plainProps "two"))) @?= [(330, 400)]
    -- An enter that moves the focus asks for none, so the warp makes no loop.
    warps (stepAfter config twoWindows (PointerEntered (window 1))) @?= []
    warps (stepAfter config twoWindows (PointerClicked (window 1))) @?= []
    -- An event that leaves the focus where it is asks for none.
    warps (stepAfter config twoWindows (WindowChanged (window 1) (plainProps "renamed"))) @?= []
    -- With no pointer place, there is nowhere to warp from.
    warps (snd (updateUnlogged config (Event (Time 5) (WindowOpened (window 2) (plainProps "two"))) (fst (runUnlogged config emptyModel oneWindow)))) @?= []
    -- The default never warps.
    warps (stepAfter defaultConfig oneWindow (WindowOpened (window 2) (plainProps "two"))) @?= []

pointerNeverWarpsProperty :: Property
pointerNeverWarpsProperty = property $ do
    (built, w) <- forAll genShownWindow
    let model = stampPointer (5000, 5000) built
        config = defaultConfig{configWarp = warpInto (1 % 2, 1 % 2) (0, 0)}
    kind <- forAll (Gen.element [PointerEntered w, PointerClicked w])
    warps (snd (updateUnlogged config (Event (Time 5) kind) model)) === []

followsOutput :: Assertion
followsOutput = do
    let config = defaultConfig{configWarp = followOutputFocus, configConnection = defaultConnection{connectionFocus = True}}
        right = Rect 1000 0 1000 800
    -- The second output takes the focus when it connects, and shows no window.
    warps (stepAfter config twoWindows (OutputConnected (outputNamed "DP-2") right)) @?= [(1625, 590)]
    -- A window that takes the focus on the same output asks for none.
    warps (stepAfter config twoWindows (WindowOpened (window 3) (plainProps "three"))) @?= []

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

warpOfLastFocusMove :: Assertion
warpOfLastFocusMove = do
    let config = defaultConfig{configWarp = warpInto (1 % 2, 1 % 2) (0, 0)}
        far = I.Point 5000 5000
        warpsIn = mapMaybe (\case S.CommandWarpPointer (I.WarpPointer (I.Point x y)) -> Just (x, y); _ -> Nothing)
        entered w = S.EventPointerEntered (I.Entered w)
    served <- withFakeCompositor config $ \fake -> do
        placed <- assertRight "the answer that places window 1" =<< manageCyclePointer fake far [connected, opened 1]
        -- Window 2 takes the focus, then the user's enter moves it to 1.
        entering <- assertRight "the answer to an open, then an enter" =<< manageCyclePointer fake far [opened 2, entered 1]
        -- The enter moves the focus to 2, then window 3 takes it.
        opening <- assertRight "the answer to an enter, then an open" =<< manageCyclePointer fake far [entered 2, opened 3]
        quiet <- assertRight "the answer to a cycle that moves no focus" =<< manageCyclePointer fake far [changed 3 "renamed"]
        pure (placed, entering, opening, quiet)
    let (placed, entering, opening, quiet) = servedResult served
    -- Window 1 alone fills the output.
    warpsIn placed @?= [(500, 400)]
    warpsIn entering @?= []
    -- Window 3 is the master now, on the left 660 of the 1000.
    warpsIn opening @?= [(330, 400)]
    warpsIn quiet @?= []
