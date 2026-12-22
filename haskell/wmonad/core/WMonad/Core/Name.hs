{- | The rule every name in the model follows: a tag's name, an output's
key, a layout's name. A name is not empty and has no control character.
-}
module WMonad.Core.Name (
    NameError (..),
    checkName,
) where

import Data.Char (isControl)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Text qualified as Text

-- | Why a text cannot be a name.
type NameError :: Type
data NameError
    = -- | The text is empty.
      EmptyName
    | -- | The text holds this control character.
      ControlCharacter !Char
    deriving stock (Eq, Show)

-- | The text, if it can be a name, or the reason it cannot.
checkName :: Text -> Either NameError Text
checkName name
    | Text.null name = Left EmptyName
    | otherwise = maybe (Right name) (Left . ControlCharacter) (Text.find isControl name)
