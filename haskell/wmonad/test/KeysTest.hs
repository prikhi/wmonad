{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | Tests of "WMonad.Core.Key": the plain call, the combinators and
'parseKey' give the same key for the same text, and a string that is no
key fails to compile with the message that 'parseKey' gives.
-}
module KeysTest (tests) where

import BadKeys (badKeys, oneCharacterNames)
import Control.Exception (TypeError (TypeError), evaluate, try)
import Data.Bits (zeroBits, (.|.))
import Data.Char (chr)
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Text qualified as Text
import Hedgehog (Property, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Test.Assert (assertContains, assertLeft, assertLength, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.Key
import WMonad.Core.Keysym (Keysym (Keysym))
import WMonad.Core.Keysyms
import WMonad.Test.Keysyms (Forms (Forms), everyKeysym)

tests :: TestTree
tests =
    testGroup
        "Keys"
        [ testCase "each form of a key gives the same key" formsAgree
        , testCase "the plain call and parseKey read every keysym name of the list alike" everyName
        , testProperty "parseKey reads any modifiers and keysym as the combinators build them" parsedAsBuilt
        , testCase "a string that is no key fails to compile with the message of parseKey" badStrings
        , testCase "parseKey refuses a keysym name of one character" oneCharacterParsed
        , testCase "the plain call refuses a keysym name of one character" oneCharacterCalled
        ]

-- | One key in each form: its text, the plain call and the combinators.
type Written :: Type
data Written = Written
    { writtenText :: Text
    , writtenCall :: Key
    , writtenBuilt :: Key
    }

formsAgree :: Assertion
formsAgree =
    for_
        [ Written "M-S-<Return>" (key "M-S-<Return>") (sessionMod .|. shift # xK_Return)
        , Written "C-M-s" (key "C-M-s") (ctrl .|. sessionMod # xK_s)
        , Written "M1-M2-M3-M4-M5-x" (key "M1-M2-M3-M4-M5-x") (mod1 .|. mod2 .|. mod3 .|. mod4 .|. mod5 # xK_x)
        , Written "M4-p" (key "M4-p") (mod4 # xK_p)
        , Written "M1-<F1>" (key "M1-<F1>") (alt # xK_F1)
        , Written "S-C-M-<XF86AudioMute>" (key "S-C-M-<XF86AudioMute>") (sessionMod .|. ctrl .|. shift # xK_XF86AudioMute)
        , -- A modifier written twice is one modifier.
          Written "S-S-a" (key "S-S-a") (shift # xK_a)
        , Written "M-M4-M-q" (key "M-M4-M-q") (sessionMod .|. mod4 # xK_q)
        , -- A letter of a modifier with no dash after it is the key.
          Written "M" (key "M") (zeroBits # xK_M)
        , Written "C" (key "C") (zeroBits # xK_C)
        , Written "S" (key "S") (zeroBits # xK_S)
        , Written "C-M" (key "C-M") (ctrl # xK_M)
        , Written "M--" (key "M--") (sessionMod # xK_minus)
        , Written "M-<" (key "M-<") (sessionMod # xK_less)
        , Written "M->" (key "M->") (sessionMod # xK_greater)
        , Written "M-<space>" (key "M-<space>") (sessionMod # xK_space)
        , -- Two names of one keysym give one key.
          Written "M-<Prior>" (key "M-<Prior>") (sessionMod # xK_Page_Up)
        , -- The ends of the two ranges of characters.
          Written "!" (key "!") (zeroBits # xK_exclam)
        , Written "~" (key "~") (zeroBits # xK_asciitilde)
        , Written "\xA0" (key "\xA0") (zeroBits # xK_nobreakspace)
        , Written "\xFF" (key "\xFF") (zeroBits # xK_ydiaeresis)
        ]
        $ \Written{writtenText = text, writtenCall = call, writtenBuilt = built} -> withDetail (show text) $ do
            call @?= built
            parseKey text @?= Right call

everyName :: Assertion
everyName = do
    assertLength "the keysyms of the generated test list" (length keysymNames) everyKeysym
    for_ (zip keysymNames everyKeysym) $ \((listed, keysym), Forms name text call built) -> withDetail (Text.unpack name) $ do
        name @?= listed
        call @?= zeroBits # keysym
        built @?= call
        parseKey text @?= Right call

-- | The text of each modifier, with its value.
modifierTexts :: [(Text, Modifiers)]
modifierTexts =
    [("M-", sessionMod), ("M1-", mod1), ("M2-", mod2), ("M3-", mod3), ("M4-", mod4), ("M5-", mod5), ("C-", ctrl), ("S-", shift)]

parsedAsBuilt :: Property
parsedAsBuilt = property $ do
    chosen <- forAll (Gen.subsequence modifierTexts >>= Gen.shuffle)
    (name, keysym@(Keysym code)) <- forAll (Gen.element keysymNames)
    let ownKey = [Text.singleton (chr (fromIntegral code)) | code >= 0x21 && code <= 0x7E || code >= 0xA0 && code <= 0xFF]
    let bracketed = ["<" <> name <> ">" | Text.length name > 1]
    written <- forAll (Gen.element (bracketed <> ownKey))
    parseKey (foldMap fst chosen <> written) === Right (foldl' (.|.) zeroBits (map snd chosen) # keysym)

badStrings :: Assertion
badStrings =
    for_ badKeys $ \(text, problem, call) -> withDetail (show text) $ do
        found <- assertLeft "the parsed text" (parseKey text)
        found @?= KeyError text problem
        result <- try (evaluate call)
        TypeError said <- assertLeft "the plain call" result
        assertContains "the compile error of the plain call" (Text.unpack (keyErrorMessage found)) said

{- | EZConfig reads @\<L\>@ as the left arrow key, but xkbcommon's name @L@
is the capital letter, so a name of one character is refused.
-}
oneCharacterParsed :: Assertion
oneCharacterParsed =
    for_ oneCharacterNames $ \(text, problem, _) ->
        withDetail (show text) $
            parseKey text @?= Left (KeyError text problem)

oneCharacterCalled :: Assertion
oneCharacterCalled =
    for_ oneCharacterNames $ \(text, _, call) -> withDetail (show text) $ do
        result <- try (evaluate call)
        TypeError said <- assertLeft "the plain call" result
        assertContains "the compile error of the plain call" "is one character: write the character itself" said
        -- EZConfig's arrow synonyms: the message names the arrow keys too.
        assertContains "the compile error of the plain call" "an arrow key as <Left>, <Up>, <Right> or <Down>" said
