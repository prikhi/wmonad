{-# LANGUAGE OverloadedStrings #-}

{- | Tests that a config can write its keys from the public module alone,
with the names the owner ruled: 'key', the combinators and 'parseKey'.
-}
module PublicKeysTest (tests) where

import Data.Text (Text)
import Test.Assert (assertDistinct, assertLeft_)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Keys

tests :: TestTree
tests =
    testGroup
        "WMonad.Keys"
        [ testCase "a config writes a key as the plain call or with the combinators" forms
        , testCase "a config reads text at run time with parseKey" parsed
        , testCase "a config names the public types in its own signatures" typed
        ]

forms :: Assertion
forms = do
    key "M4-S-p" @?= mod4 .|. shift # xK_p
    key "C-M1-<Return>" @?= ctrl .|. alt # xK_Return
    key "S-C-M1-M4-<XF86AudioMute>" @?= mod4 .|. alt .|. ctrl .|. shift # xK_XF86AudioMute
    -- Each modifier makes a different key.
    assertDistinct "the keys of p" [key "p", key "M4-p", key "S-p", key "C-p", key "M1-p", key "M-p"]

{- | A config's own function, whose signature names the public types:
the key of a keysym with Shift added to the modifiers.
-}
shifted :: Modifiers -> Keysym -> Key
shifted modifiers sym = modifiers .|. shift # sym

-- | Text read at run time, as a config holds it: a key or why it is none.
readAt :: Text -> Either KeyError Key
readAt = parseKey

typed :: Assertion
typed = do
    shifted mod4 xK_p @?= key "M4-S-p"
    readAt "C-<Return>" @?= Right (ctrl # xK_Return)

parsed :: Assertion
parsed = do
    parseKey "M4-S-p" @?= Right (mod4 .|. shift # xK_p)
    parseKey "C-M1-<Return>" @?= Right (key "C-M1-<Return>")
    parseKey "M-S-<Return>" @?= Right (key "M-S-<Return>")
    assertLeft_ "the parsed text with a misspelt name" (parseKey "M4-<Rteurn>")
    assertLeft_ "the parsed text with a one-character name" (parseKey "M4-<L>")
