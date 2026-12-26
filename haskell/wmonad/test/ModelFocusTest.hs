{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's focus operations: giving a window a tag's focus, and the window one step from it.
module ModelFocusTest (tests) where

import Data.Foldable (for_)
import Data.List (elemIndex)
import Data.Maybe (fromMaybe, listToMaybe)
import Hedgehog (Property, annotateShow, cover, forAll, property, (===))
import Test.Assert (assertJust, assertLeft, assertMatch, assertNothing, assertRight, matching)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "focus"
        [ testProperty "a window that takes a tag's focus has it, and nothing else changes" focusTakesTheTag
        , testProperty "the focus goes only to a window on the tag" focusRefuses
        , testProperty "a step from the focus follows the tag's order as each stepping says" stepsFollowTheOrder
        , testProperty "wrapping steps forward visit each of the tag's windows once, then come back" wrappingCycles
        , testCase "three windows: a step wraps or stops at the end, and one window has nowhere to step" threeWindows
        ]

-- | The windows on each of the model's tags, with the tag.
tagWindowsOf :: Model -> [(TagId, [WindowId])]
tagWindowsOf model = [(tag, fromMaybe [] (windowsOn tag model)) | tag <- tagIds model]

focusTakesTheTag :: Property
focusTakesTheTag = property $ do
    model <- forAll genModel
    cover 10 "a tag has two or more windows" (any ((>= 2) . length . snd) (tagWindowsOf model))
    for_ [(tag, w) | (tag, ws) <- tagWindowsOf model, w <- ws] $ \(tag, w) -> do
        annotateShow (tag, w)
        after <- assertRight "the model after the window takes the tag's focus" (focusWindow tag w model)
        focusOn tag after === Just w
        windowsOn tag after === windowsOn tag model
        for_ (filter (/= tag) (tagIds model)) $ \other -> focusOn other after === focusOn other model
        for_ (windowIds model) $ \x -> tagsOf x after === tagsOf x model
        focusedOutput after === focusedOutput model
        for_ (outputIds model) $ \output -> viewedOn output after === viewedOn output model

focusRefuses :: Property
focusRefuses = property $ do
    model <- forAll genModel
    tag <- forAll genTagId
    w <- forAll genWindowId
    cover 5 "a tag that does not exist" (null (windowsOn tag model))
    cover 5 "a window not on a tag that exists" (maybe False (notElem w) (windowsOn tag model))
    case windowsOn tag model of
        Nothing -> assertLeft "the focus of a tag that does not exist" (focusWindow tag w model) >>= (=== FocusNoTag tag)
        Just ws
            | w `notElem` ws -> assertLeft "the focus of a window not on the tag" (focusWindow tag w model) >>= (=== FocusNotOnTag w tag)
            | otherwise -> pure ()

{- | Read off the tag's order: the windows after the focus and before it,
for each direction, then what each stepping takes from them.
-}
stepsFollowTheOrder :: Property
stepsFollowTheOrder = property $ do
    model <- forAll genModel
    cover 10 "a tag has two or more windows" (any ((>= 2) . length . snd) (tagWindowsOf model))
    for_ (tagWindowsOf model) $ \(tag, ws) -> do
        annotateShow tag
        case focusOn tag model of
            Nothing ->
                for_ [stepWrapping, stepStopping, stepNonEmpty] $ \stepping ->
                    for_ [Forward, Backward] $ \direction -> windowBeside stepping direction tag model === Nothing
            Just focused -> do
                at <- assertJust "the focused window's place in the tag's order" (elemIndex focused ws)
                let after = drop (at + 1) ws
                    before = take at ws
                    forward = listToMaybe (after <> before)
                    backward = listToMaybe (reverse before <> reverse after)
                windowBeside stepWrapping Forward tag model === forward
                windowBeside stepWrapping Backward tag model === backward
                windowBeside stepStopping Forward tag model === listToMaybe after
                windowBeside stepStopping Backward tag model === listToMaybe (reverse before)
                -- Every window counts as having a window.
                windowBeside stepNonEmpty Forward tag model === forward
                windowBeside stepNonEmpty Backward tag model === backward

wrappingCycles :: Property
wrappingCycles = property $ do
    model <- forAll genModel
    for_ (tagWindowsOf model) $ \(tag, ws) -> case focusOn tag model of
        Nothing -> pure ()
        Just focused -> do
            annotateShow tag
            let step m = do
                    next <- windowBeside stepWrapping Forward tag m
                    either (const Nothing) (\after -> Just (next, after)) (focusWindow tag next m)
                visit m n
                    | n <= 0 = []
                    | otherwise = maybe [] (\(next, after) -> next : visit after (n - 1)) (step m)
                visited = visit model (length ws)
                (before, from) = break (== focused) ws
            -- One window has nowhere to step; more come back to the focus.
            visited === if length ws <= 1 then [] else drop 1 from <> before <> [focused]

threeWindows :: IO ()
threeWindows = do
    let one = windowsOn termTag base
    one @?= Just [window 1]
    assertNothing "a step from the tag's only window" (windowBeside stepWrapping Forward termTag base)
    model <- assertRight "the model with three windows on the tag" (foldr (\w m -> m >>= insertWindow defaultArrival w (plainProps "w") termTag) (Right base) [window 2, window 3])
    order <- assertJust "the tag's order" (windowsOn termTag model)
    (first, middle, final) <- assertMatch "the tag's order" (matching "three windows" three) order
    lastFocused <- assertRight "the model with the last window focused" (focusWindow termTag final model)
    windowBeside stepWrapping Forward termTag lastFocused @?= Just first
    assertNothing "a stopping step forward from the last window" (windowBeside stepStopping Forward termTag lastFocused)
    windowBeside stepWrapping Backward termTag lastFocused @?= Just middle
    masterFocused <- assertRight "the model with the master focused" (focusWindow termTag first lastFocused)
    assertNothing "a stopping step back from the master" (windowBeside stepStopping Backward termTag masterFocused)
    windowBeside stepWrapping Backward termTag masterFocused @?= Just final
  where
    three :: [WindowId] -> Maybe (WindowId, WindowId, WindowId)
    three = \case
        [a, b, c] -> Just (a, b, c)
        _ -> Nothing
