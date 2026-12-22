{-# LANGUAGE OverloadedStrings #-}

-- | Tests of the model's tag operations: views, a window's tags, and tags by number.
module ModelTagsTest (tests) where

import Control.Monad (void)
import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.Kind (Type)
import Data.List (nub, sort)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (isJust, mapMaybe)
import Hedgehog (Property, annotateShow, classify, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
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
            , testCase "the previous tag follows the views, the first one from connecting" previous
            ]
        , testGroup
            "a window's tags"
            [ testCase "a moved window is on one tag, as its master and focus" moveReplaces
            , testCase "a window moves to a tag of another connected output only" moveAcrossOutputs
            , testCase "send and follow shows the window with the focus" sendAndFollow
            , testCase "a tag is added and taken away without touching the other tag" toggleKeepsOtherTag
            , testCase "a toggle is refused for the last tag, another output and an unknown window" toggleRefuses
            , testCase "closing on a tag leaves it, and closes the window on its last tag" closesHere
            ]
        ]

-- Fixed values -----------------------------------------------------------

termTag, wwwTag, ghostTag :: TagId
termTag = TagId left term
wwwTag = TagId left www
ghostTag = TagId left ghost

spec :: NonEmpty TagName
spec = term :| [www]

-- | Why an operation was refused, or nothing if it was not.
refusal :: Either e a -> Maybe e
refusal = either Just (const Nothing)

-- | What an operation gave, or nothing if it was refused.
accepted :: Either e a -> Maybe a
accepted = either (const Nothing) Just

-- | The fixed model with window 2 on @www@, and window 3 above window 1 on @term@.
three :: Model
three =
    valid (insertWindow (window 3) (plainProps "three") termTag (valid (insertWindow (window 2) (plainProps "two") wwwTag base)))

-- | The fixed model with a second output that has the same tags.
twoOutputs :: Model
twoOutputs = connectOutput spec right screen three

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
    nub shown === shown
    sort shown === onViewedTag

{- | The operations that put a window on a second tag of its output and
make the output show both of the window's tags.
-}
shareOn :: Model -> WindowId -> Maybe [Op]
shareOn model w = do
    own :| _ <- tagsOf w model
    let other = TagId (tagOutput own) (if tagName own == ghost then term else ghost)
    pure [Connect (tagName own :| []) (tagOutput own) screen, ToggleTag other w, View own, ViewToggle other]

-- | The tags an operation may change, and the window it moves among them.
named :: Model -> Op -> ([TagId], Maybe WindowId)
named model op = case op of
    Connect{} -> ([], Nothing)
    FocusOutput _ -> ([], Nothing)
    View _ -> ([], Nothing)
    ViewToggle _ -> ([], Nothing)
    Open w _ tag -> ([tag], Just w)
    Close w -> (tagsNow w, Just w)
    Move tag w -> (tag : tagsNow w, Just w)
    ToggleTag tag w -> ([tag], Just w)
    CloseHere _ w -> (tagsNow w, Just w)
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
    let once = toggleTag tag w model
    let count = maybe 0 length . tagsOf w
    classify "the tag is added first" (fmap count (accepted once) > Just (count model))
    classify "the tag is taken away first" (maybe False ((< count model) . count) (accepted once))
    case once of
        Left _ -> H.success
        Right toggled -> do
            tagsOf w toggled H./== tagsOf w model
            back <- H.evalEither (toggleTag tag w toggled)
            tagsOf w back === tagsOf w model
            -- No other window gains or loses a tag on the way.
            snd (observe back) === snd (observe model)

noWindowLost :: Property
noWindowLost = property $ do
    model <- forAll genModel
    op <- forAll (genOpOn model)
    let after = applyOp model op
    case op of
        Open w _ _ -> windowIds after === sort (nub (w : windowIds model))
        Close w -> windowIds after === filter (/= w) (windowIds model)
        -- Closing a window on its last tag closes the window, and nothing else does.
        CloseHere tag w | fmap toList (tagsOf w model) == Just [tag] -> windowIds after === filter (/= w) (windowIds model)
        _ -> windowIds after === windowIds model
    for_ (windowIds after) $ \w -> H.assert (isJust (tagsOf w after))

{- | A generated model with a connected output that shows the first tag
of its spec alone. From there, viewing one tag of the output after another
makes no tag go: each is in the spec or has a window. An empty tag outside
the spec would go when the output stops showing it.
-}
settled :: H.PropertyT IO (Model, NonEmpty TagName, OutputId)
settled = do
    built <- forAll genModel
    names@(first :| _) <- forAll genNames
    output <- forAll genOutputId
    model <- H.evalEither (viewTag (TagId output first) (connectOutput names output screen built))
    pure (model, names, output)

cycleVisitsAll :: Property
cycleVisitsAll = property $ do
    (model, names, output) <- settled
    direction <- forAll Gen.enumBounded
    let tags = toList (numberedTags names output model)
        next shown = do
            tag <- tagBeside direction names output shown
            accepted (viewTag tag shown)
        visited = take (length tags) (drop 1 (iterate (>>= next) (Just model)))
    cover 10 "the output has a tag outside the spec" (length tags > length (NonEmpty.nub names))
    seen <- maybe H.failure pure (traverse (fmap (viewedOn output)) visited)
    sort (concat seen) === sort tags
    drop (length tags - 1) seen === [viewedOn output model]

cycleThereAndBack :: Property
cycleThereAndBack = property $ do
    (model, names, output) <- settled
    forward <- maybe H.failure pure (tagBeside Forward names output model)
    stepped <- H.evalEither (viewTag forward model)
    fmap pure (tagBeside Backward names output stepped) === Just (viewedOn output model)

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
        then H.assert (previousTag output model /= Just first)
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
    refusal (viewTag (TagId right term) base) @?= Just (ViewNotConnected right)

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
    refusal (viewToggle termTag base) @?= Just (ViewToggleLastView termTag)
    refusal (viewToggle (TagId right term) base) @?= Just (ViewToggleNotConnected right)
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
    let extra = valid (insertWindow (window 4) (plainProps "four") (TagId left (tagNamed "aaa")) (valid (viewToggle ghostTag twoOutputs)))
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
    tagBeside Forward names left base @?= Just wwwTag
    tagBeside Backward names left base @?= Just gfx
    tagBeside Forward names left (valid (viewTag gfx base)) @?= Just termTag
    tagBeside Backward names left (valid (viewTag gfx base)) @?= Just wwwTag
    -- A shown tag outside the spec is numbered last.
    tagBeside Forward names left onGhost @?= Just termTag
    tagBeside Backward names left onGhost @?= Just gfx
    tagBeside Backward names left (valid (viewTag gfx onGhost)) @?= Just wwwTag
    -- With several tags shown, the step is from the first.
    tagBeside Forward names left (valid (viewToggle gfx (valid (viewTag wwwTag base)))) @?= Just gfx
    tagBeside Forward (term :| []) left (connectOutput (term :| []) left screen emptyModel) @?= Just termTag
    tagBeside Forward names right base @?= Nothing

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

moveReplaces :: IO ()
moveReplaces = do
    let both = valid (toggleTag wwwTag (window 3) three)
        moved = valid (moveToTag wwwTag (window 1) three)
    -- Window 1 arrives above window 2, with the focus, and term keeps window 3.
    windowsOn wwwTag moved @?= Just [window 1, window 2]
    focusOn wwwTag moved @?= Just (window 1)
    windowsOn termTag moved @?= Just [window 3]
    tagsOf (window 1) moved @?= Just (wwwTag :| [])
    -- A window on two tags leaves the other one, keeps its place here, and passes the focus there.
    windowsOn wwwTag both @?= Just [window 3, window 2]
    let kept = valid (moveToTag wwwTag (window 3) (valid (insertWindow (window 4) (plainProps "four") wwwTag both)))
    windowsOn wwwTag kept @?= Just [window 4, window 3, window 2]
    focusOn wwwTag kept @?= Just (window 4)
    tagsOf (window 3) kept @?= Just (wwwTag :| [])
    windowsOn termTag kept @?= Just [window 1]
    focusOn termTag kept @?= Just (window 1)
    -- Moving to the one tag a window has changes nothing.
    observe (valid (moveToTag termTag (window 3) three)) @?= observe three
    focusOn termTag (valid (moveToTag termTag (window 1) three)) @?= Just (window 3)
    refusal (moveToTag wwwTag (window 9) three) @?= Just (MoveUnknownWindow (window 9))

moveAcrossOutputs :: IO ()
moveAcrossOutputs = do
    let both = valid (toggleTag wwwTag (window 3) twoOutputs)
        moved = valid (moveToTag (TagId right www) (window 3) both)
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
        waiting = valid (insertWindow (window 5) (plainProps "five") target both)
        arrived = valid (moveToTag target (window 2) waiting)
    windowsOn target arrived @?= Just [window 2, window 5]
    focusOn target arrived @?= Just (window 2)
    -- Its new home output is where a tag can be added now.
    refusal (toggleTag termTag (window 3) moved) @?= Just (ToggleTagOtherOutput (window 3) right)
    tagsOf (window 3) (valid (toggleTag (TagId right term) (window 3) moved)) @?= Just (TagId right term :| [TagId right www])
    -- A tag of an output that is not connected is refused: no output would show the window there.
    refusal (moveToTag away (window 3) both) @?= Just (MoveNotConnected (outputNamed "portrait"))
    -- A window that is on such a tag already may shed its other tags there: it gets no harder to reach.
    let there = valid (insertWindow (window 7) (plainProps "seven") away both)
    tagsOf (window 7) (valid (moveToTag away (window 7) there)) @?= Just (away :| [])
    -- An unknown window is named first, whatever the tag.
    refusal (moveToTag away (window 9) both) @?= Just (MoveUnknownWindow (window 9))

sendAndFollow :: IO ()
sendAndFollow = do
    let sent = valid (moveToTag wwwTag (window 1) three)
        followed = valid (viewTag wwwTag sent)
        target = TagId right www
        across = valid (focusOutput right (valid (viewTag target (valid (moveToTag target (window 1) twoOutputs)))))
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
    let four = valid (insertWindow (window 4) (plainProps "four") termTag three)
        joined = valid (toggleTag wwwTag (window 3) four)
        back = valid (toggleTag wwwTag (window 3) joined)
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
    let stayed = valid (toggleTag termTag (window 3) joined)
    tagsOf (window 3) stayed @?= Just (wwwTag :| [])
    windowsOn termTag stayed @?= Just [window 4, window 1]
    windowsOn wwwTag stayed @?= Just [window 3, window 2]

toggleRefuses :: IO ()
toggleRefuses = do
    refusal (toggleTag termTag (window 1) twoOutputs) @?= Just (ToggleTagLastTag (window 1) termTag)
    refusal (toggleTag (TagId right www) (window 1) twoOutputs) @?= Just (ToggleTagOtherOutput (window 1) left)
    refusal (toggleTag wwwTag (window 9) twoOutputs) @?= Just (ToggleTagUnknownWindow (window 9))
    -- The same name on the window's own output is accepted.
    refusal (toggleTag wwwTag (window 1) twoOutputs) @?= Nothing

closesHere :: IO ()
closesHere = do
    let joined = valid (toggleTag wwwTag (window 3) three)
        result = closeHere wwwTag (window 3) joined
    case result of
        Right (StaysOpen after) -> do
            tagsOf (window 3) after @?= Just (termTag :| [])
            windowsOn wwwTag after @?= Just [window 2]
            focusOn wwwTag after @?= Just (window 2)
            windowsOn termTag after @?= Just [window 3, window 1]
        other -> error ("the window should stay open: " <> show other)
    case closeHere termTag (window 1) joined of
        Right ClosesWindow -> pure ()
        other -> error ("the window should close: " <> show other)
    refusal (void (closeHere wwwTag (window 1) joined)) @?= Just (CloseHereNotOnTag (window 1) wwwTag)
    refusal (void (closeHere (TagId right term) (window 1) twoOutputs)) @?= Just (CloseHereNotOnTag (window 1) (TagId right term))
    refusal (void (closeHere wwwTag (window 9) joined)) @?= Just (CloseHereUnknownWindow (window 9))
