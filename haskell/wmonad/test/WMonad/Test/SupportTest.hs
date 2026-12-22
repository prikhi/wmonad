-- | Tests of the shared test helpers, so a helper that stops failing shows.
module WMonad.Test.SupportTest (tests) where

import Control.Exception (try)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure, assertBool, testCase)
import WMonad.Test.Assert (assertInfix, assertNotInfix)

tests :: TestTree
tests =
    testGroup
        "test support"
        [ testCase "assertInfix fails without the fragment" infixFails
        , testCase "assertNotInfix fails with the fragment" notInfixFails
        ]

-- | The assertion fails.
fails :: Assertion -> Assertion
fails assertion = do
    result <- try @HUnitFailure assertion
    assertBool "the assertion passed" (either (const True) (const False) result)

infixFails :: Assertion
infixFails = do
    assertInfix "b" "abc"
    fails (assertInfix "x" "abc")

notInfixFails :: Assertion
notInfixFails = do
    assertNotInfix "x" "abc"
    fails (assertNotInfix "b" "abc")
