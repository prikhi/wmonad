{-# LANGUAGE RequiredTypeArguments #-}
{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}

{- | The texts an assertion takes, checked while the test compiles.

A hint is a string literal in the test. A literal that says nothing stops
the build at the call, with a message that says why: it is empty, it is
only spaces, it starts or ends with a space, or it is too long.
-}
module Test.Assert.Hint (
    Hint,
    hintText,
    isHintSpace,
) where

import Data.Kind (Constraint)
import Data.Proxy (Proxy (Proxy))
import GHC.TypeLits (ErrorMessage (Text), KnownSymbol, Natural, Symbol, TypeError, UnconsSymbol, symbolVal, type (-))

{- | A string literal that says something: it is not empty, and it has no
space, tab or line break at either end, and it has 80 characters at
most.
-}
type Hint :: Symbol -> Constraint
type Hint text = KnownSymbol (Checked text)

-- | The literal as a string.
hintText :: forall text -> (Hint text) => String
hintText text = symbolVal (Proxy @(Checked text))

-- | The text itself when it says something, and a compile error when not.
type Checked :: Symbol -> Symbol
type Checked text = FromFirst text (UnconsSymbol text)

type FromFirst :: Symbol -> Maybe (Char, Symbol) -> Symbol
type family FromFirst text rest where
    FromFirst _ 'Nothing = TypeError ('Text "This hint is empty. Say what the value is, such as \"the parsed reply\".")
    FromFirst text ('Just '(c, rest)) = AfterFirst text (IsSpace c) (UnconsSymbol rest)

{- | What follows the first character. A space there starts a text of
only spaces, or a text with a space at its start.
-}
type AfterFirst :: Symbol -> Bool -> Maybe (Char, Symbol) -> Symbol
type family AfterFirst text firstIsSpace rest where
    AfterFirst _ 'True rest = SpaceAtStart (HasInk rest)
    AfterFirst text 'False _ = ToEnd text MaxLength (UnconsSymbol text)

-- | Whether a character that is no space is left.
type HasInk :: Maybe (Char, Symbol) -> Bool
type family HasInk rest where
    HasInk 'Nothing = 'False
    HasInk ('Just '(c, rest)) = InkOr (IsSpace c) (UnconsSymbol rest)

type InkOr :: Bool -> Maybe (Char, Symbol) -> Bool
type family InkOr isSpace rest where
    InkOr 'False _ = 'True
    InkOr 'True rest = HasInk rest

type SpaceAtStart :: Bool -> Symbol
type family SpaceAtStart hasInk where
    SpaceAtStart 'True = TypeError ('Text "This hint starts with a space. Take the space away.")
    SpaceAtStart 'False = TypeError ('Text "This hint is only spaces. Say what the value is, such as \"the parsed reply\".")

{- | Walk to the last character, which must be no space. The walk gives up
after 'MaxLength' characters: the compiler takes one step for each, and
it has a limit of its own, with a message that names no hint.
-}
type ToEnd :: Symbol -> Natural -> Maybe (Char, Symbol) -> Symbol
type family ToEnd text left rest where
    ToEnd text _ 'Nothing = text
    ToEnd _ 0 _ = TypeError ('Text "This hint is longer than 80 characters. Say what the value is in fewer words, and give the rest to `withDetail`.")
    ToEnd text _ ('Just '(c, "")) = EndsInInk text (IsSpace c)
    ToEnd text left ('Just '(_, rest)) = ToEnd text (left - 1) (UnconsSymbol rest)

-- | The most characters a hint may have.
type MaxLength :: Natural
type MaxLength = 80

type EndsInInk :: Symbol -> Bool -> Symbol
type family EndsInInk text lastIsSpace where
    EndsInInk _ 'True = TypeError ('Text "This hint ends with a space. Take the space away.")
    EndsInInk text 'False = text

{- | A character that a hint must not start or end with: a space, a tab,
a line break, a form feed or a no-break space. "Test.Assert" trims a
detail by the same characters.
-}
type IsSpace :: Char -> Bool
type family IsSpace c where
    IsSpace ' ' = 'True
    IsSpace '\t' = 'True
    IsSpace '\n' = 'True
    IsSpace '\r' = 'True
    IsSpace '\f' = 'True
    IsSpace '\v' = 'True
    IsSpace '\xA0' = 'True
    IsSpace _ = 'False

-- | Whether a hint must not start or end with the character, as 'IsSpace' says for a literal.
isHintSpace :: Char -> Bool
isHintSpace c = c `elem` " \t\n\r\f\v\xA0"
