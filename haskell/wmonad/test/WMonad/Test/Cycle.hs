{-# LANGUAGE OverloadedStrings #-}

{- | One manage cycle of the core, on the model that ADR 0040 measured: 100
windows over the nine stock tags, one output showing the first. Each cycle
opens or closes one window more. The cycle measurement ("CycleTimes") and
the benchmarks (@bench/Main.hs@) share it, so both time the same work.
-}
module WMonad.Test.Cycle (
    cycleModel,
    cycleStep,
    heldWindows,
    placedWindows,
) where

import Data.ByteString (ByteString)
import Data.Either (fromRight)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, listToMaybe)
import Data.Text qualified as Text
import Data.Word (Word64)
import WMonad.Core (Effect (SetGeometry), Event (Event), EventKind (WindowClosed, WindowOpened), Time (Time), defaultConfig, savedState, update)
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Layout (Rect (Rect))
import WMonad.Core.Log (Filter (Filter), LogW, Threshold (Off), runLogW)
import WMonad.Core.Model (Model, connectOutput, defaultArrival, defaultConnection, emptyModel, insertWindow)
import WMonad.Core.Model.Base (modelWindows)
import WMonad.Core.Model.Tag (NameError, OutputId, TagId (TagId), defaultTagNames, mkOutputId)
import WMonad.Core.Model.Window (WindowProps (WindowProps), windowIdFromWire)
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Runtime.Frame (encodeFrame)
import WMonad.Runtime.Manage (wireCommand)

{- | The model: output @DP-1@ showing tag @1@, and windows 1 to 100, window
@n@ on the stock tag at @n mod 9@, so tag @1@ holds 11 of them.
-}
cycleModel :: Either NameError Model
cycleModel = (\output -> foldl' (flip (place output)) (shown output) [1 .. 100]) <$> mkOutputId "DP-1"
  where
    shown output = unlogged (connectOutput defaultConnection defaultTagNames output (Rect 0 0 2560 1440) emptyModel)
    place output n model = fromRight model (insertWindow defaultArrival (windowIdFromWire n) (props n) (tagOf output n) model)

-- | Window @n@'s tag: the stock tag at @n mod 9@.
tagOf :: OutputId -> Word64 -> TagId
tagOf output n = TagId output (fromMaybe (NonEmpty.head defaultTagNames) (listToMaybe (drop (fromIntegral (n `mod` 9)) (NonEmpty.toList defaultTagNames))))

-- | A window's title and app.
props :: Word64 -> WindowProps
props n = WindowProps ("w" <> Text.pack (show n)) "app" Nothing

-- | The window each cycle opens or closes, past the model's 100.
churned :: Word64
churned = 101

{- | Cycle @i@ on @model@: window 101 opens on an odd @i@ and closes on an
even one. The stepped model, the cycle's commands, and its encoded
answer, which carries the model's saved state, since each cycle changes
it.
-}
cycleStep :: Int -> Model -> (Model, [Effect], ByteString)
cycleStep i model = (stepped, effects, encodeFrame (S.ManageFinish (fromIntegral i) (map wireCommand effects) (Just (savedState defaultConfig stepped))))
  where
    kind = if odd i then WindowOpened (windowIdFromWire churned) (props churned) else WindowClosed (windowIdFromWire churned)
    ((stepped, effects), _) = runLogW (Filter Off []) (update defaultConfig (Event (Time (fromIntegral i)) kind) model)

-- | Pure code run with every record held back.
unlogged :: LogW a -> a
unlogged = fst . runLogW (Filter Off [])

-- | The windows the model holds.
heldWindows :: Model -> Int
heldWindows = Map.size . IndexedMap.toMap . modelWindows

-- | The windows the commands place.
placedWindows :: [Effect] -> Int
placedWindows effects = length [() | SetGeometry _ _ <- effects]
