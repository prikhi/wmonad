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
    screen,
    base,

    -- * Generated models
    Op (..),
    genOp,
    applyOp,
    genModel,
    genNames,

    -- * Comparing
    observe,
) where

import Data.Either (fromRight)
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

-- | The rectangle of the fixed model's output.
screen :: Rect
screen = Rect 0 0 1920 1080

-- | One output with two tags, showing the first, and window 1 on it.
base :: Model
base =
    valid $
        insertWindow (window 1) (plainProps "one") (TagId left term) (connectOutput (term :| [www]) left screen emptyModel)

-- | One operation of the model, as a value that a failing property can show.
type Op :: Type
data Op
    = Connect (NonEmpty TagName) OutputId Rect
    | Open WindowId WindowProps TagId
    | Close WindowId
    deriving stock (Show)

-- | An operation on one of a few windows, tags and outputs, so that operations often meet.
genOp :: Gen Op
genOp =
    Gen.frequency
        [ (2, Connect <$> genNames <*> genOutputId <*> genRect)
        , (6, Open <$> genWindowId <*> genProps <*> (TagId <$> genOutputId <*> genTagName))
        , (2, Close <$> genWindowId)
        ]

-- | Apply an operation. One that the model refuses changes nothing.
applyOp :: Model -> Op -> Model
applyOp model op = case op of
    Connect names output rect -> connectOutput names output rect model
    Open w props tag -> fromRight model (insertWindow w props tag model)
    Close w -> removeWindow w model

-- | A model that up to 60 operations built from the empty one.
genModel :: Gen Model
genModel = foldl applyOp emptyModel <$> Gen.list (Range.linear 0 60) genOp

-- | The tag names of a config: one to four of them.
genNames :: Gen (NonEmpty TagName)
genNames = Gen.nonEmpty (Range.linear 1 4) genTagName

-- | What the tests compare of a model: each tag's windows and each window's tags.
observe :: Model -> ([(TagId, Maybe [WindowId])], [(WindowId, Maybe (NonEmpty TagId))])
observe model =
    ( [(tag, windowsOn tag model) | tag <- tagIds model]
    , [(w, tagsOf w model) | w <- windowIds model]
    )
