{-# LANGUAGE OverloadedStrings #-}
{-# OPTIONS_GHC -Wno-deprecations #-}

{- | The record spelling of a borders choice, which "WMonad.Layout" keeps,
deprecated, for configs written before 'borders'. The tests build with
@-Werror@, so this module turns the deprecation warning off.
-}
module DeprecatedBordersTest (tests) where

import Control.Exception (ErrorCall (ErrorCall), SomeException, evaluate, fromException, try)
import Data.Text qualified as Text
import Test.Assert (assertEndsWith, assertJust, assertRight)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core.ConfigCode (Blame (blameLocation, blameSubject), Blamed (blamedBy, blamedCause), ChoiceKind (BordersChoice), Subject (ChoiceSubject), blame)
import WMonad.Core.Log (Location (locationFile, locationLine))
import WMonad.Layout (Borders (Borders, bordersName, bordersPick), Framing (Framing, framingAlone, framingFullscreen, framingOutputs), mkChoiceName, smartBorders)
import WMonad.Test (madeAt)

tests :: TestTree
tests =
    testGroup
        "WMonad.Layout's deprecated Borders"
        [ testCase "the record spelling builds a working borders choice, made where the config wrote it" recordSpelling
        ]

recordSpelling :: Assertion
recordSpelling = do
    name <- assertRight "the choice's name" (mkChoiceName "on two outputs")
    let (choice, line) = madeAt Borders{bordersName = name, bordersPick = \framing -> framingOutputs framing > 1 || framingAlone framing && error "alone"}
        alone = Framing{framingAlone = True, framingOutputs = 1, framingFullscreen = False}
        crowded = alone{framingAlone = False}
    -- The choice picks as its function says, and matches back to its name.
    map (bordersPick choice) [crowded, crowded{framingOutputs = 2}] @?= [False, True]
    (case choice of Borders{bordersName = matched} -> matched) @?= name
    -- Positive control: a stock choice matches too.
    (case smartBorders of Borders{bordersName = matched} -> matched) @?= bordersName smartBorders
    -- A throw of the choice blames it, at the line that built it.
    thrown <- try (evaluate (bordersPick choice alone))
    blamed <- assertJust "the blame of the choice's throw" (either (blame :: SomeException -> Maybe Blamed) (const Nothing) thrown)
    blameSubject (blamedBy blamed) @?= ChoiceSubject BordersChoice name
    location <- assertJust "the place of the choice" (blameLocation (blamedBy blamed))
    assertEndsWith "the file of the choice" "DeprecatedBordersTest.hs" (Text.unpack (locationFile location))
    locationLine location @?= line
    fmap (\(ErrorCall said) -> said) (fromException (blamedCause blamed)) @?= Just "alone"
