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
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Ord (comparing)
import Data.Text qualified as Text
import Data.Word (Word64)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, annotateShow, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import ModelFocusTest qualified
import ModelMoveTest qualified
import ModelTagsTest qualified
import Test.Assert (ThrownWhenForced, assertDistinct, assertDoesNotThrow_, assertElem, assertJust, assertLeft, assertLength, assertMatch, assertNotElem, assertNothing, assertRight, assertRight_, assertSameElements, assertThrows_, matching, throwsWhenForced, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.ChoiceName
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout
import WMonad.Core.Model
import WMonad.Core.Model.Spot
import WMonad.Core.Model.Stored
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Core.NonEmptyMap qualified as NonEmptyMap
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
            "operations"
            [ testProperty "an output has the focus exactly while one is connected" focusIsConnected
            , testProperty "connecting an output moves the focus only to a new output that takes it" connectKeepsFocus
            , testCase "a new output shows the tag its start picks, and takes the focus if its connection says so" connectionChoices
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
            , testCase "a window that leaves a tag passes the tag's focus to the next window" leavePassesFocus
            , testCase "a leaving window can pass the focus to the window focused before it" leaveFocusesRecent
            , testCase "a config's own departure picks among the staying windows" ownChoice
            , testCase "a tag's focus history starts with its focus, then the most recent" historyOrder
            , testCase "the library's choices are named by the name rule" builtInNames
            , testCase "a new window opens on the viewed tags its landing picks, each once" opensWhereLanded
            , testCase "a waiting window lands in its opening order, takes a place by a move, and has no tag before" waitingWindow
            , testCase "a window on two viewed tags shows once, where the first tag has it" visibleOnce
            , testCase "a view order says whose windows come first when an output shows two tags" viewOrders
            , testProperty "every view order shows the same windows, each once" viewOrdersShowAll
            , testCase "a tag's focus need not be its master" focusNotMaster
            , testCase "a window's spots and an output's views hold no unevaluated value" storedStrictly
            ]
        , ModelTagsTest.tests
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

-- Operations -------------------------------------------------------------

focusIsConnected :: Property
focusIsConnected = property $ do
    ops <- forAll (Gen.list (Range.linear 0 60) genOp)
    for_ (scanl applyOp emptyModel ops) $ \model -> do
        annotateShow model
        case focusedOutput model of
            Nothing -> outputIds model === []
            Just output -> assertElem "the connected outputs" output (outputIds model)

{- | A new output takes the focus only when its connection says so, and
an output that connects again never moves the focus.
-}
connectKeepsFocus :: Property
connectKeepsFocus = property $ do
    model <- forAll genModel
    connection <- forAll genConnection
    output <- forAll genOutputId
    after <- connectOutput connection <$> forAll genNames <*> pure output <*> forAll genRect <*> pure model
    case focusedOutput model of
        Nothing -> assertLength "the outputs once the first one connects" 1 (outputIds after)
        Just focused
            | output `notElem` outputIds model && connectionFocus connection -> focusedOutput after === Just output
            | otherwise -> focusedOutput after === Just focused

focusByNumber :: IO ()
focusByNumber = do
    let two = connectOutput defaultConnection (term :| []) right screen base
        portrait = outputNamed "portrait"
    onRight <- assertRight "the model after the focus goes to the right output" (focusOutput right two)
    focusedOutput two @?= Just left
    focusedOutput onRight @?= Just right
    -- A third output, and the first one again, leave the focus where it is.
    focusedOutput (connectOutput defaultConnection (term :| []) portrait screen onRight) @?= Just right
    focusedOutput (connectOutput defaultConnection (term :| []) left screen onRight) @?= Just right
    backOnLeft <- assertRight "the model after the focus returns to the left output" (focusOutput left onRight)
    focusedOutput backOnLeft @?= Just left
    -- Focusing the focused output again keeps it there, and an output that is not connected is refused.
    stillOnRight <- assertRight "the model after the focused output is focused again" (focusOutput right onRight)
    focusedOutput stillOnRight @?= Just right
    assertLeft "the focus of an output that is not connected" (focusOutput portrait two) >>= (@?= FocusNotConnected portrait)

firstOutput :: IO ()
firstOutput = do
    let model = connectOutput defaultConnection (term :| [www]) right (Rect 1920 0 1920 1080) (connectOutput defaultConnection (term :| [www]) left screen emptyModel)
    focusedOutput model @?= Just left
    outputIds model @?= [left, right]
    tagIds model @?= [termTag, wwwTag, TagId right term, TagId right www]
    viewedOn left model @?= [termTag]
    viewedOn right model @?= [TagId right term]
    rectOf right model @?= Just (Rect 1920 0 1920 1080)
    assertNothing "the focused output of a model with no outputs" (focusedOutput emptyModel)
    viewedOn left emptyModel @?= []

{- | The right output starts on @www@ when a config's own start picks the
tag by the output, and takes the focus when the connection says so. An
output that connects again keeps what it shows and does not take the
focus.
-}
connectionChoices :: IO ()
connectionChoices = do
    let byOutput = OutputStart{outputStartName = valid (mkChoiceName "by output"), outputStartPick = \new -> case newOutputTags new of first :| rest -> if newOutputId new == right then fromMaybe first (listToMaybe rest) else first}
        taking = Connection{connectionStart = byOutput, connectionFocus = True}
        two = connectOutput taking (term :| [www]) right screen base
    viewedOn right two @?= [TagId right www]
    focusedOutput two @?= Just right
    viewedOn right (connectOutput defaultConnection (term :| [www]) right screen base) @?= [TagId right term]
    focusedOutput (connectOutput defaultConnection (term :| [www]) right screen base) @?= Just left
    -- Connecting the left output again with a taking connection changes neither its view nor the focus.
    let back = connectOutput taking (term :| [www]) left screen two
    viewedOn left back @?= [termTag]
    focusedOutput back @?= Just right

reconnect :: IO ()
reconnect = do
    let resized = connectOutput defaultConnection (www :| [ghost]) left (Rect 0 0 800 600) base
    rectOf left resized @?= Just (Rect 0 0 800 600)
    viewedOn left resized @?= viewedOn left base
    windowsOn termTag resized @?= Just [window 1]
    tagIds resized @?= [ghostTag, termTag, wwwTag]
    focusedOutput resized @?= Just left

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
    assertNothing "the windows on the tag once its one window left" (windowsOn away (removeWindow focusNeighbor (window 2) model))
    tagIds (removeWindow focusNeighbor (window 2) model) @?= tagIds base
    -- A tag that only a view names exists too.
    viewed <- assertRight "the model that shows ghost beside term" (viewToggle ghostTag base)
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
    let after = removeWindow focusNeighbor w model
        (tags, windows) = observe model
    assertNotElem "the windows after the removal" w (windowIds after)
    let gone = [(tag, ws) | (tag, ws) <- tags, tag `notElem` tagIds after]
    observe after === ([(tag, fmap (filter (/= w)) ws) | (tag, ws) <- tags, tag `elem` tagIds after], filter ((/= w) . fst) windows)
    -- A tag goes only when the removed window was the one thing that kept it.
    map snd gone === map (const (Just [w])) gone

-- | Window 1 is on both tags that the output shows, between window 3 on one and window 2 on the other.
visibleOnce :: IO ()
visibleOnce = do
    withTwo <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    both <- assertRight "the model after window 1 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 1) withTwo)
    withThree <- assertRight "the model after window 3 opens on term" (insertWindow defaultArrival (window 3) (plainProps "three") termTag both)
    onWww <- assertRight "the model after the view of www" (viewTag wwwTag withThree)
    wwwFirst <- assertRight "the model that shows term after www" (viewToggle termTag onWww)
    termFirst <- assertRight "the model that shows www after term" (viewToggle wwwTag withThree)
    tagsOf (window 1) both @?= Just (termTag :| [wwwTag])
    -- The views come in the order of their ranks, not of their names.
    viewedOn left wwwFirst @?= [wwwTag, termTag]
    visibleOn left wwwFirst @?= [window 1, window 2, window 3]
    viewedOn left termFirst @?= [termTag, wwwTag]
    visibleOn left termFirst @?= [window 3, window 1, window 2]
    visibleOn left base @?= [window 1]
    visibleOn right base @?= []

-- | Change a placed window's spots, as a test does by hand. A waiting window fails the test.
onSpots :: (HasCallStack) => (Spots -> Spots) -> Window -> IO Window
onSpots change known = do
    home <- assertMatch "the placement of the window whose spots change" (matching "a placed window" placed) (windowPlacement known)
    pure known{windowPlacement = Placed home{homeSpots = change (homeSpots home)}}
  where
    placed = \case
        Placed home -> Just home
        Waiting _ -> Nothing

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
            model <- removeWindow focusNeighbor (window gone) <$> focused focus
            pure (windowsOn tag model, focusOn tag model)
    windowsOn tag three @?= Just [window 3, window 2, window 1]
    after 3 3 >>= (@?= (Just [window 2, window 1], Just (window 2)))
    after 2 2 >>= (@?= (Just [window 3, window 1], Just (window 1)))
    after 1 1 >>= (@?= (Just [window 3, window 2], Just (window 2)))
    after 1 2 >>= (@?= (Just [window 3, window 1], Just (window 1)))
    after 3 2 >>= (@?= (Just [window 3, window 1], Just (window 3)))
    assertNothing "the focus on the tag after its only window left" (focusOn tag (removeWindow focusNeighbor (window 1) base))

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
    shared <- assertRight "the model after window 2 joins www" (toggleTag defaultArrival focusNeighbor other (window 2) three)
    focused <- onWindow (window 2) (onSpots (NonEmptyMap.adjust (\spot -> spot{spotFocusedAt = 99}) term)) shared
    onTag focused @?= (Just [window 3, window 2, window 1], Just (window 2))
    toggled <- assertRight "the model after window 2 leaves term by a toggle" (toggleTag defaultArrival focusNeighbor tag (window 2) focused)
    onTag toggled @?= (Just [window 3, window 1], Just (window 1))
    moved <- assertRight "the model after window 2 moves to www" (moveToTag defaultArrival focusNeighbor other (window 2) focused)
    onTag moved @?= (Just [window 3, window 1], Just (window 1))
    closed <- assertMatch "the close of window 2 on its tag" staysOpen (closeHere focusNeighbor tag (window 2) focused)
    onTag closed @?= (Just [window 3, window 1], Just (window 1))
    -- A window that moves to a tag it is on keeps the focus it has there.
    stayed <- assertRight "the model after window 2 moves to term, where it is already" (moveToTag defaultArrival focusNeighbor tag (window 2) focused)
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
    shared <- assertRight "the model after window 2 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 2) three)
    history <- focusedAt 2 99 shared >>= focusedAt 3 50 >>= focusedAt 1 10
    let leaves :: (HasCallStack) => Departure -> IO [(Maybe [WindowId], Maybe WindowId)]
        leaves departure = do
            closed <- assertMatch "the close of window 2 on its tag" staysOpen (closeHere departure tag (window 2) history)
            toggled <- assertRight "the model after window 2 leaves term by a toggle" (toggleTag defaultArrival departure tag (window 2) history)
            moved <- assertRight "the model after window 2 moves to www" (moveToTag defaultArrival departure wwwTag (window 2) history)
            pure
                [ onTag (removeWindow departure (window 2) history)
                , onTag toggled
                , onTag moved
                , onTag closed
                ]
    onTag history @?= (Just [window 3, window 2, window 1], Just (window 2))
    leaves focusNeighbor >>= (@?= replicate 4 (Just [window 3, window 1], Just (window 1)))
    leaves focusRecent >>= (@?= replicate 4 (Just [window 3, window 1], Just (window 3)))
    -- A window without the focus passes nothing, whatever the departure.
    focusOn tag (removeWindow focusRecent (window 1) history) @?= Just (window 2)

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
    let after departure = focusOn termTag (removeWindow departure (window 2) focusedInTurn)
    after focusMaster @?= Just (window 3)
    after focusRecent @?= Just (window 3)
    after focusNeighbor @?= Just (window 1)
    -- The props a pick reads are the staying window's own.
    let byTitle = Departure{departureName = valid (mkChoiceName "title"), departurePick = \leaving -> NonEmpty.head (NonEmpty.sortWith (propsTitle . leavingProps leaving) (leavingRecent leaving))}
    titled <- foldM (\model n -> withDetail (show n) (assertRight "the model after a titled window opens on term" (insertWindow defaultArrival (window n) (plainProps (if n == 4 then "a" else "z")) termTag model))) base [4, 5]
    focusOn termTag (removeWindow byTitle (window 5) titled) @?= Just (window 4)

historyOrder :: IO ()
historyOrder = do
    focusedInTurn <- buildFocusedInTurn
    focusHistoryOn termTag focusedInTurn @?= Just [window 2, window 3, window 1]
    focusHistoryOn wwwTag focusedInTurn @?= Just []
    assertNothing "the focus history of a tag that does not exist" (focusHistoryOn ghostTag focusedInTurn)

builtInNames :: IO ()
builtInNames = do
    range <- assertJust "the range of the default ratio alone" (ratioRange defaultMasterRatio defaultMasterRatio)
    for_ [countEdgeName countStaysPut, countEdgeName countClampsAtZero, ratioEdgeName stayPut, ratioEdgeName (clampWithin range), ratioEdgeName (clampAndReturn range), departureName focusNeighbor, departureName focusRecent, landingName landFirstViewed, landingName landAllViewed, steppingName stepWrapping, steppingName stepStopping, steppingName stepNonEmpty, outputStartName startOnFirst, outputOrderName byPosition, outputOrderName byLeftEdge, outputOrderName (byListed []), outputOrderName (byListed [left, right]), viewOrderName byShownOrder, viewOrderName byLastViewed, placeName atMaster, placeName aboveFocus, placeName belowFocus, placeName atEnd, bordersName alwaysBorders, bordersName smartBorders, bordersName noBorderWhenAlone] $ \name ->
        mkChoiceName (choiceNameText name) @?= Right name

{- | The output shows @term@, with window 1, and then @www@, which joined
the view last, with window 2.
-}
viewOrders :: IO ()
viewOrders = do
    shown <- assertRight "the model that shows www beside term" (viewToggle wwwTag base)
    both <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag shown)
    viewedIn byShownOrder left both @?= [termTag, wwwTag]
    visibleIn byShownOrder left both @?= [window 1, window 2]
    viewedIn byLastViewed left both @?= [wwwTag, termTag]
    visibleIn byLastViewed left both @?= [window 2, window 1]
    visibleOn left both @?= visibleIn byShownOrder left both
    -- A config's own order: by the tag's name, from the end.
    let byName = ViewOrder{viewOrderName = valid (mkChoiceName "name"), viewOrderCompare = flip (comparing viewedTagId)}
    viewedIn byName left both @?= [wwwTag, termTag]

viewOrdersShowAll :: Property
viewOrdersShowAll = property $ do
    model <- forAll genModel
    for_ (outputIds model) $ \output -> do
        let shown = visibleIn byShownOrder output model
        assertSameElements "the windows shown by last viewed" shown (visibleIn byLastViewed output model)
        assertDistinct "the windows shown in their order" shown
        assertSameElements "the tags viewed by last viewed" (viewedOn output model) (viewedIn byLastViewed output model)

-- | The output shows @term@ and then @www@.
opensWhereLanded :: IO ()
opensWhereLanded = do
    shown <- assertRight "the model that shows www beside term" (viewToggle wwwTag base)
    let open landing = openWindow defaultArrival landing (window 2) (plainProps "two") shown
        twice = Landing{landingName = valid (mkChoiceName "twice"), landingPick = \new -> newWindowViewed new <> newWindowViewed new}
    viewedOn left shown @?= [termTag, wwwTag]
    fmap (tagsOf (window 2)) (open landFirstViewed) @?= Right (Just (termTag :| []))
    fmap (tagsOf (window 2)) (open landAllViewed) @?= Right (Just (termTag :| [wwwTag]))
    fmap (tagsOf (window 2)) (open landLastViewed) @?= Right (Just (wwwTag :| []))
    fmap (tagsOf (window 2)) (open twice) @?= Right (Just (termTag :| [wwwTag]))
    -- On each tag it opens on, the window arrives as the arrival says: here, as the master with the focus.
    fmap (\model -> (focusOn termTag model, focusOn wwwTag model)) (open landAllViewed) @?= Right (Just (window 2), Just (window 2))
    assertLeft "the open of a known window" (openWindow defaultArrival landAllViewed (window 1) (plainProps "one") shown) >>= (@?= OpenWindowExists (window 1))
    -- With no output the window waits, on no tag, for one to connect.
    let waited = openWindow defaultArrival landAllViewed (window 2) (plainProps "two") emptyModel
    fmap waitingWindows waited @?= Right [window 2]
    fmap (tagsOf (window 2)) waited @?= Right Nothing
    fmap windowIds waited @?= Right [window 2]

{- | The model's never-empty map is strict: storing a value evaluates it.
A lazy map would let a long session pile up unevaluated updates.
-}
storedStrictly :: IO ()
storedStrictly = do
    let one = NonEmptyMap.singleton term (0 :: Integer)
    assertThrows_ @ThrownWhenForced "the insert of a value that cannot be evaluated" (evaluate (NonEmptyMap.insert www unevaluated one))
    assertThrows_ @ThrownWhenForced "the change to a value that cannot be evaluated" (evaluate (NonEmptyMap.adjust (const unevaluated) term one))
    assertDoesNotThrow_ "a map of evaluated values" (evaluate one)
  where
    unevaluated :: Integer
    unevaluated = throwsWhenForced

-- | Change what the model stores for one window. A window the model does not hold fails the test.
onWindow :: (HasCallStack) => WindowId -> (Window -> IO Window) -> Model -> IO Model
onWindow w change model = do
    known <- withDetail (show w) (assertJust "the window the model stores under the id" (IndexedMap.lookup w (modelWindows model)))
    changed <- change known
    pure model{modelWindows = IndexedMap.insert w changed (modelWindows model)}

{- | Windows 1 and 2 open while no output is connected, and so wait. The
output connects, but nothing has placed them yet.
-}
waitingWindow :: IO ()
waitingWindow = do
    let open :: (HasCallStack) => Word64 -> Model -> IO Model
        open n model = withDetail (show n) (assertRight "the model after a window opens with no output" (openWindow defaultArrival landFirstViewed (window n) (plainProps "w") model))
    waiting <- open 1 emptyModel >>= open 2
    let connected = connectOutput defaultConnection (term :| [www]) left screen waiting
    waitingWindows waiting @?= [window 1, window 2]
    -- With no output still, placing changes nothing.
    observe (placeWaiting defaultArrival landFirstViewed waiting) @?= observe waiting
    waitingWindows (placeWaiting defaultArrival landFirstViewed waiting) @?= [window 1, window 2]
    -- Once the output shows a tag, both land there in the order they opened, so the later one is the master.
    let placed = placeWaiting defaultArrival landFirstViewed connected
    waitingWindows placed @?= []
    windowsOn termTag placed @?= Just [window 2, window 1]
    -- A waiting window is on no tag: it cannot take another or be closed on one, and a move gives it a place.
    assertNothing "the tags of a window the model does not hold" (tagsOf (window 1) connected)
    assertLeft "the toggle of a tag on a waiting window" (toggleTag defaultArrival focusNeighbor termTag (window 1) connected) >>= (@?= ToggleTagWaiting (window 1))
    assertLeft "the close of a waiting window on a tag" (closeHere focusNeighbor termTag (window 1) connected) >>= (@?= CloseHereNotOnTag (window 1) termTag)
    moved <- assertRight "the model after the waiting window 1 moves to www" (moveToTag defaultArrival focusNeighbor wwwTag (window 1) connected)
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    waitingWindows moved @?= [window 2]
    -- Closed while it waits, it is gone.
    windowIds (removeWindow focusNeighbor (window 1) waiting) @?= [window 2]
    waitingWindows (removeWindow focusNeighbor (window 1) waiting) @?= [window 2]
