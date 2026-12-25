-- | The tests of the wmonad package.
module Main (main) where

import ActTest qualified
import CliTest qualified
import ControlTest qualified
import CoreTest qualified
import FakeCompositorTest qualified
import FrameTest qualified
import FrontDoorTest qualified
import GuardTest qualified
import HelloTest qualified
import IndexedMapTest qualified
import LayoutTest qualified
import LogQueueTest qualified
import LogTest qualified
import ManageTest qualified
import ModelTest qualified
import ProtocolTest qualified
import PublicLayoutTest qualified
import RunTest qualified
import SocketTest qualified
import StartTest qualified
import System.Environment (lookupEnv)
import Test.Tasty (defaultMain, testGroup)
import VectorsTest qualified
import VersionTest qualified
import WMonad.Core.Log.InternalTest qualified as LogInternalTest
import WMonad.Runtime.Control.InternalTest qualified as ControlInternalTest
import WMonad.Test.StandIn (roleVariable)
import WMonad.Test.SupportTest qualified as SupportTest

{- | Run every test of the package. Some tests start this program again
as a stand-in WM ("WMonad.Test.StandIn"), which the role variable selects.
-}
main :: IO ()
main = do
    selected <- lookupEnv roleVariable
    case selected >>= (`lookup` standIns) of
        Just standIn -> standIn
        Nothing ->
            defaultMain
                ( testGroup
                    "wmonad"
                    [ ActTest.tests
                    , CoreTest.tests
                    , LayoutTest.tests
                    , LogTest.tests
                    , LogQueueTest.tests
                    , ManageTest.tests
                    , LogInternalTest.tests
                    , PublicLayoutTest.tests
                    , ProtocolTest.tests
                    , FakeCompositorTest.tests
                    , FrameTest.tests
                    , FrontDoorTest.tests
                    , GuardTest.tests
                    , HelloTest.tests
                    , IndexedMapTest.tests
                    , ModelTest.tests
                    , ControlTest.tests
                    , ControlInternalTest.tests
                    , CliTest.tests
                    , RunTest.tests
                    , SocketTest.tests
                    , StartTest.tests
                    , VectorsTest.tests
                    , SupportTest.tests
                    , VersionTest.tests
                    ]
                )

-- | Each stand-in WM's role, and what it runs.
standIns :: [(String, IO ())]
standIns = (SocketTest.childRole, SocketTest.childMain) : RunTest.standIns <> FrontDoorTest.standIns <> VersionTest.standIns <> StartTest.standIns <> SupportTest.standIns
