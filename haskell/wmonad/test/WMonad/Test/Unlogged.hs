{- | Pure code run with every record held back, for tests and the
benchmark that only want the model, not the records.
-}
module WMonad.Test.Unlogged (
    unlogged,
    runUnlogged,
    updateUnlogged,
) where

import WMonad.Core (Config, Effect, Event, run, update)
import WMonad.Core.Log (Filter (Filter), LogW, Threshold (Off), runLogW)
import WMonad.Core.Model (Model)

-- | The result of pure code run with every record held back.
unlogged :: LogW a -> a
unlogged = fst . runLogW (Filter Off [])

-- | The core's 'run', with every record held back.
runUnlogged :: Config -> Model -> [Event] -> (Model, [[Effect]])
runUnlogged config model = unlogged . run config model

-- | The core's 'update', with every record held back.
updateUnlogged :: Config -> Event -> Model -> (Model, [Effect])
updateUnlogged config event = unlogged . update config event
