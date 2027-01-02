{-# LANGUAGE TypeFamilies #-}
{-# LANGUAGE UndecidableInstances #-}

{- | The compile-time rule that a config holds its code only in
'ConfigCode' (@docs\/architecture.md@, section 5.1), so that every throw
of config code names its layout or choice.

'NoRawFunctions' walks a type's 'Generic' shape, field by field, into
each type a field holds, once each. A function type anywhere in it is a
compile error that names the field. A 'ConfigCode' ends the walk there,
as do the plain types listed in 'Check'. A type with no 'Generic'
instance and not listed stops the build with GHC's own error.
-}
module WMonad.Core.NoRawFunctions (
    NoRawFunctions,
    noRawFunctions,
) where

import Data.Int (Int64)
import Data.Kind (Constraint, Type)
import Data.Proxy (Proxy (Proxy))
import Data.Ratio (Ratio)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32, Word64, Word8)
import GHC.Generics (C, D, K1, M1, Meta (MetaData, MetaSel), Rep, S, U1, V1, type (:*:), type (:+:))
import GHC.TypeError (ErrorMessage (Text), TypeError)
import GHC.TypeLits (AppendSymbol, KnownSymbol, Symbol, symbolVal)
import Numeric.Natural (Natural)
import WMonad.Core.ConfigCode (ConfigCode)

{- | A constraint that holds for a type with no raw function in it, and is
a compile error naming the field that holds one for any other.
-}
type NoRawFunctions :: Type -> Constraint
type NoRawFunctions a = KnownSymbol (Verdict (Check 'Nothing "" '[] a))

{- | The rule's verdict on a type, as text: 'NoRawFunctions' makes a type
that breaks the rule a compile error, so a call that compiles always
gives the same text.
-}
noRawFunctions :: forall a. (NoRawFunctions a) => Proxy a -> Text
noRawFunctions _ = Text.pack (symbolVal (Proxy @(Verdict (Check 'Nothing "" '[] a))))

type Verdict :: Bool -> Symbol
type family Verdict clean where
    Verdict 'True = "no raw function"

-- | Both checks hold. A compile error in either one stays in the result.
type Both :: Bool -> Bool -> Bool
type family Both first second where
    Both 'True second = second

{- | Whether a type holds no raw function: the type @a@, met in the field
@field@ of the type named @owner@, with the types already walked in
@seen@.
-}
type Check :: Maybe Symbol -> Symbol -> [Type] -> Type -> Bool
type family Check field owner seen a where
    Check _ _ _ (ConfigCode _) = 'True
    Check field owner _ (_ -> _) = TypeError ('Text (RawFunction field owner))
    Check _ _ _ Text = 'True
    Check _ _ _ Char = 'True
    Check _ _ _ Int = 'True
    Check _ _ _ Int64 = 'True
    Check _ _ _ Integer = 'True
    Check _ _ _ Natural = 'True
    Check _ _ _ Word8 = 'True
    Check _ _ _ Word32 = 'True
    Check _ _ _ Word64 = 'True
    Check _ _ _ Double = 'True
    Check field owner seen (Ratio a) = Check field owner seen a
    Check field owner seen a = Visit field owner seen a (Elem a seen)

-- | Walk a type's shape unless it was walked already, as a type that holds itself is.
type Visit :: Maybe Symbol -> Symbol -> [Type] -> Type -> Bool -> Bool
type family Visit field owner seen a walked where
    Visit _ _ _ _ 'True = 'True
    Visit field owner seen a 'False = Shape field owner (a ': seen) (Rep a)

type Elem :: Type -> [Type] -> Bool
type family Elem a types where
    Elem _ '[] = 'False
    Elem a (a ': _) = 'True
    Elem a (_ ': rest) = Elem a rest

{- | Whether each field of a type's 'Generic' shape holds no raw function.
The shape names its type, which owns the fields under it. A field without
a name, as in a constructor that is no record, keeps the name of the
field that holds its type.
-}
type Shape :: Maybe Symbol -> Symbol -> [Type] -> (Type -> Type) -> Bool
type family Shape field owner seen shape where
    Shape field _ seen (M1 D ('MetaData name _ _ _) shape) = Shape field name seen shape
    Shape field owner seen (M1 C _ shape) = Shape field owner seen shape
    Shape _ owner seen (M1 S ('MetaSel ('Just name) _ _ _) (K1 _ a)) = Check ('Just name) owner seen a
    Shape field owner seen (M1 S ('MetaSel 'Nothing _ _ _) (K1 _ a)) = Check field owner seen a
    Shape field owner seen (left :*: right) = Both (Shape field owner seen left) (Shape field owner seen right)
    Shape field owner seen (left :+: right) = Both (Shape field owner seen left) (Shape field owner seen right)
    Shape _ _ _ U1 = 'True
    Shape _ _ _ V1 = 'True

-- | The text of the compile error for a raw function in a field.
type RawFunction :: Maybe Symbol -> Symbol -> Symbol
type RawFunction field owner =
    AppendSymbol
        "The config holds a raw function in "
        ( AppendSymbol
            (FieldWords field)
            ( AppendSymbol
                " of the type "
                (AppendSymbol owner ". Hold config code in ConfigCode through the constructors of a layout or a named choice, so that a throw in it names it.")
            )
        )

type FieldWords :: Maybe Symbol -> Symbol
type family FieldWords field where
    FieldWords ('Just name) = AppendSymbol "the field " name
    FieldWords 'Nothing = "a field without a name"
