{- | The architecture doc's sketch of the pure core, with stand-in types so
the sketch typechecks. The lines between the snippet markers appear in
docs/architecture.md exactly as written here.
-}
module PureCore (Config, Event, Model, Effect, update) where

data Config

data Event

data Model

data Effect

-- snippet: pure-core
-- The update function every event goes through (a proposal).
update :: Config -> Event -> Model -> (Model, [Effect])
-- end snippet
update _ _ model = (model, [])
