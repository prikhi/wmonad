{-# LANGUAGE OverloadedStrings #-}

{- | The model's outputs: connecting them, their focus, what they show,
and stepping through tags and outputs.
-}
module ModelOutputsTest (tests) where

import Control.Monad (when)
import Data.Either (fromRight)
import Data.Foldable (for_, toList)
import Data.List (find)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (fromMaybe, listToMaybe, mapMaybe)
import Data.Ord (comparing)
import Data.Word (Word64)
import GHC.Stack (HasCallStack)
import Hedgehog (Property, annotateShow, cover, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.ChoiceName
import WMonad.Core.Layout (Rect (..))
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Test
import WMonad.Test.Model

tests :: TestTree
tests =
    testGroup
        "Outputs"
        [ testGroup
            "focus and connecting"
            [ testProperty "an output has the focus exactly while one is connected" focusIsConnected
            , testProperty "connecting an output moves the focus only to a new output that takes it" connectKeepsFocus
            , testCase "a new output shows the tag its start picks, and takes the focus if its connection says so" connectionChoices
            , testCase "the output that got the focus last has it" focusByNumber
            , testCase "the first output gets the focus, a tag for each name, and shows the first" firstOutput
            , testCase "connecting an output again changes only its rectangle" reconnect
            ]
        , testGroup
            "properties"
            [ testProperty "stepping through an output's tags visits each once and returns" cycleVisitsAll
            , testProperty "stepping forward and then backward returns to the tag" cycleThereAndBack
            , testProperty "the previous tag is the one viewed before" previousIsLastViewed
            , testProperty "every view order shows the same windows, each once" viewOrdersShowAll
            , testProperty "an output points at a tag it shows: the one it views alone, or where it was when a tag joins" pointsAtShown
            , testProperty "a tag that leaves the view keeps the focus on a window still shown" leavingKeepsFocus
            , testProperty "a tag that joins the view keeps the output's focus" joiningKeepsFocus
            , testProperty "a window that takes the focus points its output at a shown tag that holds it" focusShownPoints
            , testProperty "an output that shows a window has a focused window among those it shows" shownHasFocus
            ]
        , testGroup
            "views"
            [ testCase "viewing a tag shows it alone and makes it exist" viewShowsAlone
            , testCase "a tag joins the views last and leaves them, but the last view stays" viewToggles
            , testCase "viewing moves no focus and no window" viewKeepsFocus
            , testCase "when the pointed tag leaves, the focus stays on its window, or goes to the window where it was" leavingPointed
            , testCase "a window on two viewed tags shows once, where the first tag has it" visibleOnce
            , testCase "a view order says whose windows come first when an output shows two tags" viewOrders
            , testCase "tags are numbered by the spec, then by name" numbering
            , testCase "stepping wraps around, from a tag outside the spec too" stepping
            , testCase "a stepping can stop at the ends, or skip the tags with no window" steppingChoices
            , testCase "outputs step in an order by position, or the config's list first" outputOrders
            , testCase "the previous tag follows the views, the first one from connecting" previous
            ]
        ]

-- Focus and connecting -------------------------------------------------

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

-- Properties -------------------------------------------------------------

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

viewOrdersShowAll :: Property
viewOrdersShowAll = property $ do
    model <- forAll genModel
    for_ (outputIds model) $ \output -> do
        let shown = visibleIn byShownOrder output model
        assertSameElements "the windows shown by last viewed" shown (visibleIn byLastViewed output model)
        assertDistinct "the windows shown in their order" shown
        assertSameElements "the tags viewed by last viewed" (viewedOn output model) (viewedIn byLastViewed output model)

pointsAtShown :: Property
pointsAtShown = property $ do
    model <- forAll genModel
    tag <- forAll genTagId
    let output = tagOutput tag
        joins = output `elem` outputIds model && tag `notElem` viewedOn output model
    cover 10 "a tag joins an output's views" joins
    for_ (outputIds model) $ \o -> for_ (pointedOn o model) (assertElem "the tags the output shows" `flip` viewedOn o model)
    for_ (accepted (viewTag tag model)) $ \viewed -> pointedOn output viewed === Just tag
    when joins $ do
        joined <- H.evalEither (viewToggle testHiding tag model)
        pointedOn output joined === pointedOn output model

{- | A generated model, and mostly one of an output's shown tags when it
shows two or more, so that the tag can leave the view: most often the
pointed one.
-}
leaving :: H.PropertyT IO (Model, TagId)
leaving = do
    model <- forAll genTwoShown
    let several = [tag | o <- outputIds model, let shown = viewedOn o model, length shown >= 2, tag <- shown]
        pointed = [p | o <- outputIds model, length (viewedOn o model) >= 2, Just p <- [pointedOn o model]]
    tag <- forAll (Gen.frequency ((1, genTagId) : [(2, Gen.element several) | not (null several)] <> [(3, Gen.element pointed) | not (null pointed)]))
    pure (model, tag)

leavingKeepsFocus :: Property
leavingKeepsFocus = property $ do
    (model, tag) <- leaving
    order <- forAll genViewOrder
    let output = tagOutput tag
        focused = outputFocus order output model
    case viewToggle (hidingIn order) tag model of
        Left _ -> pure ()
        Right after
            | tag `elem` viewedOn output model -> do
                let pointed = pointedOn output model == Just tag
                    stillShown = visibleIn order output after
                cover 5 "the pointed tag leaves" pointed
                cover 1 "the pointed tag leaves, and its focus stays on screen" (pointed && maybe False (`elem` stillShown) focused)
                for_ (pointedOn output after) (assertElem "the tags the output still shows" `flip` viewedOn output after)
                snd (observe after) === snd (observe model)
                if not pointed
                    then -- A focus still shown stays, and the pointer as 'keptPointer' says. A focus that left goes to a window still shown, if any, and the pointer follows it there.
                        case focused of
                            Just w | w `elem` stillShown -> (pointedOn output after, outputFocus order output after) === (keptPointer order output w model after, focused)
                            _ -> for_ (outputFocus order output after) $ \w -> do
                                assertElem "the windows the output still shows" w stillShown
                                H.assert (pointedOn output after == pointedOn output model || maybe False (elem w . (`tagWindowsOf` after)) (pointedOn output after))
                    else case focused of
                        Just w | w `elem` stillShown -> do
                            outputFocus order output after === Just w
                            pointedOn output after === find (elem w . (`tagWindowsOf` after)) (viewedIn order output after)
                        _ -> for_ (outputFocus order output after) (assertElem "the windows the output still shows" `flip` stillShown)
            | otherwise -> pure ()
  where
    tagWindowsOf t m = fromMaybe [] (windowsOn t m)

joiningKeepsFocus :: Property
joiningKeepsFocus = property $ do
    built <- pointingAtEmpty
    let hiddenWithWindows = [t | t <- tagIds built, t `notElem` viewedOn (tagOutput t) built, not (null (tagWindowsOf t built))]
    tag <- forAll (Gen.frequency ((1, genTagId) : [(5, Gen.element hiddenWithWindows) | not (null hiddenWithWindows)]))
    order <- forAll genViewOrder
    let output = tagOutput tag
    -- Now and then the joining tag holds the output's focused window too, with another window as its own focus.
    share <- forAll (Gen.frequency [(1, pure False), (3, pure True)])
    let model = case outputFocus order output built of
            Just w | share, not (null (tagWindowsOf tag built)), w `notElem` tagWindowsOf tag built -> applyOp built (ToggleTag (Arrival atEnd False) focusNeighbor tag w)
            _ -> built
    case viewToggle (hidingIn order) tag model of
        Right after | tag `notElem` viewedOn output model -> do
            let pointedEmpty = maybe False (null . (`tagWindowsOf` model)) (pointedOn output model)
            cover 10 "the pointed tag has no window, and the joining tag has one" (pointedEmpty && not (null (tagWindowsOf tag model)))
            H.classify "the pointed tag has no window, and the joining tag holds the focused window as another's focus" (pointedEmpty && maybe False (\w -> w `elem` tagWindowsOf tag model && focusOn tag model /= Just w) (outputFocus order output model))
            for_ (outputFocus order output model) $ \w -> (pointedOn output after, outputFocus order output after) === (keptPointer order output w model after, Just w)
        _ -> pure ()
  where
    tagWindowsOf t m = fromMaybe [] (windowsOn t m)

{- | Where an output points once a change that is not its pointed tag's
keeps the focus on a window it still shows: from the model before to the
model after. A pointed tag with a window stays. While it is empty, it
stays if the tag that now gives the output's focus holds the window,
and else the output points at the first shown tag in the view order
that holds it.
-}
keptPointer :: ViewOrder -> OutputId -> WindowId -> Model -> Model -> Maybe TagId
keptPointer order output w model after
    | pointedEmpty && not (maybe False (elem w . windowsIn) source) = find (elem w . windowsIn) (viewedIn order output after)
    | otherwise = pointedOn output model
  where
    pointedEmpty = maybe True (null . fromMaybe [] . (`windowsOn` model)) (pointedOn output model)
    windowsIn t = fromMaybe [] (windowsOn t after)
    -- The tag whose focus is the output's: the pointed one if it has a window, else the first shown one that has.
    source = find (not . null . windowsIn) (maybe id (:) (pointedOn output model) (viewedIn order output after))

{- | A model from 'genTwoShown'. Few such models point at an empty tag
beside one with windows, so most get one made, on an output that shows a
window.
-}
pointingAtEmpty :: H.PropertyT IO Model
pointingAtEmpty = do
    built <- forAll genTwoShown
    let spare o = TagId o (tagNamed "spare")
    extra <- forAll (Gen.element ([] : concatMap (replicate 3) [[View (spare o), ViewToggle byShownOrder p] | o <- outputIds built, not (null (visibleOn o built)), Just p <- [pointedOn o built]]))
    pure (foldl applyOp built extra)

shownHasFocus :: Property
shownHasFocus = property $ do
    model <- pointingAtEmpty
    order <- forAll genViewOrder
    cover 3 "an output's pointed tag has no window, and it shows one" (any (\o -> maybe False (null . tagWindowsOf model) (pointedOn o model) && not (null (visibleIn order o model))) (outputIds model))
    for_ (outputIds model) $ \output -> do
        annotateShow output
        let shown = visibleIn order output model
        case outputFocus order output model of
            Nothing -> shown === []
            Just focused -> do
                assertElem "the windows the output shows" focused shown
                -- The pointed tag's own focus wins; else the first shown tag's with a window.
                outputFocus order output model === listToMaybe (mapMaybe (`focusOn` model) (maybe id (:) (pointedOn output model) (viewedIn order output model)))
  where
    tagWindowsOf m t = fromMaybe [] (windowsOn t m)

focusShownPoints :: Property
focusShownPoints = property $ do
    model <- forAll genTwoShown
    order <- forAll genViewOrder
    let shown = concatMap (\o -> visibleIn order o model) (outputIds model)
        -- The windows an output shows on a tag other than the one it points at.
        elsewhere = [w | o <- outputIds model, w <- visibleIn order o model, Just p <- [pointedOn o model], maybe True (notElem w) (windowsOn p model)]
    w <- forAll (Gen.frequency ((1, genWindowId) : [(2, Gen.element shown) | not (null shown)] <> [(4, Gen.element elsewhere) | not (null elsewhere)]))
    case [o | o <- outputIds model, w `elem` visibleIn order o model] of
        [] -> assertLeft "the focus of a window no output shows" (focusShown order w model) >>= (=== FocusShownHidden w)
        output : _ -> do
            after <- H.evalEither (focusShown order w model)
            let holds t = maybe False (elem w) (windowsOn t model)
                expected = case pointedOn output model of
                    Just pointed | holds pointed -> Just pointed
                    _ -> find holds (viewedIn order output model)
            cover 5 "the pointed tag does not hold the window" (fmap holds (pointedOn output model) == Just False)
            (pointedOn output after, outputFocus order output after, focusedOutput after) === (expected, Just w, Just output)
            observe after === observe model
            for_ (filter (/= output) (outputIds model)) $ \other -> (pointedOn other after, outputFocus order other after) === (pointedOn other model, outputFocus order other model)

-- Views ------------------------------------------------------------------

viewShowsAlone :: IO ()
viewShowsAlone = do
    both <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag base)
    pointedOn left both @?= Just termTag
    onWww <- assertRight "the model after the view of www alone" (viewTag wwwTag both)
    viewedOn left onWww @?= [wwwTag]
    pointedOn left onWww @?= Just wwwTag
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
    both <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag base)
    all3 <- assertRight "the model that shows ghost as a third tag" (viewToggle testHiding ghostTag both)
    viewedOn left both @?= [termTag, wwwTag]
    -- A tag joins after the others, whatever its name.
    viewedOn left all3 @?= [termTag, wwwTag, ghostTag]
    withoutWww <- assertRight "the model after www leaves the three views" (viewToggle testHiding wwwTag all3)
    viewedOn left withoutWww @?= [termTag, ghostTag]
    withoutTerm <- assertRight "the model after term leaves the three views" (viewToggle testHiding termTag all3)
    viewedOn left withoutTerm @?= [wwwTag, ghostTag]
    termAgain <- assertRight "the model after term joins the views again" (viewToggle testHiding termTag withoutTerm)
    viewedOn left termAgain @?= [wwwTag, ghostTag, termTag]
    onlyWww <- assertRight "the model after term leaves the two views" (viewToggle testHiding termTag both)
    viewedOn left onlyWww @?= [wwwTag]
    assertLeft "the toggle of the only viewed tag" (viewToggle testHiding termTag base) >>= (@?= ViewToggleLastView termTag)
    assertLeft "the toggle of a tag on an output that is not connected" (viewToggle testHiding (TagId right term) base) >>= (@?= ViewToggleNotConnected right)
    -- The other output's views stay as they are.
    leftShowsWww <- assertRight "the two-output model after www joins the left views" (viewToggle testHiding wwwTag twoOutputs)
    viewedOn right leftShowsWww @?= [TagId right term]

{- | The left output shows @term@ and then @www@. On @term@, window 1 is
the master and window 4 is below it; on @www@, window 2 and then window 3
below it. Window 5 is last on both tags. The default layout is tall, so the
master is on the left and the others stack on the right.
-}
leavingPointed :: IO ()
leavingPointed = do
    let open tag n = insertWindow (Arrival atEnd True) (window n) (plainProps "w") tag
    joined <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag base)
    shown <- assertRight "the model with the five windows" (open termTag 4 joined >>= open wwwTag 2 >>= open wwwTag 3)
    withFiveOnTerm <- assertRight "the model with window 5 on term" (open termTag 5 shown)
    withFive <- assertRight "the model with window 5 on both tags" (toggleTag (Arrival atEnd True) focusNeighbor byShownOrder wwwTag (window 5) withFiveOnTerm)
    let onWindow :: (HasCallStack) => Word64 -> Model -> IO Model
        onWindow n m = assertRight "the model after the window takes the focus" (focusShown byShownOrder (window n) m)
        offTerm, offWww :: (HasCallStack) => Model -> IO Model
        offTerm m = assertRight "the model after term leaves the view" (viewToggle testHiding termTag m)
        offWww m = assertRight "the model after www leaves the view" (viewToggle testHiding wwwTag m)
    -- A tag that the output does not point at leaves alone.
    onFour <- onWindow 4 withFive
    pointing onFour @?= (Just termTag, Just (window 4))
    offWww onFour >>= (@?= (Just termTag, Just (window 4))) . pointing
    -- The focused window is on www too: it keeps the focus, and the output points at www, though www's own focus was window 2.
    onFive <- assertRight "the model with www's focus on window 2" (focusWindow wwwTag (window 2) withFive) >>= onWindow 5
    focusOn wwwTag onFive @?= Just (window 2)
    afterFive <- offTerm onFive
    pointing afterFive @?= (Just wwwTag, Just (window 5))
    -- The focused window was on term alone, on the right: window 3 is now on the right, under where it was.
    afterFour <- offTerm onFour
    visibleOn left afterFour @?= [window 2, window 3, window 5]
    pointing afterFour @?= (Just wwwTag, Just (window 3))
    -- From the master on the left, window 2, the master now, is under where it was.
    afterOne <- onWindow 1 withFive >>= offTerm
    pointing afterOne @?= (Just wwwTag, Just (window 2))
    -- A config's own refocus picks among every window still shown, in the order shown.
    let lastShown = Refocus{refocusName = valid (mkChoiceName "last shown"), refocusPick = fst . NonEmpty.last . refocusingShown}
    byLast <- onWindow 1 withFive >>= assertRight "the model after term leaves, with the last shown taking the focus" . viewToggle testHiding{hidingRefocus = lastShown} termTag
    pointing byLast @?= (Just wwwTag, Just (window 5))
    -- With no window left on screen, the output points at the first tag it still shows.
    let empty = valid (viewToggle testHiding wwwTag base)
    pointing empty @?= (Just termTag, Just (window 1))
    noneLeft <- offTerm empty
    pointing noneLeft @?= (Just wwwTag, Nothing)
    -- Of the tags it still shows, the first in the view order.
    withGhost <- assertRight "the model that shows ghost as a third tag" (viewToggle testHiding ghostTag empty)
    offTerm withGhost >>= (@?= (Just wwwTag, Nothing)) . pointing
    -- Pointing at the empty ghost, the output's focus is term's window 1, which www holds too: when term leaves, it keeps the focus.
    withTwo <- assertRight "the model with window 2 on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    shared <- assertRight "the model with window 1 on www too" (toggleTag (Arrival atEnd False) focusNeighbor byShownOrder wwwTag (window 1) withTwo)
    onGhost <- assertRight "the model that shows ghost alone" (viewTag ghostTag shared)
    threeShown <- assertRight "the model that shows ghost, term and www" (viewToggle testHiding termTag onGhost >>= viewToggle testHiding wwwTag)
    pointing threeShown @?= (Just ghostTag, Just (window 1))
    focusOn wwwTag threeShown @?= Just (window 2)
    offTerm threeShown >>= (@?= (Just ghostTag, Just (window 1))) . pointing

viewKeepsFocus :: IO ()
viewKeepsFocus = do
    three <- buildThree
    twoOutputs <- buildTwoOutputs
    rightOnWww <- assertRight "the model after the right output views www" (viewTag (TagId right www) twoOutputs)
    viewed <- assertRight "the model after term joins the right output's views" (viewToggle testHiding (TagId right term) rightOnWww)
    focusedOutput twoOutputs @?= Just left
    focusedOutput viewed @?= Just left
    viewedOn left viewed @?= [termTag]
    observe viewed @?= observe twoOutputs
    onWww <- assertRight "the three-window model after the view of www" (viewTag wwwTag three)
    focusOn termTag onWww @?= Just (window 3)

-- | Window 1 is on both tags that the output shows, between window 3 on one and window 2 on the other.
visibleOnce :: IO ()
visibleOnce = do
    withTwo <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    both <- assertRight "the model after window 1 joins www" (toggleTag defaultArrival focusNeighbor byShownOrder wwwTag (window 1) withTwo)
    withThree <- assertRight "the model after window 3 opens on term" (insertWindow defaultArrival (window 3) (plainProps "three") termTag both)
    onWww <- assertRight "the model after the view of www" (viewTag wwwTag withThree)
    wwwFirst <- assertRight "the model that shows term after www" (viewToggle testHiding termTag onWww)
    termFirst <- assertRight "the model that shows www after term" (viewToggle testHiding wwwTag withThree)
    tagsOf (window 1) both @?= Just (termTag :| [wwwTag])
    -- The views come in the order of their ranks, not of their names.
    viewedOn left wwwFirst @?= [wwwTag, termTag]
    visibleOn left wwwFirst @?= [window 1, window 2, window 3]
    viewedOn left termFirst @?= [termTag, wwwTag]
    visibleOn left termFirst @?= [window 3, window 1, window 2]
    visibleOn left base @?= [window 1]
    visibleOn right base @?= []

{- | The output shows @term@, with window 1, and then @www@, which joined
the view last, with window 2.
-}
viewOrders :: IO ()
viewOrders = do
    shown <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag base)
    both <- assertRight "the model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag shown)
    viewedIn byShownOrder left both @?= [termTag, wwwTag]
    visibleIn byShownOrder left both @?= [window 1, window 2]
    viewedIn byLastViewed left both @?= [wwwTag, termTag]
    visibleIn byLastViewed left both @?= [window 2, window 1]
    visibleOn left both @?= visibleIn byShownOrder left both
    -- A config's own order: by the tag's name, from the end.
    let byName = ViewOrder{viewOrderName = valid (mkChoiceName "name"), viewOrderCompare = flip (comparing viewedTagId)}
    viewedIn byName left both @?= [wwwTag, termTag]

numbering :: IO ()
numbering = do
    twoOutputs <- buildTwoOutputs
    withGhost <- assertRight "the two-output model after ghost joins the left views" (viewToggle testHiding ghostTag twoOutputs)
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
    wwwAndGfx <- assertRight "the model that shows gfx beside www" (viewToggle testHiding gfx onWww)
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
    bothShown <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag withTwo)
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
    both <- assertRight "the model that shows www beside term" (viewToggle testHiding wwwTag base)
    onlyTerm <- assertRight "the model after www leaves the views again" (viewToggle testHiding wwwTag both)
    previousTag left onlyTerm @?= Just wwwTag
    assertNothing "the previous tag while both tags are shown" (previousTag left both)
    -- Each output has its own previous tag.
    leftOnWww <- assertRight "the two-output model after the left output views www" (viewTag wwwTag twoOutputs)
    assertNothing "the previous tag of the right output, whose view never changed" (previousTag right leftOnWww)
    assertNothing "the previous tag of the right output in the base model" (previousTag right base)
