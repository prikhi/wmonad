{-# LANGUAGE OverloadedStrings #-}

{- | The WM's saved state across mod+q (#49): a model saved and restored
onto the compositor's snapshot keeps every window's tags and order, a
state the WM cannot read leaves the model the snapshot built, and the
runtime hands its state on and reads the one it is handed.
-}
module SavedStateTest (tests) where

import Control.Monad (foldM, when)
import Data.ByteString qualified as ByteString
import Data.Either (fromRight)
import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Ratio ((%))
import GHC.Stack (HasCallStack)
import Hedgehog (Property, cover, forAll, property, (===))
import Numeric.Natural (Natural)
import Test.Assert (Matching, assertJust, assertLeft, assertLength, assertMatch_, assertRight, assertRight_, matching)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, assertBool, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core
import WMonad.Core.Layout
import WMonad.Core.Log (Field (Field), Filter (Filter), Level (Debug, Warn), LogRecord (recordFields, recordLevel, recordMessage, recordTarget), LogW, Threshold (Through), Value (TextValue, WindowValue), runLogW, targetText)
import WMonad.Core.Model
import WMonad.Core.Model.Saved (SavedError (UnknownVersion, Unreadable), readSaved, restoreSaved, saveModel)
import WMonad.Core.Model.Stored (FloatPlace (FloatPlace, floatRaisedAt, floatRect))
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Stacking (FloatRect (FloatRect, floatCenter, floatHeight, floatWidth))
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Test
import WMonad.Test.FakeCompositor (Served (servedResult), manageCycle, manageCycleHanding, withFakeCompositor, wmSavedState)
import WMonad.Test.Model
import WMonad.Test.Session (connected, opened)

tests :: TestTree
tests =
    testGroup
        "SavedState"
        [ testProperty "a model saved and restored onto its snapshot is the same model" roundTrip
        , testProperty "a window the state does not place lands, and the others keep their tags and order" othersLand
        , testCase "with 50 windows opening during the restart, the others keep their tags and order" underLoad
        , testProperty "with 50 windows opening during the restart, every window from before keeps its tags and order" crowdedRoundTrip
        , testCase "a state of another version, or of no version, is refused" refused
        , testCase "version 1 points each output at its first shown tag, and version 2 where it pointed" pointedVersions
        , testCase "version 3 keeps where a window floats, and version 2 gives every window the tiled layer" floatVersions
        , testCase "a float's size is read where it fits an Int and its middle where it lies on its output, and each is refused where it does not" floatSizeBounds
        , testCase "a float whose output is gone floats on the output it lands on, its middle at the same part of it" floatLandsElsewhere
        , testCase "after a restart, the records end on the tag a window returns to" restartRecords
        , testCase "after a restart, a window returns to every tag it held" restartReturnsSeveralTags
        , testCase "a window that waits again after a restart says so" waitsAgainAfterRestart
        , testCase "a window that opened during the restart lands as a new window, not again" landsAsNewAfterRestart
        , testCase "a float restored while no output is connected waits as a float, and floats on the output it lands on" floatWaitsToLand
        , testCase "a waiting float lands with only the float's record, after the connect and the tiled landing" waitingFloatRecords
        , testCase "a state the WM cannot read leaves the model the snapshot built, with a warning" unreadableRebuilds
        , testCase "a tag's layout moves by its name to its place in the new list" layoutsByName
        , testCase "the output the state focused keeps the focus over one that connected during the restart" focusKept
        , -- The runtime test reads from a socket that another thread writes.
          localOption (mkTimeout 10_000_000) $
            testCase "the next WM, handed the state, lays the windows out as the WM before did" handedOn
        , localOption (mkTimeout 10_000_000) $
            testCase "the next WM, handed the state and 50 windows that opened during the restart, keeps the order of the others" handedOnUnderLoad
        ]

-- | The names of 'testLayouts', which generated models step through.
names :: [NonEmpty LayoutName]
names = map layoutNames (NonEmpty.toList testLayouts)

{- | What the next WM builds from the compositor's snapshot of @model@, with
the same config: the outputs with their rectangles and their tags, then
each window in the order of the ids, as the compositor sends them, under
the default arrival and landing.
-}
snapshotOf :: Model -> Model
snapshotOf model = foldl opening outputsOnly (windowIds model)
  where
    outputsOnly = foldl connect emptyModel (outputIds model)
    connect built o = case (rectOf o model, NonEmpty.nonEmpty [tagName t | t <- tagIds model, tagOutput t == o]) of
        (Just rect, Just tagNames) -> unlogged (connectOutput defaultConnection tagNames o rect built)
        _ -> built
    opening built w = maybe built (\props -> fromRight built (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w props built))) (propsOf w model)

-- | The model restored from its own saved state onto @snapshot@.
restoredOnto :: Model -> Model -> Model
restoredOnto snapshot model = unlogged $ restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names model))) snapshot

-- | Whether a window is placed on an output that is connected.
home :: Model -> WindowId -> Bool
home model w = maybe False (all ((`elem` outputIds model) . tagOutput)) (tagsOf w model)

-- | What a restored model must give back on the connected outputs.
kept :: Model -> ([(TagId, Maybe [WindowId], Maybe WindowId, Natural, Tiling)], [(OutputId, [TagId], Maybe TagId)], Maybe OutputId)
kept model =
    ( [(t, windowsOn t model, focusOn t model, layoutPlaceOn t model, tilingOn defaultTiling t model) | t <- tagIds model, tagOutput t `elem` outputIds model]
    , [(o, viewedOn o model, pointedOn o model) | o <- outputIds model]
    , focusedOutput model
    )

roundTrip :: Property
roundTrip = property $ do
    model <- forAll genModel
    -- A window on a tag of an output that never connected is one the next property covers.
    let everyHome = all (home model) (windowIds model)
    cover 30 "every window is placed on a connected output" everyHome
    when everyHome $ do
        let back = restoredOnto (snapshotOf model) model
        observe back === observe model
        kept back === kept model
        floatsOf back === floatsOf model

othersLand :: Property
othersLand = property $ do
    model <- forAll genModel
    let back = restoredOnto (snapshotOf model) model
        placed = filter (home model) (windowIds model)
        ofPlaced = fmap (filter (`elem` placed))
    cover 5 "a window is not placed on a connected output" (not (all (home model) (windowIds model)))
    windowIds back === windowIds model
    for_ placed $ \w -> tagsOf w back === tagsOf w model
    for_ [t | t <- tagIds model, tagOutput t `elem` outputIds model] $ \t -> ofPlaced (windowsOn t back) === ofPlaced (windowsOn t model)

{- | Under load: with 50 windows that opened during the restart in the
snapshot, every window from before keeps its tags and its place in each
tag's order among the windows from before.
-}
crowdedRoundTrip :: Property
crowdedRoundTrip = property $ do
    model <- forAll genModel
    let everyHome = all (home model) (windowIds model)
        tagsShown = [t | t <- tagIds model, tagOutput t `elem` outputIds model]
    cover 30 "every window is placed on a connected output" everyHome
    cover 10 "a window from before is on two tags" (any (\w -> maybe False ((> 1) . length) (tagsOf w model)) (windowIds model))
    when everyHome $ do
        let fresh = take 50 [w | n <- [1 ..], let w = window n, w `notElem` windowIds model]
            crowded = foldl (\built w -> fromRight built (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w (plainProps "new") built))) (snapshotOf model) fresh
            back = restoredOnto crowded model
            before = filter (`elem` windowIds model)
        length (windowIds back) === length (windowIds model) + 50
        for_ (windowIds model) $ \w -> tagsOf w back === tagsOf w model
        for_ (windowIds model) $ \w -> floatPlaceOf w back === floatPlaceOf w model
        for_ tagsShown $ \t -> fmap before (windowsOn t back) === windowsOn t model

-- | Where each window floats, if it floats.
floatsOf :: Model -> [(WindowId, Maybe FloatPlace)]
floatsOf model = [(w, floatPlaceOf w model) | w <- windowIds model]

-- | Windows 3, 1 and 2 opened in that order on @term@, each the master as it opened.
openedOutOfOrder :: Model
openedOutOfOrder = valid (foldM (\built n -> unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window n) (plainProps "w") built)) (unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)) [3, 1, 2])

underLoad :: Assertion
underLoad = do
    let before = openedOutOfOrder
    windowsOn termTag before @?= Just [window 2, window 1, window 3]
    -- The snapshot holds 50 windows more, opened while no WM ran.
    let crowded = valid (foldM (\built n -> unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window n) (plainProps "new") built)) (snapshotOf before) [100 .. 149])
        back = restoredOnto crowded before
        three = [window 1, window 2, window 3]
    -- Positive control: the snapshot alone orders the three by their ids.
    fmap (filter (`elem` three)) (windowsOn termTag crowded) @?= Just [window 3, window 2, window 1]
    fmap (filter (`elem` three)) (windowsOn termTag back) @?= Just [window 2, window 1, window 3]
    assertLength "the windows after the restore" 53 (windowIds back)

refused :: Assertion
refused = do
    -- In CBOR, an array of one value, 4: a state whose version is 4.
    assertLeft "a state of version 4" (readSaved (ByteString.pack [0x81, 0x04])) >>= (@?= UnknownVersion 4)
    -- One with more values after its version, as a real later state has, is of that version too.
    assertLeft "a longer state of version 4" (readSaved (ByteString.pack [0x83, 0x04, 0x00, 0x00])) >>= (@?= UnknownVersion 4)
    assertLeft "bytes that are no state" (readSaved "not a state") >>= assertMatch_ "an unreadable state" unreadable
    let whole = saveModel names base
    assertLeft "a state cut short" (readSaved (ByteString.take (ByteString.length whole - 1) whole)) >>= assertMatch_ "an unreadable state" unreadable
    -- Positive control: the whole state reads.
    assertRight_ "the whole state" (readSaved whole)

{- | The state that the WM of version 1 saved for the fixed model after it
viewed @www@ and then showed @term@ beside it, in CBOR: @www@ has rank 0
and @term@ rank 1, so @www@ is shown first though @term@ comes first by
name. The parts before and after the outputs are the same in version 2.
-}
beforeOutputs, versionOneOutputs, afterOutputs :: String
beforeOutputs = "8182018301646c6566748183647465726d00008282646c656674647465726d82646c65667463777777"
versionOneOutputs = "8183646c656674008282647465726d01826377777700"
afterOutputs = "80828282646c656674647465726d028282646c656674637777770183816474616c6c816b6d6972726f722074616c6c816466756c6c"

-- | The same state in version 2, pointing at the tag of this name, written in CBOR.
versionTwo :: String -> ByteString.ByteString
versionTwo pointedHex = unhex ("8702" <> beforeOutputs <> "8184646c656674008282647465726d01826377777700" <> pointedHex <> afterOutputs)

pointedVersions :: Assertion
pointedVersions = do
    let snapshot = snapshotOf base
        restoring bytes = unlogged <$> (restoreSaved defaultArrival landFirstViewed byShownOrder names <$> readSaved bytes <*> pure snapshot)
    one <- assertRight "the state of version 1" (restoring (unhex ("8701" <> beforeOutputs <> versionOneOutputs <> afterOutputs)))
    viewedOn left one @?= [wwwTag, termTag]
    pointedOn left one @?= Just wwwTag
    -- In CBOR, "term" is 647465726d and "ghost" 6567686f7374.
    two <- assertRight "the state of version 2 that points at term" (restoring (versionTwo "647465726d"))
    viewedOn left two @?= [wwwTag, termTag]
    pointedOn left two @?= Just termTag
    assertLeft "a state of version 2 that points at a tag the output does not show" (readSaved (versionTwo "6567686f7374")) >>= assertMatch_ "an unreadable state" unreadable

{- | The state that the WM of version 3 saves for the state of 'versionTwo'
that points at @term@, with window 1 floating with its middle a twelfth
of the way across its output and a ninth of the way down, 300 wide and
200 high, raised at 0, in CBOR. A placed window holds a
fourth value in version 3: none or one float.
-}
versionThreeFloating :: ByteString.ByteString
versionThreeFloating = versionThreeWidth "19012c"

-- | The state of 'versionThreeFloating' with the float's width written as this CBOR value.
versionThreeWidth :: String -> ByteString.ByteString
versionThreeWidth = versionThreeFloat "82010c"

{- | The state of 'versionThreeFloating' with the part of the way across
its output that the float's middle lies at, and its width, written as
these CBOR values.
-}
versionThreeFloat :: String -> String -> ByteString.ByteString
versionThreeFloat acrossHex widthHex = unhex ("8703" <> "8182018401646c6566748183647465726d0000" <> "8185" <> acrossHex <> "820109" <> widthHex <> "18c800" <> "8282646c656674647465726d82646c65667463777777" <> "8184646c656674008282647465726d01826377777700" <> "647465726d" <> afterOutputs)

floatVersions :: Assertion
floatVersions = do
    let snapshot = snapshotOf base
        restoring bytes = unlogged <$> (restoreSaved defaultArrival landFirstViewed byShownOrder names <$> readSaved bytes <*> pure snapshot)
    two <- assertRight "the state of version 2 that points at term" (restoring (versionTwo "647465726d"))
    layerOf (window 1) two @?= Just TiledLayer
    three <- assertRight "the state of version 3 with window 1 floating" (restoring versionThreeFloating)
    floatPlaceOf (window 1) three @?= Just FloatPlace{floatRect = FloatRect{floatCenter = Fractions{fractionAcross = 1 % 12, fractionDown = 1 % 9}, floatWidth = 300, floatHeight = 200}, floatRaisedAt = 0}
    windowsOn termTag three @?= Just [window 1]
    -- The encoding of version 3 is pinned: the restored model saves the same bytes.
    saveModel names three @?= versionThreeFloating

-- | A state that cannot be read.
unreadable :: Matching SavedError ()
unreadable = matching "Unreadable" $ \case
    Unreadable _ -> Just ()
    _ -> Nothing

unreadableRebuilds :: Assertion
unreadableRebuilds = do
    let snapshot = [Event (Time 5) (OutputConnected left screen), Event (Time 5) (WindowOpened (window 1) (plainProps "w"))]
        ranWith extra = runLogW (Filter (Through Warn) []) (run defaultConfig emptyModel (snapshot <> extra))
        ((rebuilt, _), records) = ranWith [Event (Time 5) (StateRestored "not a state")]
        ((plain, _), quiet) = ranWith []
    observe rebuilt @?= observe plain
    quiet @?= []
    map (\r -> (recordLevel r, targetText (recordTarget r))) records @?= [(Warn, "wm.core")]

layoutsByName :: Assertion
layoutsByName = do
    let layouts = tall :| [mirror tall, full]
        oldNames = map layoutNames (NonEmpty.toList layouts)
        onFull = valid (stepTagLayout stepWrapping Backward layouts termTag base)
        moved newList = layoutPlaceOn termTag (unlogged $ restoreSaved defaultArrival landFirstViewed byShownOrder (map layoutNames newList) (valid (readSaved (saveModel oldNames onFull))) (snapshotOf onFull))
    layoutPlaceOn termTag onFull @?= 2
    -- The same list keeps the place.
    moved [tall, mirror tall, full] @?= 2
    -- A list in another order moves it to its name's place.
    moved [full, tall] @?= 0
    moved [tall, full] @?= 1
    -- A list without the name gives the first layout.
    moved [tall, mirror tall] @?= 0
    -- A name twice keeps its place where the name there is the same.
    let twice = tall :| [full, full]
        onSecondFull = valid (stepTagLayout stepWrapping Backward twice termTag base)
    layoutPlaceOn termTag onSecondFull @?= 2
    layoutPlaceOn termTag (unlogged $ restoreSaved defaultArrival landFirstViewed byShownOrder (map layoutNames (NonEmpty.toList twice)) (valid (readSaved (saveModel (map layoutNames (NonEmpty.toList twice)) onSecondFull))) (snapshotOf onSecondFull)) @?= 2

focusKept :: Assertion
focusKept = do
    let before = unlogged (connectOutput defaultConnection (term :| []) left screen emptyModel)
        -- The snapshot connects the new output first, so it would have the focus.
        snapshot = unlogged (connectOutput defaultConnection (term :| []) left screen (unlogged (connectOutput defaultConnection (term :| []) right (Rect 1920 0 1920 1080) emptyModel)))
    focusedOutput snapshot @?= Just right
    focusedOutput (restoredOnto snapshot before) @?= Just left

{- | The commands the first WM answers its third cycle with, after windows
3, 1 and 2 open in that order, and the state it saved.
-}
firstWm :: (HasCallStack) => IO ([S.Command], ByteString.ByteString)
firstWm = do
    first <- withFakeCompositor defaultConfig $ \fake -> do
        _ <- assertRight "the first cycle" =<< manageCycle fake [connected, opened 3]
        _ <- assertRight "the second cycle" =<< manageCycle fake [opened 1]
        laidOut <- assertRight "the third cycle" =<< manageCycle fake [opened 2]
        state <- assertJust "the state the first WM saved" =<< wmSavedState fake
        pure (laidOut, state)
    pure (servedResult first)

-- | The first cycle of a WM handed @state@, if any, and @snapshot@.
nextWm :: (HasCallStack) => Maybe ByteString.ByteString -> [S.Event] -> IO [S.Command]
nextWm state snapshot = servedResult <$> withFakeCompositor defaultConfig (\fake -> assertRight "the next WM's first cycle" =<< manageCycleHanding fake state snapshot)

handedOn :: Assertion
handedOn = do
    (laidOut, state) <- firstWm
    -- The compositor's snapshot lists the windows by their ids.
    let snapshot = [connected, opened 1, opened 2, opened 3]
    second <- nextWm (Just state) snapshot
    second @?= laidOut
    -- Positive control: the snapshot alone lays the windows out otherwise.
    alone <- nextWm Nothing snapshot
    assertBool "the layout without the state differs" (alone /= laidOut)

{- | Under load: 50 windows open while the WM restarts, so the next WM's
first cycle names them beside the three from before. The next WM places
all 53, and the three keep the order the first WM gave them.
-}
handedOnUnderLoad :: Assertion
handedOnUnderLoad = do
    (laidOut, state) <- firstWm
    let snapshot = connected : map opened ([1, 2, 3] <> [100 .. 149])
    second <- nextWm (Just state) snapshot
    assertLength "the windows the next WM places" 53 (placed second)
    three second @?= three laidOut
    -- Positive control: the snapshot alone orders the three otherwise.
    alone <- nextWm Nothing snapshot
    assertBool "the order of the three without the state differs" (three alone /= three laidOut)
  where
    placed answer = [W.setGeometryWindow geometry | S.CommandSetGeometry geometry <- answer]
    three = filter (`elem` [1, 2, 3]) . placed

floatSizeBounds :: Assertion
floatSizeBounds = do
    -- In CBOR, 1b and eight bytes is a number of 64 bits: the largest Int, and one above it.
    widest <- assertRight "the state with the largest width an Int holds" (readSaved (versionThreeWidth "1b7fffffffffffffff"))
    fmap (floatWidth . floatRect) (floatPlaceOf (window 1) (unlogged $ restoreSaved defaultArrival landFirstViewed byShownOrder names widest (snapshotOf base))) @?= Just maxBound
    assertLeft "the state with a width one above the largest Int" (readSaved (versionThreeWidth "1b8000000000000000")) >>= assertMatch_ "an unreadable state" unreadable
    -- In CBOR, 820101 is the part 1 / 1, 820302 is 3 / 2 and 822002 is -1 / 2: a part of an output is from 0 to 1.
    assertRight_ "the state whose float's middle lies at the output's far edge" (readSaved (versionThreeFloat "820101" "19012c"))
    assertLeft "the state whose float's middle lies past the output's far edge" (readSaved (versionThreeFloat "820302" "19012c")) >>= assertMatch_ "an unreadable state" unreadable
    assertLeft "the state whose float's middle lies before the output's near edge" (readSaved (versionThreeFloat "822002" "19012c")) >>= assertMatch_ "an unreadable state" unreadable

{- | Where window 2 floats in 'floatingOnRight': its middle three quarters
across its output and a third down, and 300 by 200.
-}
rightFloat :: FloatRect
rightFloat = FloatRect{floatCenter = Fractions{fractionAcross = 3 % 4, fractionDown = 1 % 3}, floatWidth = 300, floatHeight = 200}

-- | The fixed model with a right output beside it, and window 2 on that output's @term@, floating at 'rightFloat'.
floatingOnRight :: Model
floatingOnRight = valid (unlogged (floatWindow byShownOrder rightFloat (window 2) withRight))
  where
    withRight = valid (insertWindow defaultArrival (window 2) (plainProps "two") (TagId right term) (unlogged (connectOutput defaultConnection (term :| [www]) right (Rect 1920 0 800 600) base)))

floatLandsElsewhere :: Assertion
floatLandsElsewhere = do
    let
        -- The right output is gone after the restart: the snapshot holds the left output and both windows.
        snapshot = foldl (\m w -> maybe m (\props -> valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w props m))) (propsOf w floatingOnRight)) (unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)) [window 1, window 2]
        restoringOnto = restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names floatingOnRight)))
    tagsOf (window 2) (unlogged (restoringOnto snapshot)) @?= Just (termTag :| [])
    -- The output's record, window 1's return, then window 2 lands again and floats there.
    fmap floatRect (floatPlaceOf (window 2) (unlogged (restoringOnto snapshot))) @?= Just rightFloat
    debugFacts (restoringOnto snapshot) @?= [(Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])]
    map recordMessage (snd (runLogW (Filter (Through Debug) []) (restoringOnto snapshot))) @?= ["an output shows its tag from before the restart", "a window returns to its place from before the restart", "a window lands again after the restart", "a floating window whose output is gone lands on another output and keeps its middle at the same part of it"]
    -- Positive control: a float whose output is still connected comes back
    -- where it was, with only the outputs' and the returns' records, and no float's.
    fmap floatRect (floatPlaceOf (window 2) (unlogged (restoringOnto (snapshotOf floatingOnRight)))) @?= Just rightFloat
    debugFacts (restoringOnto (snapshotOf floatingOnRight)) @?= [(Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "term")]), (Debug, "wm.core", [Field "output" (TextValue "right"), Field "tag" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "right"), Field "tags" (TextValue "term")])]

{- | A window moved to tag @2@ before the restart: the snapshot lands it
on tag @1@, and the restore puts it back on @2@. The records keep the
snapshot's landing, then say where the restore put it.
-}
restartRecords :: Assertion
restartRecords = do
    let dp = outputNamed "DP-1"
        two = TagId dp (tagNamed "2")
        before = valid (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder two (window 1) (fst (updateUnlogged defaultConfig (Event (Time 5) (WindowOpened (window 1) (plainProps "one"))) (fst (updateUnlogged defaultConfig (Event (Time 5) (OutputConnected dp (Rect 0 0 1920 1080))) emptyModel))))))
        ((after, _), records) = runLogW (Filter (Through Debug) []) (run defaultConfig emptyModel [Event (Time 5) (OutputConnected dp (Rect 0 0 1920 1080)), Event (Time 5) (WindowOpened (window 1) (plainProps "one")), Event (Time 5) (StateRestored (savedState defaultConfig before))])
    tagsOf (window 1) after @?= Just (two :| [])
    map recordFacts records @?= [(Debug, "wm.core", [Field "output" (TextValue "DP-1"), Field "tag" (TextValue "1")]), (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "DP-1"), Field "tags" (TextValue "1")]), (Debug, "wm.core", [Field "output" (TextValue "DP-1"), Field "tag" (TextValue "1")]), (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "DP-1"), Field "tags" (TextValue "2")])]
    map recordMessage records @?= ["an output connects and shows its first tag", "a new window lands on an output", "an output shows its tag from before the restart", "a window returns to its place from before the restart"]
    -- The last record about window 1 names the tag it returns to.
    last [fields | (_, _, fields) <- map recordFacts records, Field "window" (WindowValue (window 1)) `elem` fields] @?= [Field "window" (WindowValue (window 1)), Field "output" (TextValue "DP-1"), Field "tags" (TextValue "2")]

{- | A window on tags @1@ and @2@ before the restart returns to both,
and its return record names both, in the order of their names.
-}
restartReturnsSeveralTags :: Assertion
restartReturnsSeveralTags = do
    let dp = outputNamed "DP-1"
        two = TagId dp (tagNamed "2")
        beforeOpened = fst (updateUnlogged defaultConfig (Event (Time 5) (WindowOpened (window 1) (plainProps "one"))) (fst (updateUnlogged defaultConfig (Event (Time 5) (OutputConnected dp (Rect 0 0 1920 1080))) emptyModel)))
        before = valid (unlogged (toggleTag defaultArrival focusNeighbor byShownOrder two (window 1) beforeOpened))
        ((after, _), records) = runLogW (Filter (Through Debug) []) (run defaultConfig emptyModel [Event (Time 5) (OutputConnected dp (Rect 0 0 1920 1080)), Event (Time 5) (WindowOpened (window 1) (plainProps "one")), Event (Time 5) (StateRestored (savedState defaultConfig before))])
    tagsOf (window 1) after @?= Just (TagId dp (tagNamed "1") :| [two])
    last [fields | (_, _, fields) <- map recordFacts records, Field "window" (WindowValue (window 1)) `elem` fields] @?= [Field "window" (WindowValue (window 1)), Field "output" (TextValue "DP-1"), Field "tags" (TextValue "1, 2")]

{- | A window whose output is gone after a restart waits again, and its
record says it waits again, not that it is a new window. Window 99
opened while no WM ran, so the saved state does not hold it, and its
record says it is new.
-}
waitsAgainAfterRestart :: Assertion
waitsAgainAfterRestart = do
    let openingOne = maybe emptyModel (\props -> valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 1) props emptyModel))) (propsOf (window 1) base)
        noOutput = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 99) (plainProps "new") openingOne))
        restoring = restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names base))) noOutput
    waitingWindows (unlogged restoring) @?= [window 1, window 99]
    map recordFacts (snd (runLogW (Filter (Through Debug) []) restoring)) @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 1))]), (Debug, "wm.core", [Field "window" (WindowValue (window 99))])]
    map recordMessage (snd (runLogW (Filter (Through Debug) []) restoring)) @?= ["a window waits again after the restart", "a new window waits for an output"]

{- | Window 2 was on the right output before the restart, so the restore
lands it again on the left. Window 99 opened while no WM ran, so the
saved state does not hold it, and the restore lands it as a new window.
-}
landsAsNewAfterRestart :: Assertion
landsAsNewAfterRestart = do
    let held = valid (insertWindow defaultArrival (window 2) (plainProps "two") (TagId right term) (unlogged (connectOutput defaultConnection (term :| [www]) right (Rect 1920 0 800 600) base)))
        snapshot = valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder (window 99) (plainProps "new") (foldl (\m w -> maybe m (\props -> valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w props m))) (propsOf w held)) (unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)) [window 1, window 2])))
        restoring = restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names held))) snapshot
    tagsOf (window 2) (unlogged restoring) @?= Just (termTag :| [])
    tagsOf (window 99) (unlogged restoring) @?= Just (termTag :| [])
    map recordFacts (snd (runLogW (Filter (Through Debug) []) restoring)) @?= [(Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")]), (Debug, "wm.core", [Field "window" (WindowValue (window 99)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])]
    map recordMessage (snd (runLogW (Filter (Through Debug) []) restoring)) @?= ["an output shows its tag from before the restart", "a window returns to its place from before the restart", "a window lands again after the restart", "a new window lands on an output"]

{- | Window 2 floats on the right output, and no output is connected after
two restarts in a row, so both windows wait. Window 2 floats on the
output that connects then, its middle at the same part of it, with one
debug record, as a float moved there does.
-}

{- | The model whose windows wait after two restarts in a row: window 2
as a float, window 1 tiled.
-}
waitingFloats :: Model
waitingFloats = restart (restart floatingOnRight)
  where
    noOutput = foldl (\m w -> maybe m (\props -> valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w props m))) (propsOf w floatingOnRight)) emptyModel [window 1, window 2]
    restart from = unlogged (restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names from))) noOutput)

-- | The output connecting onto 'waitingFloats'.
connectingWaiting :: LogW (Model, [Effect])
connectingWaiting = update defaultConfig{configLayouts = testLayouts, configTags = term :| [www]} (Event (Time 1) (OutputConnected left screen)) waitingFloats

floatWaitsToLand :: Assertion
floatWaitsToLand = do
    let waiting = waitingFloats
        connecting = connectingWaiting
        landed = fst (unlogged connecting)
        aboutTwo = [facts | facts@(_, _, fields) <- map recordFacts (snd (runLogW (Filter (Through Debug) []) connecting)), Field "window" (WindowValue (window 2)) `elem` fields]
    waitingWindows waiting @?= [window 1, window 2]
    tagsOf (window 2) landed @?= Just (termTag :| [])
    fmap floatRect (floatPlaceOf (window 2) landed) @?= Just rightFloat
    aboutTwo @?= [(Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])]
    -- It may land on the output it floated on, so its record says it waited, not that its output is gone.
    [recordMessage r | r <- snd (runLogW (Filter (Through Debug) []) connecting), Field "window" (WindowValue (window 2)) `elem` recordFields r] @?= ["a floating window that waited for an output lands on one and keeps its middle at the same part of it"]
    -- Positive control: window 1, which never floated, lands tiled.
    layerOf (window 1) landed @?= Just TiledLayer
    -- A restart whose snapshot holds an output lands the waiting float there, with the same record.
    let snapshot = foldl (\m w -> maybe m (\props -> valid (unlogged (openWindow defaultArrival landFirstViewed byShownOrder w props m))) (propsOf w floatingOnRight)) (unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel)) [window 1, window 2]
        ontoOutput = restoreSaved defaultArrival landFirstViewed byShownOrder names (valid (readSaved (saveModel names waiting))) snapshot
    fmap floatRect (floatPlaceOf (window 2) (unlogged ontoOutput)) @?= Just rightFloat
    [recordMessage r | r <- snd (runLogW (Filter (Through Debug) []) ontoOutput), Field "window" (WindowValue (window 2)) `elem` recordFields r] @?= ["a window lands again after the restart", "a floating window that waited for an output lands on one and keeps its middle at the same part of it"]
    -- A move to a tag of a connected output places it too, and it floats there.
    fmap (fmap floatRect . floatPlaceOf (window 2)) (unlogged (moveToTag defaultArrival focusNeighbor byShownOrder termTag (window 2) (unlogged (connectOutput defaultConnection (term :| [www]) left screen waiting)))) @?= Right (Just rightFloat)

{- | The full record list of the output connecting onto 'floatWaitsToLand''s
waiting model: the connect record first, then the tiled window's landing,
then only 'floatLanded''s record for the waiting float.
-}
waitingFloatRecords :: Assertion
waitingFloatRecords = do
    map recordFacts (snd (runLogW (Filter (Through Debug) []) connectingWaiting))
        @?= [ (Debug, "wm.core", [Field "output" (TextValue "left"), Field "tag" (TextValue "term")])
            , (Debug, "wm.core", [Field "window" (WindowValue (window 1)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])
            , (Debug, "wm.core", [Field "window" (WindowValue (window 2)), Field "output" (TextValue "left"), Field "tags" (TextValue "term")])
            ]
