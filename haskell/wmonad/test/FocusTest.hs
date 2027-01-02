{-# LANGUAGE OverloadedStrings #-}

{- | Directional focus (#47): which window each 'Nearness' picks from a
rectangle, and the action that moves the focus between the windows and
the outputs.
-}
module FocusTest (tests) where

import Control.Monad (foldM)
import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (isJust)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, annotateShow, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertElem, assertJust, assertNothing, assertRight)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.Act (Acted (actedModel, actedResult), runAct)
import WMonad.Core.ChoiceName
import WMonad.Core.Focus hiding (nearness)
import WMonad.Core.Layout
import WMonad.Core.Log (Filter (Filter), Level (Warn), Threshold (Through))
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Stacking (Layers (layersTop))
import WMonad.Core.View (toggleView)
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "Focus"
        [ testGroup
            "nearness"
            [ testCase "each nearness picks its window on a fixed grid, and none past the edge" fixedGrid
            , testCase "side picks the lower half going left and the upper going right, so a split goes round" splitCycles
            , testCase "center holds one edge of each quarter, and breaks ties toward it, then by the order" centerEdges
            , testProperty "a pick is always ahead in the heading" pickIsAhead
            , testProperty "the line pick crosses the line through the middle" lineCrosses
            , testCase "the library's nearness choices are named by the name rule" nearnessNames
            ]
        , testGroup
            "the action"
            [ testCase "the focus moves within an output and on to the next output" movesAcross
            , testCase "with no window focused, the focus steps to the output in the heading" emptyStepsOutputs
            , testCase "in a layout that stacks, only the top window can take the focus" stacksShowTop
            , testCase "with nothing ahead, nothing changes" nothingAhead
            , testProperty "the action changes no window's tags and no tag's windows" keepsWindows
            , testCase "from a window only the second shown tag holds, the focus moves, and the output points where it lands" fromSecondTag
            , testCase "a focus step goes through the windows the output shows, across its tags" stepsAcross
            , testCase "a view toggle hands the focus to the window under where it was" toggleHandsOver
            , testCase "a step from a focus behind an empty pointed tag starts from that focus" fromEmptyPointed
            ]
        ]

-- Nearness ---------------------------------------------------------------

{- | Four windows: @a@ on the top left, @b@ and @c@ stacked on the top
right, and @d@ across the bottom.
-}
grid :: [(Char, Rect)]
grid = [('a', Rect 0 0 100 100), ('b', Rect 100 0 100 50), ('c', Rect 100 50 100 50), ('d', Rect 0 100 200 100)]

-- | What a nearness picks from one window of a list, with the others before and after it.
pickIn :: [(Char, Rect)] -> Nearness -> Heading -> Char -> Maybe Char
pickIn windows nearness heading from = do
    rect <- lookup from windows
    let (before, after) = drop 1 <$> break ((== from) . fst) windows
    nearestToward nearness heading rect before after

-- | What a nearness picks from one window of the grid.
pickFrom :: Nearness -> Heading -> Char -> Maybe Char
pickFrom = pickIn grid

fixedGrid :: Assertion
fixedGrid = do
    -- The line through a's middle runs along the edge between b and c. It meets both, and b comes first.
    pickFrom byLine Rightward 'a' @?= Just 'b'
    -- b and c are as near as each other and as near to the upper edge of the quarter ahead, and b comes first.
    pickFrom byCenter Rightward 'a' @?= Just 'b'
    -- Going right, the middle of a's edge counts one pixel up, which is b's.
    pickFrom bySide Rightward 'a' @?= Just 'b'
    for_ [byLine, byCenter, bySide] $ \nearness -> do
        pickFrom nearness Leftward 'b' @?= Just 'a'
        pickFrom nearness Upward 'c' @?= Just 'b'
        pickFrom nearness Downward 'a' @?= Just 'd'
        -- Nothing lies past the edges, and a nearness does not go on from the other edge.
        assertNothing "the pick rightward from b" (pickFrom nearness Rightward 'b')
        assertNothing "the pick upward from a" (pickFrom nearness Upward 'a')
        assertNothing "the pick downward from d" (pickFrom nearness Downward 'd')
    -- Up from d, the line through its middle runs along the edge between a and c: both are as near, and a comes first.
    pickFrom byLine Upward 'd' @?= Just 'a'
    -- c's middle is nearer to d's than a's is.
    pickFrom byCenter Upward 'd' @?= Just 'c'

{- | Two panes on the sides, and the middle split into a top and a bottom
half: going left, left, right, right from the right pane goes round
clockwise. Turned a quarter, the same holds for up and down.
-}
splitCycles :: Assertion
splitCycles = do
    let across = [('l', Rect 0 0 100 200), ('t', Rect 100 0 100 100), ('b', Rect 100 100 100 100), ('r', Rect 200 0 100 200)]
        side = pickIn across bySide
    -- Going left, the lower half; going right, the upper.
    (side Leftward 'r', side Leftward 'b', side Rightward 'l', side Rightward 't') @?= (Just 'b', Just 'l', Just 't', Just 'r')
    let upright = [('t', Rect 0 0 200 100), ('l', Rect 0 100 100 100), ('r', Rect 100 100 100 100), ('b', Rect 0 200 200 100)]
        side' = pickIn upright bySide
    -- Going down, the right half; going up, the left.
    (side' Downward 't', side' Downward 'r', side' Upward 'b', side' Upward 'l') @?= (Just 'r', Just 'b', Just 'l', Just 't')
    -- A window that overlaps the focused one but reaches past its far edge counts for side, and not for line.
    let overlapping = [('o', Rect 0 0 100 100), ('p', Rect 50 0 100 100)]
    pickIn overlapping bySide Rightward 'o' @?= Just 'p'
    assertNothing "the line's pick of an overlapping window" (pickIn overlapping byLine Rightward 'o')

{- | From a 10-pixel square at the origin, whose middle is (5, 5), to
windows whose middles lie on the edges of the quarters ahead, or tie.
-}
centerEdges :: Assertion
centerEdges = do
    let square = ('o', Rect 0 0 10 10)
        center windows = pickIn (square : windows) byCenter
    -- A middle up and to the right, on the edge between the right and the upper quarter, counts for both.
    center [('u', Rect 10 (-10) 10 10)] Rightward 'o' @?= Just 'u'
    center [('u', Rect 10 (-10) 10 10)] Upward 'o' @?= Just 'u'
    -- Down and to the right, it counts for neither, as in Navigation2D.
    assertNothing "the pick rightward of a middle down and right" (center [('d', Rect 10 10 10 10)] Rightward 'o')
    assertNothing "the pick downward of a middle down and right" (center [('d', Rect 10 10 10 10)] Downward 'o')
    -- Two as near: going right, the one nearer the upper edge, even when it comes later.
    center [('h', Rect 20 5 10 10), ('g', Rect 20 (-5) 10 10)] Rightward 'o' @?= Just 'g'
    -- Two in the same place: the first going right, the last going left.
    center [('x', Rect 20 0 10 10), ('y', Rect 20 0 10 10)] Rightward 'o' @?= Just 'x'
    center [('x', Rect (-20) 0 10 10), ('y', Rect (-20) 0 10 10)] Leftward 'o' @?= Just 'y'
    -- Windows that share the focused one's middle come next in the order going right, and back going left.
    let stacked = [('p', Rect 0 0 10 10), ('q', Rect 0 0 10 10), ('s', Rect 30 0 10 10)]
    pickIn stacked byCenter Rightward 'p' @?= Just 'q'
    pickIn stacked byCenter Rightward 'q' @?= Just 's'
    pickIn stacked byCenter Leftward 'q' @?= Just 'p'

-- | A rectangle's near and far edges in a heading, so that further ahead is larger.
edges :: Heading -> Rect -> (Int, Int)
edges heading Rect{rectX, rectY, rectWidth, rectHeight} = case heading of
    Rightward -> (rectX, rectX + rectWidth)
    Leftward -> (negate (rectX + rectWidth), negate rectX)
    Downward -> (rectY, rectY + rectHeight)
    Upward -> (negate (rectY + rectHeight), negate rectY)

{- | Rectangles to move between: the tiles of a generated layout on a
screen, or, now and then, any rectangles, and one of them to move from.
-}
genTiles :: Gen (Rect, [(Int, Rect)], [(Int, Rect)])
genTiles = do
    rects <-
        Gen.frequency
            [ (3, map snd <$> (arrange <$> genLayout <*> genTiling <*> genRect <*> (enumFromTo 1 <$> Gen.int (Range.linear 1 8))))
            , (1, Gen.list (Range.linear 1 8) genRect)
            ]
    at <- Gen.int (Range.linear 0 (length rects - 1))
    case splitAt at (zip [0 :: Int ..] rects) of
        (before, (_, from) : after) -> pure (from, before, after)
        (_, []) -> Gen.discard

pickIsAhead :: Property
pickIsAhead = property $ do
    (from, before, after) <- forAll genTiles
    heading <- forAll Gen.enumBounded
    let numbered = before <> after
        (fromNear, fromFar) = edges heading from
        -- A middle in whole pixels, rounded toward the top left, as the strategies count it.
        middleOf' r = (rectX r + div (rectWidth r) 2, rectY r + div (rectHeight r) 2)
        middleAlong r =
            let (x, y) = middleOf' r
             in case heading of
                    Rightward -> x
                    Leftward -> negate x
                    Downward -> y
                    Upward -> negate y
    -- Line picks only a window wholly past the focused one's far edge.
    for_ (nearestToward byLine heading from before after) $ \n -> do
        picked <- assertJust "the line's pick" (lookup n numbered)
        H.diff (fst (edges heading picked)) (>=) fromFar
    -- Side picks a window that reaches past the focused one's far edge.
    for_ (nearestToward bySide heading from before after) $ \n -> do
        picked <- assertJust "the side's pick" (lookup n numbered)
        H.diff (snd (edges heading picked)) (>) fromFar
    -- Center picks a window whose middle is past the focused one's, or is the same.
    for_ (nearestToward byCenter heading from before after) $ \n -> do
        picked <- assertJust "the center's pick" (lookup n numbered)
        annotateShow (fromNear, picked)
        if middleOf' picked == middleOf' from then pure () else H.diff (middleAlong picked) (>) (middleAlong from)
    -- Measured at 16% over 10000 cases: a floor of 3 misses a run of 100 about once in 187000 runs.
    cover 3 "line picks a window" (isJust (nearestToward byLine heading from before after))

lineCrosses :: Property
lineCrosses = property $ do
    (from, before, after) <- forAll genTiles
    heading <- forAll Gen.enumBounded
    let numbered = before <> after
        across rect = case heading of
            Rightward -> (rectY rect, rectHeight rect)
            Leftward -> (rectY rect, rectHeight rect)
            Downward -> (rectX rect, rectWidth rect)
            Upward -> (rectX rect, rectWidth rect)
        (lo, size) = across from
        middle = lo + div size 2
    for_ (nearestToward byLine heading from before after) $ \n -> do
        picked <- assertJust "the picked rectangle" (lookup n numbered)
        let (pickedLo, pickedSize) = across picked
        -- The middle of the focused window, in whole pixels, lies in the picked one's range, edges included.
        H.diff pickedLo (<=) middle
        H.diff middle (<=) (pickedLo + pickedSize)

nearnessNames :: Assertion
nearnessNames = for_ [byLine, byCenter, bySide] $ \nearness ->
    mkChoiceName (choiceNameText (nearnessName nearness)) @?= Right (nearnessName nearness)

-- The action -------------------------------------------------------------

-- | The config of the action's tests: the tall layout first, then full, with half the width for one master.
config :: Config
config = defaultConfig{configLayouts = tall :| [full], configTiling = tiling 0.5 1}

{- | Windows 1, 2 and 3 on the left output's @term@, in that order, so that
1 is the master and 2 and 3 stack on the right half; window 4 alone on
the right output. The focus is on window 1 and on the left output.
-}
fourWindows :: Model
fourWindows =
    valid (focusWindow termTag (window 1) (valid (foldM (\model (n, tag) -> insertWindow (Arrival atEnd True) (window n) (plainProps "w") tag model) twoEmptyOutputs [(1, termTag), (2, termTag), (3, termTag), (4, TagId right term)])))

-- | The focused output, and its focused window.
focusNow :: Model -> Maybe (OutputId, WindowId)
focusNow model = do
    output <- focusedOutput model
    w <- outputFocus (configViewOrder defaultConfig) output model
    pure (output, w)

movesAcross :: Assertion
movesAcross = do
    let four = fourWindows
    -- Positive control: the layout puts the windows where the picks below assume.
    [(w, frameRect frame) | (w, frame) <- shownFrames (shownOn config four left screen)]
        @?= [(window 1, Rect 0 0 960 1080), (window 2, Rect 960 0 960 540), (window 3, Rect 960 540 960 540)]
    focusNow four @?= Just (left, window 1)
    let go nearness heading model = acting config model (focusToward nearness heading)
    -- The line through window 1's middle runs along the edge between 2 and 3: it meets both, and 2 comes first.
    focusNow (go byLine Rightward four) @?= Just (left, window 2)
    focusNow (go bySide Rightward four) @?= Just (left, window 2)
    onThreeTiled <- assertRight "the model with window 3 focused" (focusWindow termTag (window 3) four)
    focusNow (go byLine Upward onThreeTiled) @?= Just (left, window 2)
    onTwo <- assertRight "the model with window 2 focused" (focusWindow termTag (window 2) four)
    -- From the right column, the next window to the right is on the right output, which takes the focus.
    focusNow (go byLine Rightward onTwo) @?= Just (right, window 4)
    -- And back: from window 4, the line through its middle meets 1, 2 and 3; 2 and 3 are as near, and 2 comes first.
    focusNow (go byLine Leftward (go byLine Rightward onTwo)) @?= Just (left, window 2)
    -- Side going left counts the middle one pixel down, which is 3's.
    focusNow (go bySide Leftward (go byLine Rightward onTwo)) @?= Just (left, window 3)
    focusNow (go byLine Downward onTwo) @?= Just (left, window 3)

emptyStepsOutputs :: Assertion
emptyStepsOutputs = do
    focusedOutput twoEmptyOutputs @?= Just left
    focusedOutput (acting config twoEmptyOutputs (focusToward byLine Rightward)) @?= Just right
    -- Nothing lies left of the left output.
    focusedOutput (acting config twoEmptyOutputs (focusToward byLine Leftward)) @?= Just left
    -- With a window on the right output but none focused on the left, the step still goes to the output.
    withFour <- assertRight "the model with window 4 on the right" (insertWindow defaultArrival (window 4) (plainProps "w") (TagId right term) twoEmptyOutputs)
    focusNow (acting config withFour (focusToward bySide Rightward)) @?= Just (right, window 4)
    -- An output in the same place as the focused one is not ahead of it, so the step passes over it.
    let mirrored = unlogged (connectOutput defaultConnection (term :| []) (outputNamed "mirror") screen twoEmptyOutputs)
    focusedOutput (acting config mirrored (focusToward byLine Rightward)) @?= Just right

stacksShowTop :: Assertion
stacksShowTop = do
    let four = fourWindows
    let stacking = config{configLayouts = full :| [tall]}
        onFour = acting stacking four (focusToward byLine Rightward)
    -- Full stacks the left output's windows, and window 1, its focus, is on top.
    layersTop (shownLayers (shownOn stacking four left screen)) @?= Just (window 1)
    focusNow onFour @?= Just (right, window 4)
    -- Back left, only the top window can take the focus, whatever the order.
    focusNow (acting stacking onFour (focusToward byCenter Leftward)) @?= Just (left, window 1)
    onThree <- assertRight "the model with window 3 on top" (focusWindow termTag (window 3) four)
    focusNow (acting stacking (acting stacking onThree (focusToward byLine Rightward)) (focusToward byLine Leftward)) @?= Just (left, window 3)
    -- Pointing at the empty ghost beside term, the left output's focus is term's, window 3, which stays on top.
    ghostAndTerm <- ghostBesideTerm onThree
    visibleOn left ghostAndTerm @?= [window 1, window 2, window 3]
    layersTop (shownLayers (shownOn stacking ghostAndTerm left screen)) @?= Just (window 3)
    [w | Raise w <- commands stacking ghostAndTerm] @?= [window 3, window 4]
    -- In a layout that tiles, no window goes on top.
    assertNothing "the window on top of an output that tiles" (layersTop (shownLayers (shownOn config ghostAndTerm left screen)))

nothingAhead :: Assertion
nothingAhead = do
    let four = fourWindows
    onFour <- assertRight "the model with the right output focused" (focusOutput right four)
    focusNow onFour @?= Just (right, window 4)
    for_ [byLine, byCenter, bySide] $ \nearness ->
        for_ [Rightward, Upward, Downward] $ \heading -> do
            let after = acting config onFour (focusToward nearness heading)
            focusNow after @?= focusNow onFour
            observe after @?= observe onFour

{- | The left output shows @term@, with window 1, and then @www@, with
window 2, so the tall layout puts window 1 on the left and window 2 on
the right.
-}
twoShown :: Model
twoShown = valid (insertWindow defaultArrival (window 2) (plainProps "w") wwwTag (valid (viewToggle testHiding wwwTag (valid (insertWindow defaultArrival (window 1) (plainProps "w") termTag twoEmptyOutputs)))))

fromSecondTag :: Assertion
fromSecondTag = do
    onTwo <- assertRight "the model with the focus on window 2" (focusShown byShownOrder (window 2) twoShown)
    pointing onTwo @?= (Just wwwTag, Just (window 2))
    -- Positive control: term's own focus is window 1, which is not where the step starts.
    focusOn termTag onTwo @?= Just (window 1)
    let leftOfTwo = acting config onTwo (focusToward byLine Leftward)
    pointing leftOfTwo @?= (Just termTag, Just (window 1))
    -- Nothing lies left of window 1, so a step from it changes nothing.
    pointing (acting config leftOfTwo (focusToward byLine Leftward)) @?= (Just termTag, Just (window 1))

stepsAcross :: Assertion
stepsAcross = do
    pointing twoShown @?= (Just termTag, Just (window 1))
    let forward = acting config twoShown (focusBeside stepWrapping Forward)
    pointing forward @?= (Just wwwTag, Just (window 2))
    pointing (acting config forward (focusBeside stepWrapping Forward)) @?= (Just termTag, Just (window 1))
    -- A stopping step from the last shown window stays.
    pointing (acting config forward (focusBeside stepStopping Forward)) @?= (Just wwwTag, Just (window 2))

-- | With the focus on window 1 of term, term leaves, and window 2 fills the screen.
toggleHandsOver :: Assertion
toggleHandsOver = do
    let toggled = runAct config (Filter (Through Warn) []) twoShown (toggleView termTag)
    actedResult toggled @?= Right ()
    pointing (actedModel toggled) @?= (Just wwwTag, Just (window 2))
    -- The last view stays, and the refusal says so.
    actedResult (runAct config (Filter (Through Warn) []) (actedModel toggled) (toggleView wwwTag)) @?= Left (ViewToggleLastView wwwTag)

{- | The left output points at the empty @ghost@ tag and shows @term@
beside it, so its focus is @term@'s, found through the shown tags, and
a step starts from that focus.
-}
fromEmptyPointed :: Assertion
fromEmptyPointed = do
    onThree <- assertRight "the model with window 3 focused" (focusWindow termTag (window 3) fourWindows)
    -- Positive control: the output points at the empty ghost, and its
    -- focus is window 3, found through the shown tags.
    ghostAndTerm <- ghostBesideTerm onThree
    focusNow ghostAndTerm @?= Just (left, window 3)
    -- From window 3 the step left lands on window 1 on the same output.
    -- A step that found no focus would fall back to the output to the
    -- left, and there is none, so the focus would not move.
    focusNow (acting config ghostAndTerm (focusToward byLine Leftward)) @?= Just (left, window 1)

{- | @onThree@ with the left output pointed at the empty @ghost@ tag and
showing @term@ beside it: the output's focus stays @term@'s, window 3.
-}
ghostBesideTerm :: (HasCallStack) => Model -> IO Model
ghostBesideTerm onThree = do
    onGhost <- assertRight "the model with the left output on ghost" (viewTag ghostTag onThree)
    ghostAndTerm <- assertRight "the model that shows term beside ghost" (viewToggle testHiding termTag onGhost)
    pointing ghostAndTerm @?= (Just ghostTag, Just (window 3))
    pure ghostAndTerm

keepsWindows :: Property
keepsWindows = property $ do
    -- Generated models seldom have a window to move to, so most start from the four windows on two outputs.
    model <- forAll (Gen.frequency [(1, genModel), (3, foldl applyOp fourWindows <$> Gen.list (Range.linear 0 6) (genOpOn fourWindows))])
    heading <- forAll Gen.enumBounded
    nearness <- forAll (Gen.element [byLine, byCenter, bySide])
    let after = acting defaultConfig model (focusToward nearness heading)
    cover 5 "the focus moves" (focusNow after /= focusNow model)
    observe after === observe model
    for_ (focusedOutput after) $ \output -> assertElem "the outputs" output (outputIds model)
    -- A focus that moved lands on a window that some output shows.
    let shownAnywhere = [(output, w) | output <- outputIds model, Just rect <- [rectOf output model], (w, _) <- shownFrames (shownOn defaultConfig model output rect)]
    if focusNow after == focusNow model then pure () else for_ (focusNow after) (assertElem "the windows the outputs show" `flip` shownAnywhere)
