{-# LANGUAGE OverloadedStrings #-}

{- | The layout commands, as config actions: step a tag's layout, give it
the first one, step its master ratio and add to its master count.

Each command acts on the tag whose layout the focused output shows: its
first viewed tag in the config's 'WMonad.Core.Model.ViewOrder'. An
output that shows several tags tiles with that tag's layout and tiling,
as if the others lent it their windows, so a command changes what the
output shows. With no output connected a command does nothing.
-}
module WMonad.Core.Layout.Commands (
    stepLayout,
    firstLayout,
    resizeMaster,
    shrinkMaster,
    expandMaster,
    addMasters,
) where

import Data.Maybe (listToMaybe)
import WMonad.Core (Config (configLayouts, configTiling, configViewOrder))
import WMonad.Core.Act (Act, getConfig, getModel, putModel)
import WMonad.Core.Layout (CountEdge, RatioEdge)
import WMonad.Core.Log (Field (Field), Level (Warn), Value (TextValue), logWith, target)
import WMonad.Core.Model (
    Direction,
    Model,
    Stepping,
    TagLayoutError (LayoutNoTag),
    addTagMasters,
    firstTagLayout,
    focusedOutput,
    resizeTagMaster,
    stepTagLayout,
    viewedIn,
 )
import WMonad.Core.Model.Tag (TagId (tagName, tagOutput), outputIdText, tagNameText)

{- | Step the layout through the config's list, as the 'Stepping' picks.
@stepLayout stepWrapping Forward@ is xmonad's @NextLayout@.
-}
stepLayout :: Stepping -> Direction -> Act ()
stepLayout stepping direction = onShownTag (stepTagLayout stepping direction . configLayouts)

-- | Give the tag the config's first layout, as xmonad's @FirstLayout@ does.
firstLayout :: Act ()
firstLayout = onShownTag (const firstTagLayout)

{- | Step the master ratio by an amount, as the 'RatioEdge' says: above 0
the masters get more of the screen, below 0 less.
-}
resizeMaster :: RatioEdge -> Rational -> Act ()
resizeMaster edge by = onShownTag (resizeTagMaster edge by . configTiling)

-- | Give the masters less of the screen by an amount, as xmonad's @Shrink@ does.
shrinkMaster :: RatioEdge -> Rational -> Act ()
shrinkMaster edge by = resizeMaster edge (negate by)

-- | Give the masters more of the screen by an amount, as xmonad's @Expand@ does.
expandMaster :: RatioEdge -> Rational -> Act ()
expandMaster = resizeMaster

{- | Add to the master count, or take from it with a number below 0, as
xmonad's @IncMasterN@ does, with what the 'CountEdge' says for a step
below 0.
-}
addMasters :: CountEdge -> Int -> Act ()
addMasters edge by = onShownTag (addTagMasters edge by . configTiling)

{- | Change the focused output's first viewed tag. A change the model
refuses changes nothing, with a warning record under @wm.core@.
-}
onShownTag :: (Config -> TagId -> Model -> Either TagLayoutError Model) -> Act ()
onShownTag change = do
    config <- getConfig
    model <- getModel
    case focusedOutput model >>= \output -> listToMaybe (viewedIn (configViewOrder config) output model) of
        Nothing -> pure ()
        Just tag -> case change config tag model of
            Right changed -> putModel changed
            Left (LayoutNoTag gone) -> logWith Warn (target "wm.core") [Field "output" (TextValue (outputIdText (tagOutput gone))), Field "tag" (TextValue (tagNameText (tagName gone)))] "a layout command found no tag to change; the model is unchanged"
