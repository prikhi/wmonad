{-# LANGUAGE DataKinds #-}
{-# OPTIONS_GHC -fdefer-type-errors -Wno-deferred-type-errors #-}

{- | What must not compile: config shapes that hold a raw function
("WMonad.Core.NoRawFunctions"), and a borders choice's name as a record
field. This module defers its type errors to run time, so a test can
hold the message of each.
-}
module BadConfigs (
    RawPick (..),
    Holder (..),
    Positional (..),
    rawField,
    rawInside,
    rawPositional,
    smartName,
    smartNameField,
) where

import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import GHC.Generics (Generic)
import GHC.Records (getField)
import WMonad.Core.NoRawFunctions (noRawFunctions)
import WMonad.Layout (ChoiceName, bordersName, smartBorders)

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

-- | The name of 'smartBorders', read with the public function.
smartName :: ChoiceName
smartName = bordersName smartBorders

{- | The same name read as a record field, which must be a compile error,
deferred. GHC has this instance exactly where a config could also write
@smartBorders{bordersName = name}@, and that update's own error cannot be
deferred.
-}
smartNameField :: ChoiceName
smartNameField = getField @"bordersName" smartBorders
