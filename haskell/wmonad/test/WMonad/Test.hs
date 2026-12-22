{-# LANGUAGE OverloadedStrings #-}

{- | Test support that every test module shares: generators and fixed
values of the model, built through the smart constructors only.
-}
module WMonad.Test (
    -- * Fixed values
    valid,
    tagNamed,
    outputNamed,
    left,
    right,
    window,
    plainProps,

    -- * Generators
    genRect,
    genRatio,
    genWindowId,
    genTagName,
    genOutputId,
    genProps,
) where

import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word64)
import Hedgehog (Gen)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import WMonad.Core.Layout
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window

{- | The value a smart constructor or an operation gave, which the test
knows is valid. A refusal stops the test with what was refused.
-}
valid :: (Show e) => Either e a -> a
valid = either (error . show) id

-- | The tag name with this text, which must be a valid name.
tagNamed :: Text -> TagName
tagNamed = valid . mkTagName

-- | The output key with this text, which must be a valid key.
outputNamed :: Text -> OutputId
outputNamed = valid . mkOutputId

-- | Two outputs that tests place side by side.
left, right :: OutputId
left = outputNamed "left"
right = outputNamed "right"

-- | The window with this number.
window :: Word64 -> WindowId
window = windowIdFromWire

-- | The properties of a Wayland window with this title.
plainProps :: Text -> WindowProps
plainProps title = WindowProps{propsTitle = title, propsAppId = "app", propsX11 = Nothing}

-- | A rectangle anywhere near the origin, possibly empty.
genRect :: Gen Rect
genRect =
    Rect
        <$> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear 0 8000)
        <*> Gen.int (Range.linear 0 8000)

-- | A valid master ratio.
genRatio :: Gen MasterRatio
genRatio = Gen.mapMaybe masterRatio (toRational <$> Gen.double (Range.linearFrac 0 1))

-- | One of twelve windows, so that events often name a window again.
genWindowId :: Gen WindowId
genWindowId = window <$> Gen.word64 (Range.linear 1 12)

-- | One of four tag names.
genTagName :: Gen TagName
genTagName = Gen.element (map tagNamed ["term", "www", "gfx", "proj"])

-- | One of three outputs.
genOutputId :: Gen OutputId
genOutputId = Gen.element (map outputNamed ["left", "right", "portrait"])

-- | Properties of a Wayland or an X11 window.
genProps :: Gen WindowProps
genProps = do
    title <- Gen.text (Range.linear 0 20) Gen.unicode
    appId <- Gen.element ["firefox", "foot", "mpv", "URxvt"]
    x11 <- Gen.maybe (X11Props appId (Text.toLower appId) <$> Gen.element ["", "browser"])
    pure WindowProps{propsTitle = title, propsAppId = appId, propsX11 = x11}
