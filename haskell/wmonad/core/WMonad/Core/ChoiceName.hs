{- | The name of a named choice: a config value that is a function, such
as which window gets the focus when a window leaves a tag. A config
check, the docs and a failing test show a choice by its name (ADR 0015).
-}
module WMonad.Core.ChoiceName (
    ChoiceName,
    mkChoiceName,
    choiceNameText,
    builtIn,
) where

import Data.Kind (Type)
import Data.Text (Text)
import GHC.Generics (Generic)
import WMonad.Core.Name (NameError, checkName)

-- | A choice's name, such as @neighbor@. It is not empty and has no control character.
type ChoiceName :: Type
newtype ChoiceName = ChoiceName Text
    deriving stock (Eq, Ord, Show, Generic)

-- | A choice name, or the reason the text cannot be one.
mkChoiceName :: Text -> Either NameError ChoiceName
mkChoiceName = fmap ChoiceName . checkName

-- | The name's text.
choiceNameText :: ChoiceName -> Text
choiceNameText (ChoiceName name) = name

{- | The name of one of the library's own choices. Its text is written in
the library and follows the name rule, which a test checks for each one.
-}
builtIn :: Text -> ChoiceName
builtIn = ChoiceName
