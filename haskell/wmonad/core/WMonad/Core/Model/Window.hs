{- | A window's identity and the properties its program reports.

The properties are one neutral record for Wayland and X11 windows alike.
What only X11 reports sits in its own branch, so no X11 type reaches the
rest of the model.
-}
module WMonad.Core.Model.Window (
    -- * Identity
    WindowId,
    windowIdFromWire,
    windowIdToWire,

    -- * Properties
    WindowProps (..),
    X11Props (..),
) where

import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word64)

{- | A window, as the compositor names it. The compositor never gives a
closed window's name to a new window.
-}
type WindowId :: Type
newtype WindowId = WindowId Word64
    deriving stock (Eq, Ord, Show)

-- | The window that the compositor's number names. A codec or a test calls this.
windowIdFromWire :: Word64 -> WindowId
windowIdFromWire = WindowId

-- | The compositor's number for a window.
windowIdToWire :: WindowId -> Word64
windowIdToWire (WindowId n) = n

-- | What a window's program reports about it. All of it is foreign text.
type WindowProps :: Type
data WindowProps = WindowProps
    { propsTitle :: !Text
    -- ^ The title. It is empty when the program sets none.
    , propsAppId :: !Text
    -- ^ The Wayland app id. For an X11 window it is the class.
    , propsX11 :: !(Maybe X11Props)
    -- ^ What only an X11 window reports.
    }
    deriving stock (Eq, Show)

-- | The properties only an X11 window has.
type X11Props :: Type
data X11Props = X11Props
    { x11Class :: !Text
    -- ^ The class part of @WM_CLASS@.
    , x11Instance :: !Text
    -- ^ The instance part of @WM_CLASS@.
    , x11Role :: !Text
    -- ^ @WM_WINDOW_ROLE@. It is empty when the program sets none.
    }
    deriving stock (Eq, Show)
