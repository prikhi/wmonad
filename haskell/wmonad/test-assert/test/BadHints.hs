{-# LANGUAGE RequiredTypeArguments #-}
{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | Hints that must not compile. This module defers its type errors to
run time, so a test can hold the message of each.
-}
module BadHints (badHints) where

import Control.Exception (ErrorCall (ErrorCall), TypeError (TypeError), evaluate, throwIO, try)
import Data.Foldable (for_)
import Data.List (sort)
import Test.Assert
import Test.Assert.Hint (hintText, isHintSpace)
import Test.Tasty.HUnit (Assertion, HUnitFailure (HUnitFailure), assertFailure, (@?=))

badHints :: Assertion
badHints = do
    -- Positive control: a hint that says something is its own text.
    hintText "the first" @?= "the first"
    hintText "a" @?= "a"
    hintText "two  words" @?= "two  words"
    -- 80 characters, the most a hint may have.
    assertLength "the characters of a hint at the limit" 80 (hintText "the reply that the compositor sends back once the first session start has passed")
    -- The seven characters that count as a space, each at a hint's end. A
    -- literal and a detail must agree on them: this list is the one place
    -- that holds the type-level check and 'isHintSpace' together.
    let spaces =
            [ (' ', hintText "a ")
            , ('\t', hintText "a\t")
            , ('\n', hintText "a\n")
            , ('\r', hintText "a\r")
            , ('\f', hintText "a\f")
            , ('\v', hintText "a\v")
            , ('\xA0', hintText "a\xA0")
            ]
    filter isHintSpace [minBound .. maxBound] @?= sort (map fst spaces)
    -- No other character counts: these near misses end a hint, and start one, and it compiles.
    map length [hintText "a\x2003", hintText "a\x1F", hintText "a_", hintText "a\x85", hintText "\x2003\&a", hintText "_a"] @?= [2, 2, 2, 2, 2, 2]
    for_ spaces $ \(space, text) ->
        try (evaluate (length text)) >>= \case
            Left (TypeError said) -> withDetail (show space) (assertContains "the compile error of a hint that ends in a space" "This hint ends with a space." said)
            Right _ -> assertFailure ("a hint that ends in " <> show space <> " compiled")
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
        , ("This hint starts with a space.", hintText "\xA0the first")
        , ("This hint ends with a space.", hintText "the first\f")
        , ("This hint is longer than 80 characters. Say what the value is in fewer words, and give the rest to `withDetail`.", hintText "the reply that the compositor sends back once the first session start has passed!")
        , -- Far past the compiler's own limit of steps: the walk stops first.

            ( "This hint is longer than 80 characters."
            , hintText
                "the reply that the compositor sends back once the first session start has passed, and then the next one, and the one after that, and so on until the session ends and the compositor closes the socket of the WM for good"
            )
        ]
        $ \(message, text) ->
            try (evaluate (length text)) >>= \case
                Left (TypeError said) -> assertContains "the compile error of a bad hint" message said
                Right _ -> assertFailure ("a hint that should not compile did: " <> message)
    -- Each text of an assertion goes through the same check. The text is
    -- read when the assertion fails, so each of these fails.
    for_
        [ ("This hint is empty.", assertJust_ "" (Nothing :: Maybe Char))
        , ("This hint ends with a space.", assertRight_ "the parse " (Left 'a' :: Either Char Char))
        , ("This hint starts with a space.", assertLength " the tags" 1 "ab")
        , ("This hint is empty.", assertMatch_ "" (matching "a letter" (const (Nothing :: Maybe Char))) 'a')
        , ("This hint ends with a space.", assertMatch_ "the first" (matching "a letter " (const (Nothing :: Maybe Char))) 'a')
        , ("This hint is only spaces.", assertPredicate "the first" (satisfying " " (const False)) 'a')
        , ("This hint starts with a space.", assertAll "the letters" (satisfying " every letter" (const False)) "a")
        , ("This hint is empty.", assertThrows_ @ErrorCall "" (pure ()))
        , ("This hint is empty.", assertDoesNotThrow_ "" (throwIO (ErrorCall "boom")))
        ]
        $ \(message, assertion) ->
            try assertion >>= \case
                Left (HUnitFailure _ failure) ->
                    try (evaluate (length failure)) >>= \case
                        Left (TypeError said) -> assertContains "the compile error of a bad hint" message said
                        Right _ -> assertFailure ("an assertion with a bad hint failed as usual: " <> failure)
                Right () -> assertFailure ("an assertion that must fail passed: " <> message)
