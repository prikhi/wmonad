{-# LANGUAGE RequiredTypeArguments #-}
{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}

{- | The texts an assertion takes, checked while the test compiles.

A hint is a string literal in the test. A literal that says nothing stops
the build at the call, with a message that says why: it is empty, it is
only spaces, or it starts or ends with a space.
-}
module Test.Assert.Hint (
    Hint,
    hintText,
) where

import Data.Kind (Constraint)
import Data.Proxy (Proxy (Proxy))
import GHC.TypeLits (ErrorMessage (Text), KnownSymbol, Symbol, TypeError, UnconsSymbol, symbolVal)

{- | A string literal that says something: it is not empty, and it has no
space, tab or line break at either end.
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
    AfterFirst text 'False _ = ToEnd text (UnconsSymbol text)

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

-- | Walk to the last character, which must be no space.
type ToEnd :: Symbol -> Maybe (Char, Symbol) -> Symbol
type family ToEnd text rest where
    ToEnd text 'Nothing = text
    ToEnd text ('Just '(c, "")) = EndsInInk text (IsSpace c)
    ToEnd text ('Just '(_, rest)) = ToEnd text (UnconsSymbol rest)

type EndsInInk :: Symbol -> Bool -> Symbol
type family EndsInInk text lastIsSpace where
    EndsInInk _ 'True = TypeError ('Text "This hint ends with a space. Take the space away.")
    EndsInInk text 'False = text

-- | A space, a tab or a line break.
type IsSpace :: Char -> Bool
type family IsSpace c where
    IsSpace ' ' = 'True
    IsSpace '\t' = 'True
    IsSpace '\n' = 'True
    IsSpace '\r' = 'True
    IsSpace _ = 'False
