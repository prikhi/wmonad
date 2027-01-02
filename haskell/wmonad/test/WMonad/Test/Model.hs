{-# LANGUAGE OverloadedStrings #-}

{- | Test support for the model that more than one test module shares: a
generator of models built by the model's own operations, a small fixed
model, and what tests compare of a model.
-}
module WMonad.Test.Model (
    -- * Fixed values
    term,
    www,
    ghost,
    termTag,
    wwwTag,
    ghostTag,
    screen,
    base,
    baseShowingWww,
    twoEmptyOutputs,
    spec,
    buildThree,
    buildThreeShowingWww,
    buildTwoOutputs,
    accepted,
    withBordersPick,

    -- * Generated models
    Op (..),
    testLayouts,
    genOp,
    genOpOn,
    applyOp,
    genModel,
    genTwoShown,
    genNames,
    genTagId,
    genArrival,
    genLibraryArrival,
    placeAfterFirst,
    genDeparture,
    genMove,
    tradeFarthest,
    twoPlaces,
    moveFocused,
    genLanding,
    genViewOrder,
    byTagName,
    hidingIn,
    testHiding,
    genConnection,
    startOnLast,
    landLastViewed,
    focusMaster,

    -- * Comparing
    observe,
    pointing,
    staysOpen,
) where

import Data.Either (fromRight)
import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import Data.Ord (comparing)
import GHC.Stack (HasCallStack)
import Hedgehog (Gen)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (Matching, assertRight, matching)
import WMonad.Core (Config (configBorders, configLayouts, configViewOrder), defaultConfig, hidingOf)
import WMonad.Core.ChoiceName
import WMonad.Core.Layout
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Core.Stacking (FloatRect)
import WMonad.Test

-- | Three tag names. The fixed model has the first two, and no model has @ghost@ until a test makes it.
term, www, ghost :: TagName
term = tagNamed "term"
www = tagNamed "www"
ghost = tagNamed "ghost"

-- | The three names as tags of the left output.
termTag, wwwTag, ghostTag :: TagId
termTag = TagId left term
wwwTag = TagId left www
ghostTag = TagId left ghost

-- | The rectangle of the fixed model's output.
screen :: Rect
screen = Rect 0 0 1920 1080

-- | One output with two tags, showing the first, and window 1 on it.
base :: Model
base =
    valid $
        insertWindow defaultArrival (window 1) (plainProps "one") termTag (unlogged (connectOutput defaultConnection (term :| [www]) left screen emptyModel))

-- | The fixed model with @www@ shown beside @term@, which its output still points at.
baseShowingWww :: Model
baseShowingWww = valid (viewToggle testHiding wwwTag base)

{- | Two outputs with no windows, each with @term@ and @www@ and showing
@term@: the left one at the origin, focused, and the right one beside it.
-}
twoEmptyOutputs :: Model
twoEmptyOutputs = unlogged (connectOutput defaultConnection spec right (Rect 1920 0 1920 1080) (unlogged (connectOutput defaultConnection spec left screen emptyModel)))

-- | The fixed model's tag names, in the config's order.
spec :: NonEmpty TagName
spec = term :| [www]

-- | What an operation gave, or nothing if it was refused.
accepted :: Either e a -> Maybe a
accepted = either (const Nothing) Just

{- | The default config with its borders pick replaced by @pick@, under
the default borders' name.
-}
withBordersPick :: (Framing -> Bool) -> Config
withBordersPick pick = defaultConfig{configBorders = borders (bordersName (configBorders defaultConfig)) pick}

-- | The fixed model with window 2 on @www@, and window 3 above window 1 on @term@.
buildThree :: (HasCallStack) => IO Model
buildThree = do
    withTwo <- assertRight "the fixed model after window 2 opens on www" (insertWindow defaultArrival (window 2) (plainProps "two") wwwTag base)
    assertRight "the fixed model after window 3 opens on term" (insertWindow defaultArrival (window 3) (plainProps "three") termTag withTwo)

-- | The model of @buildThree@ with @www@ shown beside @term@, which its output still points at.
buildThreeShowingWww :: (HasCallStack) => IO Model
buildThreeShowingWww = buildThree >>= assertRight "the model that shows www beside term" . viewToggle testHiding wwwTag

-- | The fixed model with a second output that has the same tags.
buildTwoOutputs :: (HasCallStack) => IO Model
buildTwoOutputs = unlogged . connectOutput defaultConnection spec right screen <$> buildThree

-- | One operation of the model, as a value that a failing property can show.
type Op :: Type
data Op
    = Connect Connection (NonEmpty TagName) OutputId Rect
    | Open Arrival WindowId WindowProps TagId
    | OpenLanded Arrival Landing ViewOrder WindowId WindowProps
    | Close Departure ViewOrder WindowId
    | FocusOutput OutputId
    | FocusWindow TagId WindowId
    | View TagId
    | ViewToggle ViewOrder TagId
    | FocusShown ViewOrder WindowId
    | StepShown ViewOrder Direction OutputId
    | MoveToTag Arrival Departure TagId WindowId
    | MoveFocused Direction Move TagId
    | ToggleTag Arrival Departure TagId WindowId
    | CloseHere Departure TagId WindowId
    | StepLayout Direction TagId
    | ResizeMaster Rational TagId
    | AddMasters Int TagId
    | Float ViewOrder FloatRect WindowId
    | Sink WindowId
    | RaiseFloat WindowId
    deriving stock (Show)

-- | An operation on one of a few windows, tags and outputs, so that operations often meet.
genOp :: Gen Op
genOp =
    Gen.frequency
        [ (2, Connect <$> genConnection <*> genNames <*> genOutputId <*> genRect)
        , (6, Open <$> genArrival <*> genWindowId <*> genProps <*> genTagId)
        , (3, OpenLanded <$> genArrival <*> genLanding <*> genViewOrder <*> genWindowId <*> genProps)
        , (2, Close <$> genDeparture <*> genViewOrder <*> genWindowId)
        , (1, FocusOutput <$> genOutputId)
        , (1, FocusWindow <$> genTagId <*> genWindowId)
        , (2, View <$> genTagId)
        , (2, ViewToggle <$> genViewOrder <*> genTagId)
        , (1, FocusShown <$> genViewOrder <*> genWindowId)
        , (1, StepShown <$> genViewOrder <*> Gen.enumBounded <*> genOutputId)
        , (2, MoveToTag <$> genArrival <*> genDeparture <*> genTagId <*> genWindowId)
        , (1, MoveFocused <$> Gen.enumBounded <*> genMove <*> genTagId)
        , (6, ToggleTag <$> genArrival <*> genDeparture <*> genTagId <*> genWindowId)
        , (2, CloseHere <$> genDeparture <*> genTagId <*> genWindowId)
        , (1, StepLayout <$> Gen.enumBounded <*> genTagId)
        , (1, ResizeMaster <$> Gen.element [-0.1, 0.1] <*> genTagId)
        , (1, AddMasters <$> Gen.element [-1, 1] <*> genTagId)
        , (2, Float <$> genViewOrder <*> genFloatRect <*> genWindowId)
        , (1, Sink <$> genWindowId)
        , (1, RaiseFloat <$> genWindowId)
        ]

-- | Any place in a tag's order, with or without the focus.
genArrival :: Gen Arrival
genArrival = Arrival <$> Gen.element [atMaster, aboveFocus, belowFocus, atEnd, placeAfterFirst] <*> Gen.bool

-- | One of the library's arrivals, with or without the focus.
genLibraryArrival :: Gen Arrival
genLibraryArrival = Arrival <$> Gen.element [atMaster, aboveFocus, belowFocus, atEnd] <*> Gen.bool

-- | A place a config could write: just after the tag's first window.
placeAfterFirst :: Place
placeAfterFirst = place (valid (mkChoiceName "after first")) (\arriving -> listToMaybe (drop 1 (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving)))

{- | One of the library's departures, or one a config could write: the
master, the first staying window in the tag's order.
-}
genDeparture :: Gen Departure
genDeparture = Gen.element [focusNeighbor, focusRecent, focusMaster]

{- | One of the library's landings, or one a config could write: the last
viewed tag.
-}
genLanding :: Gen Landing
genLanding = Gen.element [landPointed, landFirstViewed, landAllViewed, landLastViewed]

-- | Either output start, with or without the focus.
genConnection :: Gen Connection
genConnection = Connection <$> Gen.element [startOnFirst, startOnLast] <*> Gen.bool

-- | An output start a config could write: the config's last tag.
startOnLast :: OutputStart
startOnLast = outputStart (valid (mkChoiceName "last")) (NonEmpty.last . newOutputTags)

-- | A landing a config could write: the tag the focused output shows last.
landLastViewed :: Landing
landLastViewed = landing (valid (mkChoiceName "last viewed")) (pure . NonEmpty.last . newWindowViewed)

-- | A departure a config could write: the first staying window in the tag's order.
focusMaster :: Departure
focusMaster = departure (valid (mkChoiceName "master")) (\leaving -> NonEmpty.head (NonEmpty.prependList (leavingBefore leaving <> leavingAfter leaving) (leavingRecent leaving)))

-- | One of the library's moves, or one a config could write.
genMove :: Gen Move
genMove = Gen.element [pushing, swapping, stopping, tradeFarthest, twoPlaces]

{- | A move a config could write: trade places with the window farthest
from the focus in the move's direction, wrapping around.
-}
tradeFarthest :: Move
tradeFarthest = move (valid (mkChoiceName "trade farthest")) (\steps -> maybe Stay TradeWith (listToMaybe (reverse (stepsAhead steps <> stepsAround steps))))

{- | A move a config could write: land just past the second window ahead,
two places along, when the tag has three or more windows ahead of the
focus in the move's direction; else stay.
-}
twoPlaces :: Move
twoPlaces = move (valid (mkChoiceName "two places")) (maybe Stay LandBefore . listToMaybe . drop 2 . stepsAhead)

-- | 'moveDown' or 'moveUp', as the direction says.
moveFocused :: Direction -> Move -> TagId -> Model -> Either MoveFocusedError Model
moveFocused = \case
    Forward -> moveDown
    Backward -> moveUp

-- | A tag of one of the generated outputs and names.
genTagId :: Gen TagId
genTagId = TagId <$> genOutputId <*> genTagName

{- | Apply an operation. One that the model refuses changes nothing. A
window that closes on its last tag is removed, as it is once the
compositor reports that it closed.
-}
applyOp :: Model -> Op -> Model
applyOp model op = case op of
    Connect connection names output rect -> unlogged (connectOutput connection names output rect model)
    Open arrival w props tag -> fromRight model (insertWindow arrival w props tag model)
    OpenLanded arrival lands order w props -> fromRight model (unlogged (openWindow arrival lands order w props model))
    Close leaving order w -> unlogged (removeWindow leaving order w model)
    FocusOutput output -> fromRight model (focusOutput output model)
    FocusWindow tag w -> fromRight model (focusWindow tag w model)
    View tag -> fromRight model (viewTag tag model)
    ViewToggle order tag -> fromRight model (viewToggle (hidingIn order) tag model)
    FocusShown order w -> fromRight model (focusShown order w model)
    StepShown order direction output -> maybe model (\w -> fromRight model (focusShown order w model)) (windowBesideOn order stepWrapping direction output model)
    MoveToTag arrival leaving tag w -> fromRight model (unlogged $ moveToTag arrival leaving byShownOrder tag w model)
    MoveFocused direction moving tag -> fromRight model (moveFocused direction moving tag model)
    ToggleTag arrival leaving tag w -> fromRight model (unlogged (toggleTag arrival leaving byShownOrder tag w model))
    CloseHere leaving tag w -> case unlogged (closeHere leaving byShownOrder tag w model) of
        Right (StaysOpen after) -> after
        Right ClosesWindow -> unlogged (removeWindow leaving byShownOrder w model)
        Left _ -> model
    StepLayout direction tag -> fromRight model (stepTagLayout stepWrapping direction testLayouts tag model)
    ResizeMaster by tag -> fromRight model (resizeTagMaster stayPut by defaultTiling tag model)
    AddMasters by tag -> fromRight model (addTagMasters countStaysPut by defaultTiling tag model)
    Float order rect w -> fromRight model (unlogged (floatWindow order rect w model))
    Sink w -> fromRight model (unlogged (sinkWindow w model))
    RaiseFloat w -> raiseWindow w model

-- | Either library view order, or one a config could write: by the tag's name.
genViewOrder :: Gen ViewOrder
genViewOrder = Gen.element [byShownOrder, byLastViewed, byTagName]

-- | A view order a config could write: the tags by their names.
byTagName :: ViewOrder
byTagName = viewOrder (valid (mkChoiceName "tag name")) (comparing viewedTagId)

-- | The config of the generated models' view toggles: 'testLayouts', in the given view order.
hidingIn :: ViewOrder -> Hiding
hidingIn order = hidingOf defaultConfig{configLayouts = testLayouts, configViewOrder = order}

-- | What a view toggle needs, from the default config with 'testLayouts'.
testHiding :: Hiding
testHiding = hidingIn byShownOrder

-- | The layout list of the generated models' layout steps: three layouts.
testLayouts :: NonEmpty Layout
testLayouts = tall :| [mirror tall, full]

{- | An operation that mostly names a window the model holds and a tag of
that window's output, so that it is seldom refused. Without it, few
generated windows would ever be on two tags.
-}
genOpOn :: Model -> Gen Op
genOpOn model = case windowIds model of
    [] -> genOp
    known -> Gen.frequency [(2, genOp), (3, Gen.element known >>= onWindow)]
  where
    onWindow w = do
        let own = maybe [] toList (tagsOf w model)
        tag <- Gen.frequency ((1, genTagId) : concat [[(1, pure tag), (3, TagId (tagOutput tag) <$> genTagName)] | tag <- own])
        arrival <- genArrival
        leaving <- genDeparture
        Gen.frequency
            [ (6, pure (ToggleTag arrival leaving tag w))
            , (2, pure (MoveToTag arrival leaving tag w))
            , (1, pure (CloseHere leaving tag w))
            , (1, pure (View tag))
            , (2, ViewToggle <$> genViewOrder <*> pure tag)
            , (2, FocusShown <$> genViewOrder <*> pure w)
            , (1, StepShown <$> genViewOrder <*> Gen.enumBounded <*> pure (tagOutput tag))
            , (1, pure (FocusOutput (tagOutput tag)))
            , (2, pure (FocusWindow tag w))
            , (2, MoveFocused <$> Gen.enumBounded <*> genMove <*> pure tag)
            , (1, pure (StepLayout Forward tag))
            , (1, pure (ResizeMaster 0.1 tag))
            , (2, Float <$> genViewOrder <*> genFloatRect <*> pure w)
            , (1, pure (Sink w))
            , (1, pure (RaiseFloat w))
            ]

{- | A model that up to 60 operations built, each drawn by 'genOpOn'. Most
models start with some outputs connected, because little can be seen of
a model without one.
-}
genModel :: Gen Model
genModel = do
    outputs <- Gen.frequency [(1, pure []), (9, Gen.subsequence (map outputNamed ["left", "right", "portrait"]))]
    start <- foldl applyOp emptyModel <$> traverse (\output -> Connect <$> genConnection <*> genNames <*> pure output <*> genRect) outputs
    Gen.int (Range.linear 0 60) >>= build start
  where
    build :: Model -> Int -> Gen Model
    build model n
        | n <= 0 = pure model
        | otherwise = genOpOn model >>= \op -> build (applyOp model op) (n - 1)

{- | A model that 'genModel' built, and then, most often, an output that
shows a second tag beside the one it points at, with a window there, and
now and then its focused window on both tags. Few generated models show
two tags with windows on each, which the output focus rules are about.
-}
genTwoShown :: Gen Model
genTwoShown = do
    built <- genModel
    extra <-
        Gen.element $
            [] : concat [[joins o other, sharing o other w, sharing o other w] | o <- outputIds built, Just p <- [pointedOn o built], let other = TagId o (if tagName p == ghost then term else ghost), Just w <- [outputFocus byShownOrder o built]]
    pure (foldl applyOp built extra)
  where
    joins o other = [ViewToggle byShownOrder other, Open defaultArrival (window 99) (plainProps "joined") other, FocusOutput o]
    sharing o other w = joins o other <> [ToggleTag defaultArrival focusNeighbor other w]

-- | The tag names of a config: one to four of them.
genNames :: Gen (NonEmpty TagName)
genNames = Gen.nonEmpty (Range.linear 1 4) genTagName

-- | What the tests compare of a model: each tag's windows and each window's tags.
observe :: Model -> ([(TagId, Maybe [WindowId])], [(WindowId, Maybe (NonEmpty TagId))])
observe model =
    ( [(tag, windowsOn tag model) | tag <- tagIds model]
    , [(w, tagsOf w model) | w <- windowIds model]
    )

-- | The left output's pointed tag and its focused window, by the shown order.
pointing :: Model -> (Maybe TagId, Maybe WindowId)
pointing model = (pointedOn left model, outputFocus byShownOrder left model)

-- | The model after a close that left the window open on another tag.
staysOpen :: Matching (Either CloseHereError CloseHere) Model
staysOpen = matching "a window that stays open" $ \case
    Right (StaysOpen after) -> Just after
    _ -> Nothing
