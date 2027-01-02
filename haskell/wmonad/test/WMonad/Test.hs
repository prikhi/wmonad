{-# LANGUAGE OverloadedStrings #-}

{- | Test support that every test module shares: generators and fixed
values of the model, built through the smart constructors only.
-}
module WMonad.Test (
    -- * Fixed values
    valid,
    tagNamed,
    outputNamed,
    firstTagOf,
    left,
    right,
    window,
    plainProps,
    tiling,
    unhex,

    -- * Places in the source
    madeAt,

    -- * Config code
    blamedOf,

    -- * Running the core
    acting,
    unlogged,
    runUnlogged,
    updateUnlogged,

    -- * Log records
    recordFacts,
    debugFacts,

    -- * Rectangles
    inside,

    -- * Generators
    genRect,
    genFloatRect,
    genRatio,
    genTiling,
    genLayout,
    genWindowId,
    genTagName,
    genOutputId,
    genProps,
) where

import Control.Exception (SomeException, evaluate, try)
import Data.ByteString (ByteString)
import Data.Foldable (toList)
import Data.Maybe (listToMaybe)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32, Word64)
import GHC.Stack (HasCallStack, callStack, getCallStack, srcLocStartLine)
import Hedgehog (Gen)
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import WMonad.Core (Config, Effect, Event, run, update)
import WMonad.Core.Act (Act, Acted (actedModel), runAct)
import WMonad.Core.ConfigCode (Blamed, blame)
import WMonad.Core.Layout
import WMonad.Core.Log (Field, Filter (Filter), Level (Debug), LogRecord (recordFields, recordLevel, recordTarget), LogW, Threshold (Off, Through), runLogW, targetText)
import WMonad.Core.Model (Model)
import WMonad.Core.Model.Tag
import WMonad.Core.Model.Window
import WMonad.Core.Stacking (FloatRect, floatRectIn)
import WMonad.Test.Bytes (badHexMessage, parseHex)

{- | The value a smart constructor or an operation gave, which the test
knows is valid. A refusal stops the test with what was refused.
-}
valid :: (HasCallStack, Show e) => Either e a -> a
valid = either (error . show) id

{- | The value, and the line of the call: write the value on the line of
the call, so the line is where the value was made.
-}
madeAt :: (HasCallStack) => a -> (a, Word32)
madeAt value = (value, maybe 0 (fromIntegral . srcLocStartLine . snd) (listToMaybe (getCallStack callStack)))

{- | What forcing the value whole with @force@ throws, as config code's
blame: 'Nothing' when it throws nothing, or a throw that blames no
config code.
-}
blamedOf :: a -> (a -> ()) -> IO (Maybe Blamed)
blamedOf value force = do
    result <- try (evaluate (force value))
    pure (either (blame :: SomeException -> Maybe Blamed) (const Nothing) result)

{- | The bytes that a test wrote as hexadecimal, two digits a byte. A pair
that is not two hex digits stops the test, and so does an odd count of
digits, so a test never holds other bytes than the ones it wrote.
-}
unhex :: (HasCallStack) => String -> ByteString
unhex = either (error . ("unhex: " <>) . badHexMessage) id . parseHex

-- | The tag name with this text, which must be a valid name.
tagNamed :: (HasCallStack) => Text -> TagName
tagNamed = valid . mkTagName

-- | The output key with this text, which must be a valid key.
outputNamed :: (HasCallStack) => Text -> OutputId
outputNamed = valid . mkOutputId

-- | Tag @1@ of the output with this name: the tag that the output shows first.
firstTagOf :: (HasCallStack) => Text -> TagId
firstTagOf output = TagId{tagOutput = outputNamed output, tagName = tagNamed "1"}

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

-- | The second rectangle lies within the first.
inside :: Rect -> Rect -> Bool
inside outer r =
    rectX r >= rectX outer
        && rectY r >= rectY outer
        && rectX r + rectWidth r <= rectX outer + rectWidth outer
        && rectY r + rectHeight r <= rectY outer + rectHeight outer

-- | The tiling parameters with this ratio and this many masters, which must both be valid.
tiling :: (HasCallStack) => Rational -> Int -> Tiling
tiling ratio count = case (masterRatio ratio, masterCount count) of
    (Just r, Just c) -> Tiling r c
    _ -> error ("not a tiling parameter: " <> show (ratio, count))

-- | A rectangle anywhere near the origin, possibly empty.
genRect :: Gen Rect
genRect =
    Rect
        <$> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear (-4000) 4000)
        <*> Gen.int (Range.linear 0 8000)
        <*> Gen.int (Range.linear 0 8000)

{- | Where a window floats: a window's rectangle on an output's, each from
'genRect', so the middle is often off the output and held at its edge.
-}
genFloatRect :: Gen FloatRect
genFloatRect = floatRectIn <$> genRect <*> genRect

-- | A valid master ratio.
genRatio :: Gen MasterRatio
genRatio = Gen.mapMaybe masterRatio (toRational <$> Gen.double (Range.linearFrac 0 1))

-- | A master ratio with zero to five masters.
genTiling :: Gen Tiling
genTiling = Tiling <$> genRatio <*> Gen.mapMaybe masterCount (Gen.int (Range.linear 0 5))

-- | A shipped layout, or layouts combined with 'mirror', 'noBorders' and 'ifWider'.
genLayout :: Gen Layout
genLayout =
    Gen.recursive
        Gen.choice
        [Gen.element (toList shippedLayouts)]
        [ mirror <$> genLayout
        , noBorders <$> genLayout
        , ifWider <$> Gen.int (Range.linear 0 4000) <*> genLayout <*> genLayout
        ]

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

-- | Run an action on a model under a config, with logging off, and keep the model it leaves.
acting :: Config -> Model -> Act () -> Model
acting config model action = actedModel (runAct config (Filter Off []) model action)

-- | The result of pure code run with every record held back.
unlogged :: LogW a -> a
unlogged = fst . runLogW (Filter Off [])

-- | The core's 'run', with every record held back.
runUnlogged :: Config -> Model -> [Event] -> (Model, [[Effect]])
runUnlogged config model = unlogged . run config model

-- | The core's 'update', with every record held back.
updateUnlogged :: Config -> Event -> Model -> (Model, [Effect])
updateUnlogged config event = unlogged . update config event

{- | A log record as the facts a test of it compares: its level, its
target's text and its fields.
-}
recordFacts :: LogRecord -> (Level, Text, [Field])
recordFacts record = (recordLevel record, targetText (recordTarget record), recordFields record)

{- | The records pure code makes under a filter that lets debug through,
as their facts.
-}
debugFacts :: LogW a -> [(Level, Text, [Field])]
debugFacts logged = map recordFacts (snd (runLogW (Filter (Through Debug) []) logged))
