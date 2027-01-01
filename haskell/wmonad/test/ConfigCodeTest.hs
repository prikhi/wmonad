{-# LANGUAGE OverloadedStrings #-}

{- | Config code names itself in its throws (@docs\/architecture.md@,
section 5.1): a throw deep in a layout's or a choice's output blames it,
nested code keeps the innermost blame, the step budget's exception is
blamed as a throw, any other asynchronous exception passes unblamed, and
a config that holds a raw function does not compile, nor does one that
renames a borders choice.
-}
module ConfigCodeTest (tests) where

import BadConfigs (rawField, rawInside, rawPositional, smartName, smartNameField)
import Control.Exception (AsyncException (ThreadKilled), ErrorCall (ErrorCall), SomeException, TypeError (TypeError), evaluate, fromException, throw, toException, try)
import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Text qualified as Text
import GHC.Stack (callStack)
import Test.Assert (assertContains, assertDoesNotThrow_, assertEndsWith, assertJust, assertLeft, assertNothing, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core (Config (configArrival, configBorders, configConnection, configDeparture, configFocusStyle, configLanding, configLayouts, configOutputOrder, configRefocus, configStandIns, configViewOrder, configWarp), Event (Event), EventKind (OutputConnected, WindowOpened), StandIn (standInSubject), commands, configHoldsNoRawFunctions, defaultConfig, standInFor, withStandIns)
import WMonad.Core.ChoiceName (mkChoiceName)
import WMonad.Core.ConfigCode
import WMonad.Core.Layout (Framing (Framing, framingAlone, framingFullscreen, framingOutputs), Rect (Rect), Shape (Tiles), alwaysBorders, arrange, borders, bordersName, bordersPick, layout, mirror, mkLayoutName, named, tall)
import WMonad.Core.Layout.Commands (stepLayout)
import WMonad.Core.Log (Location (locationFile, locationLine))
import WMonad.Core.Model (Arrival (arrivalPlace), Connection (connectionStart), Direction (Forward), NewOutput (newOutputTags), atEnd, byLastViewed, byLeftEdge, departureName, emptyModel, focusRecent, landAllViewed, landingName, outputOrderName, outputStart, outputStartName, placeName, refocusName, refocusNearest, stepWrapping, viewOrderName)
import WMonad.Core.Model.Tag (TagId (TagId, tagName, tagOutput))
import WMonad.Core.Pointer (focusOnClick, focusStyleName, followOutputFocus, warpName)
import WMonad.Core.Time (Time (Time))
import WMonad.Test (acting, madeAt, outputNamed, plainProps, runUnlogged, tagNamed, tiling, valid, window)

tests :: TestTree
tests =
    testGroup
        "ConfigCode"
        [ testCase "a throw deep in a layout's output blames the layout, at the place the config made it" deepThrow
        , testCase "a choice's throw blames the choice, by its kind and name" choiceThrow
        , testCase "nested config code keeps the innermost blame" innermost
        , testCase "a layout that named renames is blamed by its new name, at the place the config made it" renamedBlame
        , testCase "an asynchronous exception passes config code unblamed" asynchronous
        , testCase "the step budget's exception blames the innermost config code, as a throw" stepTimeoutBlamed
        , testCase "a subject reads as the layout or the kind of choice, and its name" subjects
        , testCase "a layout's throw names its slot, its place on its tag, and its stand-in places the tag's windows in its place" layoutSlots
        , testCase "each choice the config holds stands in with the default config's, and a command's choice has no stand-in" choiceStandIns
        , testCase "the config holds no raw function, and a record that holds one does not compile" rawFunctions
        , testCase "a config cannot rename a borders choice by record update" bordersNameIsNoField
        ]

-- | What forcing the value whole throws, as config code's blame.
blamedOf :: a -> (a -> ()) -> IO (Maybe Blamed)
blamedOf value force = do
    result <- try (evaluate (force value))
    pure (either (blame :: SomeException -> Maybe Blamed) (const Nothing) result)

-- | Every rectangle of a list forced.
forceRects :: [(Int, Rect)] -> ()
forceRects = foldr (\(_, rect) rest -> rect `seq` rest) ()

-- | A layout whose third rectangle throws, deep in its output.
thirdThrows :: Rect -> Int -> [Rect]
thirdThrows screen n = take n (cycle [screen, screen, error "the third"])

deepThrow :: Assertion
deepThrow = do
    let name = valid (mkLayoutName "thirds")
        (thrown, line) = madeAt (layout name Tiles (\_ rect n -> thirdThrows rect n))
        screen = Rect 0 0 100 100
    blamed <- assertJust "the blame of the layout's throw" =<< blamedOf (arrange thrown (tiling 0.5 1) screen [1 .. 3 :: Int]) forceRects
    blameSubject (blamedBy blamed) @?= LayoutSubject name
    location <- assertJust "the place of the blamed layout" (blameLocation (blamedBy blamed))
    assertEndsWith "the file of the blamed layout" "ConfigCodeTest.hs" (Text.unpack (locationFile location))
    locationLine location @?= line
    -- What the layout threw comes through.
    fmap (\(ErrorCall said) -> said) (fromException (blamedCause blamed)) @?= Just "the third"
    -- Positive controls: two windows never reach the throw, and a throw
    -- outside config code blames none.
    assertNothing "the blame of two windows" =<< blamedOf (arrange thrown (tiling 0.5 1) screen [1, 2 :: Int]) forceRects
    assertNothing "the blame of a bare throw" =<< blamedOf (error "bare" :: Int) (`seq` ())

choiceThrow :: Assertion
choiceThrow = do
    let name = valid (mkChoiceName "picky")
        (choice, line) = madeAt (borders name (\seen -> framingAlone seen || error "crowded"))
        framing = Framing{framingAlone = False, framingOutputs = 1, framingFullscreen = False}
    blamed <- assertJust "the blame of the choice's throw" =<< blamedOf (bordersPick choice framing) (`seq` ())
    blameSubject (blamedBy blamed) @?= ChoiceSubject BordersChoice name
    -- Its slot is its kind.
    blameSlot (blamedBy blamed) @?= Just (ChoiceSlot BordersChoice)
    location <- assertJust "the place of the blamed choice" (blameLocation (blamedBy blamed))
    assertEndsWith "the file of the blamed choice" "ConfigCodeTest.hs" (Text.unpack (locationFile location))
    locationLine location @?= line
    -- Positive control: a window alone never reaches the throw.
    assertNothing "the blame of a window alone" =<< blamedOf (bordersPick choice framing{framingAlone = True}) (`seq` ())

innermost :: Assertion
innermost = do
    let inner = valid (mkLayoutName "inner")
        turned = mirror (layout inner Tiles (\_ rect n -> thirdThrows rect n))
    blamed <- assertJust "the blame of the mirrored layout's throw" =<< blamedOf (arrange turned (tiling 0.5 1) (Rect 0 0 100 100) [1 .. 3 :: Int]) forceRects
    blameSubject (blamedBy blamed) @?= LayoutSubject inner
    -- The same nesting by hand: the outer code calls the inner, which throws.
    let innerCode = configCode callStack (\n -> if n > (2 :: Int) then error "too many" else n)
        outer = valid (mkLayoutName "outer")
        outerCode = configCode callStack (\n -> call (LayoutSubject inner) innerCode (\f -> f n) + 1)
    byHand <- assertJust "the blame of the nested call" =<< blamedOf (call (LayoutSubject outer) outerCode (\f -> f 3)) (`seq` ())
    blameSubject (blamedBy byHand) @?= LayoutSubject inner
    -- Positive control: a throw in the outer code alone blames the outer.
    let outerThrows = configCode callStack (\n -> if n > (0 :: Int) then error "outer" else call (LayoutSubject inner) innerCode (\f -> f n))
    alone <- assertJust "the blame of the outer throw" =<< blamedOf (call (LayoutSubject outer) outerThrows (\f -> f 1)) (`seq` ())
    blameSubject (blamedBy alone) @?= LayoutSubject outer

{- | A layout under a name that 'named' gives it: its throw blames the new
name, even inside a mirror, at the line the config made the layout on.
-}
renamedBlame :: Assertion
renamedBlame = do
    let (thirds, line) = madeAt (layout (valid (mkLayoutName "thirds")) Tiles (\_ rect n -> thirdThrows rect n))
        grid = valid (mkLayoutName "grid")
        screen = Rect 0 0 100 100
    blamed <- assertJust "the blame of the renamed layout's throw" =<< blamedOf (arrange (named grid thirds) (tiling 0.5 1) screen [1 .. 3 :: Int]) forceRects
    blameSubject (blamedBy blamed) @?= LayoutSubject grid
    fmap locationLine (blameLocation (blamedBy blamed)) @?= Just line
    -- A mirror made of the layout before the rename keeps the inner name, and the renamed mirror its new one.
    mirrored <- assertJust "the blame of the renamed mirror's throw" =<< blamedOf (arrange (named grid (mirror thirds)) (tiling 0.5 1) screen [1 .. 3 :: Int]) forceRects
    blameSubject (blamedBy mirrored) @?= LayoutSubject (valid (mkLayoutName "thirds"))

asynchronous :: Assertion
asynchronous = do
    let code = configCode callStack (\n -> if n > (0 :: Int) then throw ThreadKilled else n)
    result <- try (evaluate (call (LayoutSubject (valid (mkLayoutName "killed"))) code (\f -> f 1)))
    thrown <- assertLeft "the call that throws ThreadKilled" result
    -- It comes out as it went in: only the step budget's own exception is blamed.
    fromException thrown @?= Just ThreadKilled
    assertNothing "the blame of an asynchronous exception" (blame thrown)

stepTimeoutBlamed :: Assertion
stepTimeoutBlamed = do
    let stopped = StepTimeout 7
        inner = valid (mkLayoutName "inner")
        innerCode = configCode callStack (\n -> if n > (0 :: Int) then throw stopped else n)
        outerCode = configCode callStack (\n -> call (LayoutSubject inner) innerCode (\f -> f n))
    result <- try (evaluate (call (LayoutSubject (valid (mkLayoutName "outer"))) outerCode (\f -> f 1)))
    thrown <- assertLeft "the call that the step budget stops" result
    -- It reads as the step budget's own, blamed on the inner code.
    fmap (fmap (fmap blameSubject)) (timedOut thrown) @?= Just (stopped, Just (LayoutSubject inner))
    -- Positive control: as it came, it blames none.
    fmap (fmap (fmap blameSubject)) (timedOut (toException stopped)) @?= Just (stopped, Nothing)

subjects :: Assertion
subjects = do
    subjectText (LayoutSubject (valid (mkLayoutName "tall"))) @?= "the layout \"tall\""
    subjectText (ChoiceSubject BordersChoice (valid (mkChoiceName "smart"))) @?= "the borders choice \"smart\""
    subjectText (ChoiceSubject WarpChoice (valid (mkChoiceName "none"))) @?= "the pointer warp choice \"none\""
    -- Two kinds of choice with one name are two subjects.
    ChoiceSubject RatioEdgeChoice (valid (mkChoiceName "stay put")) == ChoiceSubject CountEdgeChoice (valid (mkChoiceName "stay put")) @?= False

{- | A tag on the second layout of the config's list, which throws for a
third window: its throw names that place on that tag. With the stand-in
in that slot, tall places the windows as at the first place, and a stand-in
in another slot leaves the layout in place.
-}
layoutSlots :: Assertion
layoutSlots = do
    let thirds = layout (valid (mkLayoutName "thirds")) Tiles (\_ rect n -> thirdThrows rect n)
        config = defaultConfig{configLayouts = tall :| [thirds]}
        tag = TagId{tagOutput = outputNamed "DP-1", tagName = tagNamed "1"}
        events = Event (Time 5) (OutputConnected (outputNamed "DP-1") (Rect 0 0 100 100)) : [Event (Time 5) (WindowOpened (window n) (plainProps "w")) | n <- [1 .. 3]]
        (model, _) = runUnlogged config emptyModel events
        second = acting config model (stepLayout stepWrapping Forward)
        slotOf :: Either SomeException () -> Maybe (Maybe Slot)
        slotOf thrown = fmap (blameSlot . blamedBy) (either (blame :: SomeException -> Maybe Blamed) (const Nothing) thrown)
    -- Positive control: the first layout, tall, places the three windows.
    assertDoesNotThrow_ "the commands at the first layout" (mapM_ evaluate (commands config model))
    thrown <- try (mapM_ evaluate (commands config second))
    slotOf thrown @?= Just (Just (LayoutSlot tag 1))
    commands (withStandIns [LayoutSlot tag 1] config) second @?= commands config model
    stillThrown <- try (mapM_ evaluate (commands (withStandIns [LayoutSlot tag 0] config) second))
    slotOf stillThrown @?= Just (Just (LayoutSlot tag 1))
    -- A layout run outside a tag's slot, as 'arrange' runs it, names none.
    outside <- assertJust "the blame of the layout run alone" =<< blamedOf (arrange thirds (tiling 0.5 1) (Rect 0 0 100 100) [1 .. 3 :: Int]) forceRects
    assertNothing "the slot of the layout run alone" (blameSlot (blamedBy outside))

{- | A config whose every choice is not the default's: each kind's stand-in
puts the default config's choice in its place, and leaves every other
choice as it is.
-}
choiceStandIns :: Assertion
choiceStandIns = do
    let other =
            defaultConfig
                { configArrival = (configArrival defaultConfig){arrivalPlace = atEnd}
                , configLanding = landAllViewed
                , configDeparture = focusRecent
                , configRefocus = refocusNearest
                , configConnection = (configConnection defaultConfig){connectionStart = outputStart (valid (mkChoiceName "last")) (NonEmpty.last . newOutputTags)}
                , configBorders = alwaysBorders
                , configFocusStyle = focusOnClick
                , configWarp = followOutputFocus
                , configOutputOrder = byLeftEdge
                , configViewOrder = byLastViewed
                }
        held = [PlaceChoice, LandingChoice, DepartureChoice, RefocusChoice, OutputStartChoice, BordersChoice, FocusStyleChoice, WarpChoice, OutputOrderChoice, ViewOrderChoice]
        names config =
            [ placeName (arrivalPlace (configArrival config))
            , landingName (configLanding config)
            , departureName (configDeparture config)
            , refocusName (configRefocus config)
            , outputStartName (connectionStart (configConnection config))
            , bordersName (configBorders config)
            , focusStyleName (configFocusStyle config)
            , warpName (configWarp config)
            , outputOrderName (configOutputOrder config)
            , viewOrderName (configViewOrder config)
            ]
    -- Positive control: no choice of the other config is the default's.
    and (zipWith (/=) (names other) (names defaultConfig)) @?= True
    for_ (zip3 [0 :: Int ..] held (names defaultConfig)) $ \(i, kind, stock) -> withDetail (show kind) $ do
        names (withStandIns [ChoiceSlot kind] other) @?= [if j == i then stock else name | (j, name) <- zip [0 ..] (names other)]
        fmap standInSubject (standInFor (ChoiceSlot kind)) @?= Just (ChoiceSubject kind stock)
    -- Stand-ins of several kinds all take their places, and none leaves a layout slot.
    names (withStandIns (map ChoiceSlot held) other) @?= names defaultConfig
    configStandIns (withStandIns (map ChoiceSlot held) other) @?= []
    -- A choice that a command takes has none.
    [kind | kind <- [minBound .. maxBound], null (standInFor (ChoiceSlot kind))] @?= [RatioEdgeChoice, CountEdgeChoice, MoveChoice, SteppingChoice, NearnessChoice]

-- | The name a blame gives a choice is the one it was made with, so no config may change it.
bordersNameIsNoField :: Assertion
bordersNameIsNoField = do
    -- Positive control: the public function reads the name.
    smartName @?= valid (mkChoiceName "smart")
    result <- try (evaluate smartNameField)
    TypeError said <- assertLeft "the choice's name read as a record field" result
    for_ ["No instance for", "\"bordersName\" WMonad.Core.Layout.Borders"] $ \fragment ->
        assertContains "the compile error of a record field" fragment said

rawFunctions :: Assertion
rawFunctions = do
    -- Positive control: the real config compiles under the rule.
    configHoldsNoRawFunctions @?= "no raw function"
    for_
        [ ("a record field", rawField, ["the field rawPick", "of the type RawPick"])
        , ("a record inside a Maybe", rawInside, ["the field rawPick", "of the type RawPick"])
        , ("a field without a name", rawPositional, ["a field without a name", "of the type Positional"])
        ]
        $ \(name, verdict, fragments) -> withDetail name $ do
            result <- try (evaluate (Text.length verdict))
            TypeError said <- assertLeft "the verdict on a raw function" result
            for_ ("The config holds a raw function in " : "Hold config code in ConfigCode through the constructors of a layout or a named choice" : fragments) $ \fragment ->
                assertContains "the compile error of a raw function" fragment said
