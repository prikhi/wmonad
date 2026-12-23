-- | The tests of the wmonad package.
module Main (main) where

import ActTest qualified
import CliTest qualified
import ControlTest qualified
import CoreTest qualified
import FrameTest qualified
import GuardTest qualified
import HelloTest qualified
import IndexedMapTest qualified
import LayoutTest qualified
import LogTest qualified
import ManageTest qualified
import ModelTest qualified
import ProtocolTest qualified
import PublicLayoutTest qualified
import SocketTest qualified
import StartTest qualified
import System.Environment (lookupEnv)
import Test.Tasty (defaultMain, testGroup)
import WMonad.Core.Log.InternalTest qualified as LogInternalTest
import WMonad.Runtime.Control.InternalTest qualified as ControlInternalTest
import WMonad.Test.SupportTest qualified as SupportTest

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
                    [ ActTest.tests
                    , CoreTest.tests
                    , LayoutTest.tests
                    , LogTest.tests
                    , ManageTest.tests
                    , LogInternalTest.tests
                    , PublicLayoutTest.tests
                    , ProtocolTest.tests
                    , FrameTest.tests
                    , GuardTest.tests
                    , HelloTest.tests
                    , IndexedMapTest.tests
                    , ModelTest.tests
                    , ControlTest.tests
                    , ControlInternalTest.tests
                    , CliTest.tests
                    , SocketTest.tests
                    , StartTest.tests
                    , SupportTest.tests
                    ]
                )
