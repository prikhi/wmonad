-- | The tests of the wmonad package.
module Main (main) where

import CliTest qualified
import ControlTest qualified
import CoreTest qualified
import SocketTest qualified
import System.Environment (lookupEnv)
import TagSketchTest qualified
import Test.Tasty (defaultMain, testGroup)
import WMonad.Runtime.Control.InternalTest qualified as ControlInternalTest

{- | Run every test of the package. 'SocketTest' starts this program again
as a stand-in WM, which the role variable selects.
-}
main :: IO ()
main = do
    let (roleVar, role) = SocketTest.childRole
    selected <- lookupEnv roleVar
    if selected == Just role
        then SocketTest.childMain
        else
            defaultMain
                ( testGroup
                    "wmonad"
                    [CoreTest.tests, TagSketchTest.tests, ControlTest.tests, ControlInternalTest.tests, CliTest.tests, SocketTest.tests]
                )
