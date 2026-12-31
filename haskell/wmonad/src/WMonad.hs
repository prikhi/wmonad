{- | The library a wmonad config imports. A config's program runs the WM
with its settings as the whole of @main@:

> import WMonad (defaultConfig, wmonad)
>
> main :: IO ()
> main = wmonad defaultConfig

Build the program with GHC's threaded runtime (@-threaded@), so the WM
still exits when the compositor ends it while config code computes. Build
it with @-fno-omit-yields@ too, so the WM can stop a step that runs past
its time budget even where the step loops without allocating. The front
door's ghc and stack routes add both flags, and a build script's own
flags are its own. The flag covers only the modules it compiles: a loop
that does not allocate in this library or another dependency built with
optimization, or in a config built with optimization and without the
flag, can still pass its budget unseen. The compositor's deadline then
restarts the WM.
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
