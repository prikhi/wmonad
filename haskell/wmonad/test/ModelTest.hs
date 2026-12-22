{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model: its names and ids, a window's spots, and the operations.
module ModelTest (tests) where

import Control.Exception (ErrorCall, evaluate, try)
import Data.Char (isControl)
import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List (nub, sort)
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
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout
import WMonad.Core.Model
import WMonad.Core.Model.Spot
import WMonad.Core.Model.Stored
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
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
            "Spots"
            [ testProperty "spots hold each tag once, in the order of the names" spotsSorted
            , testProperty "spots give the last spot stored for each tag" spotsLookup
            , testCase "the last tag cannot be taken away" lastSpotStays
            ]
        , testGroup
            "operations"
            [ testProperty "an output has the focus exactly while one is connected" focusIsConnected
            , testProperty "connecting an output never moves the focus" connectKeepsFocus
            , testCase "the output that got the focus last has it" focusByNumber
            , testCase "the first output gets the focus, a tag for each name, and shows the first" firstOutput
            , testCase "connecting an output again changes only its rectangle" reconnect
            , testCase "a new window is the master and the focus of its one tag" insertPlaces
            , testCase "a known window is refused" insertRefuses
            , testCase "a tag exists while a window is on it" tagExistsByWindow
            , testProperty "a window is on a tag exactly when the tag lists it" tagsAgreeWithWindows
            , testProperty "a tag with windows has one of them as its focus" focusIsOnTag
            , testProperty "a removed window is on no tag, and no other window moves" removeEverywhere
            , testCase "the focus of a removed window goes to the next window, or the one before" removePassesFocus
            , testCase "a window on two viewed tags shows once, where the first tag has it" visibleOnce
            , testCase "a tag's focus need not be its master" focusNotMaster
            , testCase "a window's spots and an output's views hold no unevaluated value" storedStrictly
            ]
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

-- Spots ------------------------------------------------------------------

type SpotOp :: Type
data SpotOp = Put TagName Spot | Adjust TagName | Take TagName
    deriving stock (Show)

genSpot :: Gen Spot
genSpot = Spot <$> Gen.integral (Range.linear (-5) 5) <*> Gen.integral (Range.linear 0 9)

genSpotOps :: Gen [SpotOp]
genSpotOps = Gen.list (Range.linear 0 30) (Gen.choice [Put <$> genTagName <*> genSpot, Adjust <$> genTagName, Take <$> genTagName])

-- | The changes applied to a window's spots, and to the plain map that is the reference. The last tag stays in both.
appliedSpots :: TagName -> Spot -> [SpotOp] -> (Spots, Map.Map TagName Spot)
appliedSpots name spot = foldl change (NonEmptyMap.singleton name spot, Map.singleton name spot)
  where
    bump s = s{spotRank = spotRank s + 100}
    change (spots, plain) op = case op of
        Put n s -> (NonEmptyMap.insert n s spots, Map.insert n s plain)
        Adjust n -> (NonEmptyMap.adjust bump n spots, Map.adjust bump n plain)
        Take n -> case NonEmptyMap.delete n spots of
            Just rest -> (rest, Map.delete n plain)
            Nothing -> (spots, plain)

spotsSorted :: Property
spotsSorted = property $ do
    (spots, plain) <- appliedSpots <$> forAll genTagName <*> forAll genSpot <*> forAll genSpotOps
    toList (NonEmptyMap.toList spots) === Map.toAscList plain

spotsLookup :: Property
spotsLookup = property $ do
    (spots, plain) <- appliedSpots <$> forAll genTagName <*> forAll genSpot <*> forAll genSpotOps
    name <- forAll genTagName
    NonEmptyMap.lookup name spots === Map.lookup name plain

lastSpotStays :: IO ()
lastSpotStays = do
    let one = NonEmptyMap.singleton term (Spot 0 0)
        two = NonEmptyMap.insert www (Spot 1 1) one
    NonEmptyMap.delete term one @?= Nothing
    NonEmptyMap.delete www one @?= Just one
    fmap (toList . NonEmptyMap.toList) (NonEmptyMap.delete term two) @?= Just [(www, Spot 1 1)]
    fmap (toList . NonEmptyMap.toList) (NonEmptyMap.delete www two) @?= Just [(term, Spot 0 0)]
    toList (NonEmptyMap.toList (NonEmptyMap.insert term (Spot 7 7) two)) @?= [(term, Spot 7 7), (www, Spot 1 1)]

-- Operations -------------------------------------------------------------

type Op :: Type
data Op
    = Connect (NonEmpty TagName) OutputId Rect
    | Open WindowId WindowProps TagId
    | Close WindowId
    deriving stock (Show)

genOp :: Gen Op
genOp =
    Gen.frequency
        [ (2, Connect <$> genNames <*> genOutputId <*> genRect)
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

genNames :: Gen (NonEmpty TagName)
genNames = Gen.nonEmpty (Range.linear 1 4) genTagName

{- | Give an output the focus. No operation of the model does that yet, so
the test stores a number above every other output's by hand.
-}
focusOutput :: OutputId -> Model -> Model
focusOutput output model = model{modelOutputs = Map.adjust (\o -> o{outputFocusedAt = newest}) output (modelOutputs model)}
  where
    newest = 1 + foldr (max . outputFocusedAt) 0 (modelOutputs model)

focusIsConnected :: Property
focusIsConnected = property $ do
    ops <- forAll (Gen.list (Range.linear 0 60) genOp)
    for_ (scanl step emptyModel ops) $ \model -> do
        annotateShow model
        case focusedOutput model of
            Nothing -> outputIds model === []
            Just output -> H.assert (output `elem` outputIds model)

connectKeepsFocus :: Property
connectKeepsFocus = property $ do
    built <- forAll genModel
    -- The generator's operations never move the focus, so the property moves it by hand first.
    model <- maybe built (`focusOutput` built) <$> forAll (Gen.maybe genOutputId)
    after <- connectOutput <$> forAll genNames <*> forAll genOutputId <*> forAll genRect <*> pure model
    case focusedOutput model of
        Nothing -> length (outputIds after) === 1
        Just output -> focusedOutput after === Just output

focusByNumber :: IO ()
focusByNumber = do
    let two = connectOutput (term :| []) right screen base
        portrait = outputNamed "portrait"
    focusedOutput two @?= Just left
    focusedOutput (focusOutput right two) @?= Just right
    -- A third output, and the first one again, leave the focus where it is.
    focusedOutput (connectOutput (term :| []) portrait screen (focusOutput right two)) @?= Just right
    focusedOutput (connectOutput (term :| []) left screen (focusOutput right two)) @?= Just right
    focusedOutput (focusOutput left (focusOutput right two)) @?= Just left

term, www, ghost :: TagName
term = tagNamed "term"
www = tagNamed "www"
ghost = tagNamed "ghost"

screen :: Rect
screen = Rect 0 0 1920 1080

firstOutput :: IO ()
firstOutput = do
    let model = connectOutput (term :| [www]) right (Rect 1920 0 1920 1080) (connectOutput (term :| [www]) left screen emptyModel)
    focusedOutput model @?= Just left
    outputIds model @?= [left, right]
    tagIds model @?= [TagId left term, TagId left www, TagId right term, TagId right www]
    viewedOn left model @?= [TagId left term]
    viewedOn right model @?= [TagId right term]
    rectOf right model @?= Just (Rect 1920 0 1920 1080)
    focusedOutput emptyModel @?= Nothing
    viewedOn left emptyModel @?= []

reconnect :: IO ()
reconnect = do
    let resized = connectOutput (www :| [ghost]) left (Rect 0 0 800 600) base
    rectOf left resized @?= Just (Rect 0 0 800 600)
    viewedOn left resized @?= viewedOn left base
    windowsOn (TagId left term) resized @?= Just [window 1]
    tagIds resized @?= [TagId left ghost, TagId left term, TagId left www]
    focusedOutput resized @?= Just left

insertPlaces :: IO ()
insertPlaces = do
    let model = valid (insertWindow (window 2) (plainProps "two") (TagId left term) base)
    windowsOn (TagId left term) model @?= Just [window 2, window 1]
    focusOn (TagId left term) model @?= Just (window 2)
    tagsOf (window 2) model @?= Just (TagId left term :| [])
    propsOf (window 2) model @?= Just (plainProps "two")
    windowIds model @?= [window 1, window 2]
    windowsOn (TagId left www) model @?= Just []
    focusOn (TagId left www) model @?= Nothing
    windowsOn (TagId left ghost) model @?= Nothing
    -- The newest window has the focus whatever its id: 5 opens, then 3.
    let older = valid (insertWindow (window 3) (plainProps "three") (TagId left term) (valid (insertWindow (window 5) (plainProps "five") (TagId left term) base)))
    windowsOn (TagId left term) older @?= Just [window 3, window 5, window 1]
    focusOn (TagId left term) older @?= Just (window 3)

insertRefuses :: IO ()
insertRefuses = do
    let refused w tag = either Just (const Nothing) (insertWindow w (plainProps "x") tag base)
    refused (window 1) (TagId left www) @?= Just (WindowExists (window 1))
    refused (window 2) (TagId left www) @?= Nothing

-- | A tag that no output got exists while a window is on it, and on an output that is not connected too.
tagExistsByWindow :: IO ()
tagExistsByWindow = do
    let away = TagId right ghost
        model = valid (insertWindow (window 2) (plainProps "two") away base)
    windowsOn away base @?= Nothing
    (away `elem` tagIds base) @?= False
    windowsOn away model @?= Just [window 2]
    (away `elem` tagIds model) @?= True
    windowsOn away (removeWindow (window 2) model) @?= Nothing
    tagIds (removeWindow (window 2) model) @?= tagIds base
    -- A tag that only a view names exists too.
    windowsOn (TagId left ghost) (setViews (term :| [ghost]) base) @?= Just []
    tagIds (setViews (term :| [ghost]) base) @?= [TagId left ghost, TagId left term, TagId left www]

tagsAgreeWithWindows :: Property
tagsAgreeWithWindows = property $ do
    model <- forAll genModel
    let fromTags = sort [(w, tag) | tag <- tagIds model, w <- concat (windowsOn tag model)]
        fromWindows = sort [(w, tag) | w <- windowIds model, tag <- maybe [] toList (tagsOf w model)]
    fromTags === fromWindows
    nub fromTags === fromTags

focusIsOnTag :: Property
focusIsOnTag = property $ do
    model <- forAll genModel
    for_ (tagIds model) $ \tag -> case (windowsOn tag model, focusOn tag model) of
        (Just [], focus) -> focus === Nothing
        (Just ws, Just focus) -> H.assert (focus `elem` ws)
        other -> annotateShow other >> H.failure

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
    let gone = [(tag, ws) | (tag, ws) <- tags, tag `notElem` tagIds after]
    observe after === ([(tag, fmap (filter (/= w)) ws) | (tag, ws) <- tags, tag `elem` tagIds after], filter ((/= w) . fst) windows)
    -- A tag goes only when the removed window was the one thing that kept it.
    map snd gone === map (const (Just [w])) gone

{- | Window 1 is on both tags that the output shows. The model's operations
cannot build that yet, so the test stores it by hand.
-}
visibleOnce :: IO ()
visibleOnce = do
    let withTwo = valid (insertWindow (window 2) (plainProps "two") (TagId left www) base)
        shared = setViews (www :| [term]) (onWindow (window 1) (\w -> w{windowSpots = NonEmptyMap.insert www (Spot (-5) 0) (windowSpots w)}) withTwo)
    -- The views come in the order of their ranks, not of their names.
    viewedOn left shared @?= [TagId left www, TagId left term]
    windowsOn (TagId left www) shared @?= Just [window 1, window 2]
    focusOn (TagId left www) shared @?= Just (window 2)
    visibleOn left shared @?= [window 1, window 2]
    visibleOn left base @?= [window 1]
    visibleOn right base @?= []
    tagsOf (window 1) shared @?= Just (TagId left term :| [TagId left www])

-- | No operation moves a tag's focus yet, so the test gives window 1 a higher number by hand.
focusNotMaster :: IO ()
focusNotMaster = do
    let two = valid (insertWindow (window 2) (plainProps "two") (TagId left term) base)
        refocused = onWindow (window 1) (\w -> w{windowSpots = NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term (windowSpots w)}) two
    focusOn (TagId left term) two @?= Just (window 2)
    windowsOn (TagId left term) refocused @?= Just [window 2, window 1]
    focusOn (TagId left term) refocused @?= Just (window 1)

-- | Three windows on one tag, the newest first: 3, 2, 1.
removePassesFocus :: IO ()
removePassesFocus = do
    let tag = TagId left term
        three = foldl (\model n -> valid (insertWindow (window n) (plainProps "w") tag model)) base [2, 3]
        focused n = onWindow (window n) (\w -> w{windowSpots = NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term (windowSpots w)}) three
        after focus gone = let model = removeWindow (window gone) (focused focus) in (windowsOn tag model, focusOn tag model)
    windowsOn tag three @?= Just [window 3, window 2, window 1]
    after 3 3 @?= (Just [window 2, window 1], Just (window 2))
    after 2 2 @?= (Just [window 3, window 1], Just (window 1))
    after 1 1 @?= (Just [window 3, window 2], Just (window 2))
    after 1 2 @?= (Just [window 3, window 1], Just (window 1))
    after 3 2 @?= (Just [window 3, window 1], Just (window 3))
    focusOn tag (removeWindow (window 1) base) @?= Nothing

{- | The model's never-empty map is strict: storing a value evaluates it.
A lazy map would let a long session pile up unevaluated updates.
-}
storedStrictly :: IO ()
storedStrictly = do
    let one = NonEmptyMap.singleton term (0 :: Integer)
    throws (NonEmptyMap.insert www unevaluated one) >>= (@?= True)
    throws (NonEmptyMap.adjust (const unevaluated) term one) >>= (@?= True)
    throws one >>= (@?= False)
  where
    unevaluated :: Integer
    unevaluated = error "evaluated"
    throws :: a -> IO Bool
    throws value = either (\(_ :: ErrorCall) -> True) (const False) <$> try (evaluate value)

-- | Change what the model stores for one window.
onWindow :: WindowId -> (Window -> Window) -> Model -> Model
onWindow w change model = case IndexedMap.lookup w (modelWindows model) of
    Just known -> model{modelWindows = IndexedMap.insert w (change known) (modelWindows model)}
    Nothing -> model

-- | One output with two tags, showing the first, and window 1 on it.
base :: Model
base =
    valid $
        insertWindow (window 1) (plainProps "one") (TagId left term) (connectOutput (term :| [www]) left screen emptyModel)

-- | Make the left output show these tags, in this order.
setViews :: NonEmpty TagName -> Model -> Model
setViews (first :| later) model = model{modelOutputs = Map.adjust (\o -> o{outputViews = views}) left (modelOutputs model)}
  where
    views = foldr (\(rank, name) -> NonEmptyMap.insert name rank) (NonEmptyMap.singleton first 0) (zip [1 ..] later)
