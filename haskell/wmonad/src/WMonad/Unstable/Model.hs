{- | How the model is stored. This shape may change in any release, with
no deprecation first.

A value built here by hand can break the model's invariants.
'WMonad.Model.validModel' lists what is broken. The windows are in an
'IndexedMap', which "WMonad.Unstable.IndexedMap" reads and changes.
-}
module WMonad.Unstable.Model
    {-# WARNING in "x-wmonad-unstable" "WMonad.Unstable.Model may change in any release." #-} (
    -- * The stored shape
    module WMonad.Core.Model.Unstable,

    -- * What the check finds
    Violation (..),

    -- * A window's spots
    Spot (..),
    Spots,
    oneSpot,
    spotsList,
    spotOn,
    insertSpot,
    adjustSpot,
    deleteSpot,

    -- * The indexed map of the windows
    IndexedMap,
) where

import WMonad.Core.IndexedMap (IndexedMap)
import WMonad.Core.Model (Violation (FocusNotConnected, NoFocus, ViewTwice))
import WMonad.Core.Model.Spot (Spot (Spot, spotFocus, spotRank), Spots, adjustSpot, deleteSpot, insertSpot, oneSpot, spotOn, spotsList)
import WMonad.Core.Model.Unstable (
    Model (Model, modelFocus, modelGen, modelNow, modelOutputs, modelTags, modelWindows),
    Output (Output, outputRect, outputViews),
    Window (Window, windowOutput, windowProps, windowSpots),
    WindowGroup (ByFocus, ByRank),
 )
