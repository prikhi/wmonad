{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}
{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | Keys that must not compile. This module defers its type errors to
run time, so a test can hold the message of each.
-}
module BadKeys (badKeys) where

import Data.Text (Text)
import WMonad.Core.Key (Key, KeyProblem (..), key)

-- | Strings that are no keys: each with what is wrong with it, and its plain call, which fails when it runs.
badKeys :: [(Text, KeyProblem, Key)]
badKeys =
    [ ("C-Ms", MissingDash, key "C-Ms")
    , ("M-<Rteurn>", UnknownName "Rteurn", key "M-<Rteurn>")
    , ("M-<return>", UnknownName "return", key "M-<return>")
    , ("M-<>", UnknownName "", key "M-<>")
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
