{-# LANGUAGE OverloadedStrings #-}

{- | Tests that a config can write its keys from the public module alone,
with the names the owner ruled: 'key', the combinators, 'parseKey' and
'keyErrorMessage'.
-}
module PublicKeysTest (tests) where

import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import Test.Assert (assertContains, assertDistinct, assertLeft, assertLeft_)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Keys

tests :: TestTree
tests =
    testGroup
        "WMonad.Keys"
        [ testCase "a config writes a key as the plain call or with the combinators" forms
        , testCase "a config joins modifiers with <> and writes none as noModifiers or mempty" joined
        , testCase "a config writes a key as a plain string" plainString
        , testCase "a config reads text at run time with parseKey" parsed
        , testCase "a config shows why text is no key with keyErrorMessage" message
        , testCase "a config names the public types in its own signatures" typed
        ]

forms :: Assertion
forms = do
    key "M-S-p" @?= modKey .|. shift # xK_p
    key "M4-S-p" @?= mod4 .|. shift # xK_p
    key "C-M1-<Return>" @?= ctrl .|. alt # xK_Return
    key "M1-M2-M3-M4-M5-p" @?= mod1 .|. mod2 .|. mod3 .|. mod4 .|. mod5 # xK_p
    key "S-C-M1-M4-<XF86AudioMute>" @?= mod4 .|. alt .|. ctrl .|. shift # xK_XF86AudioMute
    -- Each modifier makes a different key.
    assertDistinct "the keys of p" [key "p", key "M4-p", key "S-p", key "C-p", key "M1-p", key "M-p"]
    assertDistinct "the modifiers" [noModifiers, modKey, mod1, mod2, mod3, mod4, mod5, shift, ctrl]

joined :: Assertion
joined = do
    noModifiers # xK_a @?= key "a"
    mempty # xK_a @?= key "a"
    modKey <> shift # xK_p @?= key "M-S-p"
    mconcat [ctrl, alt, mod4] # xK_p @?= key "C-M1-M4-p"

plainString :: Assertion
plainString = do
    ("M-S-p" :: Key) @?= key "M-S-p"
    ("C-M1-<Return>" :: Key) @?= ctrl .|. alt # xK_Return

{- | A config's own function, whose signature names the public types:
the key of a keysym with Shift added to the modifiers.
-}
shifted :: Modifiers -> Keysym -> Key
shifted modifiers sym = modifiers .|. shift # sym

-- | Text read at run time, as a config holds it: a key or why it is none.
readAt :: Text -> Either KeyError Key
readAt = parseKey

{- | A config's own function over the plain call, whose signature names
'KeyLiteral': the key of the string that the proxy carries.
-}
keyOf :: forall text. (KeyLiteral text) => Proxy text -> Key
keyOf _ = key text

typed :: Assertion
typed = do
    shifted mod4 xK_p @?= key "M4-S-p"
    readAt "C-<Return>" @?= Right (ctrl # xK_Return)
    keyOf (Proxy @"M-S-p") @?= modKey .|. shift # xK_p

parsed :: Assertion
parsed = do
    parseKey "M4-S-p" @?= Right (mod4 .|. shift # xK_p)
    parseKey "C-M1-<Return>" @?= Right (key "C-M1-<Return>")
    parseKey "M-S-<Return>" @?= Right (key "M-S-<Return>")
    assertLeft_ "the parsed text with a misspelt name" (parseKey "M4-<Rteurn>")
    assertLeft_ "the parsed text with a one-character name" (parseKey "M4-<L>")

message :: Assertion
message = do
    found <- assertLeft "the parsed text with no dash" (parseKey "C-Ms")
    assertContains "the message of the error" "a modifier needs a dash" (Text.unpack (keyErrorMessage found))
