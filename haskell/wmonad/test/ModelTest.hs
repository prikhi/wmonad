{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model: its names and ids, a window's spots, and the operations.
module ModelTest (tests) where

import Control.Exception (evaluate)
import Control.Monad (foldM)
import Data.Char (isControl)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Text qualified as Text
import Data.Word (Word64)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, annotateShow, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import ModelFocusTest qualified
import ModelMoveTest qualified
import ModelOutputsTest qualified
import ModelTagsTest qualified
import Test.Assert (ThrownWhenForced, assertDistinct, assertDoesNotThrow_, assertElem, assertJust, assertLeft, assertMatch, assertMatch_, assertNotElem, assertNothing, assertRight, assertRight_, assertSameElements, assertThrows_, matching, throwsWhenForced, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core (Event (Event), EventKind (OutputConnected), Time (Time), defaultConfig, update)
import WMonad.Core.ChoiceName
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout
import WMonad.Core.Log (Field (Field), Filter (Filter), Level (Debug), LogRecord (recordMessage), Threshold (Through), Value (TextValue, WindowValue), runLogW)
import WMonad.Core.Model
import WMonad.Core.Model.Base (modelWindows, putWindow)
import WMonad.Core.Model.Spot
import WMonad.Core.Model.Stored
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
import WMonad.Core.PointedMap qualified as PointedMap
import WMonad.Test
import WMonad.Test.Model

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
            "Views"
            [ testProperty "a pointed map holds what a plain map does, and points at one of its keys" pointedFollowsPlain
            , testCase "the pointed key cannot be taken away, and a pointer goes only to a key the map has" pointedKeyStays
            ]
        , testGroup
            "operations"
            [ testCase "a new window is the master and the focus of its one tag" insertPlaces
            , testCase "a known window is refused" insertRefuses
            , testCase "a tag exists while a window is on it" tagExistsByWindow
            , testProperty "a window is on a tag exactly when the tag lists it" tagsAgreeWithWindows
            , testProperty "a tag with windows has one of them as its focus" focusIsOnTag
            , testProperty "a removed window is on no tag, and no other window moves" removeEverywhere
            , testCase "the focus of a removed window goes to the next window, or the one before" removePassesFocus
            , testCase "a window that leaves a tag passes the tag's focus to the next window" leavePassesFocus
            , testCase "a leaving window can pass the focus to the window focused before it" leaveFocusesRecent
            , testCase "a config's own departure picks among the staying windows" ownChoice
            , testCase "a tag's focus history starts with its focus, then the most recent" historyOrder
            , testCase "the library's choices are named by the name rule" builtInNames
            , testCase "a new window opens on the viewed tags its landing picks, each once" opensWhereLanded
            , testCase "a new window that takes the focus points its output at the tag it landed on" landingPoints
            , testCase "a closed window's output focus passes as if one tag held every shown window" closePassesAcrossShown
            , testCase "a recent departure passes a closed window's output focus to the window focused last on any shown tag" closeFocusesRecentAcross
            , testCase "a focused window that leaves the view passes the output's focus as a close does" leavingPassesAcrossShown
            , testCase "a window that comes to a shown tag with the focus takes the output's focus" arrivingTakesFocus
            , testCase "an output pointing at an empty tag passes its focus by the cause" emptyPointedFocus
            , testCase "the pointer leaves a tag a window action emptied" emptiedPointedTag
            , testCase "a tag that joins or a window that arrives without the focus keeps the focus" quietKeepsFocus
            , testCase "a refocus picks the window under the old focus's middle, or the nearest middle" refocusPicks
            , testCase "a waiting window lands in its opening order, takes a place by a move, and has no tag before" waitingWindow
            , testCase "a tag's focus need not be its master" focusNotMaster
            , testCase "a window's spots and an output's views hold no unevaluated value" storedStrictly
            , testCase "an opening makes one record of where it lands" landingRecords
            , testCase "an opening with no output makes one record that it waits" waitingRecords
            , testCase "waiting windows make one record each as they land, and none while they wait" placeWaitingRecords
            , testCase "a first connection makes one record of its first tag, a reconnect none" connectRecords
            , testCase "a closing window passes its tag's focus, then its output's, with one record each" passFocusRecords
            , testCase "a toggle that leaves a tag passes only the tag's focus when the output still shows it" toggleRecords
            , testCase "a close on one tag passes the focus, and a close on the last tag passes none yet" closeHereRecords
            , testCase "a move passes the focus it leaves, and a move onto its own tag passes none" moveToTagRecords
            , testCase "an output connecting through update names its first tag, then lands waiting windows in order" updateRecords
            ]
        , ModelTagsTest.tests
        , ModelOutputsTest.tests
        , ModelFocusTest.tests
        , ModelMoveTest.tests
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
    assertNothing "the map left after its only key goes" (NonEmptyMap.delete term one)
    NonEmptyMap.delete www one @?= Just one
    fmap (toList . NonEmptyMap.toList) (NonEmptyMap.delete term two) @?= Just [(www, Spot 1 1)]
    fmap (toList . NonEmptyMap.toList) (NonEmptyMap.delete www two) @?= Just [(term, Spot 0 0)]
    toList (NonEmptyMap.toList (NonEmptyMap.insert term (Spot 7 7) two)) @?= [(term, Spot 7 7), (www, Spot 1 1)]

-- Views ------------------------------------------------------------------

type ViewOp :: Type
data ViewOp = PutView TagName Integer | PointAt TagName | TakeView TagName
    deriving stock (Show)

genViewOps :: Gen [ViewOp]
genViewOps = Gen.list (Range.linear 0 30) (Gen.choice [PutView <$> genTagName <*> Gen.integral (Range.linear 0 9), PointAt <$> genTagName, TakeView <$> genTagName])

{- | The changes applied to an output's views, and to a plain map with the
key it points at, which is the reference: a pointer moves only to a key
the map holds, and the pointed key stays.
-}
appliedViews :: TagName -> [ViewOp] -> (PointedMap.PointedMap TagName Integer, (Map.Map TagName Integer, TagName))
appliedViews name = foldl change (PointedMap.singleton name 0, (Map.singleton name 0, name))
  where
    change (views, (plain, at)) op = case op of
        PutView n rank -> (PointedMap.insert n rank views, (Map.insert n rank plain, at))
        PointAt n -> case PointedMap.point n views of
            Just moved -> (moved, (plain, n))
            Nothing -> (views, (plain, at))
        TakeView n -> case PointedMap.delete n views of
            Just rest -> (rest, (Map.delete n plain, at))
            Nothing -> (views, (plain, at))

pointedFollowsPlain :: Property
pointedFollowsPlain = property $ do
    (views, (plain, at)) <- appliedViews <$> forAll genTagName <*> forAll genViewOps
    name <- forAll genTagName
    toList (PointedMap.toList views) === Map.toAscList plain
    PointedMap.pointed views === (at, Map.findWithDefault (-1) at plain)
    PointedMap.lookup name views === Map.lookup name plain

pointedKeyStays :: IO ()
pointedKeyStays = do
    let one = PointedMap.singleton term (0 :: Integer)
        two = PointedMap.insert www 1 one
    assertNothing "the map left after its pointed key goes" (PointedMap.delete term two)
    fmap (toList . PointedMap.toList) (PointedMap.delete www two) @?= Just [(term, 0)]
    assertNothing "a pointer to a key the map lacks" (PointedMap.point ghost two)
    onWww <- assertJust "the map pointing at www" (PointedMap.point www two)
    PointedMap.pointed onWww @?= (www, 1)
    fmap (toList . PointedMap.toList) (PointedMap.delete term onWww) @?= Just [(www, 1)]
    -- A new value for the pointed key keeps the pointer.
    PointedMap.pointed (PointedMap.insert www 7 onWww) @?= (www, 7)

-- Operations -------------------------------------------------------------

insertPlaces :: IO ()
insertPlaces = do
    model <- assertRight "the model after window 2 opens on term" (insertWindow defaultArrival (window 2) (plainProps "two") termTag base)
    windowsOn termTag model @?= Just [window 2, window 1]
    focusOn termTag model @?= Just (window 2)
    tagsOf (window 2) model @?= Just (termTag :| [])
    propsOf (window 2) model @?= Just (plainProps "two")
    windowIds model @?= [window 1, window 2]
    windowsOn wwwTag model @?= Just []
    assertNothing "the focus on www, which has no window" (focusOn wwwTag model)
    assertNothing "the windows on a tag no output has" (windowsOn ghostTag model)
    -- The newest window has the focus whatever its id: 5 opens, then 3.
    withFive <- assertRight "the model after window 5 opens on term" (insertWindow defaultArrival (window 5) (plainProps "five") termTag base)
    older <- assertRight "the model after window 3 opens on term" (insertWindow defaultArrival (window 3) (plainProps "three") termTag withFive)
    windowsOn termTag older @?= Just [window 3, window 5, window 1]
    focusOn termTag older @?= Just (window 3)

insertRefuses :: IO ()
insertRefuses = do
    let inserted w tag = insertWindow defaultArrival w (plainProps "x") tag base
    assertLeft "the insert of a known window" (inserted (window 1) wwwTag) >>= (@?= WindowExists (window 1))
    assertRight_ "the insert of a new window" (inserted (window 2) wwwTag)

-- | A tag that no output got exists while a window is on it, and on an output that is not connected too.
tagExistsByWindow :: IO ()
tagExistsByWindow = do
    let away = TagId right ghost
    model <- assertRight "the model after window 2 opens on a tag no output got" (insertWindow defaultArrival (window 2) (plainProps "two") away base)
    assertNothing "the windows on a tag before any window is on it" (windowsOn away base)
    assertNotElem "the tags before a window is on the tag" away (tagIds base)
    windowsOn away model @?= Just [window 2]
    assertElem "the tags while a window is on the tag" away (tagIds model)
    assertNothing "the windows on the tag once its one window left" (windowsOn away (unlogged (removeWindow focusNeighbor byShownOrder (window 2) model)))
    tagIds (unlogged (removeWindow focusNeighbor byShownOrder (window 2) model)) @?= tagIds base
    -- A tag that only a view names exists too.
    viewed <- assertRight "the model that shows ghost beside term" (viewToggle testHiding ghostTag base)
    windowsOn ghostTag viewed @?= Just []
    tagIds viewed @?= [ghostTag, termTag, wwwTag]

tagsAgreeWithWindows :: Property
tagsAgreeWithWindows = property $ do
    model <- forAll genModel
    let fromTags = [(w, tag) | tag <- tagIds model, w <- concat (windowsOn tag model)]
        fromWindows = [(w, tag) | w <- windowIds model, tag <- maybe [] toList (tagsOf w model)]
    assertSameElements "the windows that the tags list" fromWindows fromTags
    assertDistinct "the windows that the tags list" fromTags

focusIsOnTag :: Property
focusIsOnTag = property $ do
    model <- forAll genModel
    for_ (tagIds model) $ \tag -> do
        annotateShow tag
        ws <- assertJust "the windows of a tag the model lists" (windowsOn tag model)
        if null ws
            then focusOn tag model === Nothing
            else do
                focus <- assertJust "the focus of a tag with windows" (focusOn tag model)
                assertElem "the windows of the focused window's tag" focus ws

removeEverywhere :: Property
removeEverywhere = property $ do
    model <- forAll genModel
    w <- forAll genWindowId
    let after = unlogged (removeWindow focusNeighbor byShownOrder w model)
        (tags, windows) = observe model
    assertNotElem "the windows after the removal" w (windowIds after)
    let gone = [(tag, ws) | (tag, ws) <- tags, tag `notElem` tagIds after]
    observe after === ([(tag, fmap (filter (/= w)) ws) | (tag, ws) <- tags, tag `elem` tagIds after], filter ((/= w) . fst) windows)
    -- A tag goes only when the removed window was the one thing that kept it.
    map snd gone === map (const (Just [w])) gone

-- | Change a placed window's spots, as a test does by hand. A waiting window fails the test.
onSpots :: (HasCallStack) => (Spots -> Spots) -> Window -> IO Window
onSpots change known = do
    home <- assertMatch "the placement of the window whose spots change" (matching "a placed window" placed) (windowPlacement known)
    pure known{windowPlacement = Placed home{homeSpots = change (homeSpots home)}}
  where
    placed = \case
        Placed home -> Just home
        Waiting _ _ -> Nothing

-- | No operation moves a tag's focus yet, so the test gives window 1 a higher number by hand.
focusNotMaster :: IO ()
focusNotMaster = do
    two <- assertRight "the model after window 2 opens on term" (insertWindow defaultArrival (window 2) (plainProps "two") termTag base)
    refocused <- onWindow (window 1) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term)) two
    focusOn termTag two @?= Just (window 2)
    windowsOn termTag refocused @?= Just [window 2, window 1]
    focusOn termTag refocused @?= Just (window 1)

-- | Three windows on one tag, the newest first: 3, 2, 1.
removePassesFocus :: IO ()
removePassesFocus = do
    let tag = termTag
    three <- foldM (\model n -> withDetail (show n) (assertRight "the model after the next window opens on term" (insertWindow defaultArrival (window n) (plainProps "w") tag model))) base [2, 3]
    let focused :: (HasCallStack) => Word64 -> IO Model
        focused n = onWindow (window n) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term)) three
        after :: (HasCallStack) => Word64 -> Word64 -> IO (Maybe [WindowId], Maybe WindowId)
        after focus gone = do
            before <- focused focus
            let model = unlogged (removeWindow focusNeighbor byShownOrder (window gone) before)
            pure (windowsOn tag model, focusOn tag model)
    windowsOn tag three @?= Just [window 3, window 2, window 1]
    after 3 3 >>= (@?= (Just [window 2, window 1], Just (window 2)))
    after 2 2 >>= (@?= (Just [window 3, window 1], Just (window 1)))
    after 1 1 >>= (@?= (Just [window 3, window 2], Just (window 2)))
    after 1 2 >>= (@?= (Just [window 3, window 1], Just (window 1)))
    after 3 2 >>= (@?= (Just [window 3, window 1], Just (window 3)))
    assertNothing "the focus on the tag after its only window left" (focusOn tag (unlogged (removeWindow focusNeighbor byShownOrder (window 1) base)))

{- | Windows 3, 2, 1 on @term@, with the focus stored on the middle one,
which is on @www@ too. However the middle window leaves @term@, the focus
goes to the window after it, and not to the one that had it before.
-}
leavePassesFocus :: IO ()
leavePassesFocus = do
    let tag = termTag
        other = wwwTag
        onTag model = (windowsOn tag model, focusOn tag model)
    three <- foldM (\model n -> withDetail (show n) (assertRight "the model after the next window opens on term" (insertWindow defaultArrival (window n) (plainProps "w") tag model))) base [2, 3]
    shared <- assertRight "the model after window 2 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder other (window 2) three))
    focused <- onWindow (window 2) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term)) shared
    onTag focused @?= (Just [window 3, window 2, window 1], Just (window 2))
    toggled <- assertRight "the model after window 2 leaves term by a toggle" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder tag (window 2) focused))
    onTag toggled @?= (Just [window 3, window 1], Just (window 1))
    moved <- assertRight "the model after window 2 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder other (window 2) focused)
    onTag moved @?= (Just [window 3, window 1], Just (window 1))
    closed <- assertMatch "the close of window 2 on its tag" staysOpen (unlogged (closeHere focusNeighbor byShownOrder tag (window 2) focused))
    onTag closed @?= (Just [window 3, window 1], Just (window 1))
    -- A window that moves to a tag it is on keeps the focus it has there.
    stayed <- assertRight "the model after window 2 moves to term, where it is already" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder tag (window 2) focused)
    onTag stayed @?= (Just [window 3, window 2, window 1], Just (window 2))
    assertNothing "the focus on the other tag, which has no windows" (focusOn other stayed)

{- | Windows 3, 2, 1 on @term@, focused first 1, then 3, then 2, and
window 2 on @www@ too. However window 2 leaves @term@, 'focusNeighbor'
gives the focus to window 1, the next in order, and 'focusRecent' to
window 3, which had it before window 2.
-}
leaveFocusesRecent :: IO ()
leaveFocusesRecent = do
    let tag = termTag
        onTag model = (windowsOn tag model, focusOn tag model)
        focusedAt :: (HasCallStack) => Word64 -> Integer -> Model -> IO Model
        focusedAt n at = onWindow (window n) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = at}) term))
    three <- foldM (\model n -> withDetail (show n) (assertRight "the model after the next window opens on term" (insertWindow defaultArrival (window n) (plainProps "w") tag model))) base [2, 3]
    shared <- assertRight "the model after window 2 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 2) three))
    history <- focusedAt 2 99 shared >>= focusedAt 3 50 >>= focusedAt 1 10
    let leaves :: (HasCallStack) => Departure -> IO [(Maybe [WindowId], Maybe WindowId)]
        leaves leaving = do
            closed <- assertMatch "the close of window 2 on its tag" staysOpen (unlogged (closeHere leaving byShownOrder tag (window 2) history))
            toggled <- assertRight "the model after window 2 leaves term by a toggle" (unlogged (toggleTag defaultArrival leaving byShownOrder tag (window 2) history))
            moved <- assertRight "the model after window 2 moves to www" (unlogged $ moveToTag defaultArrival leaving byShownOrder wwwTag (window 2) history)
            pure
                [ onTag (unlogged (removeWindow leaving byShownOrder (window 2) history))
                , onTag toggled
                , onTag moved
                , onTag closed
                ]
    onTag history @?= (Just [window 3, window 2, window 1], Just (window 2))
    leaves focusNeighbor >>= (@?= replicate 4 (Just [window 3, window 1], Just (window 1)))
    leaves focusRecent >>= (@?= replicate 4 (Just [window 3, window 1], Just (window 3)))
    -- A window without the focus passes nothing, whatever the departure.
    focusOn tag (unlogged (removeWindow focusRecent byShownOrder (window 1) history)) @?= Just (window 2)

-- | Windows 3, 2, 1 on @term@, focused first 1, then 3, then 2.
buildFocusedInTurn :: (HasCallStack) => IO Model
buildFocusedInTurn = do
    three <- foldM (\model n -> withDetail (show n) (assertRight "the model after the next window opens on term" (insertWindow defaultArrival (window n) (plainProps "w") termTag model))) base [2, 3]
    focusedAt 2 99 three >>= focusedAt 3 50 >>= focusedAt 1 10
  where
    focusedAt :: (HasCallStack) => Word64 -> Integer -> Model -> IO Model
    focusedAt n at = onWindow (window n) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = at}) term))

{- | A config's own departure picks among the staying windows. Its type
lets it pick no other, so the leaving window, a window on no tag and no
window at all cannot be written.
-}
ownChoice :: IO ()
ownChoice = do
    focusedInTurn <- buildFocusedInTurn
    let after leaving = focusOn termTag (unlogged (removeWindow leaving byShownOrder (window 2) focusedInTurn))
    after focusMaster @?= Just (window 3)
    after focusRecent @?= Just (window 3)
    after focusNeighbor @?= Just (window 1)
    -- The props a pick reads are the staying window's own.
    let byTitle = departure (valid (mkChoiceName "title")) (\leaving -> NonEmpty.head (NonEmpty.sortWith (propsTitle . leavingProps leaving) (leavingRecent leaving)))
    titled <- foldM (\model n -> withDetail (show n) (assertRight "the model after a titled window opens on term" (insertWindow defaultArrival (window n) (plainProps (if n == 4 then "a" else "z")) termTag model))) base [4, 5]
    focusOn termTag (unlogged (removeWindow byTitle byShownOrder (window 5) titled)) @?= Just (window 4)

historyOrder :: IO ()
historyOrder = do
    focusedInTurn <- buildFocusedInTurn
    focusHistoryOn termTag focusedInTurn @?= Just [window 2, window 3, window 1]
    focusHistoryOn wwwTag focusedInTurn @?= Just []
    assertNothing "the focus history of a tag that does not exist" (focusHistoryOn ghostTag focusedInTurn)

builtInNames :: IO ()
builtInNames = do
    range <- assertJust "the range of the default ratio alone" (ratioRange defaultMasterRatio defaultMasterRatio)
    for_ [countEdgeName countStaysPut, countEdgeName countClampsAtZero, ratioEdgeName stayPut, ratioEdgeName (clampWithin range), ratioEdgeName (clampAndReturn range), departureName focusNeighbor, departureName focusRecent, landingName landPointed, landingName landFirstViewed, landingName landAllViewed, refocusName refocusUnder, refocusName refocusNearest, steppingName stepWrapping, steppingName stepStopping, steppingName stepNonEmpty, outputStartName startOnFirst, outputOrderName byPosition, outputOrderName byLeftEdge, outputOrderName (byListed []), outputOrderName (byListed [left, right]), viewOrderName byShownOrder, viewOrderName byLastViewed, placeName atMaster, placeName aboveFocus, placeName belowFocus, placeName atEnd, bordersName alwaysBorders, bordersName smartBorders, bordersName noBorderWhenAlone] $ \name ->
        mkChoiceName (choiceNameText name) @?= Right name

-- | The output shows @term@ and then @www@.
opensWhereLanded :: IO ()
opensWhereLanded = do
    let shown = baseShowingWww
    let open lands = unlogged (openWindow defaultArrival lands byShownOrder (window 2) (plainProps "two") shown)
        twice = landing (valid (mkChoiceName "twice")) (\new -> newWindowViewed new <> newWindowViewed new)
    viewedOn left shown @?= [termTag, wwwTag]
    fmap (tagsOf (window 2)) (open landFirstViewed) @?= Right (Just (termTag :| []))
    fmap (tagsOf (window 2)) (open landAllViewed) @?= Right (Just (termTag :| [wwwTag]))
    fmap (tagsOf (window 2)) (open landLastViewed) @?= Right (Just (wwwTag :| []))
    fmap (tagsOf (window 2)) (open twice) @?= Right (Just (termTag :| [wwwTag]))
    -- On each tag it opens on, the window arrives as the arrival says: here, as the master with the focus.
    fmap (\model -> (focusOn termTag model, focusOn wwwTag model)) (open landAllViewed) @?= Right (Just (window 2), Just (window 2))
    assertLeft "the open of a known window" (unlogged (openWindow defaultArrival landAllViewed byShownOrder (window 1) (plainProps "one") shown)) >>= (@?= OpenWindowExists (window 1))
    -- With no output the window waits, on no tag, for one to connect.
    let waited = unlogged (openWindow defaultArrival landAllViewed byShownOrder (window 2) (plainProps "two") emptyModel)
    fmap waitingWindows waited @?= Right [window 2]
    fmap (tagsOf (window 2)) waited @?= Right Nothing
    fmap windowIds waited @?= Right [window 2]

{- | The output shows @term@, with window 1, and then @www@, with window 2.
A new window with the focus takes the output's focus too.
-}
landingPoints :: IO ()
landingPoints = do
    let joined = baseShowingWww
    shown <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag joined)
    let open arrival lands model = unlogged (openWindow arrival lands byShownOrder (window 3) (plainProps "three") model)
    pointing shown @?= (Just termTag, Just (window 1))
    -- The default lands on the pointed tag.
    onTerm <- assertRight "the model after window 3 opens on the pointed term" (open defaultArrival landPointed shown)
    (tagsOf (window 3) onTerm, pointing onTerm) @?= (Just (termTag :| []), (Just termTag, Just (window 3)))
    onWww <- assertRight "the model with the focus on window 2" (focusShown byShownOrder (window 2) shown)
    pointing onWww @?= (Just wwwTag, Just (window 2))
    landed <- assertRight "the model after window 3 opens on the pointed www" (open defaultArrival landPointed onWww)
    (tagsOf (window 3) landed, pointing landed) @?= (Just (wwwTag :| []), (Just wwwTag, Just (window 3)))
    -- On a tag that is not pointed, a window with the focus points the output there.
    onFirst <- assertRight "the model after window 3 opens on term" (open defaultArrival landFirstViewed onWww)
    pointing onFirst @?= (Just termTag, Just (window 3))
    -- Without the focus, the pointer and the output's focus stay.
    quiet <- assertRight "the model after window 3 opens on term without the focus" (open (Arrival atMaster False) landFirstViewed onWww)
    pointing quiet @?= (Just wwwTag, Just (window 2))
    -- On several shown tags, the pointer stays where it is among them.
    onBoth <- assertRight "the model after window 3 opens on both" (open defaultArrival landAllViewed onWww)
    (tagsOf (window 3) onBoth, pointing onBoth) @?= (Just (termTag :| [wwwTag]), (Just wwwTag, Just (window 3)))

{- | The output shows @term@, with windows 3 and 1, and then @www@, with
window 2, so it shows 3, 1 and 2 in that order.
-}
closePassesAcrossShown :: IO ()
closePassesAcrossShown = do
    shown <- buildThreeShowingWww
    visibleOn left shown @?= [window 3, window 1, window 2]
    onOne <- assertRight "the model with the focus on window 1" (focusShown byShownOrder (window 1) shown)
    pointing onOne @?= (Just termTag, Just (window 1))
    -- The next shown window is on www: it takes the focus there, and the output points at www.
    let closedNeighbor = unlogged (removeWindow focusNeighbor byShownOrder (window 1) onOne)
    pointing closedNeighbor @?= (Just wwwTag, Just (window 2))
    -- term still passes its own focus as its departure says.
    focusOn termTag closedNeighbor @?= Just (window 3)
    -- A recent departure takes the window focused most recently on any shown tag.
    pointing (unlogged (removeWindow focusRecent byShownOrder (window 1) onOne)) @?= (Just termTag, Just (window 3))
    -- Shown with www first, the focus history still decides: window 3, focused after window 2.
    outputFocus byLastViewed left (unlogged (removeWindow focusRecent byLastViewed (window 1) onOne)) @?= Just (window 3)
    visibleIn byLastViewed left onOne @?= [window 2, window 3, window 1]
    -- A window that is not the output's focus moves neither the focus nor the pointer.
    let closedOther = unlogged (removeWindow focusNeighbor byShownOrder (window 2) onOne)
    pointing closedOther @?= (Just termTag, Just (window 1))

{- | The output shows @term@, with windows 1 and 2, and then @www@, with
window 3. Focused in turn 1, 3 and 2, window 2 closes, and 'focusRecent'
gives the output's focus to window 3 on @www@, focused after window 1.
-}
closeFocusesRecentAcross :: IO ()
closeFocusesRecentAcross = do
    let opened = foldl (\m (n, tag) -> valid (insertWindow defaultArrival (window n) (plainProps "w") tag m)) baseShowingWww [(2, termTag), (3, wwwTag)]
        closedAfter :: [Word64] -> Model
        closedAfter numbers = unlogged (removeWindow focusRecent byShownOrder (window 2) (foldl (\m n -> valid (focusShown byShownOrder (window n) m)) opened numbers))
    pointing (closedAfter [1, 3, 2]) @?= (Just wwwTag, Just (window 3))
    -- Positive control: with window 1 focused after window 3, window 1 takes it.
    pointing (closedAfter [3, 1, 2]) @?= (Just termTag, Just (window 1))

{- | The output shows @term@, with windows 3 and 1, and then @www@, with
window 2, with the focus on window 1. Window 1 leaves @term@ in each way
a window can leave a tag.
-}
leavingPassesAcrossShown :: IO ()
leavingPassesAcrossShown = do
    shown <- buildThreeShowingWww
    onOne <- assertRight "the model with the focus on window 1" (focusShown byShownOrder (window 1) shown)
    -- Off the view, the focus passes to the next window shown, window 2 on www, as a close passes it.
    moved <- assertRight "the model after window 1 moves to ghost" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder ghostTag (window 1) onOne)
    pointing moved @?= (Just wwwTag, Just (window 2))
    onGhost <- assertRight "the model with window 1 on ghost too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder ghostTag (window 1) onOne))
    pointing onGhost @?= (Just termTag, Just (window 1))
    toggled <- assertRight "the model after window 1 leaves term by a toggle" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) onGhost))
    pointing toggled @?= (Just wwwTag, Just (window 2))
    closed <- assertMatch "the close of window 1 on term" staysOpen (unlogged (closeHere focusNeighbor byShownOrder termTag (window 1) onGhost))
    pointing closed @?= (Just wwwTag, Just (window 2))
    -- Still shown on www, window 1 keeps the focus, and the output points at www.
    movedShown <- assertRight "the model after window 1 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) onOne)
    pointing movedShown @?= (Just wwwTag, Just (window 1))
    onWww <- assertRight "the model with window 1 on www too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder wwwTag (window 1) onOne))
    pointing onWww @?= (Just termTag, Just (window 1))
    offTerm <- assertRight "the model after window 1 leaves term, still on www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) onWww))
    pointing offTerm @?= (Just wwwTag, Just (window 1))
    -- A window that is not the output's focus moves neither the focus nor the pointer.
    movedOther <- assertRight "the model after window 3 moves to ghost" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder ghostTag (window 3) onOne)
    pointing movedOther @?= (Just termTag, Just (window 1))

{- | An output that points at an empty tag takes its focus from a shown tag
with windows. Each way the focused window can leave keeps to the rules of
a window action and a tag action, and the pointer stays on an empty tag
only while it was already empty.
-}
emptyPointedFocus :: IO ()
emptyPointedFocus = do
    three <- buildThree
    withFour <- assertRight "the model after window 4 opens on www" (insertWindow defaultArrival (window 4) (plainProps "four") wwwTag three)
    onOne <- assertRight "the model with term's own focus on window 1" (focusWindow termTag (window 1) withFour)
    ghostAlone <- assertRight "the model that shows ghost alone" (viewTag ghostTag onOne)
    withTerm <- assertRight "the model that shows term beside ghost" (viewToggle testHiding termTag ghostAlone)
    shown <- assertRight "the model that shows www too" (viewToggle testHiding wwwTag withTerm)
    pointing shown @?= (Just ghostTag, Just (window 1))
    visibleOn left shown @?= [window 3, window 1, window 4, window 2]
    -- A tag action: term leaves and takes window 1 off the screen, so the
    -- window now under its middle takes the focus, window 2, not www's own
    -- focus, window 4.
    termGone <- assertRight "the model after term leaves the view" (viewToggle testHiding termTag shown)
    pointing termGone @?= (Just wwwTag, Just (window 2))
    -- A window action on an output pointing at an empty tag: the recent
    -- focus comes from the tag that holds the output's focus.
    withFive <- assertRight "the model after window 5 opens on term" (insertWindow defaultArrival (window 5) (plainProps "five") termTag onOne)
    recent <- assertRight "the model with term's focus on 3, then 1" (focusWindow termTag (window 3) withFive >>= focusWindow termTag (window 1))
    ghostAgain <- assertRight "the model that shows ghost alone again" (viewTag ghostTag recent)
    termBeside <- assertRight "the model that shows term beside ghost again" (viewToggle testHiding termTag ghostAgain)
    pointing termBeside @?= (Just ghostTag, Just (window 1))
    outputFocus byShownOrder left (unlogged (removeWindow focusRecent byShownOrder (window 1) termBeside)) @?= Just (window 3)

{- | The pointer leaves a tag that a window action just emptied, and a moved
focused window takes the focus of a hidden tag it was on already.
-}
emptiedPointedTag :: IO ()
emptiedPointedTag = do
    let joined = baseShowingWww
    withTwo <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag joined)
    onBoth <- assertRight "the model with window 1 on www too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder wwwTag (window 1) withTwo))
    pointing onBoth @?= (Just termTag, Just (window 1))
    -- term had window 1 alone: once it leaves term, the output points at www, which still shows it.
    offTerm <- assertRight "the model after window 1 leaves term" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) onBoth))
    pointing offTerm @?= (Just wwwTag, Just (window 1))
    -- Window 1 is also on the hidden ghost, where window 5 has the focus.
    onGhost <- assertRight "the model with window 1 on ghost too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder ghostTag (window 1) base))
    withFive <- assertRight "the model after window 5 opens on ghost" (insertWindow defaultArrival (window 5) (plainProps "five") ghostTag onGhost)
    focusOn ghostTag withFive @?= Just (window 5)
    moved <- assertRight "the model after window 1 moves to ghost" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder ghostTag (window 1) withFive)
    focusOn ghostTag moved @?= Just (window 1)
    -- Window 1 is www's focus too: the output's focus does not move, and the pointer still leaves term.
    sharedFocus <- assertRight "the model with window 1 on www as its focus" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) withTwo))
    (pointing sharedFocus, focusOn wwwTag sharedFocus) @?= ((Just termTag, Just (window 1)), Just (window 1))
    assertRight "the model after window 1 leaves term, www's focus" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) sharedFocus)) >>= (@?= (Just wwwTag, Just (window 1))) . pointing
    assertMatch "the close of window 1 on term, www's focus" staysOpen (unlogged (closeHere focusNeighbor byShownOrder termTag (window 1) sharedFocus)) >>= (@?= (Just wwwTag, Just (window 1))) . pointing

{- | The output points at the empty @www@ and shows @term@ beside it, so
its focus is window 1, @term@'s. A tag that joins first in the view
order, or a window that lands on @www@ without the focus, keeps the
focus on window 1: the output points at @term@, which holds it, unless
the tag now first holds window 1 too.
-}
quietKeepsFocus :: IO ()
quietKeepsFocus = do
    onGhost <- assertRight "the model with window 5 on the hidden ghost" (insertWindow defaultArrival (window 5) (plainProps "five") ghostTag base)
    alone <- assertRight "the model that shows www alone" (viewTag wwwTag onGhost)
    beside <- assertRight "the model that shows term beside www" (viewToggle (hidingIn byLastViewed) termTag alone)
    (pointedOn left beside, outputFocus byShownOrder left beside) @?= (Just wwwTag, Just (window 1))
    -- ghost joins last viewed, so it comes first in that order, and its window 5 is not the focus.
    joined <- assertRight "the model after ghost joins" (viewToggle (hidingIn byLastViewed) ghostTag beside)
    (pointedOn left joined, outputFocus byLastViewed left joined) @?= (Just termTag, Just (window 1))
    -- With window 1 on ghost too, the pointer stays on www, and window 1 takes ghost's focus, as when a tag that is not pointed leaves.
    onBoth <- assertRight "the model with window 1 on ghost too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder ghostTag (window 1) beside))
    focusOn ghostTag onBoth @?= Just (window 5)
    joinedBoth <- assertRight "the model after ghost joins, holding window 1" (viewToggle (hidingIn byLastViewed) ghostTag onBoth)
    (pointedOn left joinedBoth, outputFocus byLastViewed left joinedBoth, focusOn ghostTag joinedBoth) @?= (Just wwwTag, Just (window 1), Just (window 1))
    -- When term, not pointed, leaves, window 1 stays shown on spare, and ghost, now first with a window, does not hold it: the output points at spare.
    let spareTag = TagId left (tagNamed "spare")
    four <- assertRight "the model that shows ghost and spare too" (viewToggle testHiding ghostTag beside >>= viewToggle testHiding spareTag)
    onSpare <- assertRight "the model with window 1 on spare too" (unlogged (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder spareTag (window 1) four))
    pointing onSpare @?= (Just wwwTag, Just (window 1))
    termLeft <- assertRight "the model after term leaves" (viewToggle testHiding termTag onSpare)
    (pointing termLeft, focusOn ghostTag termLeft) @?= ((Just spareTag, Just (window 1)), Just (window 5))
    -- A window that lands on www without the focus leaves it on window 1.
    opened <- assertRight "the model after window 2 opens on www without the focus" (unlogged (openWindow (Arrival atEnd False) landPointed byShownOrder (window 2) (plainProps "two") beside))
    windowsOn wwwTag opened @?= Just [window 2]
    pointing opened @?= (Just termTag, Just (window 1))

{- | The output shows @term@, with windows 3 and 1, and then @www@, with
window 2, with the focus on window 1. Window 3 comes to another tag.
-}
arrivingTakesFocus :: IO ()
arrivingTakesFocus = do
    shown <- buildThreeShowingWww
    onOne <- assertRight "the model with the focus on window 1" (focusShown byShownOrder (window 1) shown)
    let quietly = Arrival atMaster False
    -- Moved to www with the focus, window 3 takes the output's focus there.
    moved <- assertRight "the model after window 3 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) onOne)
    pointing moved @?= (Just wwwTag, Just (window 3))
    movedQuietly <- assertRight "the model after window 3 moves to www without the focus" (unlogged $ moveToTag quietly focusNeighbor byShownOrder wwwTag (window 3) onOne)
    pointing movedQuietly @?= (Just termTag, Just (window 1))
    -- Joined to www, it is still on the pointed term: the pointer stays, and the focus is window 3.
    joined <- assertRight "the model after window 3 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) onOne))
    pointing joined @?= (Just termTag, Just (window 3))
    joinedQuietly <- assertRight "the model after window 3 joins www without the focus" (unlogged (toggleTag quietly focusNeighbor byShownOrder wwwTag (window 3) onOne))
    pointing joinedQuietly @?= (Just termTag, Just (window 1))
    -- On a tag the output does not show, the output's focus stays.
    hidden <- assertRight "the model after window 3 joins ghost" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder ghostTag (window 3) onOne))
    pointing hidden @?= (Just termTag, Just (window 1))
    -- On the hidden tag it took that tag's focus, so viewing the tag focuses it.
    focusOn ghostTag hidden @?= Just (window 3)
    assertRight "the model after the view of ghost" (viewTag ghostTag hidden) >>= (@?= (Just ghostTag, Just (window 3))) . pointing
    -- The output's focused window keeps the focus where it lands, whatever the arrival says.
    withFive <- assertRight "the model with window 5 on ghost" (insertWindow defaultArrival (window 5) (plainProps "five") ghostTag shown)
    onThree <- assertRight "the model with the focus on window 3" (focusShown byShownOrder (window 3) withFive)
    focusOn ghostTag onThree @?= Just (window 5)
    away <- assertRight "the model after window 3 moves to ghost without the arrival's focus" (unlogged $ moveToTag quietly focusNeighbor byShownOrder ghostTag (window 3) onThree)
    focusOn ghostTag away @?= Just (window 3)
    withSix <- assertRight "the model with window 6 on the right output's term" (insertWindow defaultArrival (window 6) (plainProps "six") (TagId right term) (unlogged (connectOutput defaultConnection spec right screen shown)))
    twoOutputs <- assertRight "the model with the focus on window 3 and a second output" (focusShown byShownOrder (window 3) withSix)
    outputFocus byShownOrder right twoOutputs @?= Just (window 6)
    across <- assertRight "the model after window 3 moves to the right output's term" (unlogged $ moveToTag quietly focusNeighbor byShownOrder (TagId right term) (window 3) twoOutputs)
    (pointedOn right across, outputFocus byShownOrder right across) @?= (Just (TagId right term), Just (window 3))

{- | From a 100-pixel square at the origin, whose middle is (50, 50), to
windows around it.
-}
refocusPicks :: IO ()
refocusPicks = do
    let from = Rect 0 0 100 100
        pick :: Refocus -> NonEmpty (Char, Rect) -> Char
        pick choice shown = refocusPick choice Refocusing{refocusingFrom = from, refocusingShown = shown, refocusingOnTop = []}
        holding = ('b', Rect 0 0 60 60) :| [('a', Rect 200 0 50 50), ('c', Rect 40 40 10 10)]
    -- b and c both hold the middle: under takes the first of them; c's middle is the nearest.
    pick refocusUnder holding @?= 'b'
    pick refocusNearest holding @?= 'c'
    -- A rectangle holds a point on its edge, even when another middle is nearer.
    let edge = ('e', Rect 51 0 40 40) :| [('d', Rect 50 50 100 100)]
    pick refocusUnder edge @?= 'd'
    pick refocusNearest edge @?= 'e'
    -- With none under the middle, under takes the nearest too, and of two as near the first.
    let apart = ('a', Rect 200 200 10 10) :| [('f', Rect 100 0 10 10), ('g', Rect 0 100 10 10)]
    pick refocusUnder apart @?= 'f'
    pick refocusNearest apart @?= 'f'

{- | The model's never-empty map is strict: storing a value evaluates it.
A lazy map would let a long session pile up unevaluated updates.
-}
storedStrictly :: IO ()
storedStrictly = do
    let one = NonEmptyMap.singleton term (0 :: Integer)
    assertThrows_ @ThrownWhenForced "the insert of a value that cannot be evaluated" (evaluate (NonEmptyMap.insert www unevaluated one))
    assertThrows_ @ThrownWhenForced "the change to a value that cannot be evaluated" (evaluate (NonEmptyMap.adjust (const unevaluated) term one))
    assertDoesNotThrow_ "a map of evaluated values" (evaluate one)
    let views = PointedMap.singleton term (0 :: Integer)
    assertThrows_ @ThrownWhenForced "the views of a value that cannot be evaluated" (evaluate (PointedMap.singleton term unevaluated))
    assertThrows_ @ThrownWhenForced "the insert of a view that cannot be evaluated" (evaluate (PointedMap.insert www unevaluated views))
    assertThrows_ @ThrownWhenForced "the new value of the pointed view that cannot be evaluated" (evaluate (PointedMap.insert term unevaluated views))
    assertDoesNotThrow_ "views of evaluated values" (evaluate views)
  where
    unevaluated :: Integer
    unevaluated = throwsWhenForced

-- | Change what the model stores for one window. A window the model does not hold fails the test.
onWindow :: (HasCallStack) => WindowId -> (Window -> IO Window) -> Model -> IO Model
onWindow w change model = do
    known <- withDetail (show w) (assertJust "the window the model stores under the id" (IndexedMap.lookup w (modelWindows model)))
    changed <- change known
    pure (putWindow w changed model)

{- | Windows 1 and 2 open while no output is connected, and so wait. The
output connects, but nothing has placed them yet.
-}
waitingWindow :: IO ()
waitingWindow = do
    let open :: (HasCallStack) => Word64 -> Model -> IO Model
        open n model = withDetail (show n) (assertRight "the model after a window opens with no output" (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window n) (plainProps "w") model)))
    waiting <- open 1 emptyModel >>= open 2
    let connected = unlogged (connectOutput defaultConnection (term :| [www]) left screen waiting)
    waitingWindows waiting @?= [window 1, window 2]
    -- With no output still, placing changes nothing.
    observe (unlogged (placeWaiting defaultArrival landFirstViewed byShownOrder waiting)) @?= observe waiting
    waitingWindows (unlogged (placeWaiting defaultArrival landFirstViewed byShownOrder waiting)) @?= [window 1, window 2]
    -- Once the output shows a tag, both land there in the order they opened, so the later one is the master.
    let placed = unlogged (placeWaiting defaultArrival landFirstViewed byShownOrder connected)
    waitingWindows placed @?= []
    windowsOn termTag placed @?= Just [window 2, window 1]
    -- A waiting window is on no tag: it cannot take another or be closed on one, and a move gives it a place.
    assertNothing "the tags of a window the model does not hold" (tagsOf (window 1) connected)
    assertLeft "the toggle of a tag on a waiting window" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) connected)) >>= (@?= ToggleTagWaiting (window 1))
    assertLeft "the close of a waiting window on a tag" (unlogged (closeHere focusNeighbor byShownOrder termTag (window 1) connected)) >>= (@?= CloseHereNotOnTag (window 1) termTag)
    moved <- assertRight "the model after the waiting window 1 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) connected)
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    waitingWindows moved @?= [window 2]
    -- Closed while it waits, it is gone.
    windowIds (unlogged (removeWindow focusNeighbor byShownOrder (window 1) waiting)) @?= [window 2]
    waitingWindows (unlogged (removeWindow focusNeighbor byShownOrder (window 1) waiting)) @?= [window 2]

-- Log records -----------------------------------------------------------

landingRecords :: IO ()
landingRecords = do
    let connected = unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)
    debugFacts (openWindow defaultArrival landPointed byShownOrder (window 1) (plainProps "one") connected)
        @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])]
    -- On every viewed tag, the tags come in the pick's order, first first.
    debugFacts (openWindow defaultArrival landAllViewed byShownOrder (window 2) (plainProps "two") baseShowingWww)
        @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term, www")])]
    map recordMessage (snd (runLogW (Filter (Through Debug) []) (openWindow defaultArrival landPointed byShownOrder (window 1) (plainProps "one") connected))) @?= ["a new window lands on an output"]

waitingRecords :: IO ()
waitingRecords = do
    debugFacts (openWindow defaultArrival landFirstViewed byShownOrder (window 2) (plainProps "two") emptyModel)
        @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 2))])]
    map recordMessage (snd (runLogW (Filter (Through Debug) []) (openWindow defaultArrival landFirstViewed byShownOrder (window 2) (plainProps "two") emptyModel))) @?= ["a new window waits for an output"]
    -- Positive control: a refused open makes none.
    debugFacts (openWindow defaultArrival landPointed byShownOrder (window 1) (plainProps "one") base) @?= []

placeWaitingRecords :: IO ()
placeWaitingRecords = do
    let first = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 1) (plainProps "one") emptyModel))
        waiting = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 2) (plainProps "two") first))
    -- With no output still, nothing lands, and nothing is recorded.
    debugFacts (placeWaiting defaultArrival landFirstViewed byShownOrder waiting) @?= []
    let connected = unlogged (connectOutput defaultConnection (term :| [www]) left screen waiting)
    debugFacts (placeWaiting defaultArrival landFirstViewed byShownOrder connected)
        @?= [ (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])
            , (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])
            ]

connectRecords :: IO ()
connectRecords = do
    debugFacts (connectOutput defaultConnection (term :| [www]) left screen emptyModel)
        @?= [(Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "term")])]
    let connected = unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)
    -- Positive control: a reconnect only changes the rectangle.
    debugFacts (connectOutput defaultConnection (www :| [ghost]) left (Rect 0 0 800 600) connected) @?= []

passFocusRecords :: IO ()
passFocusRecords = do
    three <- buildThree
    debugFacts (removeWindow focusNeighbor byShownOrder (window 3) three)
        @?= [ (Debug, "wm.core", [Field "window" (WindowValue (window 3)), Field "tag" (TextValue "term"), Field "output" (TextValue "left"), Field "to" (WindowValue (window 1))])
            , (Debug, "wm.core", [Field "output" (TextValue "left"), Field "window" (WindowValue (window 3)), Field "to" (WindowValue (window 1))])
            ]
    -- Positive controls: a window that had no focus, and an unknown window, pass nothing.
    debugFacts (removeWindow focusNeighbor byShownOrder (window 1) three) @?= []
    debugFacts (removeWindow focusNeighbor byShownOrder (window 9) three) @?= []

{- | Window 1 on @term@ and @www@, with @term@'s focus, and window 2 on
@term@; the output shows both tags.
-}
windowOnBothFocused :: Model
windowOnBothFocused =
    valid
        ( focusWindow
            termTag
            (window 1)
            ( valid
                ( unlogged
                    ( toggleTag
                        (Arrival atEnd False)
                        focusNeighbor
                        byShownOrder
                        wwwTag
                        (window 1)
                        (valid (insertWindow defaultArrival (window 2) (plainProps "two") termTag baseShowingWww))
                    )
                )
            )
        )

toggleRecords :: IO ()
toggleRecords = do
    -- Leaving @term@ passes its focus to window 2. The output still shows
    -- window 1 on @www@, so its focus passes nothing.
    debugFacts (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) windowOnBothFocused)
        @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "tag" (TextValue "term"), Field "output" (TextValue "left"), Field "to" (WindowValue (window 2))])]
    -- Positive control: adding a tag passes nothing.
    debugFacts (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder wwwTag (window 2) (valid (insertWindow defaultArrival (window 2) (plainProps "two") termTag baseShowingWww))) @?= []

closeHereRecords :: IO ()
closeHereRecords = do
    three <- buildThree
    -- The last tag closes the window, and passes nothing here.
    assertMatch_ "the close of window 3 on its only tag" (matching "a window that closes" (\case Right ClosesWindow -> Just (); _ -> Nothing)) (unlogged (closeHere focusNeighbor byShownOrder termTag (window 3) three))
    debugFacts (closeHere focusNeighbor byShownOrder termTag (window 3) three) @?= []
    -- The pass comes later, through removeWindow.
    debugFacts (removeWindow focusNeighbor byShownOrder (window 3) three)
        @?= [ (Debug, "wm.core", [Field "window" (WindowValue (window 3)), Field "tag" (TextValue "term"), Field "output" (TextValue "left"), Field "to" (WindowValue (window 1))])
            , (Debug, "wm.core", [Field "output" (TextValue "left"), Field "window" (WindowValue (window 3)), Field "to" (WindowValue (window 1))])
            ]
    -- Staying open on @www@ passes @term@'s focus, and only that.
    debugFacts (closeHere focusNeighbor byShownOrder termTag (window 1) windowOnBothFocused)
        @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "tag" (TextValue "term"), Field "output" (TextValue "left"), Field "to" (WindowValue (window 2))])]

moveToTagRecords :: IO ()
moveToTagRecords = do
    three <- buildThree
    debugFacts (moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) three)
        @?= [ (Debug, "wm.core", [Field "window" (WindowValue (window 3)), Field "tag" (TextValue "term"), Field "output" (TextValue "left"), Field "to" (WindowValue (window 1))])
            , (Debug, "wm.core", [Field "output" (TextValue "left"), Field "window" (WindowValue (window 3)), Field "to" (WindowValue (window 1))])
            ]
    -- Positive control: a move onto the tag the window is on passes nothing.
    debugFacts (moveToTag defaultArrival focusNeighbor byShownOrder termTag (window 3) three) @?= []

updateRecords :: IO ()
updateRecords = do
    let first = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 1) (plainProps "one") emptyModel))
        waiting = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 2) (plainProps "two") first))
        (_, records) = runLogW (Filter (Through Debug) []) (update defaultConfig (Event (Time 99) (OutputConnected left screen)) waiting)
    map recordFacts records
        @?= [ (Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "1")])
            , (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "1")])
            , (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "1")])
            ]
