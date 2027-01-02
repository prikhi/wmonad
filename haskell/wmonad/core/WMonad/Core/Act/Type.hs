{- | The type of a config action, with its inside hidden: the modules
outside the action's own tree that must name the type, such as
"WMonad.Core.Internal" for the config's key bindings, import it from
here, and cannot build or run an action.
-}
module WMonad.Core.Act.Type (
    ActOf,
) where

import WMonad.Core.Act.Internal (ActOf)
