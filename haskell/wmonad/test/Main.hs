-- | The tests of the wmonad package.
module Main (main) where

import CliTest qualified
import ControlTest qualified
import CoreTest qualified
import Test.Tasty (defaultMain, testGroup)

-- | Run every test of the package.
main :: IO ()
main = defaultMain (testGroup "wmonad" [CoreTest.tests, ControlTest.tests, CliTest.tests])
