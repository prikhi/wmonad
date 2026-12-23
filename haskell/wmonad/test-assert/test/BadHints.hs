{-# LANGUAGE RequiredTypeArguments #-}
{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | Hints that must not compile. This module defers its type errors to
run time, so a test can hold the message of each.
-}
module BadHints (badHints) where

import Control.Exception (TypeError (TypeError), evaluate, try)
import Data.Foldable (for_)
import Test.Assert
import Test.Assert.Hint (hintText)
import Test.Tasty.HUnit (Assertion, assertFailure, (@?=))

badHints :: Assertion
badHints = do
    -- Positive control: a hint that says something is its own text.
    hintText "the first" @?= "the first"
    hintText "a" @?= "a"
    hintText "two  words" @?= "two  words"
    for_
        [ ("This hint is empty.", hintText "")
        , ("This hint is only spaces.", hintText " ")
        , ("This hint is only spaces.", hintText " \t\n ")
        , ("This hint starts with a space.", hintText " the first")
        , ("This hint starts with a space.", hintText "\tthe first")
        , ("This hint ends with a space.", hintText "the first ")
        , ("This hint ends with a space.", hintText "the first\n")
        , ("This hint ends with a space.", hintText "a ")
        , ("This hint ends with a space.", hintText "the first\r")
        ]
        $ \(message, text) ->
            try (evaluate (length text)) >>= \case
                Left (TypeError said) -> assertContains "the compile error of a bad hint" message said
                Right _ -> assertFailure ("a hint that should not compile did: " <> message)
