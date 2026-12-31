{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | Config shapes that hold a raw function, which must not compile
("WMonad.Core.NoRawFunctions"). This module defers its type errors to
run time, so a test can hold the message of each.
-}
module BadConfigs (
    RawPick (..),
    Holder (..),
    Positional (..),
    rawField,
    rawInside,
    rawPositional,
) where

import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import GHC.Generics (Generic)
import WMonad.Core.NoRawFunctions (noRawFunctions)

-- | A choice that holds its pick as a plain function.
type RawPick :: Type
data RawPick = RawPick
    { rawName :: Text
    , rawPick :: Int -> Bool
    }
    deriving stock (Generic)

-- | A record that holds a 'RawPick' inside a 'Maybe'.
type Holder :: Type
data Holder = Holder
    { holderTags :: [Text]
    , holderPick :: Maybe RawPick
    }
    deriving stock (Generic)

-- | A raw function in a field without a name.
type Positional :: Type
newtype Positional = Positional (Int -> Int)
    deriving stock (Generic)

-- | The rule's verdict on 'RawPick': a compile error, deferred.
rawField :: Text
rawField = noRawFunctions (Proxy @RawPick)

-- | The rule's verdict on 'Holder': a compile error, deferred.
rawInside :: Text
rawInside = noRawFunctions (Proxy @Holder)

-- | The rule's verdict on 'Positional': a compile error, deferred.
rawPositional :: Text
rawPositional = noRawFunctions (Proxy @Positional)
