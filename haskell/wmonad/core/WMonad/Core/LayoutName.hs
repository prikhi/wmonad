{- | The name of a layout, such as @tall@. Code and the status bar tell
layouts apart by it, and a layout's config code is blamed by it
("WMonad.Core.ConfigCode"). "WMonad.Core.Layout" re-exports it.
-}
module WMonad.Core.LayoutName (
    LayoutName,
    mkLayoutName,
    layoutNameText,
    builtInLayoutName,
) where

import Data.Kind (Type)
import Data.Text (Text)
import GHC.Generics (Generic)
import WMonad.Core.Name (NameError, checkName)

{- | A layout's stable name, such as @tall@. Code and the status bar tell
layouts apart by it. It is not empty and has no control character.
-}
type LayoutName :: Type
newtype LayoutName = LayoutName Text
    deriving stock (Eq, Ord, Show, Generic)

-- | A layout name, or the reason the text cannot be one.
mkLayoutName :: Text -> Either NameError LayoutName
mkLayoutName = fmap LayoutName . checkName

-- | The name's text.
layoutNameText :: LayoutName -> Text
layoutNameText (LayoutName name) = name

{- | The name of one of the library's own layouts, or of one it makes from
another, such as a mirrored one. Its text is written in the library and
follows the name rule.
-}
builtInLayoutName :: Text -> LayoutName
builtInLayoutName = LayoutName
