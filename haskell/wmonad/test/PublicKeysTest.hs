{-# LANGUAGE OverloadedStrings #-}

{- | Tests that a config can write its keys from the public module alone,
with the names the owner ruled: 'key', the combinators and 'parseKey'.
-}
module PublicKeysTest (tests) where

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
        ]

forms :: Assertion
forms = do
    key "M4-S-p" @?= mod4 .|. shift # xK_p
    key "C-M1-<Return>" @?= ctrl .|. alt # xK_Return
    key "S-C-M1-M4-<XF86AudioMute>" @?= mod4 .|. alt .|. ctrl .|. shift # xK_XF86AudioMute
    -- Each modifier makes a different key.
    assertDistinct "the keys of p" [key "p", key "M4-p", key "S-p", key "C-p", key "M1-p", key "M-p"]

parsed :: Assertion
parsed = do
    parseKey "M4-S-p" @?= Right (mod4 .|. shift # xK_p)
    parseKey "C-M1-<Return>" @?= Right (key "C-M1-<Return>")
    parseKey "M-S-<Return>" @?= Right (key "M-S-<Return>")
    assertLeft_ "the parsed text with a misspelt name" (parseKey "M4-<Rteurn>")
    assertLeft_ "the parsed text with a one-character name" (parseKey "M4-<L>")
