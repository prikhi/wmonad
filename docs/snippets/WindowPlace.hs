{- | The architecture doc's sketch of how the model stores a window and a
tag, with stand-in types so the sketch typechecks. The lines between the
snippet markers appear in docs/architecture.md exactly as written here.
-}
module WindowPlace (TagId (..), Window (..), Placement (..), Home (..), FloatPlace (..), Spot (..), Output (..)) where

data OutputId

data TagName

data WindowProps

data Spots

data Views

data Rect

data FloatRect

-- snippet: window-place
-- The stored shape, private to the core.
data TagId = TagId {tagOutput :: !OutputId, tagName :: !TagName}
data Window = Window
    { windowProps :: !WindowProps
    , windowPlacement :: !Placement
    }
data Placement
    = Placed !Home
    | Waiting !Integer !(Maybe FloatPlace) -- no output yet; the lowest opened first
data Home = Home
    { homeOutput :: !OutputId -- the home output of all its tags
    , homeSpots :: !Spots -- a Spot per TagName, never empty
    , homeFloat :: !(Maybe FloatPlace) -- Nothing while its layout places it
    }
data FloatPlace = FloatPlace
    { floatRect :: !FloatRect -- its middle as a part of its output, its size
    , floatRaisedAt :: !Integer -- the highest of all floats lies on top
    }
data Spot = Spot
    { spotRank :: !Integer -- lower comes first on the tag
    , spotFocusedAt :: !Integer -- the highest has the tag's focus
    }
data Output = Output
    { outputRect :: !Rect
    , outputFocusedAt :: !Integer -- the highest has the focus
    , outputViews :: !Views -- a rank per TagName it shows, one pointed
    }

-- end snippet
