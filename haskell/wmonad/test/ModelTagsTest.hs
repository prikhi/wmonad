{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's tag operations: views, a window's tags, and tags by number.
module ModelTagsTest (tests) where

import Control.Monad (foldM)
import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List (find, nub, sort)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (isJust, listToMaybe, mapMaybe)
import Data.Ord (comparing)
import Data.Text (Text)
import GHC.Stack (HasCallStack)
import Hedgehog (Property, annotateShow, classify, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertDistinct, assertJust, assertLeft, assertLength, assertMatch, assertMatch_, assertNothing, assertRight, assertRight_, assertSameElements, matching, withDetail)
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
buildThree :: (HasCallStack) => IO Model
buildThree = do
    withTwo <- assertRight "the fixed model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    assertRight "the fixed model after window 3 opens on term" (insertWindow defaultArrival (window 3) (plainProps "three") termTag withTwo)

-- | The fixed model with a second output that has the same tags.
buildTwoOutputs :: (HasCallStack) => IO Model
buildTwoOutputs = connectOutput defaultConnection spec right screen <$> buildThree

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
    FocusWindow tag _ -> ([tag], Nothing)
    View _ -> ([], Nothing)
    ViewToggle _ -> ([], Nothing)
    Open _ w _ tag -> ([tag], Just w)
    OpenLanded _ _ w _ -> (maybe [] (`viewedOn` model) (focusedOutput model), Just w)
    Close _ w -> (tagsNow w, Just w)
    MoveToTag _ _ tag w -> (tag : tagsNow w, Just w)
    MoveFocused _ _ tag -> ([tag], Nothing)
    ToggleTag _ _ tag w -> ([tag], Just w)
    CloseHere _ _ w -> (tagsNow w, Just w)
    -- A layout command changes no tag's windows or focus.
    StepLayout _ _ -> ([], Nothing)
    ResizeMaster _ _ -> ([], Nothing)
    AddMasters _ _ -> ([], Nothing)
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
    both <- assertRight "the model that shows www beside term" (viewToggle wwwTag base)
    onWww <- assertRight "the model after the view of www alone" (viewTag wwwTag both)
    viewedOn left onWww @?= [wwwTag]
    backOnTerm <- assertRight "the model after the view of term alone" (viewTag termTag both)
    viewedOn left backOnTerm @?= [termTag]
    -- A tag that nothing named before exists while the output shows it.
    assertNothing "the windows on ghost before anything names it" (windowsOn ghostTag base)
    onGhost <- assertRight "the model after the view of ghost" (viewTag ghostTag base)
    viewedOn left onGhost @?= [ghostTag]
    windowsOn ghostTag onGhost @?= Just []
    offGhost <- assertRight "the model after the view leaves ghost for term" (viewTag termTag onGhost)
    assertNothing "the windows on ghost once the view leaves it" (windowsOn ghostTag offGhost)
    assertLeft "the view of a tag on an output that is not connected" (viewTag (TagId right term) base) >>= (@?= ViewNotConnected right)

viewToggles :: IO ()
viewToggles = do
    twoOutputs <- buildTwoOutputs
    both <- assertRight "the model that shows www beside term" (viewToggle wwwTag base)
    all3 <- assertRight "the model that shows ghost as a third tag" (viewToggle ghostTag both)
    viewedOn left both @?= [termTag, wwwTag]
    -- A tag joins after the others, whatever its name.
    viewedOn left all3 @?= [termTag, wwwTag, ghostTag]
    withoutWww <- assertRight "the model after www leaves the three views" (viewToggle wwwTag all3)
    viewedOn left withoutWww @?= [termTag, ghostTag]
    withoutTerm <- assertRight "the model after term leaves the three views" (viewToggle termTag all3)
    viewedOn left withoutTerm @?= [wwwTag, ghostTag]
    termAgain <- assertRight "the model after term joins the views again" (viewToggle termTag withoutTerm)
    viewedOn left termAgain @?= [wwwTag, ghostTag, termTag]
    onlyWww <- assertRight "the model after term leaves the two views" (viewToggle termTag both)
    viewedOn left onlyWww @?= [wwwTag]
    assertLeft "the toggle of the only viewed tag" (viewToggle termTag base) >>= (@?= ViewToggleLastView termTag)
    assertLeft "the toggle of a tag on an output that is not connected" (viewToggle (TagId right term) base) >>= (@?= ViewToggleNotConnected right)
    -- The other output's views stay as they are.
    leftShowsWww <- assertRight "the two-output model after www joins the left views" (viewToggle wwwTag twoOutputs)
    viewedOn right leftShowsWww @?= [TagId right term]

viewKeepsFocus :: IO ()
viewKeepsFocus = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    rightOnWww <- assertRight "the model after the right output views www" (viewTag (TagId right www) twoOutputs)
    viewed <- assertRight "the model after term joins the right output's views" (viewToggle (TagId right term) rightOnWww)
    focusedOutput twoOutputs @?= Just left
    focusedOutput viewed @?= Just left
    viewedOn left viewed @?= [termTag]
    observe viewed @?= observe twoOutputs
    onWww <- assertRight "the three-window model after the view of www" (viewTag wwwTag three)
    focusOn termTag onWww @?= Just (window 3)

numbering :: IO ()
numbering = do
    twoOutputs <- buildTwoOutputs
    withGhost <- assertRight "the two-output model after ghost joins the left views" (viewToggle ghostTag twoOutputs)
    extra <- assertRight "the model after window 4 opens on aaa" (insertWindow defaultArrival (window 4) (plainProps "four") (TagId left (tagNamed "aaa")) withGhost)
    numberedTags spec left base @?= termTag :| [wwwTag]
    -- The spec's order wins over the names, and the other tags follow by name.
    numberedTags (www :| [term]) left extra @?= wwwTag :| [termTag, TagId left (tagNamed "aaa"), ghostTag]
    numberedTags spec right extra @?= TagId right term :| [TagId right www]
    -- A spec name is numbered before its tag exists, and a name given twice counts once.
    numberedTags (ghost :| [term, ghost, www]) left base @?= ghostTag :| [termTag, wwwTag]
    numberedTags spec (outputNamed "portrait") base @?= TagId (outputNamed "portrait") term :| [TagId (outputNamed "portrait") www]

stepping :: IO ()
stepping = do
    let names = term :| [www, tagNamed "gfx"]
        gfx = TagId left (tagNamed "gfx")
    onGhost <- assertRight "the model after the view of ghost" (viewTag ghostTag base)
    onGfx <- assertRight "the model after the view of gfx" (viewTag gfx base)
    tagBeside stepWrapping Forward names left base @?= Just wwwTag
    tagBeside stepWrapping Backward names left base @?= Just gfx
    tagBeside stepWrapping Forward names left onGfx @?= Just termTag
    tagBeside stepWrapping Backward names left onGfx @?= Just wwwTag
    -- A shown tag outside the spec is numbered last.
    tagBeside stepWrapping Forward names left onGhost @?= Just termTag
    tagBeside stepWrapping Backward names left onGhost @?= Just gfx
    gfxAfterGhost <- assertRight "the model after the view moves from ghost to gfx" (viewTag gfx onGhost)
    tagBeside stepWrapping Backward names left gfxAfterGhost @?= Just wwwTag
    -- With several tags shown, the step is from the first.
    onWww <- assertRight "the model after the view of www" (viewTag wwwTag base)
    wwwAndGfx <- assertRight "the model that shows gfx beside www" (viewToggle gfx onWww)
    tagBeside stepWrapping Forward names left wwwAndGfx @?= Just gfx
    -- With one tag there is nowhere to step to.
    assertNothing "the tag beside the only tag" (tagBeside stepWrapping Forward (term :| []) left (connectOutput defaultConnection (term :| []) left screen emptyModel))
    assertNothing "the tag beside, on an output that is not connected" (tagBeside stepWrapping Forward names right base)

{- | The output's tags are @term@, @www@ and @gfx@, and window 1 is on
@term@. 'stepStopping' does not step past either end; 'stepNonEmpty'
steps past @www@, which has no window, and does not step when no other
tag has one.
-}
steppingChoices :: IO ()
steppingChoices = do
    let names = term :| [www, tagNamed "gfx"]
        gfx = TagId left (tagNamed "gfx")
        beside choice direction = tagBeside choice direction names left
    onGfx <- assertRight "the model after the view of gfx" (viewTag gfx base)
    withTwo <- assertRight "the model after window 2 opens on gfx" (insertWindow defaultArrival (window 2) (plainProps "two") gfx base)
    beside stepStopping Forward base @?= Just wwwTag
    assertNothing "the tag before the first, by a step that stops at the ends" (beside stepStopping Backward base)
    assertNothing "the tag after the last, by a step that stops at the ends" (beside stepStopping Forward onGfx)
    beside stepStopping Backward onGfx @?= Just wwwTag
    assertNothing "the next tag with a window, when no other tag has one" (beside stepNonEmpty Forward base)
    beside stepNonEmpty Forward withTwo @?= Just gfx
    beside stepNonEmpty Backward withTwo @?= Just gfx
    -- On an output that shows two tags, the step is from the first, and the second is a tag to step to.
    bothShown <- assertRight "the model that shows www beside term" (viewToggle wwwTag withTwo)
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
    assertNothing "the output after the last, by a step that stops at the ends" (outputBeside stepStopping byPosition Forward rightmost model)
    assertNothing "the output before the first, by a step that stops at the ends" (outputBeside stepStopping byPosition Backward above model)
    -- No output shows a window, so a step that passes over empty outputs does not move.
    assertNothing "the next output that shows a window, when none does" (outputBeside stepNonEmpty byPosition Forward center model)
    withWindow <- assertRight "the model after window 1 opens on the leftmost output" (insertWindow defaultArrival (window 1) (plainProps "one") (TagId leftmost term) model)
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
    assertNothing "the output beside the only output" (outputBeside stepWrapping byPosition Forward center (connect (center, screen) emptyModel))
    assertNothing "the output beside one that is not connected" (outputBeside stepWrapping byPosition Forward (outputNamed "gone") model)

previous :: IO ()
previous = do
    twoOutputs <- buildTwoOutputs
    onWww <- assertRight "the model after the view of www" (viewTag wwwTag base)
    onGhost <- assertRight "the model after the view moves from www to ghost" (viewTag ghostTag onWww)
    assertNothing "the previous tag of an output whose view never changed" (previousTag left base)
    -- The tag a new output shows counts as viewed.
    previousTag left onWww @?= Just termTag
    backOnTerm <- assertRight "the model after the view returns from www to term" (viewTag termTag onWww)
    previousTag left backOnTerm @?= Just wwwTag
    previousTag left onGhost @?= Just wwwTag
    -- A tag that is gone is not the previous one: ghost goes when the output leaves it.
    offGhost <- assertRight "the model after the view leaves ghost for term" (viewTag termTag onGhost)
    previousTag left offGhost @?= Just wwwTag
    -- A tag shown beside another was viewed, and a tag still shown is not previous.
    both <- assertRight "the model that shows www beside term" (viewToggle wwwTag base)
    onlyTerm <- assertRight "the model after www leaves the views again" (viewToggle wwwTag both)
    previousTag left onlyTerm @?= Just wwwTag
    assertNothing "the previous tag while both tags are shown" (previousTag left both)
    -- Each output has its own previous tag.
    leftOnWww <- assertRight "the two-output model after the left output views www" (viewTag wwwTag twoOutputs)
    assertNothing "the previous tag of the right output, whose view never changed" (previousTag right leftOnWww)
    assertNothing "the previous tag of the right output in the base model" (previousTag right base)

-- A window's tags --------------------------------------------------------

{- | Windows 1, 2, 3 on @term@ in that order, with the focus on window 2
in the middle. Window 9 waits on @www@.
-}
buildMiddleFocus :: (HasCallStack) => IO Model
buildMiddleFocus =
    foldM
        (\model (arrival, n, tag) -> withDetail (show n) (assertRight "the fixed model after its next window opens" (insertWindow arrival (window n) (plainProps "w") tag model)))
        (connectOutput defaultConnection spec left screen emptyModel)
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
        opened place focus =
            withDetail (show (choiceNameText (placeName place), focus)) $
                onTerm <$> assertRight "the model after window 4 arrives on term" (insertWindow (Arrival place focus) (window 4) (plainProps "new") termTag middleFocus)
    opened atMaster True >>= (@?= ([window 4, window 1, window 2, window 3], Just (window 4)))
    opened aboveFocus True >>= (@?= ([window 1, window 4, window 2, window 3], Just (window 4)))
    opened belowFocus True >>= (@?= ([window 1, window 2, window 4, window 3], Just (window 4)))
    opened atEnd True >>= (@?= ([window 1, window 2, window 3, window 4], Just (window 4)))
    -- Without the focus, the window lands in the same places and window 2 keeps the focus.
    unfocused <- traverse (`opened` False) places
    focused <- traverse (`opened` True) places
    unfocused @?= map (\(order, _) -> (order, Just (window 2))) focused
    -- A window that a move or a toggle brings lands by the same rule.
    moved <- assertRight "the model after window 9 moves to term below the focus" (moveToTag (Arrival belowFocus False) focusNeighbor termTag (window 9) middleFocus)
    onTerm moved @?= ([window 1, window 2, window 9, window 3], Just (window 2))
    toggled <- assertRight "the model after window 9 joins term above the focus" (toggleTag (Arrival aboveFocus True) focusNeighbor termTag (window 9) middleFocus)
    onTerm toggled @?= ([window 1, window 9, window 2, window 3], Just (window 9))
    -- A second arrival finds the first one in its place.
    withFour <- assertRight "the model after window 4 arrives below the focus" (insertWindow (Arrival belowFocus False) (window 4) (plainProps "new") termTag middleFocus)
    twice <- assertRight "the model after window 5 arrives above the focus" (insertWindow (Arrival aboveFocus False) (window 5) (plainProps "new") termTag withFour)
    onTerm twice @?= ([window 1, window 5, window 2, window 4, window 3], Just (window 2))
    -- The default is the master place with the focus.
    (placeName (arrivalPlace defaultArrival), arrivalFocus defaultArrival) @?= (placeName atMaster, True)
    -- Above a focus that is first, and below one that is last.
    let ends :: (HasCallStack) => Place -> IO [WindowId]
        ends place = withDetail (show (choiceNameText (placeName place))) $ do
            withFive <- assertRight "the model after window 5 arrives with the focus" (insertWindow (Arrival place True) (window 5) (plainProps "new") termTag middleFocus)
            fst . onTerm <$> assertRight "the model after window 4 arrives with the focus" (insertWindow (Arrival place True) (window 4) (plainProps "new") termTag withFive)
    ends atMaster >>= (@?= [window 4, window 5, window 1, window 2, window 3])
    ends aboveFocus >>= (@?= [window 1, window 4, window 5, window 2, window 3])
    ends atEnd >>= (@?= [window 1, window 2, window 3, window 5, window 4])
    ends belowFocus >>= (@?= [window 1, window 2, window 5, window 4, window 3])
    -- A config's own place: just before the tag's first window titled as the arriving one, else last.
    let beside = Place{placeName = valid (mkChoiceName "beside its kin"), placePick = \arriving -> find ((== propsTitle (arrivingWindow arriving)) . propsTitle . arrivingProps arriving) (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving)}
    titled <- assertRight "the model after window 7, titled kin, arrives at the end" (insertWindow (Arrival atEnd False) (window 7) (plainProps "kin") termTag middleFocus)
    withKin <- assertRight "the model after window 8, titled kin, arrives beside its kin" (insertWindow (Arrival beside False) (window 8) (plainProps "kin") termTag titled)
    fst (onTerm withKin) @?= [window 1, window 2, window 3, window 8, window 7]
    withStranger <- assertRight "the model after window 8, titled stranger, arrives" (insertWindow (Arrival beside False) (window 8) (plainProps "stranger") termTag titled)
    fst (onTerm withStranger) @?= [window 1, window 2, window 3, window 7, window 8]

arrivalOnEmptyTag :: IO ()
arrivalOnEmptyTag = do
    let empty = connectOutput defaultConnection spec left screen emptyModel
    for_ [Arrival place focus | place <- [atMaster, aboveFocus, belowFocus, atEnd], focus <- [False, True]] $ \arrival -> do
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
    both <- assertRight "the model after window 3 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 3) three)
    moved <- assertRight "the model after window 1 moves to www" (moveToTag defaultArrival focusNeighbor wwwTag (window 1) three)
    -- Window 1 arrives above window 2, with the focus, and term keeps window 3.
    windowsOn wwwTag moved @?= Just [window 1, window 2]
    focusOn wwwTag moved @?= Just (window 1)
    windowsOn termTag moved @?= Just [window 3]
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    -- A window on two tags leaves the other one, keeps its place here, and passes the focus there.
    windowsOn wwwTag both @?= Just [window 3, window 2]
    withFour <- assertRight "the model after window 4 opens on www" (insertWindow defaultArrival (window 4) (plainProps "four") wwwTag both)
    kept <- assertRight "the model after window 3 moves to www, where it is already" (moveToTag defaultArrival focusNeighbor wwwTag (window 3) withFour)
    windowsOn wwwTag kept @?= Just [window 4, window 3, window 2]
    focusOn wwwTag kept @?= Just (window 4)
    tagsOf (window 3) kept @?= Just (wwwTag :| [])
    windowsOn termTag kept @?= Just [window 1]
    focusOn termTag kept @?= Just (window 1)
    -- Moving to the one tag a window has changes nothing.
    threeStays <- assertRight "the model after window 3 moves to its one tag" (moveToTag defaultArrival focusNeighbor termTag (window 3) three)
    observe threeStays @?= observe three
    oneStays <- assertRight "the model after window 1 moves to its one tag" (moveToTag defaultArrival focusNeighbor termTag (window 1) three)
    focusOn termTag oneStays @?= Just (window 3)
    assertLeft "the move of an unknown window" (moveToTag defaultArrival focusNeighbor wwwTag (window 9) three) >>= (@?= MoveUnknownWindow (window 9))

moveAcrossOutputs :: IO ()
moveAcrossOutputs = do
    twoOutputs <- buildTwoOutputs
    both <- assertRight "the model after window 3 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 3) twoOutputs)
    moved <- assertRight "the model after window 3 moves to the right output's www" (moveToTag defaultArrival focusNeighbor (TagId right www) (window 3) both)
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
    arrived <- assertRight "the model after window 2 moves to the right output's www" (moveToTag defaultArrival focusNeighbor target (window 2) waiting)
    windowsOn target arrived @?= Just [window 2, window 5]
    focusOn target arrived @?= Just (window 2)
    -- Its new home output is where a tag can be added now.
    assertLeft "the toggle of a tag on the output the window left" (toggleTag defaultArrival focusNeighbor termTag (window 3) moved) >>= (@?= ToggleTagOtherOutput (window 3) right)
    retagged <- assertRight "the model after window 3 joins the right output's term" (toggleTag defaultArrival focusNeighbor (TagId right term) (window 3) moved)
    tagsOf (window 3) retagged @?= Just (TagId right term :| [TagId right www])
    -- A tag of an output that is not connected is refused: no output would show the window there.
    assertLeft "the move to a tag of an output that is not connected" (moveToTag defaultArrival focusNeighbor away (window 3) both) >>= (@?= MoveNotConnected (outputNamed "portrait"))
    -- A window that is on such a tag already may shed its other tags there: it gets no harder to reach.
    there <- assertRight "the model after window 7 opens on a tag of an unconnected output" (insertWindow defaultArrival (window 7) (plainProps "seven") away both)
    shed <- assertRight "the model after window 7 moves to the tag it is on" (moveToTag defaultArrival focusNeighbor away (window 7) there)
    tagsOf (window 7) shed @?= Just (away :| [])
    -- An unknown window is named first, whatever the tag.
    assertLeft "the move of an unknown window" (moveToTag defaultArrival focusNeighbor away (window 9) both) >>= (@?= MoveUnknownWindow (window 9))

sendAndFollow :: IO ()
sendAndFollow = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    let target = TagId right www
    sent <- assertRight "the model after window 1 moves to www" (moveToTag defaultArrival focusNeighbor wwwTag (window 1) three)
    followed <- assertRight "the model after the view follows window 1 to www" (viewTag wwwTag sent)
    sentAcross <- assertRight "the model after window 1 moves to the right output's www" (moveToTag defaultArrival focusNeighbor target (window 1) twoOutputs)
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
    joined <- assertRight "the model after window 3 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 3) four)
    back <- assertRight "the model after window 3 leaves www again" (toggleTag defaultArrival focusNeighbor wwwTag (window 3) joined)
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
    stayed <- assertRight "the model after window 3 leaves term and stays on www" (toggleTag defaultArrival focusNeighbor termTag (window 3) joined)
    tagsOf (window 3) stayed @?= Just (wwwTag :| [])
    windowsOn termTag stayed @?= Just [window 4, window 1]
    windowsOn wwwTag stayed @?= Just [window 3, window 2]

toggleRefuses :: IO ()
toggleRefuses = do
    twoOutputs <- buildTwoOutputs
    assertLeft "the toggle of the window's last tag" (toggleTag defaultArrival focusNeighbor termTag (window 1) twoOutputs) >>= (@?= ToggleTagLastTag (window 1) termTag)
    assertLeft "the toggle of a tag on another output" (toggleTag defaultArrival focusNeighbor (TagId right www) (window 1) twoOutputs) >>= (@?= ToggleTagOtherOutput (window 1) left)
    assertLeft "the toggle of a tag on an unknown window" (toggleTag defaultArrival focusNeighbor wwwTag (window 9) twoOutputs) >>= (@?= ToggleTagUnknownWindow (window 9))
    -- The same name on the window's own output is accepted.
    assertRight_ "the toggle of the same name on the window's own output" (toggleTag defaultArrival focusNeighbor wwwTag (window 1) twoOutputs)

closesHere :: IO ()
closesHere = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    joined <- assertRight "the model after window 3 joins www" (toggleTag defaultArrival focusNeighbor wwwTag (window 3) three)
    after <- assertMatch "the close of window 3 on www" staysOpen (closeHere focusNeighbor wwwTag (window 3) joined)
    tagsOf (window 3) after @?= Just (termTag :| [])
    windowsOn wwwTag after @?= Just [window 2]
    focusOn wwwTag after @?= Just (window 2)
    windowsOn termTag after @?= Just [window 3, window 1]
    assertMatch_ "the close of window 1 on its only tag" (matching "a window that closes" (\case Right ClosesWindow -> Just (); _ -> Nothing)) (closeHere focusNeighbor termTag (window 1) joined)
    assertLeft "the close of window 1 on a tag it is not on" (closeHere focusNeighbor wwwTag (window 1) joined) >>= (@?= CloseHereNotOnTag (window 1) wwwTag)
    assertLeft "the close of window 1 on another output's tag" (closeHere focusNeighbor (TagId right term) (window 1) twoOutputs) >>= (@?= CloseHereNotOnTag (window 1) (TagId right term))
    assertLeft "the close of an unknown window" (closeHere focusNeighbor wwwTag (window 9) joined) >>= (@?= CloseHereUnknownWindow (window 9))
