{- | A keysym: the number that xkbcommon gives the symbol of a key, such
as Return or the letter a.
-}
module WMonad.Core.Keysym (
    Keysym (..),
) where

import Data.Kind (Type)
import Data.Word (Word32)
import GHC.Generics (Generic)

{- | A keysym of xkbcommon. Only the generated names of
"WMonad.Core.Keysyms" and the key parsers of "WMonad.Core.Key" make one,
so each keysym has an xkbcommon name.
-}
type Keysym :: Type
newtype Keysym = Keysym Word32
    deriving stock (Eq, Ord, Show, Generic)
