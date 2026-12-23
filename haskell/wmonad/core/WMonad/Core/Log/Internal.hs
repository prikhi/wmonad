{-# LANGUAGE RequiredTypeArguments #-}
{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}
-- 'target' takes 'ValidTarget' only for GHC to check it; no code uses it.
{-# OPTIONS_GHC -Wno-redundant-constraints #-}

{- | The compile-time check of a log target written as a literal
(@docs\/adr\/0032-config-literals-are-checked-at-compile-time.md@).

'TargetProblem' walks a type-level string and names what is wrong with it
as a target, the same rule 'WMonad.Core.Log.parseTarget' applies at run
time: dotted segments of lower-case letters, digits and underscores, the
first starting with a letter, at most 64 bytes, under the root @wm@ or
@user@ (@docs\/agents\/logging.md@, "Targets").
'ValidTarget' turns a problem into a compile error at the call.
-}
module WMonad.Core.Log.Internal (
    Target (..),
    targetText,
    target,
    TargetProblem,
    ValidTarget,
    maxTargetBytes,
) where

import Data.Kind (Constraint, Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Type.Bool (If, type (&&), type (||))
import Data.Type.Ord (type (<=?))
import GHC.TypeError (ErrorMessage (Text), TypeError)
import GHC.TypeLits (AppendSymbol, KnownSymbol, Nat, Symbol, UnconsSymbol, symbolVal, type (+))

{- | Where a record comes from: dotted segments under @wm@, for the
library and the runtime, or @user@, for config code.
-}
type Target :: Type
newtype Target = Target Text
    deriving stock (Eq, Ord, Show)

-- | The target as its dotted text.
targetText :: Target -> Text
targetText (Target text) = text

{- | A target written in a config, such as @target "user.layout"@. GHC
checks the text while it builds the config, and a text that is no target
is a compile error at the call that says what is wrong.
-}
target :: forall (s :: Symbol) -> (KnownSymbol s, ValidTarget s) => Target
target s = Target (Text.pack (symbolVal (Proxy @s)))

-- | The most bytes a target holds.
maxTargetBytes :: Int
maxTargetBytes = 64

{- | What is wrong with @s@ as a log target, or @'Nothing@. The reasons are
the texts 'WMonad.Core.Log.describeTargetError' gives at run time.
-}
type TargetProblem :: Symbol -> Maybe Symbol
type family TargetProblem s where
    TargetProblem s = OrRoot (First (UnconsSymbol s)) s

{- | A constraint that holds for a valid target, and is a compile error
naming the problem for any other.
-}
type ValidTarget :: Symbol -> Constraint
type family ValidTarget s where
    ValidTarget s = Report s (TargetProblem s)

type Report :: Symbol -> Maybe Symbol -> Constraint
type family Report s problem where
    Report _ 'Nothing = ()
    Report s ('Just reason) = TypeError ('Text (AppendSymbol "not a log target: \"" (AppendSymbol s (AppendSymbol "\" (" (AppendSymbol reason ")")))))

-- | The grammar's problem, or else the root's.
type OrRoot :: Maybe Symbol -> Symbol -> Maybe Symbol
type family OrRoot grammar s where
    OrRoot ('Just reason) _ = 'Just reason
    OrRoot 'Nothing s = If (IsRoot "wm" s || IsRoot "user" s) 'Nothing ('Just "it starts with neither wm nor user")

-- | At the first byte.
type First :: Maybe (Char, Symbol) -> Maybe Symbol
type family First m where
    First 'Nothing = 'Just "it is empty"
    First ('Just '(c, rest)) = FirstIs (Lower c) rest

type FirstIs :: Bool -> Symbol -> Maybe Symbol
type family FirstIs lower rest where
    FirstIs 'True rest = Rest (UnconsSymbol rest) 1
    FirstIs 'False _ = 'Just "it starts with a character other than a-z"

-- | At the start of a later segment, after @n@ bytes.
type Start :: Maybe (Char, Symbol) -> Nat -> Maybe Symbol
type family Start m n where
    Start 'Nothing _ = 'Just "it has an empty segment"
    Start ('Just '( '.', _)) _ = 'Just "it has an empty segment"
    Start ('Just '(c, rest)) n = Within (64 <=? n) c rest n

{- | Inside a segment, after @n@ bytes. A byte past the 64th ends the walk,
so a text of any length reads as too long rather than overflowing GHC's
reduction depth, one step a byte.
-}
type Rest :: Maybe (Char, Symbol) -> Nat -> Maybe Symbol
type family Rest m n where
    Rest 'Nothing _ = 'Nothing
    Rest ('Just '( '.', rest)) n = Dot (64 <=? n) rest n
    Rest ('Just '(c, rest)) n = Within (64 <=? n) c rest n

{- | A dot after @n@ bytes, then @rest@. Each step matches on its condition
before it recurses, as GHC may reduce both arms of an 'If'.
-}
type Dot :: Bool -> Symbol -> Nat -> Maybe Symbol
type family Dot full rest n where
    Dot 'True _ _ = 'Just "it is over 64 bytes"
    Dot 'False rest n = Start (UnconsSymbol rest) (n + 1)

-- | The byte @c@ of a segment after @n@ bytes, then @rest@.
type Within :: Bool -> Char -> Symbol -> Nat -> Maybe Symbol
type family Within full c rest n where
    Within 'True _ _ _ = 'Just "it is over 64 bytes"
    Within 'False c rest n = Byte (Inner c) rest n

type Byte :: Bool -> Symbol -> Nat -> Maybe Symbol
type family Byte inner rest n where
    Byte 'True rest n = Rest (UnconsSymbol rest) (n + 1)
    Byte 'False _ _ = 'Just "it holds a character other than a-z, 0-9, _ and ."

-- | A byte a segment may hold.
type Inner :: Char -> Bool
type Inner c = Lower c || Digit c || IsUnderscore c

type Lower :: Char -> Bool
type Lower c = 'a' <=? c && c <=? 'z'

type Digit :: Char -> Bool
type Digit c = '0' <=? c && c <=? '9'

type IsUnderscore :: Char -> Bool
type family IsUnderscore c where
    IsUnderscore '_' = 'True
    IsUnderscore _ = 'False

-- | Whether @s@ is the root @root@, or starts with it and a dot.
type IsRoot :: Symbol -> Symbol -> Bool
type family IsRoot root s where
    IsRoot root s = Prefix (UnconsSymbol root) (UnconsSymbol s)

type Prefix :: Maybe (Char, Symbol) -> Maybe (Char, Symbol) -> Bool
type family Prefix root s where
    Prefix 'Nothing 'Nothing = 'True
    Prefix 'Nothing ('Just '( '.', _)) = 'True
    Prefix ('Just '(c, root)) ('Just '(c, s)) = Prefix (UnconsSymbol root) (UnconsSymbol s)
    Prefix _ _ = 'False
