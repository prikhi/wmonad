{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's moves of a tag's focused window through the tag's order.
module ModelMoveTest (tests) where

import Data.Either (fromRight)
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.List (elemIndex)
import Data.Maybe (fromMaybe)
import Hedgehog (Gen, Property, annotateShow, cover, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertJust, assertLeft, assertMatch, assertRight, assertSameElements, matching)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.ChoiceName (mkChoiceName)
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "moves"
        [ testProperty "each move reorders the tag as its reference does, and the focus stays on the moved window" movesFollowTheReference
        , testProperty "a move changes only its tag's order" movesTouchOnlyTheirTag
        , testProperty "as many pushes as the tag has windows bring its order back" pushesCycle
        , testProperty "a move needs a tag that has a window" movesRefuse
        , testCase "three windows: the moves at either end of the order" threeWindows
        ]

{- | A generated model with up to five more windows on one of its tags,
so that tags with three or more windows are common.
-}
genCrowdedModel :: Gen Model
genCrowdedModel = do
    model <- genModel
    case tagIds model of
        [] -> pure model
        tags -> do
            tag <- Gen.element tags
            count <- Gen.int (Range.linear 0 5)
            arrivals <- Gen.list (Range.singleton count) genArrival
            let open m (n, arrival) = fromRight m (insertWindow arrival (window (100 + n)) (plainProps "more") tag m)
            pure (foldl' open model (zip [0 ..] arrivals))

-- | The windows on each of the model's tags, with the tag.
tagWindowsOf :: Model -> [(TagId, [WindowId])]
tagWindowsOf model = [(tag, fromMaybe [] (windowsOn tag model)) | tag <- tagIds model]

{- | What a move in the direction makes of a tag's order with the focused
window at the place given.
-}
type Reference :: Type
type Reference = Direction -> Int -> [WindowId] -> [WindowId]

{- | What a move should make of a tag's order, with the focused window at
the place given, read off the list: each move with its reference.
-}
references :: [(Move, Reference)]
references =
    [ (pushing, stepOr pushEnd)
    , (swapping, stepOr swapEnd)
    , (stopping, stepOr (\_ _ ws -> ws))
    , (tradeFarthest, farthest)
    , (twoPlaces, twoAlong)
    ]
  where
    -- Trade with the next window in the direction, or else do what the move does at the end.
    stepOr :: Reference -> Reference
    stepOr end direction at ws = case direction of
        Forward | at + 1 < length ws -> trade at (at + 1) ws
        Backward | at > 0 -> trade at (at - 1) ws
        _ -> end direction at ws
    -- From the end around to the other end, the others moving one place.
    pushEnd :: Reference
    pushEnd direction at ws = case direction of
        Forward -> (ws !! at) : take at ws
        Backward -> drop 1 ws <> [ws !! at]
    swapEnd :: Reference
    swapEnd direction at ws = trade at (if direction == Forward then 0 else length ws - 1) ws
    -- The farthest window when going around: the one just behind the focus, or the far end.
    farthest :: Reference
    farthest direction at ws = case direction of
        Forward -> trade at (if at > 0 then at - 1 else length ws - 1) ws
        Backward -> trade at (if at + 1 < length ws then at + 1 else 0) ws
    -- Two places along when there are three or more windows ahead, else nowhere.
    twoAlong :: Reference
    twoAlong direction at ws = case direction of
        Forward | at + 3 < length ws -> take at ws <> take 2 (drop (at + 1) ws) <> ((ws !! at) : drop (at + 3) ws)
        Backward | at >= 3 -> take (at - 2) ws <> ((ws !! at) : take 2 (drop (at - 2) ws)) <> drop (at + 1) ws
        _ -> ws
    trade :: Int -> Int -> [WindowId] -> [WindowId]
    trade i j ws = [if k == i then ws !! j else if k == j then ws !! i else w | (k, w) <- zip [0 ..] ws]

movesFollowTheReference :: Property
movesFollowTheReference = property $ do
    model <- forAll genCrowdedModel
    cover 10 "a tag has three or more windows" (any ((>= 3) . length . snd) (tagWindowsOf model))
    for_ (tagWindowsOf model) $ \(tag, ws) -> for_ (focusOn tag model) $ \focused -> do
        at <- assertJust "the focused window's place in the tag's order" (elemIndex focused ws)
        for_ references $ \(move, reference) -> for_ [Forward, Backward] $ \direction -> do
            annotateShow (tag, move, direction)
            moved <- assertRight "the model after the move" (moveFocused direction move tag model)
            windowsOn tag moved === Just (reference direction at ws)
            focusOn tag moved === Just focused

movesTouchOnlyTheirTag :: Property
movesTouchOnlyTheirTag = property $ do
    model <- forAll genModel
    move <- forAll genMove
    direction <- forAll Gen.enumBounded
    for_ (tagWindowsOf model) $ \(tag, ws) -> for_ (focusOn tag model) $ \_ -> do
        annotateShow tag
        moved <- assertRight "the model after the move" (moveFocused direction move tag model)
        assertSameElements "the tag's windows after the move" ws (fromMaybe [] (windowsOn tag moved))
        for_ (filter (/= tag) (tagIds model)) $ \other -> do
            windowsOn other moved === windowsOn other model
            focusOn other moved === focusOn other model
        for_ (windowIds model) $ \w -> tagsOf w moved === tagsOf w model
        focusedOutput moved === focusedOutput model
        for_ (outputIds model) $ \output -> viewedOn output moved === viewedOn output model

pushesCycle :: Property
pushesCycle = property $ do
    model <- forAll genCrowdedModel
    for_ (tagWindowsOf model) $ \(tag, ws) -> for_ (focusOn tag model) $ \_ -> for_ [pushDown, pushUp] $ \push -> do
        let pushed = iterate (>>= push tag) (Right model) !! length ws
        after <- assertRight "the model after the pushes" pushed
        windowsOn tag after === Just ws

movesRefuse :: Property
movesRefuse = property $ do
    model <- forAll genModel
    tag <- forAll genTagId
    cover 5 "a tag that does not exist" (null (windowsOn tag model))
    cover 5 "a tag with no window" (windowsOn tag model == Just [])
    case windowsOn tag model of
        Nothing -> assertLeft "a move on a tag that does not exist" (pushDown tag model) >>= (=== MoveNoTag tag)
        Just [] -> assertLeft "a move on a tag with no window" (pushUp tag model) >>= (=== MoveNoFocus tag)
        Just _ -> pure ()

threeWindows :: IO ()
threeWindows = do
    model <- assertRight "the model with three windows on the tag" (foldr (\w m -> m >>= insertWindow defaultArrival w (plainProps "w") termTag) (Right base) [window 2, window 3])
    order <- assertJust "the tag's order" (windowsOn termTag model)
    (a, b, c) <- assertMatch "the tag's order" (matching "three windows" three) order
    lastFocused <- assertRight "the model with the last window focused" (focusWindow termTag c model)
    let orderAfter :: (TagId -> Model -> Either MoveFocusedError Model) -> Model -> Either MoveFocusedError (Maybe [WindowId])
        orderAfter step m = fmap (windowsOn termTag) (step termTag m)
    orderAfter pushDown lastFocused @?= Right (Just [c, a, b])
    orderAfter swapDown lastFocused @?= Right (Just [c, b, a])
    orderAfter (moveDown stopping) lastFocused @?= Right (Just [a, b, c])
    orderAfter pushUp lastFocused @?= Right (Just [a, c, b])
    masterFocused <- assertRight "the model with the master focused" (focusWindow termTag a model)
    orderAfter pushUp masterFocused @?= Right (Just [b, c, a])
    orderAfter swapUp masterFocused @?= Right (Just [c, b, a])
    orderAfter (moveUp stopping) masterFocused @?= Right (Just [a, b, c])
    orderAfter pushDown masterFocused @?= Right (Just [b, a, c])
    -- A config's own move: one that never moves.
    let staying = Move{moveName = valid (mkChoiceName "never"), movePick = const Stay}
    orderAfter (moveDown staying) masterFocused @?= Right (Just [a, b, c])
  where
    three :: [WindowId] -> Maybe (WindowId, WindowId, WindowId)
    three = \case
        [x, y, z] -> Just (x, y, z)
        _ -> Nothing
