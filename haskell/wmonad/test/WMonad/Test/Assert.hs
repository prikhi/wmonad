-- | Assertions that more than one test module makes.
module WMonad.Test.Assert (
    assertInfix,
    assertNotInfix,
    assertRight,
    assertMatch,
) where

import Data.List (isInfixOf)
import GHC.Stack (HasCallStack)
import Test.Tasty.HUnit (Assertion, assertBool, assertFailure)

-- | The text holds the fragment. A failure shows both.
assertInfix :: (HasCallStack) => String -> String -> Assertion
assertInfix fragment text =
    assertBool (show fragment <> " is not in " <> show text) (fragment `isInfixOf` text)

-- | The text does not hold the fragment. A failure shows both.
assertNotInfix :: (HasCallStack) => String -> String -> Assertion
assertNotInfix fragment text =
    assertBool (show fragment <> " is in " <> show text) (not (fragment `isInfixOf` text))

{- | The value inside a 'Right'. A 'Left' fails the test with the hint and
the error it holds, at the caller's line.
-}
assertRight :: (HasCallStack, Show e) => String -> Either e a -> IO a
assertRight hint = either (\err -> assertFailure (hint <> ": got Left " <> show err)) pure

{- | What @match@ takes from the value. A value it does not match fails
the test with the hint and the value, at the caller's line.
-}
assertMatch :: (HasCallStack, Show a) => String -> (a -> Maybe b) -> a -> IO b
assertMatch hint match value = maybe (assertFailure (hint <> ": got " <> show value)) pure (match value)
