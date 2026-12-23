{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's tag operations: views, a window's tags, and tags by number.
module ModelTagsTest (tests) where

import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List (find, nub, sort)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (isJust, listToMaybe, mapMaybe)
import Data.Ord (comparing)
import GHC.Stack (HasCallStack)
import Hedgehog (Property, annotateShow, classify, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertDistinct, assertJust, assertLeft, assertLength, assertMatch, assertMatch_, assertRight_, assertSameElements)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.ChoiceName
import WMonad.Core.Layout (Rect (..))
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
            , testProperty "stepping through an output's tags visits each once and returns" cycleVisitsAll
            , testProperty "stepping forward and then backward returns to the tag" cycleThereAndBack
            , testProperty "the previous tag is the one viewed before" previousIsLastViewed
            ]
        , testGroup
            "views"
            [ testCase "viewing a tag shows it alone and makes it exist" viewShowsAlone
            , testCase "a tag joins the views last and leaves them, but the last view stays" viewToggles
            , testCase "viewing moves no focus and no window" viewKeepsFocus
            , testCase "tags are numbered by the spec, then by name" numbering
            , testCase "stepping wraps around, from a tag outside the spec too" stepping
            , testCase "a stepping can stop at the ends, or skip the tags with no window" steppingChoices
            , testCase "outputs step in an order by position, or the config's list first" outputOrders
            , testCase "the previous tag follows the views, the first one from connecting" previous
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

-- Fixed values -----------------------------------------------------------

spec :: NonEmpty TagName
spec = term :| [www]

-- | What an operation gave, or nothing if it was refused.
accepted :: Either e a -> Maybe a
accepted = either (const Nothing) Just

-- | The fixed model with window 2 on @www@, and window 3 above window 1 on @term@.
three :: Model
three =
    valid (insertWindow defaultArrival (window 3) (plainProps "three") termTag (valid (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)))

-- | The fixed model with a second output that has the same tags.
twoOutputs :: Model
twoOutputs = connectOutput defaultConnection spec right screen three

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
    pure [Connect defaultConnection (tagName own :| []) (tagOutput own) screen, ToggleTag defaultArrival focusNeighbor other w, View own, ViewToggle other]

-- | The tags an operation may change, and the window it moves among them.
named :: Model -> Op -> ([TagId], Maybe WindowId)
named model op = case op of
    Connect{} -> ([], Nothing)
    FocusOutput _ -> ([], Nothing)
    View _ -> ([], Nothing)
    ViewToggle _ -> ([], Nothing)
    Open _ w _ tag -> ([tag], Just w)
    OpenLanded _ _ w _ -> (maybe [] (`viewedOn` model) (focusedOutput model), Just w)
    Close _ w -> (tagsNow w, Just w)
    Move _ _ tag w -> (tag : tagsNow w, Just w)
    ToggleTag _ _ tag w -> ([tag], Just w)
    CloseHere _ _ w -> (tagsNow w, Just w)
  where
    tagsNow w = maybe [] toList (tagsOf w model)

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
    isMove = \case Move{} -> True; _ -> False

othersKeepOrder :: Property
othersKeepOrder = property $ do
    model <- forAll genModel
    op <- forAll (genOpOn model)
    let after = applyOp model op
        without = maybe id (\w -> filter (/= w)) (snd (named model op))
    for_ (tagsAcross model after) $ \change ->
        annotateShow (changeTag change) >> without (fst (changeWas change)) === without (fst (changeIs change))

toggleTwice :: Property
toggleTwice = property $ do
    model <- forAll genModel
    w <- forAll (Gen.choice (genWindowId : map pure (windowIds model)))
    let own = maybe [] toList (tagsOf w model)
    tag <- forAll (Gen.frequency ((1, genTagId) : concat [[(2, pure t), (2, TagId (tagOutput t) <$> genTagName)] | t <- own]))
    let once = toggleTag defaultArrival focusNeighbor tag w model
    let count = maybe 0 length . tagsOf w
    classify "the tag is added first" (fmap count (accepted once) > Just (count model))
    classify "the tag is taken away first" (maybe False ((< count model) . count) (accepted once))
    case once of
        Left _ -> H.success
        Right toggled -> do
            tagsOf w toggled H./== tagsOf w model
            back <- H.evalEither (toggleTag defaultArrival focusNeighbor tag w toggled)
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
        OpenLanded _ _ w _ -> windowIds after === sort (nub (w : windowIds model))
        Close _ w -> windowIds after === filter (/= w) (windowIds model)
        -- Closing a window on its last tag closes the window, and nothing else does.
        CloseHere _ tag w | fmap toList (tagsOf w model) == Just [tag] -> windowIds after === filter (/= w) (windowIds model)
        _ -> windowIds after === windowIds model
    -- Every window is on a tag, or waits for an output, and never both.
    for_ (windowIds after) $ \w -> isJust (tagsOf w after) H./== (w `elem` waitingWindows after)

{- | A generated model with a connected output that shows the first tag
of its spec alone. From there, viewing one tag of the output after another
makes no tag go: each is in the spec or has a window. An empty tag outside
the spec would go when the output stops showing it.
-}
settled :: (HasCallStack) => H.PropertyT IO (Model, NonEmpty TagName, OutputId)
settled = do
    built <- forAll genModel
    names@(first :| _) <- forAll genNames
    output <- forAll genOutputId
    model <- H.evalEither (viewTag (TagId output first) (connectOutput defaultConnection names output screen built))
    pure (model, names, output)

cycleVisitsAll :: Property
cycleVisitsAll = property $ do
    (model, names, output) <- settled
    direction <- forAll Gen.enumBounded
    let tags = toList (numberedTags names output model)
        next shown = do
            tag <- tagBeside stepWrapping direction names output shown
            accepted (viewTag tag shown)
        visited = take (length tags) (drop 1 (iterate (>>= next) (Just model)))
    cover 10 "the output has a tag outside the spec" (length tags > length (NonEmpty.nub names))
    case tags of
        -- With one tag there is nowhere to step to.
        [_] -> tagBeside stepWrapping direction names output model === Nothing
        _ -> do
            seen <- assertJust "the views after each step" (traverse (fmap (viewedOn output)) visited)
            assertSameElements "the tags the steps showed" tags (concat seen)
            drop (length tags - 1) seen === [viewedOn output model]

cycleThereAndBack :: Property
cycleThereAndBack = property $ do
    (model, names, output) <- settled
    case tagBeside stepWrapping Forward names output model of
        -- Only an output with one tag has nowhere to step to.
        Nothing -> assertLength "the tags of an output with nowhere to step to" 1 (numberedTags names output model)
        Just forward -> do
            stepped <- H.evalEither (viewTag forward model)
            fmap pure (tagBeside stepWrapping Backward names output stepped) === Just (viewedOn output model)

previousIsLastViewed :: Property
previousIsLastViewed = property $ do
    (settledModel, names, output) <- settled
    let tags = toList (numberedTags names output settledModel)
    first <- forAll (Gen.element tags)
    second <- forAll (Gen.element tags)
    elsewhere <- forAll (Gen.list (Range.linear 0 5) (Gen.filter ((/= output) . tagOutput) genTagId))
    cover 10 "two tags are viewed" (first /= second)
    viewedFirst <- H.evalEither (viewTag first settledModel)
    -- Views on other outputs in between change nothing here.
    let between = foldl (\m tag -> fromRight m (viewTag tag m)) viewedFirst elsewhere
    model <- H.evalEither (viewTag second between)
    if first == second
        then previousTag output model H./== Just first
        else do
            previousTag output model === Just first
            back <- H.evalEither (viewTag first model)
            previousTag output back === Just second

-- Views ------------------------------------------------------------------

viewShowsAlone :: IO ()
viewShowsAlone = do
    let both = valid (viewToggle wwwTag base)
    viewedOn left (valid (viewTag wwwTag both)) @?= [wwwTag]
    viewedOn left (valid (viewTag termTag both)) @?= [termTag]
    -- A tag that nothing named before exists while the output shows it.
    windowsOn ghostTag base @?= Nothing
    let onGhost = valid (viewTag ghostTag base)
    viewedOn left onGhost @?= [ghostTag]
    windowsOn ghostTag onGhost @?= Just []
    windowsOn ghostTag (valid (viewTag termTag onGhost)) @?= Nothing
    assertLeft "the view of a tag on an output that is not connected" (viewTag (TagId right term) base) >>= (@?= ViewNotConnected right)

viewToggles :: IO ()
viewToggles = do
    let both = valid (viewToggle wwwTag base)
        all3 = valid (viewToggle ghostTag both)
    viewedOn left both @?= [termTag, wwwTag]
    -- A tag joins after the others, whatever its name.
    viewedOn left all3 @?= [termTag, wwwTag, ghostTag]
    viewedOn left (valid (viewToggle wwwTag all3)) @?= [termTag, ghostTag]
    viewedOn left (valid (viewToggle termTag all3)) @?= [wwwTag, ghostTag]
    viewedOn left (valid (viewToggle termTag (valid (viewToggle termTag all3)))) @?= [wwwTag, ghostTag, termTag]
    viewedOn left (valid (viewToggle termTag both)) @?= [wwwTag]
    assertLeft "the toggle of the only viewed tag" (viewToggle termTag base) >>= (@?= ViewToggleLastView termTag)
    assertLeft "the toggle of a tag on an output that is not connected" (viewToggle (TagId right term) base) >>= (@?= ViewToggleNotConnected right)
    -- The other output's views stay as they are.
    viewedOn right (valid (viewToggle wwwTag twoOutputs)) @?= [TagId right term]

viewKeepsFocus :: IO ()
viewKeepsFocus = do
    let viewed = valid (viewToggle (TagId right term) (valid (viewTag (TagId right www) twoOutputs)))
    focusedOutput twoOutputs @?= Just left
    focusedOutput viewed @?= Just left
    viewedOn left viewed @?= [termTag]
    observe viewed @?= observe twoOutputs
    focusOn termTag (valid (viewTag wwwTag three)) @?= Just (window 3)

numbering :: IO ()
numbering = do
    let extra = valid (insertWindow defaultArrival (window 4) (plainProps "four") (TagId left (tagNamed "aaa")) (valid (viewToggle ghostTag twoOutputs)))
    numberedTags spec left base @?= termTag :| [wwwTag]
    -- The spec's order wins over the names, and the other tags follow by name.
    numberedTags (www :| [term]) left extra @?= wwwTag :| [termTag, TagId left (tagNamed "aaa"), ghostTag]
    numberedTags spec right extra @?= TagId right term :| [TagId right www]
    -- A spec name is numbered before its tag exists, and a name given twice counts once.
    numberedTags (ghost :| [term, ghost, www]) left base @?= ghostTag :| [termTag, wwwTag]
    numberedTags spec (outputNamed "portrait") base @?= TagId (outputNamed "portrait") term :| [TagId (outputNamed "portrait") www]

stepping :: IO ()
stepping = do
    let onGhost = valid (viewTag ghostTag base)
        names = term :| [www, tagNamed "gfx"]
        gfx = TagId left (tagNamed "gfx")
    tagBeside stepWrapping Forward names left base @?= Just wwwTag
    tagBeside stepWrapping Backward names left base @?= Just gfx
    tagBeside stepWrapping Forward names left (valid (viewTag gfx base)) @?= Just termTag
    tagBeside stepWrapping Backward names left (valid (viewTag gfx base)) @?= Just wwwTag
    -- A shown tag outside the spec is numbered last.
    tagBeside stepWrapping Forward names left onGhost @?= Just termTag
    tagBeside stepWrapping Backward names left onGhost @?= Just gfx
    tagBeside stepWrapping Backward names left (valid (viewTag gfx onGhost)) @?= Just wwwTag
    -- With several tags shown, the step is from the first.
    tagBeside stepWrapping Forward names left (valid (viewToggle gfx (valid (viewTag wwwTag base)))) @?= Just gfx
    -- With one tag there is nowhere to step to.
    tagBeside stepWrapping Forward (term :| []) left (connectOutput defaultConnection (term :| []) left screen emptyModel) @?= Nothing
    tagBeside stepWrapping Forward names right base @?= Nothing

{- | The output's tags are @term@, @www@ and @gfx@, and window 1 is on
@term@. 'stepStopping' does not step past either end; 'stepNonEmpty'
steps past @www@, which has no window, and does not step when no other
tag has one.
-}
steppingChoices :: IO ()
steppingChoices = do
    let names = term :| [www, tagNamed "gfx"]
        gfx = TagId left (tagNamed "gfx")
        onGfx = valid (viewTag gfx base)
        withTwo = valid (insertWindow defaultArrival (window 2) (plainProps "two") gfx base)
        beside choice direction = tagBeside choice direction names left
    beside stepStopping Forward base @?= Just wwwTag
    beside stepStopping Backward base @?= Nothing
    beside stepStopping Forward onGfx @?= Nothing
    beside stepStopping Backward onGfx @?= Just wwwTag
    beside stepNonEmpty Forward base @?= Nothing
    beside stepNonEmpty Forward withTwo @?= Just gfx
    beside stepNonEmpty Backward withTwo @?= Just gfx
    -- On an output that shows two tags, the step is from the first, and the second is a tag to step to.
    let bothShown = valid (viewToggle wwwTag withTwo)
    beside stepWrapping Forward bothShown @?= Just wwwTag
    beside stepNonEmpty Forward bothShown @?= Just gfx
    -- A config's own stepping: two tags on, wrapping.
    let twoOn = Stepping{steppingName = valid (mkChoiceName "two on"), steppingPick = \steps -> listToMaybe (drop 1 (stepsAhead steps <> stepsAround steps))}
    beside twoOn Forward base @?= Just gfx
    beside twoOn Backward base @?= Just wwwTag

{- | One output above three in a row, with ids that sort in another order
than the places: @DP-3@ above, @HDMI-1@ left, @DP-1@ in the center and
@DP-2@ right.
-}
outputOrders :: IO ()
outputOrders = do
    let above = outputNamed "DP-3"
        leftmost = outputNamed "HDMI-1"
        center = outputNamed "DP-1"
        rightmost = outputNamed "DP-2"
        connect (output, rect) = connectOutput defaultConnection (term :| []) output rect
        four tops = foldr connect emptyModel (zip [above, leftmost, center, rightmost] [Rect 0 (-1080) 1920 1080, Rect (-1920) tops 1920 1080, Rect 0 0 1920 1080, Rect 1920 0 1920 1080])
        model = four 0
    outputIds model @?= [center, rightmost, above, leftmost]
    outputsInOrder byPosition model @?= [above, leftmost, center, rightmost]
    -- One key steps through all of them, going on from the end.
    outputBeside stepWrapping byPosition Forward center model @?= Just rightmost
    outputBeside stepWrapping byPosition Forward rightmost model @?= Just above
    outputBeside stepWrapping byPosition Forward above model @?= Just leftmost
    outputBeside stepWrapping byPosition Backward center model @?= Just leftmost
    outputBeside stepWrapping byPosition Backward above model @?= Just rightmost
    -- The stepping is the same as between tags: this one stops at the ends.
    outputBeside stepStopping byPosition Forward rightmost model @?= Nothing
    outputBeside stepStopping byPosition Backward above model @?= Nothing
    -- No output shows a window, so a step that passes over empty outputs does not move.
    outputBeside stepNonEmpty byPosition Forward center model @?= Nothing
    let withWindow = valid (insertWindow defaultArrival (window 1) (plainProps "one") (TagId leftmost term) model)
    outputBeside stepNonEmpty byPosition Forward center withWindow @?= Just leftmost
    -- A left output whose top edge is lower comes after the center one by
    -- position, but not by the left edge.
    outputsInOrder byPosition (four 10) @?= [above, center, rightmost, leftmost]
    outputsInOrder byLeftEdge (four 10) @?= [leftmost, above, center, rightmost]
    -- Outputs at the same place keep the order of their ids.
    outputsInOrder byPosition (connect (above, screen) (connect (center, screen) emptyModel)) @?= [center, above]
    -- A listed order is named by its list.
    choiceNameText (outputOrderName (byListed [center, rightmost])) @?= "listed DP-1 DP-2"
    -- The listed outputs first, in the list's order, then the others by position.
    outputsInOrder (byListed [center, rightmost, above]) model @?= [center, rightmost, above, leftmost]
    outputsInOrder (byListed []) model @?= outputsInOrder byPosition model
    -- A config's own order: by the id.
    let byId = OutputOrder{outputOrderName = valid (mkChoiceName "id"), outputOrderCompare = comparing placeOutput, outputOrderPrimary = Nothing}
    outputsInOrder byId model @?= outputIds model
    -- One output alone, or one that is not connected, has no output beside it.
    outputBeside stepWrapping byPosition Forward center (connect (center, screen) emptyModel) @?= Nothing
    outputBeside stepWrapping byPosition Forward (outputNamed "gone") model @?= Nothing

previous :: IO ()
previous = do
    let onWww = valid (viewTag wwwTag base)
        onGhost = valid (viewTag ghostTag onWww)
    previousTag left base @?= Nothing
    -- The tag a new output shows counts as viewed.
    previousTag left onWww @?= Just termTag
    previousTag left (valid (viewTag termTag onWww)) @?= Just wwwTag
    previousTag left onGhost @?= Just wwwTag
    -- A tag that is gone is not the previous one: ghost goes when the output leaves it.
    previousTag left (valid (viewTag termTag onGhost)) @?= Just wwwTag
    -- A tag shown beside another was viewed, and a tag still shown is not previous.
    previousTag left (valid (viewToggle wwwTag (valid (viewToggle wwwTag base)))) @?= Just wwwTag
    previousTag left (valid (viewToggle wwwTag base)) @?= Nothing
    -- Each output has its own previous tag.
    previousTag right (valid (viewTag wwwTag twoOutputs)) @?= Nothing
    previousTag right base @?= Nothing

-- A window's tags --------------------------------------------------------

{- | Windows 1, 2, 3 on @term@ in that order, with the focus on window 2
in the middle. Window 9 waits on @www@.
-}
middleFocus :: Model
middleFocus =
    foldl
        (\model (arrival, n, tag) -> valid (insertWindow arrival (window n) (plainProps "w") tag model))
        (connectOutput defaultConnection spec left screen emptyModel)
        [(defaultArrival, 1, termTag), (Arrival atEnd True, 2, termTag), (Arrival atEnd False, 3, termTag), (defaultArrival, 9, wwwTag)]

-- | The order and the focus of @term@.
onTerm :: Model -> ([WindowId], Maybe WindowId)
onTerm model = (concat (windowsOn termTag model), focusOn termTag model)

arrivalPlaces :: IO ()
arrivalPlaces = do
    onTerm middleFocus @?= ([window 1, window 2, window 3], Just (window 2))
    let opened place focus = onTerm (valid (insertWindow (Arrival place focus) (window 4) (plainProps "new") termTag middleFocus))
    opened atMaster True @?= ([window 4, window 1, window 2, window 3], Just (window 4))
    opened aboveFocus True @?= ([window 1, window 4, window 2, window 3], Just (window 4))
    opened belowFocus True @?= ([window 1, window 2, window 4, window 3], Just (window 4))
    opened atEnd True @?= ([window 1, window 2, window 3, window 4], Just (window 4))
    -- Without the focus, the window lands in the same places and window 2 keeps the focus.
    map (`opened` False) [atMaster, aboveFocus, belowFocus, atEnd] @?= map (\place -> (fst (opened place True), Just (window 2))) [atMaster, aboveFocus, belowFocus, atEnd]
    -- A window that a move or a toggle brings lands by the same rule.
    onTerm (valid (moveToTag (Arrival belowFocus False) focusNeighbor termTag (window 9) middleFocus)) @?= ([window 1, window 2, window 9, window 3], Just (window 2))
    onTerm (valid (toggleTag (Arrival aboveFocus True) focusNeighbor termTag (window 9) middleFocus)) @?= ([window 1, window 9, window 2, window 3], Just (window 9))
    -- A second arrival finds the first one in its place.
    let twice = valid (insertWindow (Arrival aboveFocus False) (window 5) (plainProps "new") termTag (valid (insertWindow (Arrival belowFocus False) (window 4) (plainProps "new") termTag middleFocus)))
    onTerm twice @?= ([window 1, window 5, window 2, window 4, window 3], Just (window 2))
    -- The default is the master place with the focus.
    (placeName (arrivalPlace defaultArrival), arrivalFocus defaultArrival) @?= (placeName atMaster, True)
    -- Above a focus that is first, and below one that is last.
    let ends place = fst (onTerm (valid (insertWindow (Arrival place True) (window 4) (plainProps "new") termTag (valid (insertWindow (Arrival place True) (window 5) (plainProps "new") termTag middleFocus)))))
    ends atMaster @?= [window 4, window 5, window 1, window 2, window 3]
    ends aboveFocus @?= [window 1, window 4, window 5, window 2, window 3]
    ends atEnd @?= [window 1, window 2, window 3, window 5, window 4]
    ends belowFocus @?= [window 1, window 2, window 5, window 4, window 3]
    -- A config's own place: just before the tag's first window titled as the arriving one, else last.
    let beside = Place{placeName = valid (mkChoiceName "beside its kin"), placePick = \arriving -> find ((== propsTitle (arrivingWindow arriving)) . propsTitle . arrivingProps arriving) (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving)}
        titled = valid (insertWindow (Arrival atEnd False) (window 7) (plainProps "kin") termTag middleFocus)
    fst (onTerm (valid (insertWindow (Arrival beside False) (window 8) (plainProps "kin") termTag titled))) @?= [window 1, window 2, window 3, window 8, window 7]
    fst (onTerm (valid (insertWindow (Arrival beside False) (window 8) (plainProps "stranger") termTag titled))) @?= [window 1, window 2, window 3, window 7, window 8]

arrivalOnEmptyTag :: IO ()
arrivalOnEmptyTag = do
    let empty = connectOutput defaultConnection spec left screen emptyModel
    for_ [Arrival place focus | place <- [atMaster, aboveFocus, belowFocus, atEnd], focus <- [False, True]] $ \arrival ->
        onTerm (valid (insertWindow arrival (window 4) (plainProps "new") termTag empty)) @?= ([window 4], Just (window 4))

arrivalKeepsOrder :: Property
arrivalKeepsOrder = property $ do
    built <- forAll genModel
    tag <- forAll (Gen.choice (genTagId : map pure (tagIds built)))
    -- Few generated tags hold several windows, so up to five more come first, each by an arrival of its own.
    earlier <- forAll (Gen.list (Range.constant 0 5) genArrival)
    let model = foldl (\m (n, came) -> valid (insertWindow came (window n) (plainProps "earlier") tag m)) built (zip [90 ..] earlier)
    -- The oracle below knows the library's places only.
    arrival <- forAll genLibraryArrival
    let new = window 99
        order = concat (windowsOn tag model)
        focus = focusOn tag model
        before = length (takeWhile ((/= focus) . Just) order)
        index = case choiceNameText (placeName (arrivalPlace arrival)) of
            "master" -> 0
            "above focus" -> min before (length order)
            "below focus" -> min (before + 1) (length order)
            "end" -> length order
            other -> error ("a place genArrival does not make: " <> show other)
    cover 5 "the window lands between two others" (index > 0 && index < length order)
    after <- H.evalEither (insertWindow arrival new (plainProps "new") tag model)
    concat (windowsOn tag after) === take index order <> [new] <> drop index order
    focusOn tag after === (if arrivalFocus arrival || null order then Just new else focus)
    -- No other tag changes, in its order or its focus.
    for_ (filter (/= tag) (tagIds model)) $ \other -> (windowsOn other after, focusOn other after) === (windowsOn other model, focusOn other model)

moveReplaces :: IO ()
moveReplaces = do
    let both = valid (toggleTag defaultArrival focusNeighbor wwwTag (window 3) three)
        moved = valid (moveToTag defaultArrival focusNeighbor wwwTag (window 1) three)
    -- Window 1 arrives above window 2, with the focus, and term keeps window 3.
    windowsOn wwwTag moved @?= Just [window 1, window 2]
    focusOn wwwTag moved @?= Just (window 1)
    windowsOn termTag moved @?= Just [window 3]
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    -- A window on two tags leaves the other one, keeps its place here, and passes the focus there.
    windowsOn wwwTag both @?= Just [window 3, window 2]
    let kept = valid (moveToTag defaultArrival focusNeighbor wwwTag (window 3) (valid (insertWindow defaultArrival (window 4) (plainProps "four") wwwTag both)))
    windowsOn wwwTag kept @?= Just [window 4, window 3, window 2]
    focusOn wwwTag kept @?= Just (window 4)
    tagsOf (window 3) kept @?= Just (wwwTag :| [])
    windowsOn termTag kept @?= Just [window 1]
    focusOn termTag kept @?= Just (window 1)
    -- Moving to the one tag a window has changes nothing.
    observe (valid (moveToTag defaultArrival focusNeighbor termTag (window 3) three)) @?= observe three
    focusOn termTag (valid (moveToTag defaultArrival focusNeighbor termTag (window 1) three)) @?= Just (window 3)
    assertLeft "the move of an unknown window" (moveToTag defaultArrival focusNeighbor wwwTag (window 9) three) >>= (@?= MoveUnknownWindow (window 9))

moveAcrossOutputs :: IO ()
moveAcrossOutputs = do
    let both = valid (toggleTag defaultArrival focusNeighbor wwwTag (window 3) twoOutputs)
        moved = valid (moveToTag defaultArrival focusNeighbor (TagId right www) (window 3) both)
        away = TagId (outputNamed "portrait") term
    tagsOf (window 3) moved @?= Just (TagId right www :| [])
    windowsOn (TagId right www) moved @?= Just [window 3]
    windowsOn termTag moved @?= Just [window 1]
    focusOn termTag moved @?= Just (window 1)
    windowsOn wwwTag moved @?= Just [window 2]
    visibleOn left moved @?= [window 1]
    visibleOn right (valid (viewTag (TagId right www) moved)) @?= [window 3]
    -- A window that was on the tag of the same name takes a new place: above window 5, with the focus.
    let target = TagId right www
        waiting = valid (insertWindow defaultArrival (window 5) (plainProps "five") target both)
        arrived = valid (moveToTag defaultArrival focusNeighbor target (window 2) waiting)
    windowsOn target arrived @?= Just [window 2, window 5]
    focusOn target arrived @?= Just (window 2)
    -- Its new home output is where a tag can be added now.
    assertLeft "the toggle of a tag on the output the window left" (toggleTag defaultArrival focusNeighbor termTag (window 3) moved) >>= (@?= ToggleTagOtherOutput (window 3) right)
    tagsOf (window 3) (valid (toggleTag defaultArrival focusNeighbor (TagId right term) (window 3) moved)) @?= Just (TagId right term :| [TagId right www])
    -- A tag of an output that is not connected is refused: no output would show the window there.
    assertLeft "the move to a tag of an output that is not connected" (moveToTag defaultArrival focusNeighbor away (window 3) both) >>= (@?= MoveNotConnected (outputNamed "portrait"))
    -- A window that is on such a tag already may shed its other tags there: it gets no harder to reach.
    let there = valid (insertWindow defaultArrival (window 7) (plainProps "seven") away both)
    tagsOf (window 7) (valid (moveToTag defaultArrival focusNeighbor away (window 7) there)) @?= Just (away :| [])
    -- An unknown window is named first, whatever the tag.
    assertLeft "the move of an unknown window" (moveToTag defaultArrival focusNeighbor away (window 9) both) >>= (@?= MoveUnknownWindow (window 9))

sendAndFollow :: IO ()
sendAndFollow = do
    let sent = valid (moveToTag defaultArrival focusNeighbor wwwTag (window 1) three)
        followed = valid (viewTag wwwTag sent)
        target = TagId right www
        across = valid (focusOutput right (valid (viewTag target (valid (moveToTag defaultArrival focusNeighbor target (window 1) twoOutputs)))))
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
    let four = valid (insertWindow defaultArrival (window 4) (plainProps "four") termTag three)
        joined = valid (toggleTag defaultArrival focusNeighbor wwwTag (window 3) four)
        back = valid (toggleTag defaultArrival focusNeighbor wwwTag (window 3) joined)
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
    let stayed = valid (toggleTag defaultArrival focusNeighbor termTag (window 3) joined)
    tagsOf (window 3) stayed @?= Just (wwwTag :| [])
    windowsOn termTag stayed @?= Just [window 4, window 1]
    windowsOn wwwTag stayed @?= Just [window 3, window 2]

toggleRefuses :: IO ()
toggleRefuses = do
    assertLeft "the toggle of the window's last tag" (toggleTag defaultArrival focusNeighbor termTag (window 1) twoOutputs) >>= (@?= ToggleTagLastTag (window 1) termTag)
    assertLeft "the toggle of a tag on another output" (toggleTag defaultArrival focusNeighbor (TagId right www) (window 1) twoOutputs) >>= (@?= ToggleTagOtherOutput (window 1) left)
    assertLeft "the toggle of a tag on an unknown window" (toggleTag defaultArrival focusNeighbor wwwTag (window 9) twoOutputs) >>= (@?= ToggleTagUnknownWindow (window 9))
    -- The same name on the window's own output is accepted.
    assertRight_ "the toggle of the same name on the window's own output" (toggleTag defaultArrival focusNeighbor wwwTag (window 1) twoOutputs)

closesHere :: IO ()
closesHere = do
    let joined = valid (toggleTag defaultArrival focusNeighbor wwwTag (window 3) three)
    after <- assertMatch "the close of window 3 on www" "a window that stays open" staysOpen (closeHere focusNeighbor wwwTag (window 3) joined)
    tagsOf (window 3) after @?= Just (termTag :| [])
    windowsOn wwwTag after @?= Just [window 2]
    focusOn wwwTag after @?= Just (window 2)
    windowsOn termTag after @?= Just [window 3, window 1]
    assertMatch_ "the close of window 1 on its only tag" "a window that closes" (\case Right ClosesWindow -> Just (); _ -> Nothing) (closeHere focusNeighbor termTag (window 1) joined)
    assertLeft "the close of window 1 on a tag it is not on" (closeHere focusNeighbor wwwTag (window 1) joined) >>= (@?= CloseHereNotOnTag (window 1) wwwTag)
    assertLeft "the close of window 1 on another output's tag" (closeHere focusNeighbor (TagId right term) (window 1) twoOutputs) >>= (@?= CloseHereNotOnTag (window 1) (TagId right term))
    assertLeft "the close of an unknown window" (closeHere focusNeighbor wwwTag (window 9) joined) >>= (@?= CloseHereUnknownWindow (window 9))
