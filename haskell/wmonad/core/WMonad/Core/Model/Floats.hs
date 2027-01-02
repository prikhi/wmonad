{-# LANGUAGE OverloadedStrings #-}

{- | Floating windows: floating a window and sinking it back, raising one,
and the reads of the two layers an output shows.

Floating is a state of the window (@docs\/architecture.md@, section 5.2).
A floating window keeps its tags and its place in each tag's order, so it
sinks back to that place, and a window list can show it there. Its
layout leaves it out, and it lies above the tiled layer.
"WMonad.Core.Model" re-exports all of this.
-}
module WMonad.Core.Model.Floats (
    -- * Layers
    Layer (..),
    layerOf,
    floatPlaceOf,
    tiledIn,
    floatsIn,

    -- * Floating and sinking
    FloatError (..),
    floatWindow,
    SinkError (..),
    sinkWindow,
    raiseWindow,
    raiseFocused,
    uncoverFocused,

    -- * Stepping through one layer
    windowBesideIn,
) where

import Data.Either (fromRight)
import Data.Kind (Type)
import Data.Map.Strict qualified as Map
import Data.Maybe (mapMaybe)
import WMonad.Core.IndexedMap qualified as IndexedMap
import WMonad.Core.Log (Field (Field), Level (Debug), LogW, Value (TextValue, WindowValue), logWith, target)
import WMonad.Core.Model.Base (Model, aboveAll, modelWindows, putWindow, tiledOn)
import WMonad.Core.Model.Outputs (ViewOrder, focusShown, focusedOutput, outputFocus, outputIds, visibleIn, windowBesideAmong, windowsThrough)
import WMonad.Core.Model.Step (Direction, Stepping)
import WMonad.Core.Model.Stored (
    FloatPlace (FloatPlace, floatRaisedAt, floatRect),
    Home (homeFloat, homeOutput),
    Placement (Placed, Waiting),
    Window (Window, windowPlacement),
 )
import WMonad.Core.Model.Tag (OutputId, outputIdText)
import WMonad.Core.Model.Window (WindowId)
import WMonad.Core.Stacking (FloatRect)

-- | One of the two layers an output shows.
type Layer :: Type
data Layer
    = -- | The windows the layout places.
      TiledLayer
    | -- | The floating windows, which lie above the tiled layer.
      FloatLayer
    deriving stock (Eq, Show, Enum, Bounded)

{- | The layer of a placed window. Nothing for a window the model does not
hold, or one that waits for an output.
-}
layerOf :: WindowId -> Model -> Maybe Layer
layerOf window model = case windowPlacement <$> IndexedMap.lookup window (modelWindows model) of
    Just (Placed home) -> Just (maybe TiledLayer (const FloatLayer) (homeFloat home))
    _ -> Nothing

-- | Where a window floats, if it floats.
floatPlaceOf :: WindowId -> Model -> Maybe FloatPlace
floatPlaceOf window model = case windowPlacement <$> IndexedMap.lookup window (modelWindows model) of
    Just (Placed home) -> homeFloat home
    _ -> Nothing

{- | The windows an output's layout places: those it shows, its viewed tags
taken in a 'ViewOrder', without the floating windows. A window on two
viewed tags appears once, at its place on the first.
-}
tiledIn :: ViewOrder -> OutputId -> Model -> [WindowId]
tiledIn = windowsThrough tiledOn

{- | The floating windows an output shows, in the order it shows them, each
with where it floats.
-}
floatsIn :: ViewOrder -> OutputId -> Model -> [(WindowId, FloatPlace)]
floatsIn order output model = mapMaybe (\window -> (window,) <$> floatPlaceOf window model) (visibleIn order output model)

-- | Why a window cannot float.
type FloatError :: Type
data FloatError
    = -- | The model does not hold this window.
      FloatUnknownWindow !WindowId
    | -- | The window waits for an output, so it has no output to float on.
      FloatWaiting !WindowId
    | -- | The window floats already.
      FloatFloats !WindowId
    deriving stock (Eq, Show)

{- | Make a window float where the 'FloatRect' says: its middle at a part of
its home output, and its size. The window keeps its tags and its place in
each tag's order. It lies above every other floating window, and it
takes the focus when an output shows it, as 'focusShown' gives the
focus. Each float makes one debug record under @wm.core@.
-}
floatWindow :: ViewOrder -> FloatRect -> WindowId -> Model -> LogW (Either FloatError Model)
floatWindow order rect window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> pure (Left (FloatUnknownWindow window))
    Just Window{windowPlacement = Waiting _ _} -> pure (Left (FloatWaiting window))
    Just known@Window{windowPlacement = Placed home} -> case homeFloat home of
        Just _ -> pure (Left (FloatFloats window))
        Nothing -> do
            let floated = putWindow window known{windowPlacement = Placed home{homeFloat = Just FloatPlace{floatRect = rect, floatRaisedAt = aboveRaises model}}} model
                focused = fromRight floated (focusShown order window floated)
            logWith Debug (target "wm.core") [Field "window" (WindowValue window), Field "output" (TextValue (outputIdText (homeOutput home)))] "a window floats above every other floating window, and takes the focus if it is shown"
            pure (Right focused)

-- | Why a window cannot sink back into its layout.
type SinkError :: Type
data SinkError
    = -- | The model does not hold this window.
      SinkUnknownWindow !WindowId
    | -- | The window does not float.
      SinkNotFloating !WindowId
    deriving stock (Eq, Show)

{- | Make a floating window a tiled one again. It goes back to the place it
kept in each tag's order, and the focus stays where it is. Each sink
makes one debug record under @wm.core@.
-}
sinkWindow :: WindowId -> Model -> LogW (Either SinkError Model)
sinkWindow window model = case IndexedMap.lookup window (modelWindows model) of
    Nothing -> pure (Left (SinkUnknownWindow window))
    Just known@Window{windowPlacement = Placed home}
        | Just _ <- homeFloat home -> do
            logWith Debug (target "wm.core") [Field "window" (WindowValue window), Field "output" (TextValue (outputIdText (homeOutput home)))] "a floating window sinks back to its place in each of its tags' orders"
            pure (Right (putWindow window known{windowPlacement = Placed home{homeFloat = Nothing}} model))
    Just _ -> pure (Left (SinkNotFloating window))

{- | Put a floating window above every other floating window. A window that
does not float stays as it is: its layout says how it lies.
-}
raiseWindow :: WindowId -> Model -> Model
raiseWindow window model = case IndexedMap.lookup window (modelWindows model) of
    Just known@Window{windowPlacement = Placed home}
        | Just place <- homeFloat home -> putWindow window known{windowPlacement = Placed home{homeFloat = Just place{floatRaisedAt = aboveRaises model}}} model
    _ -> model

{- | Raise each floating window that took the focus, from the model before
to the model after, above every other floating window. Each floating
window that took the focus of an output the focus is not on goes up
first. The model's focused window goes on top of them when the focus
moved (to another window, or to another output whose focused window
stays the same), and also when this change lets another floating window
lie above it: one raised just now, or one an output shows only now. So the focus is
never on a floating window that another one covers: with any other
window on top, the focus would be on a window that cannot be seen
(@docs\/architecture.md@, section 5.3). The config's
'WMonad.Core.Stacking.FocusRaise' says whether the WM applies this after
each event and each change an action makes.
-}
raiseFocused :: ViewOrder -> Model -> Model -> Model
raiseFocused order before after = foldl (flip raiseWindow) othersRaised focused
  where
    others = [window | output <- outputIds after, Just output /= focusedOutput after, Just window <- [outputFocus order output after], outputFocus order output before /= Just window]
    othersRaised = foldl (flip raiseWindow) after others
    focused = [window | Just (_, window) <- [modelFocus after], modelFocus before /= modelFocus after || (covered order window othersRaised && not (covered order window before))]
    -- The focused output and its focused window.
    modelFocus model = focusedOutput model >>= \output -> (output,) <$> outputFocus order output model

{- | Raise the model's focused window above every other floating window
when another floating window that an output shows covers it. A restore
after mod+q keeps the stacking the last WM saved, but it can leave the
focus on a covered float: a window that closed while no WM ran moves the
focus, and a float landed on another output keeps its old raise. This
puts the focus back on a window that can be seen
(@docs\/architecture.md@, section 5.3).
-}
uncoverFocused :: ViewOrder -> Model -> Model
uncoverFocused order model = case focusedOutput model >>= \output -> outputFocus order output model of
    Just window | covered order window model -> raiseWindow window model
    _ -> model

-- | A raise number above every floating window's.
aboveRaises :: Model -> Integer
aboveRaises model = aboveAll (map snd (floatRaises model))

{- | Whether another floating window that an output shows lies above this
floating one. A tiled window is never covered so: its layout says how it
lies.
-}
covered :: ViewOrder -> WindowId -> Model -> Bool
covered order window model = case floatPlaceOf window model of
    Just place -> any (\(other, shown) -> other /= window && floatRaisedAt shown >= floatRaisedAt place) [float | output <- outputIds model, float <- floatsIn order output model]
    Nothing -> False

-- | Each floating window with its raise number.
floatRaises :: Model -> [(WindowId, Integer)]
floatRaises model = [(window, floatRaisedAt place) | (window, Window{windowPlacement = Placed home}) <- Map.toList (IndexedMap.toMap (modelWindows model)), Just place <- [homeFloat home]]

{- | The window one step from an output's focused window among the windows
of one layer that the output shows, in the order it shows them, as the
'Stepping' picks. The step goes from the focused window's place in that
order, also when the focused window is in the other layer. So it lands
where a step through every shown window would land after the other
layer's windows are skipped, because a step goes through the windows as
the output shows them (#47 comment 8240214175). Nothing if the output has
no focused window, or if the stepping picks none.
-}
windowBesideIn :: Layer -> ViewOrder -> Stepping -> Direction -> OutputId -> Model -> Maybe WindowId
windowBesideIn layer order stepping direction output model = windowBesideAmong ((== Just layer) . (`layerOf` model)) order stepping direction output model
