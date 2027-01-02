{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's tag operations: views, a window's tags, and tags by number.
module ModelTagsTest (tests) where

import Control.Monad (foldM)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List (find, nub, sort)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (isJust, mapMaybe)
import Data.Text (Text)
import GHC.Stack (HasCallStack)
import Hedgehog (Property, annotateShow, classify, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertDistinct, assertLeft, assertMatch, assertMatch_, assertRight, assertRight_, assertSameElements, matching, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.ChoiceName
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "Tags"
        [ testGroup
            "properties"
            [ testProperty "the outputs show each window at most once, and exactly the windows on a viewed tag" shownOnce
            , testProperty "an operation leaves every tag it does not name as it was" otherTagsUntouched
            , testProperty "an operation keeps the order of the other windows on every tag" othersKeepOrder
            , testProperty "toggling a tag twice restores the window's tags" toggleTwice
            , testProperty "only opening and closing change which windows the model holds" noWindowLost
            ]
        , testGroup
            "a window's tags"
            [ testCase "a window lands where its arrival says, with the focus or without" arrivalPlaces
            , testCase "on an empty tag every place is the first, with the focus" arrivalOnEmptyTag
            , testProperty "an arriving window takes its place and the other windows keep their order" arrivalKeepsOrder
            , testCase "a moved window is on one tag, as its master and focus" moveReplaces
            , testCase "a window moves to a tag of another connected output only" moveAcrossOutputs
            , testCase "send and follow shows the window with the focus" sendAndFollow
            , testCase "a tag is added and taken away without touching the other tag" toggleKeepsOtherTag
            , testCase "a toggle is refused for the last tag, another output and an unknown window" toggleRefuses
            , testCase "closing on a tag leaves it, and closes the window on its last tag" closesHere
            ]
        ]

-- Properties -------------------------------------------------------------

shownOnce :: Property
shownOnce = property $ do
    built <- forAll genModel
    -- Most models get a window on two tags that its output shows, which few have by chance.
    sharing <- forAll (Gen.element ([] : concatMap (replicate 4) (mapMaybe (shareOn built) (windowIds built))))
    let model = foldl applyOp built sharing
        shown = concatMap (`visibleOn` model) (outputIds model)
        onViewedTag = [w | w <- windowIds model, any (\tag -> tag `elem` viewedOn (tagOutput tag) model) (maybe [] toList (tagsOf w model))]
    cover 20 "a window is on two tags that one output shows" (any (\w -> length (filter (\tag -> tag `elem` viewedOn (tagOutput tag) model) (maybe [] toList (tagsOf w model))) > 1) (windowIds model))
    assertDistinct "the windows the outputs show" shown
    assertSameElements "the windows the outputs show" onViewedTag shown

{- | The operations that put a window on a second tag of its output and
make the output show both of the window's tags.
-}
shareOn :: Model -> WindowId -> Maybe [Op]
shareOn model w = do
    own :| _ <- tagsOf w model
    let other = TagId (tagOutput own) (if tagName own == ghost then term else ghost)
    pure [Connect defaultConnection (tagName own :| []) (tagOutput own) screen, ToggleTag defaultArrival focusNeighbor other w, View own, ViewToggle byShownOrder other]

{- | The tags an operation may change, and the window it moves among them.
An operation that moves an output's focus may change the focus of any tag
the output shows.
-}
named :: Model -> Op -> ([TagId], Maybe WindowId)
named model op = case op of
    Connect{} -> ([], Nothing)
    FocusOutput _ -> ([], Nothing)
    FocusWindow tag _ -> ([tag], Nothing)
    View _ -> ([], Nothing)
    ViewToggle _ tag -> (viewedOn (tagOutput tag) model, Nothing)
    FocusShown _ w -> (shownWith w, Nothing)
    StepShown _ _ output -> (viewedOn output model, Nothing)
    Open _ w _ tag -> ([tag], Just w)
    OpenLanded _ _ _ w _ -> (maybe [] (`viewedOn` model) (focusedOutput model), Just w)
    Close _ _ w -> (tagsNow w <> shownWith w, Just w)
    MoveToTag _ _ tag w -> (tag : tagsNow w <> shownWith w, Just w)
    MoveFocused _ _ tag -> ([tag], Nothing)
    ToggleTag _ _ tag w -> (tag : shownWith w, Just w)
    CloseHere _ _ w -> (tagsNow w <> shownWith w, Just w)
    -- A layout command changes no tag's windows or focus.
    StepLayout _ _ -> ([], Nothing)
    ResizeMaster _ _ -> ([], Nothing)
    AddMasters _ _ -> ([], Nothing)
    -- A float gives its window the focus where it is shown, and no window changes its tags.
    Float _ _ w -> (shownWith w, Nothing)
    Sink _ -> ([], Nothing)
    RaiseFloat _ -> ([], Nothing)
  where
    tagsNow w = maybe [] toList (tagsOf w model)
    -- The tags that the window's output shows.
    shownWith w = maybe [] (\(tag :| _) -> viewedOn (tagOutput tag) model) (tagsOf w model)

-- | One tag before and after an operation.
type Change :: Type
data Change = Change
    { changeTag :: TagId
    , changeWas :: ([WindowId], Maybe WindowId)
    -- ^ The tag's windows and its focus before.
    , changeIs :: ([WindowId], Maybe WindowId)
    -- ^ The tag's windows and its focus after.
    }

-- | Each tag of either model, in both.
tagsAcross :: Model -> Model -> [Change]
tagsAcross before after = [Change tag (on before) (on after) | tag <- nub (tagIds before <> tagIds after), let on m = (concat (windowsOn tag m), focusOn tag m)]

otherTagsUntouched :: Property
otherTagsUntouched = property $ do
    model <- forAll genModel
    op <- forAll (genOpOn model)
    let after = applyOp model op
        (tags, _) = named model op
        changed = observe after /= observe model
    classify "a tag is added to a window" (changed && isToggle op && length (snd (observe after)) == length (snd (observe model)))
    classify "a window moves" (changed && isMove op)
    for_ (tagsAcross model after) $ \change ->
        if changeTag change `elem` tags then pure () else annotateShow (changeTag change) >> changeWas change === changeIs change
  where
    isToggle = \case ToggleTag{} -> True; _ -> False
    isMove = \case MoveToTag{} -> True; _ -> False

othersKeepOrder :: Property
othersKeepOrder = property $ do
    model <- forAll genModel
    op <- forAll (genOpOn model)
    let after = applyOp model op
        without = maybe id (\w -> filter (/= w)) (snd (named model op))
        -- A move reorders its own tag, and a trade moves two windows there;
        -- ModelMoveTest checks that order against each move's reference.
        reordered = case op of
            MoveFocused _ _ tag -> [tag]
            _ -> []
    for_ (filter ((`notElem` reordered) . changeTag) (tagsAcross model after)) $ \change ->
        annotateShow (changeTag change) >> without (fst (changeWas change)) === without (fst (changeIs change))

toggleTwice :: Property
toggleTwice = property $ do
    model <- forAll genModel
    w <- forAll (Gen.choice (genWindowId : map pure (windowIds model)))
    let own = maybe [] toList (tagsOf w model)
    tag <- forAll (Gen.frequency ((1, genTagId) : concat [[(2, pure t), (2, TagId (tagOutput t) <$> genTagName)] | t <- own]))
    let once = unlogged (toggleTag defaultArrival focusNeighbor byShownOrder tag w model)
    let count = maybe 0 length . tagsOf w
    classify "the tag is added first" (fmap count (accepted once) > Just (count model))
    classify "the tag is taken away first" (maybe False ((< count model) . count) (accepted once))
    case once of
        Left _ -> H.success
        Right toggled -> do
            tagsOf w toggled H./== tagsOf w model
            back <- H.evalEither (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder tag w toggled))
            tagsOf w back === tagsOf w model
            -- No other window gains or loses a tag on the way.
            snd (observe back) === snd (observe model)

noWindowLost :: Property
noWindowLost = property $ do
    model <- forAll genModel
    op <- forAll (genOpOn model)
    let after = applyOp model op
    case op of
        Open _ w _ _ -> windowIds after === sort (nub (w : windowIds model))
        -- With no output there is no tag to open on, and the window waits for one.
        OpenLanded _ _ _ w _ -> windowIds after === sort (nub (w : windowIds model))
        Close _ _ w -> windowIds after === filter (/= w) (windowIds model)
        -- Closing a window on its last tag closes the window, and nothing else does.
        CloseHere _ tag w | fmap toList (tagsOf w model) == Just [tag] -> windowIds after === filter (/= w) (windowIds model)
        _ -> windowIds after === windowIds model
    -- Every window is on a tag, or waits for an output, and never both.
    for_ (windowIds after) $ \w -> isJust (tagsOf w after) H./== (w `elem` waitingWindows after)

-- Views ------------------------------------------------------------------

-- A window's tags --------------------------------------------------------

{- | Windows 1, 2, 3 on @term@ in that order, with the focus on window 2
in the middle. Window 9 waits on @www@.
-}
buildMiddleFocus :: (HasCallStack) => IO Model
buildMiddleFocus =
    foldM
        (\model (arrival, n, tag) -> withDetail (show n) (assertRight "the fixed model after its next window opens" (insertWindow arrival (window n) (plainProps "w") tag model)))
        (unlogged (connectOutput defaultConnection spec left screen emptyModel))
        [(defaultArrival, 1, termTag), (Arrival atEnd True, 2, termTag), (Arrival atEnd False, 3, termTag), (defaultArrival, 9, wwwTag)]

-- | The order and the focus of @term@.
onTerm :: Model -> ([WindowId], Maybe WindowId)
onTerm model = (concat (windowsOn termTag model), focusOn termTag model)

arrivalPlaces :: IO ()
arrivalPlaces = do
    middleFocus <- buildMiddleFocus
    onTerm middleFocus @?= ([window 1, window 2, window 3], Just (window 2))
    let places = [atMaster, aboveFocus, belowFocus, atEnd]
        opened :: (HasCallStack) => Place -> Bool -> IO ([WindowId], Maybe WindowId)
        opened choice focus =
            withDetail (show (choiceNameText (placeName choice), focus)) $
                onTerm <$> assertRight "the model after window 4 arrives on term" (insertWindow (Arrival choice focus) (window 4) (plainProps "new") termTag middleFocus)
    opened atMaster True >>= (@?= ([window 4, window 1, window 2, window 3], Just (window 4)))
    opened aboveFocus True >>= (@?= ([window 1, window 4, window 2, window 3], Just (window 4)))
    opened belowFocus True >>= (@?= ([window 1, window 2, window 4, window 3], Just (window 4)))
    opened atEnd True >>= (@?= ([window 1, window 2, window 3, window 4], Just (window 4)))
    -- Without the focus, the window lands in the same places and window 2 keeps the focus.
    unfocused <- traverse (`opened` False) places
    focused <- traverse (`opened` True) places
    unfocused @?= map (\(order, _) -> (order, Just (window 2))) focused
    -- A window that a move or a toggle brings lands by the same rule.
    moved <- assertRight "the model after window 9 moves to term below the focus" (unlogged $ moveToTag (Arrival belowFocus False) focusNeighbor byShownOrder termTag (window 9) middleFocus)
    onTerm moved @?= ([window 1, window 2, window 9, window 3], Just (window 2))
    toggled <- assertRight "the model after window 9 joins term above the focus" (unlogged (toggleTag (Arrival aboveFocus True) focusNeighbor byShownOrder termTag (window 9) middleFocus))
    onTerm toggled @?= ([window 1, window 9, window 2, window 3], Just (window 9))
    -- A second arrival finds the first one in its place.
    withFour <- assertRight "the model after window 4 arrives below the focus" (insertWindow (Arrival belowFocus False) (window 4) (plainProps "new") termTag middleFocus)
    twice <- assertRight "the model after window 5 arrives above the focus" (insertWindow (Arrival aboveFocus False) (window 5) (plainProps "new") termTag withFour)
    onTerm twice @?= ([window 1, window 5, window 2, window 4, window 3], Just (window 2))
    -- The default is the master place with the focus.
    (placeName (arrivalPlace defaultArrival), arrivalFocus defaultArrival) @?= (placeName atMaster, True)
    -- Above a focus that is first, and below one that is last.
    let ends :: (HasCallStack) => Place -> IO [WindowId]
        ends choice = withDetail (show (choiceNameText (placeName choice))) $ do
            withFive <- assertRight "the model after window 5 arrives with the focus" (insertWindow (Arrival choice True) (window 5) (plainProps "new") termTag middleFocus)
            fst . onTerm <$> assertRight "the model after window 4 arrives with the focus" (insertWindow (Arrival choice True) (window 4) (plainProps "new") termTag withFive)
    ends atMaster >>= (@?= [window 4, window 5, window 1, window 2, window 3])
    ends aboveFocus >>= (@?= [window 1, window 4, window 5, window 2, window 3])
    ends atEnd >>= (@?= [window 1, window 2, window 3, window 5, window 4])
    ends belowFocus >>= (@?= [window 1, window 2, window 5, window 4, window 3])
    -- A config's own place: just before the tag's first window titled as the arriving one, else last.
    let beside = place (valid (mkChoiceName "beside its kin")) (\arriving -> find ((== propsTitle (arrivingWindow arriving)) . propsTitle . arrivingProps arriving) (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving))
    titled <- assertRight "the model after window 7, titled kin, arrives at the end" (insertWindow (Arrival atEnd False) (window 7) (plainProps "kin") termTag middleFocus)
    withKin <- assertRight "the model after window 8, titled kin, arrives beside its kin" (insertWindow (Arrival beside False) (window 8) (plainProps "kin") termTag titled)
    fst (onTerm withKin) @?= [window 1, window 2, window 3, window 8, window 7]
    withStranger <- assertRight "the model after window 8, titled stranger, arrives" (insertWindow (Arrival beside False) (window 8) (plainProps "stranger") termTag titled)
    fst (onTerm withStranger) @?= [window 1, window 2, window 3, window 7, window 8]

arrivalOnEmptyTag :: IO ()
arrivalOnEmptyTag = do
    let empty = unlogged (connectOutput defaultConnection spec left screen emptyModel)
    for_ [Arrival choice focus | choice <- [atMaster, aboveFocus, belowFocus, atEnd], focus <- [False, True]] $ \arrival -> do
        opened <- withDetail (show arrival) (assertRight "the model after window 4 arrives on the empty tag" (insertWindow arrival (window 4) (plainProps "new") termTag empty))
        onTerm opened @?= ([window 4], Just (window 4))

arrivalKeepsOrder :: Property
arrivalKeepsOrder = property $ do
    built <- forAll genModel
    tag <- forAll (Gen.choice (genTagId : map pure (tagIds built)))
    -- Few generated tags hold several windows, so up to five more come first, each by an arrival of its own.
    earlier <- forAll (Gen.list (Range.constant 0 5) genArrival)
    model <- foldM (\m (n, came) -> withDetail (show n) (assertRight "the model after an earlier window arrives" (insertWindow came (window n) (plainProps "earlier") tag m))) built (zip [90 ..] earlier)
    -- The oracle below knows the library's places only.
    arrival <- forAll genLibraryArrival
    let new = window 99
        order = concat (windowsOn tag model)
        focus = focusOn tag model
        before = length (takeWhile ((/= focus) . Just) order)
        placeIndex :: Text -> Maybe Int
        placeIndex = \case
            "master" -> Just 0
            "above focus" -> Just (min before (length order))
            "below focus" -> Just (min (before + 1) (length order))
            "end" -> Just (length order)
            _ -> Nothing
    index <- assertMatch "the name of the arrival's place" (matching "the name of one of the library's places" placeIndex) (choiceNameText (placeName (arrivalPlace arrival)))
    cover 5 "the window lands between two others" (index > 0 && index < length order)
    after <- H.evalEither (insertWindow arrival new (plainProps "new") tag model)
    concat (windowsOn tag after) === take index order <> [new] <> drop index order
    focusOn tag after === (if arrivalFocus arrival || null order then Just new else focus)
    -- No other tag changes, in its order or its focus.
    for_ (filter (/= tag) (tagIds model)) $ \other -> (windowsOn other after, focusOn other after) === (windowsOn other model, focusOn other model)

moveReplaces :: IO ()
moveReplaces = do
    three <- buildThree
    both <- assertRight "the model after window 3 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) three))
    moved <- assertRight "the model after window 1 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) three)
    -- Window 1 arrives above window 2, with the focus, and term keeps window 3.
    windowsOn wwwTag moved @?= Just [window 1, window 2]
    focusOn wwwTag moved @?= Just (window 1)
    windowsOn termTag moved @?= Just [window 3]
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    -- A window on two tags leaves the other one, keeps its place here, and passes the focus there.
    windowsOn wwwTag both @?= Just [window 3, window 2]
    withFour <- assertRight "the model after window 4 opens on www" (insertWindow defaultArrival (window 4) (plainProps "four") wwwTag both)
    kept <- assertRight "the model after window 3 moves to www, where it is already" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) withFour)
    windowsOn wwwTag kept @?= Just [window 4, window 3, window 2]
    -- Window 3 had the output's focus, so it takes www's focus where it lands.
    focusOn wwwTag kept @?= Just (window 3)
    tagsOf (window 3) kept @?= Just (wwwTag :| [])
    windowsOn termTag kept @?= Just [window 1]
    focusOn termTag kept @?= Just (window 1)
    -- Moving to the one tag a window has changes nothing.
    threeStays <- assertRight "the model after window 3 moves to its one tag" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder termTag (window 3) three)
    observe threeStays @?= observe three
    oneStays <- assertRight "the model after window 1 moves to its one tag" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder termTag (window 1) three)
    focusOn termTag oneStays @?= Just (window 3)
    assertLeft "the move of an unknown window" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 9) three) >>= (@?= MoveUnknownWindow (window 9))

moveAcrossOutputs :: IO ()
moveAcrossOutputs = do
    twoOutputs <- buildTwoOutputs
    both <- assertRight "the model after window 3 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) twoOutputs))
    moved <- assertRight "the model after window 3 moves to the right output's www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder (TagId right www) (window 3) both)
    let away = TagId (outputNamed "portrait") term
    tagsOf (window 3) moved @?= Just (TagId right www :| [])
    windowsOn (TagId right www) moved @?= Just [window 3]
    windowsOn termTag moved @?= Just [window 1]
    focusOn termTag moved @?= Just (window 1)
    windowsOn wwwTag moved @?= Just [window 2]
    visibleOn left moved @?= [window 1]
    rightOnWww <- assertRight "the model after the right output views www" (viewTag (TagId right www) moved)
    visibleOn right rightOnWww @?= [window 3]
    -- A window that was on the tag of the same name takes a new place: above window 5, with the focus.
    let target = TagId right www
    waiting <- assertRight "the model after window 5 opens on the right output's www" (insertWindow defaultArrival (window 5) (plainProps "five") target both)
    arrived <- assertRight "the model after window 2 moves to the right output's www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder target (window 2) waiting)
    windowsOn target arrived @?= Just [window 2, window 5]
    focusOn target arrived @?= Just (window 2)
    -- Its new home output is where a tag can be added now.
    assertLeft "the toggle of a tag on the output the window left" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 3) moved)) >>= (@?= ToggleTagOtherOutput (window 3) right)
    retagged <- assertRight "the model after window 3 joins the right output's term" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder (TagId right term) (window 3) moved))
    tagsOf (window 3) retagged @?= Just (TagId right term :| [TagId right www])
    -- A tag of an output that is not connected is refused: no output would show the window there.
    assertLeft "the move to a tag of an output that is not connected" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder away (window 3) both) >>= (@?= MoveNotConnected (outputNamed "portrait"))
    -- A window that is on such a tag already may shed its other tags there: it gets no harder to reach.
    there <- assertRight "the model after window 7 opens on a tag of an unconnected output" (insertWindow defaultArrival (window 7) (plainProps "seven") away both)
    shed <- assertRight "the model after window 7 moves to the tag it is on" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder away (window 7) there)
    tagsOf (window 7) shed @?= Just (away :| [])
    -- An unknown window is named first, whatever the tag.
    assertLeft "the move of an unknown window" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder away (window 9) both) >>= (@?= MoveUnknownWindow (window 9))

sendAndFollow :: IO ()
sendAndFollow = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    let target = TagId right www
    sent <- assertRight "the model after window 1 moves to www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) three)
    followed <- assertRight "the model after the view follows window 1 to www" (viewTag wwwTag sent)
    sentAcross <- assertRight "the model after window 1 moves to the right output's www" (unlogged $ moveToTag defaultArrival focusNeighbor byShownOrder target (window 1) twoOutputs)
    shownAcross <- assertRight "the model after the right output views www" (viewTag target sentAcross)
    across <- assertRight "the model after the focus follows to the right output" (focusOutput right shownAcross)
    visibleOn left sent @?= [window 3]
    visibleOn left followed @?= [window 1, window 2]
    focusOn wwwTag followed @?= Just (window 1)
    focusedOutput across @?= Just right
    visibleOn right across @?= [window 1]
    focusOn target across @?= Just (window 1)
    -- The Nth tag of the focused output is where a number key sends.
    fmap (\output -> NonEmpty.take 2 (numberedTags spec output across)) (focusedOutput across) @?= Just [TagId right term, target]

{- | The same-output half of the design's acceptance test: an editor on
@term@ joins @www@ for a while and comes back to one tag at its old place.
-}
toggleKeepsOtherTag :: IO ()
toggleKeepsOtherTag = do
    three <- buildThree
    four <- assertRight "the model after window 4 opens on term" (insertWindow defaultArrival (window 4) (plainProps "four") termTag three)
    joined <- assertRight "the model after window 3 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) four))
    back <- assertRight "the model after window 3 leaves www again" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) joined))
    windowsOn termTag four @?= Just [window 4, window 3, window 1]
    -- On the new tag it is the master and the focus. On its old tag nothing moves.
    windowsOn wwwTag joined @?= Just [window 3, window 2]
    focusOn wwwTag joined @?= Just (window 3)
    windowsOn termTag joined @?= Just [window 4, window 3, window 1]
    focusOn termTag joined @?= Just (window 4)
    tagsOf (window 3) joined @?= Just (termTag :| [wwwTag])
    -- Taken away again, the tag's focus goes to the window after it.
    observe back @?= observe four
    focusOn wwwTag back @?= Just (window 2)
    focusOn termTag back @?= Just (window 4)
    -- Leaving the first tag instead keeps the place on the second.
    stayed <- assertRight "the model after window 3 leaves term and stays on www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 3) joined))
    tagsOf (window 3) stayed @?= Just (wwwTag :| [])
    windowsOn termTag stayed @?= Just [window 4, window 1]
    windowsOn wwwTag stayed @?= Just [window 3, window 2]

toggleRefuses :: IO ()
toggleRefuses = do
    twoOutputs <- buildTwoOutputs
    assertLeft "the toggle of the window's last tag" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder termTag (window 1) twoOutputs)) >>= (@?= ToggleTagLastTag (window 1) termTag)
    assertLeft "the toggle of a tag on another output" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder (TagId right www) (window 1) twoOutputs)) >>= (@?= ToggleTagOtherOutput (window 1) left)
    assertLeft "the toggle of a tag on an unknown window" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 9) twoOutputs)) >>= (@?= ToggleTagUnknownWindow (window 9))
    -- The same name on the window's own output is accepted.
    assertRight_ "the toggle of the same name on the window's own output" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) twoOutputs))

closesHere :: IO ()
closesHere = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    joined <- assertRight "the model after window 3 joins www" (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 3) three))
    after <- assertMatch "the close of window 3 on www" staysOpen (unlogged (closeHere focusNeighbor byShownOrder wwwTag (window 3) joined))
    tagsOf (window 3) after @?= Just (termTag :| [])
    windowsOn wwwTag after @?= Just [window 2]
    focusOn wwwTag after @?= Just (window 2)
    windowsOn termTag after @?= Just [window 3, window 1]
    assertMatch_ "the close of window 1 on its only tag" (matching "a window that closes" (\case Right ClosesWindow -> Just (); _ -> Nothing)) (unlogged (closeHere focusNeighbor byShownOrder termTag (window 1) joined))
    assertLeft "the close of window 1 on a tag it is not on" (unlogged (closeHere focusNeighbor byShownOrder wwwTag (window 1) joined)) >>= (@?= CloseHereNotOnTag (window 1) wwwTag)
    assertLeft "the close of window 1 on another output's tag" (unlogged (closeHere focusNeighbor byShownOrder (TagId right term) (window 1) twoOutputs)) >>= (@?= CloseHereNotOnTag (window 1) (TagId right term))
    assertLeft "the close of an unknown window" (unlogged (closeHere focusNeighbor byShownOrder wwwTag (window 9) joined)) >>= (@?= CloseHereUnknownWindow (window 9))
