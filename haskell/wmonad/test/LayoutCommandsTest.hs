{-# LANGUAGE OverloadedStrings #-}

{- | The layout commands (#46): a tag's place in the config's layout list,
its master ratio and its master count, and the actions that change them.
-}
module LayoutCommandsTest (tests) where

import Control.Monad (foldM, when)
import Data.Either (fromRight)
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, listToMaybe)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, PropertyT, annotateShow, cover, discard, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Numeric.Natural (Natural)
import Test.Assert (assertElem, assertJust, assertLeft, assertNotElem, assertPredicate, assertRight, assertRight_, satisfying)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.Layout
import WMonad.Core.Layout.Commands
import WMonad.Core.Model
import WMonad.Core.Model.Base (Model (modelLayouts))
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "Layout.Commands"
        [ testProperty "a layout step lands where the stepping says, and changes nothing else" stepsFollowTheList
        , testProperty "wrapping layout steps visit each layout once, then come back" wrappingCycles
        , testProperty "the first layout is the list's first, and nothing else changes" firstIsFirst
        , testProperty "a tag that does not exist is refused, and one that exists is not" refusesMissing
        , testProperty "staying put, every ratio reached is the start plus whole steps" stayPutWholeSteps
        , testProperty "a clamp keeps the ratio inside its range" clampKeepsRange
        , testProperty "after a clamp, the step back returns to the ratio before it" clampReturns
        , testProperty "a master count step stays at 0 or above, in whole steps, and changes nothing else" mastersWholeSteps
        , testCase "0.6 stepped by 0.17 to the edge and back, under each edge choice" edgeChoices
        , testCase "one master stepped by 2, under each count edge choice" countChoices
        , testProperty "a count that clamps at zero is 0 or above and moves by whole steps above it" clampsAtZero
        , testCase "a step that moves nothing keeps the tag on the config's tiling" noMoveNoPin
        , testCase "an output tiles with the layout and tiling of its first viewed tag" firstViewedTiles
        , testCase "the actions change the focused output's first viewed tag" actionsOnShownTag
        , testCase "a place past the end of a shorter list reads as the first layout" pastTheEnd
        , testCase "a tag stepped back to where it started keeps no entry" noEntryLeft
        , testProperty "a ratio step changes the tag's ratio only, and no other tag" ratioOnlyHere
        , testProperty "only a tag that exists keeps what the layout commands set" onlyExistingTags
        , testCase "a tag that is gone and made again starts over" goneStartsOver
        ]

-- | What a layout command may change on a tag: its place and its tiling.
type Held :: Type
type Held = (Natural, Tiling)

heldOn :: TagId -> Model -> Held
heldOn tag model = (layoutPlaceOn tag model, tilingOn defaultTiling tag model)

-- | A list of this many layouts. Only its length matters to the model.
layoutsOf :: Int -> NonEmpty Layout
layoutsOf n = tall :| replicate (n - 1) full

-- | A generated model on whose tags some layout steps already moved the place.
genStepped :: NonEmpty Layout -> Gen Model
genStepped layouts = do
    model <- genModel
    moves <- Gen.list (Range.linear 0 8) ((,) <$> Gen.element (tagIds model <> [termTag]) <*> Gen.element [Forward, Backward])
    pure (foldl (\made (tag, direction) -> fromRight made (stepTagLayout stepWrapping direction layouts tag made)) model moves)

{- | Assert that only the tag's held state may differ, and nothing of the
windows, tags and outputs.
-}
othersUnchanged :: (HasCallStack) => TagId -> Model -> Model -> PropertyT IO ()
othersUnchanged tag before after = do
    observe after === observe before
    for_ (filter (/= tag) (tagIds before)) $ \other -> heldOn other after === heldOn other before
    for_ (outputIds before) $ \output -> viewedOn output after === viewedOn output before

stepsFollowTheList :: Property
stepsFollowTheList = property $ do
    n <- forAll (Gen.int (Range.linear 1 4))
    let layouts = layoutsOf n
        count = fromIntegral n :: Natural
    model <- forAll (genStepped layouts)
    (name, stepping) <- forAll (Gen.element [("wrapping", stepWrapping), ("stopping", stepStopping), ("non-empty", stepNonEmpty)] :: Gen (String, Stepping))
    direction <- forAll (Gen.enumBounded :: Gen Direction)
    cover 10 "a place other than the first" (any (\tag -> layoutPlaceOn tag model > 0) (tagIds model))
    for_ (tagIds model) $ \tag -> do
        annotateShow tag
        after <- assertRight "the model after the layout step" (stepTagLayout stepping direction layouts tag model)
        -- A place past the end of this list, as the generated models' longer list leaves, steps from the first.
        let at = if layoutPlaceOn tag model < count then layoutPlaceOn tag model else 0
            places = [0 .. count - 1]
            ahead = case direction of
                Forward -> filter (> at) places
                Backward -> reverse (filter (< at) places)
            around = case direction of
                Forward -> filter (< at) places
                Backward -> reverse (filter (> at) places)
            -- A step that the stepping refuses leaves the place as it was, even past the end.
            expected = fromMaybe (layoutPlaceOn tag model) $ case name of
                "stopping" -> listToMaybe ahead
                _ -> listToMaybe (ahead <> around)
        layoutPlaceOn tag after === expected
        tilingOn defaultTiling tag after === tilingOn defaultTiling tag model
        othersUnchanged tag model after

wrappingCycles :: Property
wrappingCycles = property $ do
    n <- forAll (Gen.int (Range.linear 1 5))
    let layouts = layoutsOf n
    direction <- forAll (Gen.enumBounded :: Gen Direction)
    let step model = valid (stepTagLayout stepWrapping direction layouts termTag model)
        visited = map (layoutPlaceOn termTag) (take (n + 1) (iterate step base))
    NonEmpty.sort (NonEmpty.fromList (take n visited)) === NonEmpty.fromList [0 .. fromIntegral n - 1]
    drop n visited === [0]

firstIsFirst :: Property
firstIsFirst = property $ do
    let layouts = layoutsOf 3
    model <- forAll (genStepped layouts)
    for_ (tagIds model) $ \tag -> do
        after <- assertRight "the model after the first layout" (firstTagLayout tag model)
        layoutPlaceOn tag after === 0
        tilingOn defaultTiling tag after === tilingOn defaultTiling tag model
        othersUnchanged tag model after

refusesMissing :: Property
refusesMissing = property $ do
    model <- forAll genModel
    tag <- forAll genTagId
    let ops =
            [ stepTagLayout stepWrapping Forward (layoutsOf 2) tag
            , firstTagLayout tag
            , resizeTagMaster stayPut 0.1 defaultTiling tag
            , addTagMasters countStaysPut 1 defaultTiling tag
            ]
    cover 5 "a tag that does not exist" (tag `notElem` tagIds model)
    cover 5 "a tag that exists" (tag `elem` tagIds model)
    for_ ops $ \op ->
        if tag `elem` tagIds model
            then assertRight_ "the model after a command on a tag that exists" (op model)
            else assertLeft "a command on a tag that does not exist" (op model) >>= (=== LayoutNoTag tag)

-- | A step size from 1/100 to 30/100.
genStep :: Gen Rational
genStep = (/ 100) . fromIntegral <$> Gen.int (Range.linear 1 30)

-- | Up to 30 steps, each forward or back.
genSigns :: Gen [Rational]
genSigns = Gen.list (Range.linear 0 30) (Gen.element [1, -1])

-- | The tag's ratio after each of the steps, from the config's tiling, under the edge choice.
ratiosAfter :: RatioEdge -> Tiling -> [Rational] -> [Rational]
ratiosAfter edge config bys = map (ratioValue . tilingRatio . tilingOn config termTag) (scanl stepOnce base bys)
  where
    stepOnce model by = valid (resizeTagMaster edge by config termTag model)

stayPutWholeSteps :: Property
stayPutWholeSteps = property $ do
    config <- forAll genTiling
    size <- forAll genStep
    signs <- forAll genSigns
    let ratios = ratiosAfter stayPut config (map (* size) signs)
        start = ratioValue (tilingRatio config)
    cover 10 "a step stayed put" (or [a == b | (a, b) <- zip ratios (drop 1 ratios)])
    for_ (zip3 ratios (drop 1 ratios) signs) $ \(before, after, sign) ->
        if before + sign * size > 0 && before + sign * size < 1
            then after === before + sign * size
            else after === before
    for_ ratios $ \ratio -> assertPredicate "a ratio reached" (satisfying "the start plus whole steps" (\r -> fromIntegral (round ((r - start) / size) :: Integer) * size == r - start)) ratio

-- | A range of ratios, the lower first.
genRange :: Gen RatioRange
genRange = Gen.mapMaybe (\(a, b) -> ratioRange (min' a b) (max' a b)) ((,) <$> genRatio <*> genRatio)
  where
    min' a b = if ratioValue a <= ratioValue b then a else b
    max' a b = if ratioValue a <= ratioValue b then b else a

clampKeepsRange :: Property
clampKeepsRange = property $ do
    config <- forAll genTiling
    range <- forAll genRange
    size <- forAll genStep
    signs <- forAll (Gen.nonEmpty (Range.linear 1 30) (Gen.element [1, -1]))
    for_ [clampWithin range, clampAndReturn range] $ \edge ->
        for_ (drop 1 (ratiosAfter edge config (map (* size) (NonEmpty.toList signs)))) $
            assertPredicate "a ratio after a step" (satisfying "a ratio inside the range" (\r -> r >= ratioValue (rangeLow range) && r <= ratioValue (rangeHigh range)))

clampReturns :: Property
clampReturns = property $ do
    config <- forAll genTiling
    range <- forAll genRange
    size <- forAll genStep
    signs <- forAll genSigns
    let ratios = ratiosAfter (clampAndReturn range) config (map (* size) signs)
        steps = zip3 ratios (drop 1 ratios) signs
        cut (before, after, sign) = after /= before + sign * size && after /= before
    cover 5 "a clamp cut a step short, and the next step went back" (or [cut s && sign' == negate sign | (s@(_, _, sign), (_, _, sign')) <- zip steps (drop 1 steps)])
    for_ (zip steps (drop 1 steps)) $ \(s@(before, _, sign), (_, back, sign')) ->
        when (cut s && sign' == negate sign && before >= ratioValue (rangeLow range) && before <= ratioValue (rangeHigh range)) $
            back === before

mastersWholeSteps :: Property
mastersWholeSteps = property $ do
    model <- forAll (genStepped (layoutsOf 2))
    tag <- case tagIds model of
        [] -> discard
        tags -> forAll (Gen.element tags)
    config <- forAll genTiling
    size <- forAll (Gen.int (Range.linear 1 3))
    signs <- forAll (Gen.list (Range.linear 0 12) (Gen.element [1, -1]))
    final <-
        foldM
            ( \made sign -> do
                after <- assertRight "the model after a master count step" (addTagMasters countStaysPut (sign * size) config tag made)
                let before = countValue (tilingMasters (tilingOn config tag made))
                    count = countValue (tilingMasters (tilingOn config tag after))
                if before + sign * size >= 0 then count === before + sign * size else count === before
                tilingRatio (tilingOn config tag after) === tilingRatio (tilingOn config tag made)
                layoutPlaceOn tag after === layoutPlaceOn tag made
                pure after
            )
            model
            signs
    othersUnchanged tag model final
    cover 5 "a step below 0 stayed" (any (< 0) signs)

-- | The model's tag after each step of 0.17 from 0.6, three forward and three back.
edgeChoices :: Assertion
edgeChoices = do
    low <- assertJust "the ratio 0.01" (masterRatio 0.01)
    high <- assertJust "the ratio 0.99" (masterRatio 0.99)
    range <- assertJust "the range from 0.01 to 0.99" (ratioRange low high)
    let config = tiling 0.6 1
        bys = replicate 3 0.17 <> replicate 3 (-0.17) :: [Rational]
    drop 1 (ratiosAfter stayPut config bys) @?= [0.77, 0.94, 0.94, 0.77, 0.6, 0.43]
    drop 1 (ratiosAfter (clampWithin range) config bys) @?= [0.77, 0.94, 0.99, 0.82, 0.65, 0.48]
    drop 1 (ratiosAfter (clampAndReturn range) config bys) @?= [0.77, 0.94, 0.99, 0.94, 0.77, 0.6]
    -- A step on toward the edge stays there, and the step back still returns.
    drop 1 (ratiosAfter (clampAndReturn range) config [0.17, 0.17, 0.17, 0.17, -0.17]) @?= [0.77, 0.94, 0.99, 0.99, 0.94]
    -- A step back under a narrower range brings the kept ratio inside that range.
    narrowHigh <- assertJust "the ratio 0.9" (masterRatio 0.9)
    narrow <- assertJust "the range from 0.01 to 0.9" (ratioRange low narrowHigh)
    atEdge <- assertRight "term at the edge" (foldM (\made by -> resizeTagMaster (clampAndReturn range) by config termTag made) base [0.17, 0.17, 0.17])
    backNarrow <- assertRight "term stepped back under the narrower range" (resizeTagMaster (clampAndReturn narrow) (-0.17) config termTag atEdge)
    ratioValue (tilingRatio (tilingOn config termTag backNarrow)) @?= 0.9

noMoveNoPin :: Assertion
noMoveNoPin = do
    stuck <- assertRight "the model after a step past the edge" (resizeTagMaster stayPut 0.1 (tiling 0.95 0) termTag base)
    none <- assertRight "the model after a step below no masters" (addTagMasters countStaysPut (-1) (tiling 0.95 0) termTag stuck)
    tilingOn (tiling 0.5 2) termTag none @?= tiling 0.5 2
    -- Positive control: a step that moves sets the tag's own ratio, which a new config does not change.
    moved <- assertRight "the model after a step that moves" (resizeTagMaster stayPut (-0.1) (tiling 0.95 0) termTag none)
    tilingOn (tiling 0.5 2) termTag moved @?= Tiling (tilingRatio (tiling 0.85 0)) (tilingMasters (tiling 0.5 2))

-- | Where the commands place each window on the fixed model's output.
placed :: Config -> Model -> [(WindowId, Rect)]
placed config model = [(w, rect) | SetGeometry w rect <- commands config model]

firstViewedTiles :: Assertion
firstViewedTiles = do
    let layouts = tall :| [full]
        config = defaultConfig{configLayouts = layouts}
    twoTags <- assertRight "the model with window 2 on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    shown <- assertRight "the model showing term and www" (viewToggle testHiding wwwTag twoTags)
    -- www stacks, term tiles with 0.5 for its master.
    wwwFull <- assertRight "www on its second layout" (stepTagLayout stepWrapping Forward layouts wwwTag shown)
    termHalf <- assertRight "term at half the screen" (resizeTagMaster stayPut (-0.16) (configTiling config) termTag wwwFull)
    viewedIn byShownOrder left termHalf @?= [termTag, wwwTag]
    placed config termHalf @?= [(window 1, Rect 0 0 960 1080), (window 2, Rect 960 0 960 1080)]
    -- With www first, the output stacks both windows and has the default ratio for none.
    viewedIn byLastViewed left termHalf @?= [wwwTag, termTag]
    placed config{configViewOrder = byLastViewed} termHalf @?= [(window 2, screen), (window 1, screen)]
    -- The first viewed tag's layout decides whether one window goes on top: www stacks, and term tiles.
    -- The one on top is the output's focused window, the focus of term, which the output points at.
    [w | Raise w <- commands config{configViewOrder = byLastViewed} termHalf] @?= [window 1]
    [w | Raise w <- commands config termHalf] @?= []
    onWww <- assertRight "the model after window 2 takes the output's focus" (focusShown byLastViewed (window 2) termHalf)
    [w | Raise w <- commands config{configViewOrder = byLastViewed} onWww] @?= [window 2]

actionsOnShownTag :: Assertion
actionsOnShownTag = do
    let config = defaultConfig{configLayouts = tall :| [full], configTiling = tiling 0.6 1}
        after = acting config base (stepLayout stepWrapping Forward *> shrinkMaster stayPut 0.1 *> addMasters countStaysPut 2)
    heldOn' config termTag after @?= (1, tiling 0.5 3)
    heldOn' config wwwTag after @?= (0, tiling 0.6 1)
    heldOn' config termTag (acting config after (firstLayout *> expandMaster stayPut 0.2 *> addMasters countStaysPut (-1))) @?= (0, tiling 0.7 2)
    -- With www shown too and viewed last, the last-viewed order makes www the first viewed tag.
    shown <- assertRight "the model showing term and www" (viewToggle testHiding wwwTag base)
    let lastFirst = config{configViewOrder = byLastViewed}
        onWww = acting lastFirst shown (stepLayout stepWrapping Forward *> addMasters countStaysPut 1)
    (heldOn' lastFirst wwwTag onWww, heldOn' lastFirst termTag onWww) @?= ((1, tiling 0.6 2), (0, tiling 0.6 1))
  where
    heldOn' config tag model = (layoutPlaceOn tag model, tilingOn (configTiling config) tag model)

pastTheEnd :: Assertion
pastTheEnd = do
    let three = tall :| [mirror tall, full]
    second <- assertRight "term on its second layout" (stepTagLayout stepWrapping Forward three termTag base)
    third <- assertRight "term on its third layout" (stepTagLayout stepWrapping Forward three termTag second)
    layoutPlaceOn termTag third @?= 2
    activeName screen (layoutOn three termTag third) @?= activeName screen full
    activeName screen (layoutOn (full :| [tall]) termTag third) @?= activeName screen full
    activeName screen (layoutOn (tall :| [full]) termTag third) @?= activeName screen tall
    -- A step from a place past the end starts from the first layout.
    stepped <- assertRight "term stepped in the shorter list" (stepTagLayout stepWrapping Forward (tall :| [full]) termTag third)
    layoutPlaceOn termTag stepped @?= 1
    -- Positive control: inside the shorter list the place still counts.
    activeName screen (layoutOn (tall :| [mirror tall]) termTag second) @?= activeName screen (mirror tall)

noEntryLeft :: Assertion
noEntryLeft = do
    let two = tall :| [full]
    stepped <- assertRight "term on its second layout" (stepTagLayout stepWrapping Forward two termTag base)
    Map.keys (modelLayouts stepped) @?= [termTag]
    -- A step of nothing sets nothing.
    still <- assertRight "term after steps of nothing" (addTagMasters countStaysPut 0 defaultTiling termTag base >>= resizeTagMaster stayPut 0 defaultTiling termTag)
    Map.keys (modelLayouts still) @?= []
    back <- assertRight "term back on its first layout" (stepTagLayout stepWrapping Forward two termTag stepped)
    Map.keys (modelLayouts back) @?= []
    grown <- assertRight "term with one more master" (addTagMasters countStaysPut 1 defaultTiling termTag back)
    shrunk <- assertRight "term with its master back" (addTagMasters countStaysPut (-1) defaultTiling termTag grown)
    -- The count is the config's value again, but a command set it, so the tag keeps it as its own.
    Map.keys (modelLayouts shrunk) @?= [termTag]

ratioOnlyHere :: Property
ratioOnlyHere = property $ do
    model <- forAll genModel
    config <- forAll genTiling
    by <- forAll ((* 0.05) . fromIntegral <$> Gen.int (Range.linear (-6) 6))
    for_ (tagIds model) $ \tag -> do
        after <- assertRight "the model after a ratio step" (resizeTagMaster stayPut by config tag model)
        tilingMasters (tilingOn config tag after) === tilingMasters (tilingOn config tag model)
        layoutPlaceOn tag after === layoutPlaceOn tag model
        othersUnchanged tag model after

onlyExistingTags :: Property
onlyExistingTags = property $ do
    model <- forAll genModel
    cover 10 "a tag keeps something a command set" (not (Map.null (modelLayouts model)))
    for_ (Map.keys (modelLayouts model)) $ assertElem "the tags that exist" `flip` tagIds model

goneStartsOver :: Assertion
goneStartsOver = do
    shown <- assertRight "the model showing ghost" (viewTag ghostTag base)
    stepped <- assertRight "ghost on its second layout" (stepTagLayout stepWrapping Forward testLayouts ghostTag shown)
    layoutPlaceOn ghostTag stepped @?= 1
    away <- assertRight "the model showing term again" (viewTag termTag stepped)
    assertNotElem "the tags after ghost is no longer shown" ghostTag (tagIds away)
    Map.keys (modelLayouts away) @?= []
    back <- assertRight "the model showing ghost again" (viewTag ghostTag away)
    layoutPlaceOn ghostTag back @?= 0
    -- A tag that only a window kept, and that the window leaves, is gone too.
    onGhost <- assertRight "window 1 on ghost too" (toggleTag defaultArrival focusNeighbor byShownOrder ghostTag (window 1) base)
    ghostStepped <- assertRight "ghost on its second layout" (stepTagLayout stepWrapping Forward testLayouts ghostTag onGhost)
    offGhost <- assertRight "window 1 off ghost" (toggleTag defaultArrival focusNeighbor byShownOrder ghostTag (window 1) ghostStepped)
    assertNotElem "the tags after window 1 leaves ghost" ghostTag (tagIds offGhost)
    Map.keys (modelLayouts offGhost) @?= []
    -- And so is one whose only window closes.
    moved <- assertRight "window 1 on ghost alone" (moveToTag defaultArrival focusNeighbor byShownOrder ghostTag (window 1) base)
    closed <- assertRight "ghost on its second layout" (stepTagLayout stepWrapping Forward testLayouts ghostTag moved)
    Map.keys (modelLayouts (removeWindow focusNeighbor byShownOrder (window 1) closed)) @?= []
    -- Positive control: a spec tag that is no longer shown still exists, and keeps its layout.
    termStepped <- assertRight "term on its second layout" (stepTagLayout stepWrapping Forward testLayouts termTag base)
    leftTerm <- assertRight "the model showing www" (viewTag wwwTag termStepped)
    layoutPlaceOn termTag leftTerm @?= 1

-- | The count of term after each step from one master.
countsAfter :: CountEdge -> [Int] -> [Int]
countsAfter edge bys = map (countValue . tilingMasters . tilingOn (tiling 0.5 1) termTag) (scanl (\made by -> valid (addTagMasters edge by (tiling 0.5 1) termTag made)) base bys)

countChoices :: Assertion
countChoices = do
    drop 1 (countsAfter countStaysPut [-2, 2, -2]) @?= [1, 3, 1]
    drop 1 (countsAfter countClampsAtZero [-2, 2, -2]) @?= [0, 2, 0]

clampsAtZero :: Property
clampsAtZero = property $ do
    bys <- forAll (Gen.list (Range.linear 0 20) (Gen.int (Range.linear (-3) 3)))
    let counts = countsAfter countClampsAtZero bys
    for_ (zip3 counts (drop 1 counts) bys) $ \(before, after, by) -> after === max 0 (before + by)
