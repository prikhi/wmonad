{- | View actions: change what the focused output shows, with the config's
layouts known, so that a tag that leaves the view can hand the output's
focus to the window now where the focused one was.
-}
module WMonad.Core.View (
    toggleView,
) where

import WMonad.Core (hidingOf)
import WMonad.Core.Act (Act, getConfig, getModel, putModel)
import WMonad.Core.Model (ViewToggleError, viewToggle)
import WMonad.Core.Model.Tag (TagId)

{- | Show a tag beside the tags its output shows, or stop showing it, as
'viewToggle' does under the config's view order, its refocus choice and
its layouts. A refused toggle changes nothing and says why.
-}
toggleView :: TagId -> Act (Either ViewToggleError ())
toggleView tag = do
    config <- getConfig
    model <- getModel
    traverse putModel (viewToggle (hidingOf config) tag model)
