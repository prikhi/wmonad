{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}
{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}

{- | Keys: a set of modifiers and a keysym, written three ways.

A config writes a key as a plain call that GHC checks while it builds the
config (ADR 0032), builds one with the combinators, or writes a plain
string, with @OverloadedStrings@:

> key "M-S-<Return>"
> mod4 .|. shift # xK_p
> "M-S-<Return>"

A plain string is read when the WM loads the config, not while GHC builds
it: a string that is no key makes a key that throws 'KeyNotParsed' when it
is forced, and the load reports it as the binding's error.

Text that arrives at run time goes through 'parseKey', which reads the
same syntax as 'key'. The syntax is xmonad's (EZConfig): modifiers, then
one character or an xkbcommon keysym name in angle brackets. A
character that stands for its own key is written as itself, never as a
name in angle brackets: EZConfig reads @\<L\>@ as the left arrow key,
while xkbcommon's name @L@ is the capital letter.

* @M-@ is the session's mod: Super on a session that owns the keyboard,
  and Super+Alt in a nested window (docs\/architecture.md, section 2.4).
  A key keeps it as a modifier of its own, because the config does not
  know the session it runs in when it loads.
* @M1-@ to @M5-@ are the modifiers Mod1 to Mod5. Mod1 is Alt and Mod4 is
  Super.
* @C-@ is Control and @S-@ is Shift.

A character is one of @!@ to @~@ or a Latin-1 character from U+00A0 to
U+00FF, as in EZConfig. Any other key, a space among them, takes its
keysym name, such as @\<space\>@.
-}
module WMonad.Core.Key (
    -- * Keys
    Key,
    keyModifiers,
    keyKeysym,
    (#),
    keyText,

    -- * Modifiers
    Modifiers,
    shift,
    ctrl,
    alt,
    mod1,
    mod2,
    mod3,
    mod4,
    mod5,
    modKey,
    noModifiers,

    -- * Keysyms
    Keysym,

    -- * The plain call
    key,
    KeyLiteral,

    -- * Text at run time
    parseKey,
    KeyError (..),
    KeyProblem (..),
    keyErrorMessage,

    -- * A plain string
    KeyNotParsed (..),
) where

import Control.Exception (Exception (displayException), throw)
import Data.Bits (Bits, bit, testBit, zeroBits, (.|.))
import Data.Char (chr, ord)
import Data.Kind (Constraint, Type)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe)
import Data.Proxy (Proxy (Proxy))
import Data.String (IsString (fromString))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Type.Bool (type (&&), type (||))
import Data.Word (Word8)
import GHC.Generics (Generic)
import GHC.TypeLits (
    AppendSymbol,
    CharToNat,
    ConsSymbol,
    Div,
    ErrorMessage (Text),
    KnownNat,
    KnownSymbol,
    Mod,
    Natural,
    Symbol,
    TypeError,
    UnconsSymbol,
    natVal,
    symbolVal,
    type (+),
    type (<=?),
 )
import WMonad.Core.Keysym (Keysym (Keysym))
import WMonad.Core.Keysyms (KeysymNamed, keysymNames)

-- | A key: a set of modifiers and a keysym.
type Key :: Type
data Key = Key
    { modifiersOf :: !Modifiers
    , keysymOf :: !Keysym
    }
    deriving stock (Eq, Ord, Show, Generic)

{- | A plain string as a key, read as 'parseKey' reads it, such as
@"M-S-<Return>"@ with @OverloadedStrings@. GHC does not check the string:
a string that is no key makes a key that throws 'KeyNotParsed', with what
is wrong, when it is forced. The WM forces each binding's key when it
loads the config, and reports the string and the binding's place.
-}
instance IsString Key where
    fromString text = either (throw . KeyNotParsed) id (parseKey (Text.pack text))

{- | What a key from a plain string that is no key throws when it is
forced: why the string is no key. It shows as 'keyErrorMessage' says.
-}
type KeyNotParsed :: Type
newtype KeyNotParsed = KeyNotParsed KeyError
    deriving stock (Eq, Show)

-- | Shown as 'keyErrorMessage' says.
instance Exception KeyNotParsed where
    displayException (KeyNotParsed err) = Text.unpack (keyErrorMessage err)

{- | The key as a string that 'parseKey' reads back: its modifiers in the
order @M-@, @M1-@ to @M5-@, @C-@, @S-@, then its character, or its
keysym's first xkbcommon name in angle brackets, such as @M-S-\<Return\>@.
-}
keyText :: Key -> Text
keyText (Key (Modifiers bits) keysym@(Keysym code)) = foldMap modifier modifierOrder <> keyPartText
  where
    modifier (index, prefix)
        | testBit bits index = prefix
        | otherwise = ""
    keyPartText
        | ownKey (fromIntegral code) = Text.singleton (chr (fromIntegral code))
        | otherwise = "<" <> fromMaybe (Text.pack (show code)) (Map.lookup keysym nameOf) <> ">"
    ownKey :: Int -> Bool
    ownKey n = (n >= 0x21 && n <= 0x7E) || (n >= 0xA0 && n <= 0xFF)

-- | The bit of each modifier, with its prefix, in the order 'keyText' writes them.
modifierOrder :: [(Int, Text)]
modifierOrder = [(7, "M-"), (2, "M1-"), (3, "M2-"), (4, "M3-"), (5, "M4-"), (6, "M5-"), (1, "C-"), (0, "S-")]

-- | The first xkbcommon name of each keysym, in the header's order.
nameOf :: Map.Map Keysym Text
nameOf = Map.fromListWith (\_ first -> first) [(keysym, name) | (name, keysym) <- keysymNames]

-- | The modifiers of the key.
keyModifiers :: Key -> Modifiers
keyModifiers = modifiersOf

-- | The keysym of the key.
keyKeysym :: Key -> Keysym
keyKeysym = keysymOf

{- | The key of the modifiers and the keysym, such as
@mod4 .|. shift # xK_p@.
-}
(#) :: Modifiers -> Keysym -> Key
(#) = Key

infix 4 #

{- | A set of modifiers. Join two sets with '.|.' or '<>', and write no
modifier as 'noModifiers' or 'mempty'. Each set of the eight modifiers is
a valid set.
-}
type Modifiers :: Type
newtype Modifiers = Modifiers Word8
    deriving stock (Show, Generic)
    deriving newtype (Eq, Ord, Bits)

-- | The modifiers of both sets, as '.|.' joins them.
instance Semigroup Modifiers where
    (<>) = (.|.)

-- | No modifier: 'noModifiers'.
instance Monoid Modifiers where
    mempty = noModifiers

-- | No modifier: the empty set.
noModifiers :: Modifiers
noModifiers = Modifiers zeroBits

-- | Shift, @S-@.
shift :: Modifiers
shift = Modifiers (bit 0)

-- | Control, @C-@.
ctrl :: Modifiers
ctrl = Modifiers (bit 1)

-- | Alt, which is Mod1, @M1-@.
alt :: Modifiers
alt = mod1

-- | Mod1, @M1-@: Alt.
mod1 :: Modifiers
mod1 = Modifiers (bit 2)

-- | Mod2, @M2-@.
mod2 :: Modifiers
mod2 = Modifiers (bit 3)

-- | Mod3, @M3-@.
mod3 :: Modifiers
mod3 = Modifiers (bit 4)

-- | Mod4, @M4-@: Super.
mod4 :: Modifiers
mod4 = Modifiers (bit 5)

-- | Mod5, @M5-@.
mod5 :: Modifiers
mod5 = Modifiers (bit 6)

{- | The session's mod, @M-@: Super on a session that owns the keyboard,
and Super+Alt in a nested window.
-}
modKey :: Modifiers
modKey = Modifiers (bit 7)

-- The bits of the modifiers, for the type-level parser. Each is the bit
-- of its term above.
type ShiftBit :: Natural
type ShiftBit = 1
type CtrlBit :: Natural
type CtrlBit = 2
type Mod1Bit :: Natural
type Mod1Bit = 4
type Mod2Bit :: Natural
type Mod2Bit = 8
type Mod3Bit :: Natural
type Mod3Bit = 16
type Mod4Bit :: Natural
type Mod4Bit = 32
type Mod5Bit :: Natural
type Mod5Bit = 64
type SessionBit :: Natural
type SessionBit = 128

{- | The key that the string names, checked while GHC builds the config:
a string that is no key is a compile error at the call, with a message
that says what is wrong.

> key "M-S-<Return>"
-}
key :: forall text -> (KeyLiteral text) => Key
key text = reflect (Proxy @(ParseKey text))

{- | A string that is a key, which 'key' takes. A string that is not is a
compile error that says why.
-}
type KeyLiteral :: Symbol -> Constraint
type KeyLiteral text = KnownKey (ParseKey text)

-- | A parsed key: its modifier bits and its keysym.
type KnownKey :: (Natural, Natural) -> Constraint
class KnownKey parsed where
    reflect :: Proxy parsed -> Key

instance (KnownNat modifiers, KnownNat keysym) => KnownKey '(modifiers, keysym) where
    reflect _ =
        Key
            (Modifiers (fromInteger (natVal (Proxy @modifiers))))
            (Keysym (fromInteger (natVal (Proxy @keysym))))

-- | The modifier bits and the keysym of the string, or a compile error.
type ParseKey :: Symbol -> (Natural, Natural)
type ParseKey text = Mods text 0 (UnconsSymbol text)

-- | Read the modifiers, then the key.
type Mods :: Symbol -> Natural -> Maybe (Char, Symbol) -> (Natural, Natural)
type family Mods text acc rest where
    Mods text _ 'Nothing = NotAKey text NoKeyReason
    Mods text acc ('Just '( 'M', after)) = AfterM text acc (UnconsSymbol after)
    Mods text acc ('Just '( 'C', after)) = AfterLetter text acc CtrlBit 'C' (UnconsSymbol after)
    Mods text acc ('Just '( 'S', after)) = AfterLetter text acc ShiftBit 'S' (UnconsSymbol after)
    Mods text acc ('Just '(c, after)) = KeyPart text acc c (UnconsSymbol after)

-- | After @C@ or @S@: a dash makes it a modifier, and the end makes it the key.
type AfterLetter :: Symbol -> Natural -> Natural -> Char -> Maybe (Char, Symbol) -> (Natural, Natural)
type family AfterLetter text acc modifier letter rest where
    AfterLetter text acc modifier _ ('Just '( '-', after)) = Mods text (With acc modifier) (UnconsSymbol after)
    AfterLetter text acc _ letter 'Nothing = '(acc, CharKeysym text letter)
    AfterLetter text _ _ _ _ = NotAKey text MissingDashReason

-- | After @M@: a dash, a digit from 1 to 5 and a dash, or the end.
type AfterM :: Symbol -> Natural -> Maybe (Char, Symbol) -> (Natural, Natural)
type family AfterM text acc rest where
    AfterM text acc ('Just '( '-', after)) = Mods text (With acc SessionBit) (UnconsSymbol after)
    AfterM text acc 'Nothing = '(acc, CharKeysym text 'M')
    AfterM text acc ('Just '(digit, after)) = AfterDigit text acc (DigitBit digit) (UnconsSymbol after)

-- | After @M@ and a digit: the digit's modifier needs a dash.
type AfterDigit :: Symbol -> Natural -> Maybe Natural -> Maybe (Char, Symbol) -> (Natural, Natural)
type family AfterDigit text acc modifier rest where
    AfterDigit text acc ('Just modifier) ('Just '( '-', after)) = Mods text (With acc modifier) (UnconsSymbol after)
    AfterDigit text _ _ _ = NotAKey text MissingDashReason

-- | The modifier of @M1@ to @M5@.
type DigitBit :: Char -> Maybe Natural
type family DigitBit digit where
    DigitBit '1' = 'Just Mod1Bit
    DigitBit '2' = 'Just Mod2Bit
    DigitBit '3' = 'Just Mod3Bit
    DigitBit '4' = 'Just Mod4Bit
    DigitBit '5' = 'Just Mod5Bit
    DigitBit _ = 'Nothing

-- | The modifier bits with one more modifier, which may be there already.
type With :: Natural -> Natural -> Natural
type With acc modifier = WithBit acc modifier (Mod (Div acc modifier) 2)

type WithBit :: Natural -> Natural -> Natural -> Natural
type family WithBit acc modifier has where
    WithBit acc _ 1 = acc
    WithBit acc modifier _ = acc + modifier

-- | The key after the modifiers: one character, or a name in angle brackets.
type KeyPart :: Symbol -> Natural -> Char -> Maybe (Char, Symbol) -> (Natural, Natural)
type family KeyPart text acc c rest where
    KeyPart text acc c 'Nothing = '(acc, CharKeysym text c)
    KeyPart text acc '<' rest = Bracket text acc "" rest
    KeyPart text _ _ _ = NotAKey text NotOneKeyReason

-- | The name inside angle brackets, up to the closing one at the end.
type Bracket :: Symbol -> Natural -> Symbol -> Maybe (Char, Symbol) -> (Natural, Natural)
type family Bracket text acc name rest where
    Bracket text acc name ('Just '( '>', "")) = WholeName text acc name (UnconsSymbol name)
    Bracket text _ _ ('Just '( '>', _)) = NotAKey text TextAfterNameReason
    Bracket text acc name ('Just '(c, after)) = Bracket text acc (AppendSymbol name (ConsSymbol c "")) (UnconsSymbol after)
    Bracket text _ _ 'Nothing = NotAKey text UnclosedNameReason

{- | The keysym of the whole name in angle brackets. A name of one character
that stands for its own key is a compile error: write the character itself.
-}
type WholeName :: Symbol -> Natural -> Symbol -> Maybe (Char, Symbol) -> (Natural, Natural)
type family WholeName text acc name first where
    WholeName text acc name ('Just '(c, "")) = OneCharacter text acc name c (InRanges (CharToNat c))
    WholeName text acc name _ = '(acc, Named text name (KeysymNamed name))

-- | A name of one character: refused if the character stands for its own key.
type OneCharacter :: Symbol -> Natural -> Symbol -> Char -> Bool -> (Natural, Natural)
type family OneCharacter text acc name c own where
    OneCharacter text _ _ c 'True = NotAKey text (Concat '["the keysym name '", ConsSymbol c "", "' ", OneCharacterNameReason])
    OneCharacter text acc name _ 'False = '(acc, Named text name (KeysymNamed name))

-- | The keysym of a name, or a compile error for a name xkbcommon does not have.
type Named :: Symbol -> Symbol -> Maybe Natural -> Natural
type family Named text name found where
    Named _ _ ('Just keysym) = keysym
    Named text name 'Nothing =
        TypeError ('Text (Concat '["not a key name: ", Quoted name, " in ", Quoted text, " (", UnknownNameReason, "). ", KeyForms]))

-- | The keysym of a character, which is its code point in the two ranges.
type CharKeysym :: Symbol -> Char -> Natural
type CharKeysym text c = InRange text c (CharToNat c) (InRanges (CharToNat c))

-- | Whether a code point is one of @!@ to @~@, or from U+00A0 to U+00FF.
type InRanges :: Natural -> Bool
type InRanges n = ((0x21 <=? n) && (n <=? 0x7E)) || ((0xA0 <=? n) && (n <=? 0xFF))

type InRange :: Symbol -> Char -> Natural -> Bool -> Natural
type family InRange text c n ok where
    InRange _ _ n 'True = n
    InRange text c _ 'False = NotAKey text (Concat '["the character '", ConsSymbol c "", "' ", NoKeysymReason])

-- | A compile error for a string that is no key, with the reason.
type NotAKey :: Symbol -> Symbol -> k
type NotAKey text reason = TypeError ('Text (Concat '["not a key: ", Quoted text, " (", reason, "). ", KeyForms]))

-- | The text in double quotes.
type Quoted :: Symbol -> Symbol
type Quoted text = AppendSymbol "\"" (AppendSymbol text "\"")

-- | The texts joined.
type Concat :: [Symbol] -> Symbol
type family Concat parts where
    Concat '[] = ""
    Concat (part ': rest) = AppendSymbol part (Concat rest)

-- The reasons, which both parsers give in their messages.
type NoKeyReason :: Symbol
type NoKeyReason = "no key after the modifiers"
type MissingDashReason :: Symbol
type MissingDashReason = "a modifier needs a dash"
type NotOneKeyReason :: Symbol
type NotOneKeyReason = "more than one character: write a keysym name in angle brackets"
type UnclosedNameReason :: Symbol
type UnclosedNameReason = "the keysym name has no closing >"
type TextAfterNameReason :: Symbol
type TextAfterNameReason = "text after the keysym name"
type UnknownNameReason :: Symbol
type UnknownNameReason = "xkbcommon has no keysym of that name"
type NoKeysymReason :: Symbol
type NoKeysymReason = "is no key of its own: write its keysym name in angle brackets"
type OneCharacterNameReason :: Symbol
type OneCharacterNameReason =
    "is one character: write the character itself, with no angle brackets, or an arrow key as <Left>, <Up>, <Right> or <Down>"
type KeyForms :: Symbol
type KeyForms =
    "A key is modifiers (M-, M1- to M5-, C-, S-), then one character or an xkbcommon keysym name in angle brackets, such as \"M-S-<Return>\"."

-- | Why text is no key: the text, and what is wrong with it.
type KeyError :: Type
data KeyError = KeyError
    { keyErrorText :: Text
    -- ^ The text.
    , keyErrorProblem :: KeyProblem
    -- ^ What is wrong with it.
    }
    deriving stock (Eq, Show)

-- | What is wrong with text that is no key.
type KeyProblem :: Type
data KeyProblem
    = -- | Nothing follows the modifiers.
      NoKey
    | -- | A modifier has no dash, as in @C-Ms@.
      MissingDash
    | -- | The key is more than one character and not in angle brackets.
      NotOneKey
    | -- | A keysym name has no closing @>@.
      UnclosedName
    | -- | Text follows the closing @>@ of a keysym name.
      TextAfterName
    | -- | xkbcommon has no keysym of the name.
      UnknownName Text
    | -- | The character is not one that stands for its own key, such as a space.
      NoKeysym Char
    | {- | The keysym name is one character that stands for its own key, as
      in @M-\<L\>@, which EZConfig reads as the left arrow key.
      -}
      OneCharacterName Char
    deriving stock (Eq, Show)

-- | The error as a message that names the text and the forms of a key.
keyErrorMessage :: KeyError -> Text
keyErrorMessage (KeyError text problem) = case problem of
    UnknownName name ->
        mconcat ["not a key name: ", quoted name, " in ", quoted text, " (", reason UnknownNameReason, "). ", reason KeyForms]
    NoKeysym c -> notAKey (mconcat ["the character '", Text.singleton c, "' ", reason NoKeysymReason])
    OneCharacterName c -> notAKey (mconcat ["the keysym name '", Text.singleton c, "' ", reason OneCharacterNameReason])
    NoKey -> notAKey (reason NoKeyReason)
    MissingDash -> notAKey (reason MissingDashReason)
    NotOneKey -> notAKey (reason NotOneKeyReason)
    UnclosedName -> notAKey (reason UnclosedNameReason)
    TextAfterName -> notAKey (reason TextAfterNameReason)
  where
    notAKey why = mconcat ["not a key: ", quoted text, " (", why, "). ", reason KeyForms]
    quoted :: Text -> Text
    quoted shown = "\"" <> shown <> "\""

-- | The text of a reason.
reason :: forall why -> (KnownSymbol why) => Text
reason why = Text.pack (symbolVal (Proxy @why))

{- | The key that the text names, in the syntax of 'key'. This is the
parser for text that arrives at run time.
-}
parseKey :: Text -> Either KeyError Key
parseKey text = mods noModifiers (Text.unpack text)
  where
    failing :: KeyProblem -> Either KeyError a
    failing = Left . KeyError text
    mods acc = \case
        [] -> failing NoKey
        'M' : after -> afterM acc after
        'C' : after -> afterLetter acc ctrl 'C' after
        'S' : after -> afterLetter acc shift 'S' after
        c : after -> keyPart acc c after
    afterLetter acc modifier letter = \case
        '-' : after -> mods (acc .|. modifier) after
        [] -> Key acc <$> charKeysym letter
        _ -> failing MissingDash
    afterM acc = \case
        '-' : after -> mods (acc .|. modKey) after
        [] -> Key acc <$> charKeysym 'M'
        digit : '-' : after | Just modifier <- digitModifier digit -> mods (acc .|. modifier) after
        _ -> failing MissingDash
    keyPart acc c = \case
        [] -> Key acc <$> charKeysym c
        after | c == '<' -> bracket acc [] after
        _ -> failing NotOneKey
    bracket acc name = \case
        ['>'] -> case name of
            [c] | inRanges (ord c) -> failing (OneCharacterName c)
            _ -> Key acc <$> named (Text.pack (reverse name))
        '>' : _ -> failing TextAfterName
        c : after -> bracket acc (c : name) after
        [] -> failing UnclosedName
    named name = maybe (failing (UnknownName name)) Right (Map.lookup name byName)
    charKeysym c
        | inRanges (ord c) = Right (Keysym (fromIntegral (ord c)))
        | otherwise = failing (NoKeysym c)
    inRanges :: Int -> Bool
    inRanges n = (n >= 0x21 && n <= 0x7E) || (n >= 0xA0 && n <= 0xFF)

-- | The modifier of a digit from 1 to 5, after @M@.
digitModifier :: Char -> Maybe Modifiers
digitModifier = \case
    '1' -> Just mod1
    '2' -> Just mod2
    '3' -> Just mod3
    '4' -> Just mod4
    '5' -> Just mod5
    _ -> Nothing

-- | The keysym of each xkbcommon name.
byName :: Map.Map Text Keysym
byName = Map.fromList keysymNames
