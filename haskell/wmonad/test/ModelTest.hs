{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model: its names and ids, a tag's order, the operations and the invariant check.
module ModelTest (tests) where

import Data.Char (isControl)
import Data.Either (fromRight)
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.List (nub)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Map.Strict qualified as Map
import Data.Text qualified as Text
import Hedgehog (Gen, Property, annotateShow, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.Layout
import WMonad.Core.Model
import WMonad.Core.Model.Order
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Unstable
import WMonad.Core.Model.Window
import WMonad.Test

tests :: TestTree
tests =
    testGroup
        "Model"
        [ testGroup
            "Types"
            [ testCase "a name must not be empty" emptyNames
            , testCase "a name must have no control character" controlNames
            , testProperty "a valid name keeps its text" namesKeepText
            , testCase "the default tags are 1 to 9" defaultTags
            , testProperty "a window id keeps the compositor's number" windowIdRoundTrip
            ]
        , testGroup
            "Order"
            [ testProperty "insertMaster makes the element the master and the focus" insertIsMaster
            , testProperty "an order never holds an element twice" orderNoDuplicates
            , testProperty "orderRemove takes out only that element" removeOnlyThat
            , testCase "the focus moves to the next element, or the last one left" removeMovesFocus
            , testProperty "focusElement moves only the focus" focusOnlyFocus
            ]
        , testGroup
            "operations"
            [ testProperty "the model is valid after every step" validAfterEveryStep
            , testCase "the first output gets the focus, a tag for each name, and shows the first" firstOutput
            , testCase "connecting an output again changes only its rectangle" reconnect
            , testCase "a new window is the master and the focus of its one tag" insertPlaces
            , testCase "a known window or an unknown tag is refused" insertRefuses
            , testProperty "a removed window is on no tag, and no other window moves" removeEverywhere
            , testCase "a window on two viewed tags shows once, where the first tag has it" visibleOnce
            , testCase "a tag's focus need not be its master" focusNotMaster
            ]
        , testGroup
            "validModel"
            ( testCase "the unbroken model has no violation" (validModel base @?= [])
                : [testCase name (validModel broken @?= expected) | (name, broken, expected) <- brokenModels]
            )
        ]

-- Types ------------------------------------------------------------------

emptyNames :: IO ()
emptyNames = do
    mkTagName "" @?= Left EmptyName
    mkOutputId "" @?= Left EmptyName

controlNames :: IO ()
controlNames = do
    mkTagName "a\tb" @?= Left (ControlCharacter '\t')
    mkOutputId "left\n" @?= Left (ControlCharacter '\n')

namesKeepText :: Property
namesKeepText = property $ do
    text <- forAll (Gen.text (Range.linear 1 20) (Gen.filter (not . isControl) Gen.unicode))
    fmap tagNameText (mkTagName text) === Right text
    fmap outputIdText (mkOutputId text) === Right text

defaultTags :: IO ()
defaultTags = fmap tagNameText defaultTagNames @?= fmap Text.singleton ('1' :| "23456789")

windowIdRoundTrip :: Property
windowIdRoundTrip = property $ do
    n <- forAll (Gen.word64 Range.linearBounded)
    windowIdToWire (windowIdFromWire n) === n

-- Order ------------------------------------------------------------------

type OrderOp :: Type
data OrderOp = Insert Int | Remove Int | Focus Int
    deriving stock (Show)

genOrder :: Gen (Order Int)
genOrder = foldl (flip applyOrderOp) emptyOrder <$> Gen.list (Range.linear 0 30) genOrderOp
  where
    genOrderOp = Gen.choice [Insert <$> element, Insert <$> element, Remove <$> element, Focus <$> element]

element :: Gen Int
element = Gen.int (Range.linear 1 8)

applyOrderOp :: OrderOp -> Order Int -> Order Int
applyOrderOp (Insert x) = insertMaster x
applyOrderOp (Remove x) = orderRemove x
applyOrderOp (Focus x) = focusElement x

insertIsMaster :: Property
insertIsMaster = property $ do
    order <- forAll genOrder
    x <- forAll element
    let after = insertMaster x order
    orderList after === x : filter (/= x) (orderList order)
    orderFocus after === Just x

orderNoDuplicates :: Property
orderNoDuplicates = property $ do
    order <- forAll genOrder
    nub (orderList order) === orderList order
    H.assert (maybe (null (orderList order)) (`orderMember` order) (orderFocus order))

removeOnlyThat :: Property
removeOnlyThat = property $ do
    order <- forAll genOrder
    x <- forAll element
    let after = orderRemove x order
    orderList after === filter (/= x) (orderList order)
    H.assert (not (orderMember x after))
    if orderFocus order == Just x then pure () else orderFocus after === orderFocus order

focusOnlyFocus :: Property
focusOnlyFocus = property $ do
    order <- forAll genOrder
    x <- forAll element
    let after = focusElement x order
    orderList after === orderList order
    orderFocus after === if orderMember x order then Just x else orderFocus order

removeMovesFocus :: IO ()
removeMovesFocus = do
    let order = foldr insertMaster emptyOrder [1, 2, 3 :: Int]
    orderFocus order @?= Just 1
    orderFocus (orderRemove 1 order) @?= Just 2
    orderList (orderRemove 1 order) @?= [2, 3]
    orderFocus (orderRemove 3 (insertMaster (3 :: Int) emptyOrder)) @?= Nothing
    let atEnd = focusElement 3 order
    orderList atEnd @?= [1, 2, 3]
    orderFocus (orderRemove 3 atEnd) @?= Just 2
    orderList (orderRemove 2 (focusElement 2 order)) @?= [1, 3]
    orderFocus (orderRemove 2 (focusElement 2 order)) @?= Just 3

-- Operations -------------------------------------------------------------

type Op :: Type
data Op
    = Connect [TagName] OutputId Rect
    | Open WindowId WindowProps TagId
    | Close WindowId
    deriving stock (Show)

genOp :: Gen Op
genOp =
    Gen.frequency
        [ (2, Connect <$> Gen.list (Range.linear 0 4) genTagName <*> genOutputId <*> genRect)
        , (6, Open <$> genWindowId <*> genProps <*> (TagId <$> genOutputId <*> genTagName))
        , (2, Close <$> genWindowId)
        ]

step :: Model -> Op -> Model
step model op = case op of
    Connect names output rect -> connectOutput names output rect model
    Open w props tag -> fromRight model (insertWindow w props tag model)
    Close w -> removeWindow w model

genModel :: Gen Model
genModel = foldl step emptyModel <$> Gen.list (Range.linear 0 60) genOp

validAfterEveryStep :: Property
validAfterEveryStep = property $ do
    ops <- forAll (Gen.list (Range.linear 0 60) genOp)
    for_ (scanl step emptyModel ops) $ \model -> do
        annotateShow model
        validModel model === []

left, right :: OutputId
left = outputNamed "left"
right = outputNamed "right"

term, www, ghost :: TagName
term = tagNamed "term"
www = tagNamed "www"
ghost = tagNamed "ghost"

screen :: Rect
screen = Rect 0 0 1920 1080

firstOutput :: IO ()
firstOutput = do
    let model = connectOutput [term, www] right (Rect 1920 0 1920 1080) (connectOutput [term, www] left screen emptyModel)
    focusedOutput model @?= Just left
    outputIds model @?= [left, right]
    tagIds model @?= [TagId left term, TagId left www, TagId right term, TagId right www]
    viewedOn left model @?= [TagId left term]
    viewedOn right model @?= [TagId right term]
    rectOf right model @?= Just (Rect 1920 0 1920 1080)
    focusedOutput emptyModel @?= Nothing
    viewedOn left (connectOutput [] left screen emptyModel) @?= []

reconnect :: IO ()
reconnect = do
    let resized = connectOutput [www, ghost] left (Rect 0 0 800 600) base
    rectOf left resized @?= Just (Rect 0 0 800 600)
    viewedOn left resized @?= viewedOn left base
    windowsOn (TagId left term) resized @?= Just [window 1]
    tagIds resized @?= [TagId left ghost, TagId left term, TagId left www]
    focusedOutput resized @?= Just left

insertPlaces :: IO ()
insertPlaces = do
    let model = either (error . show) id (insertWindow (window 2) (plainProps "two") (TagId left term) base)
    windowsOn (TagId left term) model @?= Just [window 2, window 1]
    focusOn (TagId left term) model @?= Just (window 2)
    tagsOf (window 2) model @?= Just (TagId left term :| [])
    propsOf (window 2) model @?= Just (plainProps "two")
    windowIds model @?= [window 1, window 2]
    windowsOn (TagId left www) model @?= Just []
    focusOn (TagId left www) model @?= Nothing
    windowsOn (TagId left ghost) model @?= Nothing

insertRefuses :: IO ()
insertRefuses = do
    let refused w tag = either Just (const Nothing) (insertWindow w (plainProps "x") tag base)
    refused (window 1) (TagId left www) @?= Just (WindowExists (window 1))
    refused (window 2) (TagId left ghost) @?= Just (TagMissing (TagId left ghost))
    refused (window 2) (TagId right term) @?= Just (TagMissing (TagId right term))
    refused (window 2) (TagId left www) @?= Nothing

-- | What the tests compare of a model: each tag's windows and each window's tags.
observe :: Model -> ([(TagId, Maybe [WindowId])], [(WindowId, Maybe (NonEmpty TagId))])
observe model =
    ( [(tag, windowsOn tag model) | tag <- tagIds model]
    , [(w, tagsOf w model) | w <- windowIds model]
    )

removeEverywhere :: Property
removeEverywhere = property $ do
    model <- forAll genModel
    w <- forAll genWindowId
    let after = removeWindow w model
        (tags, windows) = observe model
    H.assert (w `notElem` windowIds after)
    observe after === ([(tag, fmap (filter (/= w)) ws) | (tag, ws) <- tags], filter ((/= w) . fst) windows)
    validModel after === []

{- | Window 1 is on both tags that the output shows. The model's operations
cannot build that yet, so the test stores it by hand and checks it first.
-}
visibleOnce :: IO ()
visibleOnce = do
    let withTwo = either (error . show) id (insertWindow (window 2) (plainProps "two") (TagId left www) base)
        shared =
            withTwo
                { modelWindows = Map.adjust (\w -> w{windowTagNames = term :| [www]}) (window 1) (modelWindows withTwo)
                , modelTags = Map.adjust (\(Tag order) -> Tag (insertMaster (Single (window 1)) order)) (TagId left www) (modelTags withTwo)
                , modelOutputs = Map.adjust (\o -> o{outputViews = [www, term]}) left (modelOutputs withTwo)
                }
    validModel shared @?= []
    windowsOn (TagId left www) shared @?= Just [window 1, window 2]
    visibleOn left shared @?= [window 1, window 2]
    visibleOn left base @?= [window 1]
    visibleOn right base @?= []
    tagsOf (window 1) shared @?= Just (TagId left term :| [TagId left www])

-- | No operation moves a tag's focus yet, so the test moves it in the stored order.
focusNotMaster :: IO ()
focusNotMaster = do
    let two = either (error . show) id (insertWindow (window 2) (plainProps "two") (TagId left term) base)
        refocused = two{modelTags = Map.adjust (\(Tag order) -> Tag (focusElement (Single (window 1)) order)) (TagId left term) (modelTags two)}
    focusOn (TagId left term) two @?= Just (window 2)
    windowsOn (TagId left term) refocused @?= Just [window 2, window 1]
    focusOn (TagId left term) refocused @?= Just (window 1)
    validModel refocused @?= []

-- validModel -------------------------------------------------------------

-- | One output with two tags, showing the first, and window 1 on it.
base :: Model
base =
    either (error . show) id $
        insertWindow (window 1) (plainProps "one") (TagId left term) (connectOutput [term, www] left screen emptyModel)

setTags :: NonEmpty TagName -> Model -> Model
setTags names model = model{modelWindows = Map.adjust (\w -> w{windowTagNames = names}) (window 1) (modelWindows model)}

setViews :: [TagName] -> Model -> Model
setViews names model = model{modelOutputs = Map.adjust (\o -> o{outputViews = names}) left (modelOutputs model)}

addToOrder :: WindowId -> TagName -> Model -> Model
addToOrder w name model =
    model{modelTags = Map.adjust (\(Tag order) -> Tag (insertMaster (Single w) order)) (TagId left name) (modelTags model)}

-- | Each way to break the base model, with exactly the violations it must give.
brokenModels :: [(String, Model, [Violation])]
brokenModels =
    [ ("a window lists a tag that does not exist", setTags (term :| [ghost]) base, [WindowTagMissing (window 1) (TagId left ghost)])
    , ("a window lists a tag twice", setTags (term :| [term]) base, [WindowTagTwice (window 1) (TagId left term)])
    , ("a window lists a tag whose order lacks it", setTags (term :| [www]) base, [WindowNotInOrder (window 1) (TagId left www)])
    , ("a tag's order holds a window that does not list it", addToOrder (window 1) www base, [OrderWindowUnlisted (TagId left www) (window 1)])
    , ("a tag's order holds an unknown window", addToOrder (window 9) term base, [OrderWindowUnlisted (TagId left term) (window 9)])
    , ("an output shows a tag that does not exist", setViews [term, ghost] base, [ViewMissing (TagId left ghost)])
    , ("an output shows a tag twice", setViews [term, term] base, [ViewTwice (TagId left term)])
    , ("the focus names an output that is not connected", base{modelFocus = Just right}, [FocusNotConnected right])
    , ("an output is connected and none has the focus", base{modelFocus = Nothing}, [NoFocus])
    ,
        ( "two breaks give two violations"
        , setViews [] (setTags (www :| []) base){modelFocus = Nothing}
        , [WindowNotInOrder (window 1) (TagId left www), OrderWindowUnlisted (TagId left term) (window 1), NoFocus]
        )
    ]
