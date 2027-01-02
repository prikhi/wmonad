{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}
{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | Keys that must not compile. This module defers its type errors to
run time, so a test can hold the message of each.
-}
module BadKeys (badKeys, oneCharacterNames, placedBadKey) where

import Data.Text (Text)
import Data.Word (Word32)
import WMonad.Core.Key (Key, KeyProblem (..), key)
import WMonad.Test (madeAt)

-- | Strings that are no keys: each with what is wrong with it, and its plain call, which fails when it runs.
badKeys :: [(Text, KeyProblem, Key)]
badKeys =
    oneCharacterNames
        <> [ ("C-Ms", MissingDash, key "C-Ms")
           , ("M-<Rteurn>", UnknownName "Rteurn", key "M-<Rteurn>")
           , ("M-<return>", UnknownName "return", key "M-<return>")
           , ("M-<>", UnknownName "", key "M-<>")
           , -- A name of one character that is no key of its own is only unknown.
             ("M-< >", UnknownName " ", key "M-< >")
           , ("", NoKey, key "")
           , ("M-", NoKey, key "M-")
           , ("C-S-", NoKey, key "C-S-")
           , ("Sx", MissingDash, key "Sx")
           , ("M1", MissingDash, key "M1")
           , ("M1x", MissingDash, key "M1x")
           , ("M6-x", MissingDash, key "M6-x")
           , ("Mx", MissingDash, key "Mx")
           , ("M-ab", NotOneKey, key "M-ab")
           , ("M-Return", NotOneKey, key "M-Return")
           , ("M-<Return", UnclosedName, key "M-<Return")
           , ("M-<Return>x", TextAfterName, key "M-<Return>x")
           , ("M-<Return>>", TextAfterName, key "M-<Return>>")
           , ("M- ", NoKeysym ' ', key "M- ")
           , ("M-\t", NoKeysym '\t', key "M-\t")
           , ("M-\x7F", NoKeysym '\x7F', key "M-\x7F")
           , ("M-\x9F", NoKeysym '\x9F', key "M-\x9F")
           , ("M-\x100", NoKeysym '\x100', key "M-\x100")
           ]

-- | The plain call of a string that is no key, with the line of the call.
placedBadKey :: (Key, Word32)
placedBadKey = madeAt (key "M-Q-x")

{- | Keysym names of one character that stands for its own key. EZConfig
reads the first four as the arrow keys, and xkbcommon as capital letters.
-}
oneCharacterNames :: [(Text, KeyProblem, Key)]
oneCharacterNames =
    [ ("M-<L>", OneCharacterName 'L', key "M-<L>")
    , ("M-<U>", OneCharacterName 'U', key "M-<U>")
    , ("M-<R>", OneCharacterName 'R', key "M-<R>")
    , ("M-<D>", OneCharacterName 'D', key "M-<D>")
    , ("<a>", OneCharacterName 'a', key "<a>")
    , ("C-<1>", OneCharacterName '1', key "C-<1>")
    , ("M-<~>", OneCharacterName '~', key "M-<~>")
    , ("M-<\xE9>", OneCharacterName '\xE9', key "M-<\xE9>")
    ]
