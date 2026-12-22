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

    -- * Generated models
    Op (..),
    genOp,
    genOpOn,
    applyOp,
    genModel,
    genNames,
    genTagId,
    genArrival,

    -- * Comparing
    observe,
) where

import Data.Either (fromRight)
import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Hedgehog (Gen)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import WMonad.Core.Layout
import WMonad.Core.Model
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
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
        insertWindow defaultArrival (window 1) (plainProps "one") termTag (connectOutput (term :| [www]) left screen emptyModel)

-- | One operation of the model, as a value that a failing property can show.
type Op :: Type
data Op
    = Connect (NonEmpty TagName) OutputId Rect
    | Open Arrival WindowId WindowProps TagId
    | Close WindowId
    | FocusOutput OutputId
    | View TagId
    | ViewToggle TagId
    | Move Arrival TagId WindowId
    | ToggleTag Arrival TagId WindowId
    | CloseHere TagId WindowId
    deriving stock (Show)

-- | An operation on one of a few windows, tags and outputs, so that operations often meet.
genOp :: Gen Op
genOp =
    Gen.frequency
        [ (2, Connect <$> genNames <*> genOutputId <*> genRect)
        , (6, Open <$> genArrival <*> genWindowId <*> genProps <*> genTagId)
        , (2, Close <$> genWindowId)
        , (1, FocusOutput <$> genOutputId)
        , (2, View <$> genTagId)
        , (2, ViewToggle <$> genTagId)
        , (2, Move <$> genArrival <*> genTagId <*> genWindowId)
        , (6, ToggleTag <$> genArrival <*> genTagId <*> genWindowId)
        , (2, CloseHere <$> genTagId <*> genWindowId)
        ]

-- | Any place in a tag's order, with or without the focus.
genArrival :: Gen Arrival
genArrival = Arrival <$> Gen.enumBounded <*> Gen.bool

-- | A tag of one of the generated outputs and names.
genTagId :: Gen TagId
genTagId = TagId <$> genOutputId <*> genTagName

{- | Apply an operation. One that the model refuses changes nothing. A
window that closes on its last tag is removed, as it is once the
compositor reports that it closed.
-}
applyOp :: Model -> Op -> Model
applyOp model op = case op of
    Connect names output rect -> connectOutput names output rect model
    Open arrival w props tag -> fromRight model (insertWindow arrival w props tag model)
    Close w -> removeWindow w model
    FocusOutput output -> fromRight model (focusOutput output model)
    View tag -> fromRight model (viewTag tag model)
    ViewToggle tag -> fromRight model (viewToggle tag model)
    Move arrival tag w -> fromRight model (moveToTag arrival tag w model)
    ToggleTag arrival tag w -> fromRight model (toggleTag arrival tag w model)
    CloseHere tag w -> case closeHere tag w model of
        Right (StaysOpen after) -> after
        Right ClosesWindow -> removeWindow w model
        Left _ -> model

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
        Gen.frequency
            [ (6, pure (ToggleTag arrival tag w))
            , (2, pure (Move arrival tag w))
            , (1, pure (CloseHere tag w))
            , (1, pure (View tag))
            , (2, pure (ViewToggle tag))
            , (1, pure (FocusOutput (tagOutput tag)))
            ]

{- | A model that up to 60 operations built, each drawn by 'genOpOn'. Most
models start with some outputs connected, because little can be seen of
a model without one.
-}
genModel :: Gen Model
genModel = do
    outputs <- Gen.frequency [(1, pure []), (9, Gen.subsequence (map outputNamed ["left", "right", "portrait"]))]
    start <- foldl applyOp emptyModel <$> traverse (\output -> Connect <$> genNames <*> pure output <*> genRect) outputs
    Gen.int (Range.linear 0 60) >>= build start
  where
    build :: Model -> Int -> Gen Model
    build model n
        | n <= 0 = pure model
        | otherwise = genOpOn model >>= \op -> build (applyOp model op) (n - 1)

-- | The tag names of a config: one to four of them.
genNames :: Gen (NonEmpty TagName)
genNames = Gen.nonEmpty (Range.linear 1 4) genTagName

-- | What the tests compare of a model: each tag's windows and each window's tags.
observe :: Model -> ([(TagId, Maybe [WindowId])], [(WindowId, Maybe (NonEmpty TagId))])
observe model =
    ( [(tag, windowsOn tag model) | tag <- tagIds model]
    , [(w, tagsOf w model) | w <- windowIds model]
    )
