{-# LANGUAGE OverloadedStrings #-}

{- | Tests of "WMonad.Core.Keymap": the load's check of the keys a config
binds. Two bindings of one key fail, once each key is normalized, and so
does a binding of a reserved chord. Every error comes in one pass.
-}
module KeymapTest (tests) where

import Data.Bits ((.|.))
import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (nub, nubBy)
import Data.Text (Text)
import Data.Text qualified as Text
import GHC.Stack (HasCallStack)
import Hedgehog (Gen, Property, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertJust, assertLeft, assertRight, assertRight_)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core (Config (configKeys), defaultConfig)
import WMonad.Core.ConfigCode (codePlace)
import WMonad.Core.Key (Key, Modifiers, ctrl, keyModifiers, mod1, mod2, mod3, mod4, mod5, modKey, noModifiers, shift, (#))
import WMonad.Core.Keymap
import WMonad.Core.Keysyms (keysymNames, xK_A, xK_Escape, xK_Q, xK_a, xK_b, xK_colon, xK_q, xK_semicolon, xK_x)
import WMonad.Core.Log (Location (Location))
import WMonad.Test (madeAt)

tests :: TestTree
tests =
    testGroup
        "Keymap"
        [ testCase "a key bound twice fails once, naming both bindings" boundTwice
        , testCase "keys that differ only in case are one key" caseTwice
        , testCase "a key bound three times fails once, naming each binding" boundThrice
        , testCase "each reserved chord fails to bind" reserved
        , testCase "a reserved chord bound twice fails once as reserved and once as bound twice" reservedTwice
        , testCase "a reserved chord written in the other case is reserved too" reservedInCase
        , testCase "the check gives every error in one pass, in the order of the bindings" onePass
        , testCase "a shifted symbol loads as written, apart from its key with Shift" shiftedSymbol
        , testCase "distinct keys load, in the config's order" distinct
        , testCase "bind records the place the config called it" bindPlace
        , testCase "the default config's keymap loads" defaultLoads
        , testCase "normalKey gives a cased keysym its lower case form with Shift" normalizes
        , testProperty "distinct, normalized keys that are no reserved chord always load" distinctLoad
        , testProperty "each key fails at most once as reserved and once as bound twice" oneErrorOfEachKind
        ]

-- | What an error says, by the descriptions of its bindings.
type Found :: Type
data Found
    = -- | The first binding's description, each later one's, and the key they bind.
      Twice Text [Text] Key
    | -- | The binding's description, and the chord it binds.
      ReservedAt Text ReservedChord
    deriving stock (Eq, Show)

-- | What each error of a failed check says, in its order.
found :: (HasCallStack) => [Binding] -> IO [Found]
found bindings = do
    errors <- assertLeft "the check of the keymap" (keymap bindings)
    pure (map summary (toList errors))
  where
    summary = \case
        BoundTwice TwiceBound{twiceFirst, twiceAgain, twiceKey} -> Twice (bindingDescription twiceFirst) (map bindingDescription (toList twiceAgain)) twiceKey
        Reserved ReservedBinding{reservedBinding, reservedChord} -> ReservedAt (bindingDescription reservedBinding) reservedChord

-- | A binding of the key, described as the text, which does nothing.
binding :: Key -> Text -> Binding
binding bound description = bind bound description "a group" (pure ())

boundTwice :: Assertion
boundTwice = do
    found [binding (modKey # xK_x) "first", binding (modKey # xK_b) "other", binding (modKey # xK_x) "again"]
        >>= (@?= [Twice "first" ["again"] (modKey # xK_x)])

caseTwice :: Assertion
caseTwice = do
    -- M-S-a, then M-A and M-S-A, which are M-S-a once normalized.
    found [binding (modKey .|. shift # xK_a) "first", binding (modKey # xK_A) "capital", binding (modKey .|. shift # xK_A) "capital with shift"]
        >>= (@?= [Twice "first" ["capital", "capital with shift"] (modKey .|. shift # xK_a)])
    -- The capital first: M-A and M-S-a are one key, with one error.
    found [binding (modKey # xK_A) "capital", binding (modKey .|. shift # xK_a) "shifted"]
        >>= (@?= [Twice "capital" ["shifted"] (modKey .|. shift # xK_a)])

boundThrice :: Assertion
boundThrice =
    found [binding (modKey # xK_b) "one", binding (modKey # xK_b) "two", binding (modKey # xK_b) "three"]
        >>= (@?= [Twice "one" ["two", "three"] (modKey # xK_b)])

reserved :: Assertion
reserved = do
    found [binding (modKey # xK_q) "restart", binding (modKey .|. shift # xK_q) "quit", binding (ctrl .|. modKey # xK_Escape) "revert"]
        >>= (@?= [ReservedAt "restart" RestartChord, ReservedAt "quit" QuitChord, ReservedAt "revert" RevertChord])
    -- Positive control: the same keys on another modifier load.
    assertRight_ "the check of keys beside the reserved chords" (keymap [binding (mod4 # xK_q) "a", binding (mod1 .|. shift # xK_q) "b", binding (ctrl .|. mod1 # xK_Escape) "c"])

reservedTwice :: Assertion
reservedTwice =
    found [binding (modKey # xK_q) "restart", binding (modKey # xK_q) "restart again"]
        >>= (@?= [ReservedAt "restart" RestartChord, Twice "restart" ["restart again"] (modKey # xK_q)])

reservedInCase :: Assertion
reservedInCase =
    -- M-Q is M-S-q, the quit chord, once normalized.
    found [binding (modKey # xK_Q) "capital q"] >>= (@?= [ReservedAt "capital q" QuitChord])

onePass :: Assertion
onePass =
    found
        [ binding (modKey # xK_x) "x"
        , binding (modKey # xK_q) "restart"
        , binding (modKey # xK_x) "x again"
        , binding (modKey # xK_q) "restart again"
        ]
        -- Each key's errors come at its first binding: its reserved chord, then its other bindings.
        >>= (@?= [Twice "x" ["x again"] (modKey # xK_x), ReservedAt "restart" RestartChord, Twice "restart" ["restart again"] (modKey # xK_q)])

{- | @M-:@ and @M-S-;@ are one key only on a layout that types the colon
with Shift, which the WM does not know when it loads: both load as
written (#51, comment 8295671684).
-}
shiftedSymbol :: Assertion
shiftedSymbol = do
    loaded <- assertRight "the check of the colon and the shifted semicolon" (keymap [binding (modKey # xK_colon) "colon", binding (modKey .|. shift # xK_semicolon) "shifted semicolon"])
    map bindingKey (keymapBindings loaded) @?= [modKey # xK_colon, modKey .|. shift # xK_semicolon]

distinct :: Assertion
distinct = do
    let keys = [modKey # xK_x, modKey .|. shift # xK_x, ctrl # xK_x, noModifiers # xK_x, mod4 # xK_q]
    loaded <- assertRight "the check of distinct keys" (keymap [binding bound "a binding" | bound <- keys])
    map bindingKey (keymapBindings loaded) @?= keys

bindPlace :: Assertion
bindPlace = do
    let (made, line) = madeAt (bind (modKey # xK_x) "place" "a group" (pure ()))
    place <- assertJust "the place of the binding" (codePlace (bindingAction made))
    place @?= Location "test/KeymapTest.hs" line
    (bindingDescription made, bindingGroup made) @?= ("place", "a group")

defaultLoads :: Assertion
defaultLoads = assertRight_ "the check of the default config's keys" (keymap (configKeys defaultConfig))

normalizes :: Assertion
normalizes = do
    normalKey (modKey # xK_A) @?= modKey .|. shift # xK_a
    normalKey (modKey .|. shift # xK_A) @?= modKey .|. shift # xK_a
    -- Keys with no upper case keysym stay as they are.
    normalKey (modKey # xK_a) @?= modKey # xK_a
    normalKey (modKey .|. shift # xK_a) @?= modKey .|. shift # xK_a
    normalKey (ctrl # xK_colon) @?= ctrl # xK_colon
    normalKey (noModifiers # xK_Escape) @?= noModifiers # xK_Escape

-- | Each modifier a key can have.
modifiers :: [Modifiers]
modifiers = [modKey, mod1, mod2, mod3, mod4, mod5, ctrl, shift]

distinctLoad :: Property
distinctLoad = property $ do
    -- A few keysyms, in both cases and with the reserved chords', so keys
    -- that differ only in a modifier or in case come often, and any other.
    let few = [xK_a, xK_A, xK_q, xK_Q, xK_Escape, xK_colon, xK_semicolon]
        drawnKey :: Gen Key
        drawnKey = do
            chosen <- Gen.subsequence modifiers
            keysym <- Gen.choice [Gen.element few, snd <$> Gen.element keysymNames]
            pure (foldr (.|.) noModifiers chosen # keysym)
    drawn <- forAll (Gen.list (Range.linear 0 30) drawnKey)
    let reservedKeys = map reservedKey reservedChords
        keys = filter (\bound -> normalKey bound `notElem` reservedKeys) (nubBy (\a b -> normalKey a == normalKey b) (map normalKey drawn))
    -- Normalizing a normal key changes nothing.
    map normalKey keys === keys
    loaded <- assertRight "the check of distinct keys" (keymap [binding bound (Text.pack (show (keyModifiers bound))) | bound <- keys])
    map bindingKey (keymapBindings loaded) === keys

{- | Drawn keys, some bound more than once and some reserved: the check
fails once as reserved for each reserved key bound, and once as bound
twice for each key bound more than once.
-}
oneErrorOfEachKind :: Property
oneErrorOfEachKind = property $ do
    let few = [modKey # xK_q, modKey .|. shift # xK_q, modKey # xK_Q, ctrl .|. modKey # xK_Escape, modKey # xK_a, modKey # xK_A, modKey .|. shift # xK_a, ctrl # xK_x]
    drawn <- forAll (Gen.list (Range.linear 1 20) (Gen.element few))
    let normal = map normalKey drawn
        keys = nub normal
        bindings = [binding bound (Text.pack (show index)) | (index, bound) <- zip [0 :: Int ..] drawn]
        reservedKeys = map reservedKey reservedChords
        countOf bound = length (filter (== bound) normal)
        errors = either toList (const []) (keymap bindings)
    length [() | Reserved _ <- errors] === length (filter (`elem` reservedKeys) keys)
    length [() | BoundTwice _ <- errors] === length (filter (\bound -> countOf bound > 1) keys)
