-- | Assertions that more than one test module makes.
module WMonad.Test.Assert (
    assertInfix,
    assertNotInfix,
) where

import Data.List (isInfixOf)
import GHC.Stack (HasCallStack)
import Test.Tasty.HUnit (Assertion, assertBool)

-- | The text holds the fragment. A failure shows both.
assertInfix :: (HasCallStack) => String -> String -> Assertion
assertInfix fragment text =
    assertBool (show fragment <> " is not in " <> show text) (fragment `isInfixOf` text)

-- | The text does not hold the fragment. A failure shows both.
assertNotInfix :: (HasCallStack) => String -> String -> Assertion
assertNotInfix fragment text =
    assertBool (show fragment <> " is in " <> show text) (not (fragment `isInfixOf` text))
