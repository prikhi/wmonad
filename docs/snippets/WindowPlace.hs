{- | The architecture doc's sketch of how the model stores a window and a
tag, with stand-in types so the sketch typechecks. The lines between the
snippet markers appear in docs/architecture.md exactly as written here.
-}
module WindowPlace (TagId (..), Window (..), Tag (..), Slot (..), Output (..)) where

import Data.List.NonEmpty (NonEmpty)

data OutputId

data TagName

data WindowId

data WindowProps

data Order a

data Rect

-- snippet: window-place
-- The stored shape, public only in WMonad.Unstable.Model.
data TagId = TagId {tagOutput :: !OutputId, tagName :: !TagName}
data Window = Window
    { windowProps :: !WindowProps
    , windowOutput :: !OutputId -- the home output of all its tags
    , windowTagNames :: !(NonEmpty TagName) -- head = primary
    }
newtype Tag = Tag {tagOrder :: Order Slot} -- empty, or with one focus
newtype Slot = Single WindowId -- a group of windows can join later
data Output = Output
    { outputRect :: !Rect
    , outputViews :: ![TagName] -- its own tags that it shows
    }

-- end snippet
