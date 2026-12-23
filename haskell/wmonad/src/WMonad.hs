{- | The library a wmonad config imports. A config's program runs the WM
with its settings as the whole of @main@:

> import WMonad (defaultConfig, wmonad)
>
> main :: IO ()
> main = wmonad defaultConfig

Build the program with GHC's threaded runtime (@-threaded@), so the WM
still exits when the compositor ends it while config code computes.
-}
module WMonad (
    -- * Running
    wmonad,

    -- * Config
    Config,
    defaultConfig,
) where

import WMonad.Core (Config, defaultConfig)
import WMonad.Runtime.Run (runWm)

{- | Run the WM with the config: join the compositor's session, serve it,
and end the program when the session ends.
-}
wmonad :: Config -> IO ()
wmonad = runWm
