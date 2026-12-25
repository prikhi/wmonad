{- | @wmonad log@: become the compositor's @log@ command, which reads the
last session's log and renders it with the one renderer the compositor's
stderr uses (#35).
-}
module WMonad.Cli.Log (showLog) where

import System.Posix.Process (executeFile)
import WMonad.Cli.Build.Run (Environment (envVariables), readEnvironment)
import WMonad.Cli.Start (findCompositor)

{- | Become @wmonad-compositor log@ with the arguments. Exit 1 when the
compositor is not on @PATH@.
-}
showLog :: [String] -> IO a
showLog args = do
    env <- readEnvironment
    compositor <- findCompositor env
    executeFile compositor False ("log" : args) (Just (envVariables env))
