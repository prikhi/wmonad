{- | How the model is stored. This shape may change in any release.

"WMonad.Core.Model" builds and reads these values and keeps them valid.
Code that builds one by hand must keep 'WMonad.Core.Model.validModel'
empty itself.
-}
module WMonad.Core.Model.Unstable (
    Model (..),
    Window (..),
    Tag (..),
    Output (..),
    Slot (..),
) where

import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty)
import Data.Map.Strict (Map)
import WMonad.Core.Layout (Rect)
import WMonad.Core.Model.Order (Order)
import WMonad.Core.Model.Tag (OutputId, TagId, TagName)
import WMonad.Core.Model.Window (WindowId, WindowProps)
import WMonad.Core.Random (Gen)
import WMonad.Core.Time (Time)

-- | The window manager's state.
type Model :: Type
data Model = Model
    { modelWindows :: !(Map WindowId Window)
    -- ^ Every window.
    , modelTags :: !(Map TagId Tag)
    -- ^ Every tag. A tag may belong to an output that is not connected.
    , modelOutputs :: !(Map OutputId Output)
    -- ^ The connected outputs.
    , modelFocus :: !(Maybe OutputId)
    -- ^ The output with the focus. It is set whenever an output is connected.
    , modelNow :: !Time
    -- ^ The time of the last event.
    , modelGen :: !Gen
    -- ^ The generator for layouts.
    }
    deriving stock (Show)

{- | What the model keeps for one window. A window's tags share one home
output, so the output is stored once.
-}
type Window :: Type
data Window = Window
    { windowProps :: !WindowProps
    -- ^ What the window's program reports.
    , windowOutput :: !OutputId
    -- ^ The home output of the window's tags.
    , windowTagNames :: !(NonEmpty TagName)
    -- ^ The window's tags on that output, the primary tag first.
    }
    deriving stock (Eq, Show)

-- | What the model keeps for one tag.
type Tag :: Type
newtype Tag = Tag
    { tagOrder :: Order Slot
    -- ^ The tag's tiles, master first, with the tag's focus.
    }
    deriving stock (Eq, Show)

-- | What the model keeps for one connected output.
type Output :: Type
data Output = Output
    { outputRect :: !Rect
    -- ^ The output's rectangle in physical pixels.
    , outputViews :: ![TagName]
    -- ^ The output's own tags that it shows, the one viewed first at the head.
    }
    deriving stock (Eq, Show)

{- | One tile of a tag. It is a type of its own so that a group of windows
can become one tile later.
-}
type Slot :: Type
newtype Slot
    = -- | One window.
      Single WindowId
    deriving stock (Eq, Show)
