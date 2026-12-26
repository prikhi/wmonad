{-# LANGUAGE OverloadedStrings #-}

-- | Config actions (#33): 'Act' keeps the model, commands and records, and logging changes nothing else.
module ActTest (tests) where

import Control.Exception (evaluate)
import Data.Kind (Type)
import Data.Text qualified as Text
import Hedgehog (Gen, Property, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (throwsWhenForced)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core (Effect (Raise), defaultConfig)
import WMonad.Core.Act
import WMonad.Core.Log
import WMonad.Core.Model (emptyModel, stampTime)
import WMonad.Core.Model.Stored (Model (modelNow))
import WMonad.Core.Time (Time (Time))
import WMonad.Test (window)

tests :: TestTree
tests =
    testGroup
        "Act"
        [ testCase "an action keeps its commands and records in order, and its model" inOrder
        , testCase "a record the filter holds back is never built" heldBack
        , testProperty "an action gives the model, commands and records its steps say, in order" asStepsSay
        , testProperty "the filter all on and all off give the same result, model and commands" filterBlind
        ]

everything :: Filter
everything = Filter (Through Trace) []

nothing :: Filter
nothing = Filter Off []

inOrder :: Assertion
inOrder = do
    let Acted{actedResult, actedModel, actedEffects, actedRecords} =
            runAct defaultConfig everything emptyModel $ do
                queue (Raise (window 1))
                logInfo "one"
                getModel >>= putModel . stampTime (Time 7)
                queue (Raise (window 2))
                logWarn "two"
                modelNow <$> getModel
    (actedResult, modelNow actedModel) @?= (Time 7, Time 7)
    actedEffects @?= [Raise (window 1), Raise (window 2)]
    map recordMessage actedRecords @?= ["one", "two"]

heldBack :: Assertion
heldBack = do
    let acted = runAct defaultConfig (Filter (Through Info) []) emptyModel (logDebug throwsWhenForced *> queue (Raise (window 1)))
    _ <- evaluate (length (actedRecords acted))
    (length (actedRecords acted), actedEffects acted) @?= (0, [Raise (window 1)])

-- | One step of a generated action.
type Step :: Type
data Step = Log Level | Queue Int | Stamp Int
    deriving stock (Show)

genStep :: Gen Step
genStep =
    Gen.choice
        [ Log <$> Gen.enumBounded
        , Queue <$> Gen.int (Range.linear 1 9)
        , Stamp <$> Gen.int (Range.linear 0 1000)
        ]

-- | The steps as an action that gives how many it ran.
act :: [Step] -> Act Int
act steps = length <$> traverse step steps
  where
    step s = case s of
        Log level -> logWith level userTarget [] (Text.pack (show s))
        Queue n -> queue (Raise (window (fromIntegral n)))
        Stamp n -> getModel >>= putModel . stampTime (Time (fromIntegral n))

asStepsSay :: Property
asStepsSay = property $ do
    steps <- forAll (Gen.list (Range.linear 0 40) genStep)
    let Acted{actedResult, actedModel, actedEffects, actedRecords} = runAct defaultConfig everything emptyModel (act steps)
    actedResult === length steps
    actedEffects === [Raise (window (fromIntegral n)) | Queue n <- steps]
    modelNow actedModel === last (modelNow emptyModel : [Time (fromIntegral n) | Stamp n <- steps])
    map recordLevel actedRecords === [level | Log level <- steps]

filterBlind :: Property
filterBlind = property $ do
    steps <- forAll (Gen.list (Range.linear 0 40) genStep)
    let seen logFilter =
            let Acted{actedResult, actedModel, actedEffects} = runAct defaultConfig logFilter emptyModel (act steps)
             in (actedResult, modelNow actedModel, actedEffects)
    seen everything === seen nothing
    -- Positive control: the filters do differ in what they log.
    length (actedRecords (runAct defaultConfig everything emptyModel (act steps))) === length [() | Log _ <- steps]
