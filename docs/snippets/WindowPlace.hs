{- | The architecture doc's sketch of how the model stores a window and a
tag, with stand-in types so the sketch typechecks. The lines between the
snippet markers appear in docs/architecture.md exactly as written here.
-}
module WindowPlace (TagId (..), Window (..), Spot (..), Output (..)) where

data OutputId

data TagName

data WindowProps

data Spots

data Rect

-- snippet: window-place
-- The stored shape, public only in WMonad.Unstable.Model.
data TagId = TagId {tagOutput :: !OutputId, tagName :: !TagName}
data Window = Window
    { windowProps :: !WindowProps
    , windowOutput :: !OutputId -- the home output of all its tags
    , windowSpots :: !Spots -- a Spot per TagName, never empty
    }
data Spot = Spot
    { spotRank :: !Integer -- lower comes first on the tag
    , spotFocus :: !Integer -- the highest has the tag's focus
    }
data Output = Output
    { outputRect :: !Rect
    , outputViews :: ![TagName] -- its own tags that it shows
    }

-- end snippet
