{- | The names of tags and outputs, and a tag's identity.

A tag belongs to an output. Its identity is its home output plus its name,
so two outputs can each have a tag called @www@ (ADR 0025).
-}
module WMonad.Core.Model.Tag (
    -- * Names
    NameError (..),
    TagName,
    mkTagName,
    tagNameText,
    defaultTagNames,

    -- * Outputs
    OutputId,
    mkOutputId,
    outputIdText,

    -- * Tags
    TagId (..),
) where

import Data.Char (isControl)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Text (Text)
import Data.Text qualified as Text

-- | Why a text cannot name a tag or an output.
type NameError :: Type
data NameError
    = -- | The text is empty.
      EmptyName
    | -- | The text holds this control character.
      ControlCharacter !Char
    deriving stock (Eq, Show)

-- | A tag's name, such as @www@. It is not empty and has no control character.
type TagName :: Type
newtype TagName = TagName Text
    deriving stock (Eq, Ord, Show)

-- | A tag name, or the reason the text cannot be one.
mkTagName :: Text -> Either NameError TagName
mkTagName = fmap TagName . checkName

-- | The name's text.
tagNameText :: TagName -> Text
tagNameText (TagName name) = name

-- | The tags of a config that names none: @1@ to @9@.
defaultTagNames :: NonEmpty TagName
defaultTagNames = fmap (TagName . Text.singleton) ('1' :| ['2' .. '9'])

{- | An output's stable key. It names the output whether the output is
connected or not, so the output's tags outlive an unplug. It is not empty
and has no control character.
-}
type OutputId :: Type
newtype OutputId = OutputId Text
    deriving stock (Eq, Ord, Show)

-- | An output's key, or the reason the text cannot be one.
mkOutputId :: Text -> Either NameError OutputId
mkOutputId = fmap OutputId . checkName

-- | The key's text.
outputIdText :: OutputId -> Text
outputIdText (OutputId key) = key

-- | A tag: its home output and its name.
type TagId :: Type
data TagId = TagId
    { tagOutput :: !OutputId
    -- ^ The output the tag belongs to.
    , tagName :: !TagName
    -- ^ The name. It is unique on that output.
    }
    deriving stock (Eq, Ord, Show)

checkName :: Text -> Either NameError Text
checkName name
    | Text.null name = Left EmptyName
    | otherwise = maybe (Right name) (Left . ControlCharacter) (Text.find isControl name)
