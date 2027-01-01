{- | The smallest wmonad config: the stock WM's defaults, as a file to
copy to ~/.config/wmonad/wmonad.hs and change. wmonad never reads this
file: with no config it runs the same defaults, built into wmonad.
Outside `just nested`, until wmonad is on Hackage, the copy also needs
a stack.yaml beside it that names the library from git (#76).
-}
module Main (main) where

import WMonad (defaultConfig, wmonad)

main :: IO ()
main = wmonad defaultConfig
