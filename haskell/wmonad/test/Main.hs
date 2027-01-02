-- | The tests of the wmonad package.
module Main (main) where

import ActTest qualified
import CliTest qualified
import ConfigCodeTest qualified
import ControlTest qualified
import CoreTest qualified
import CycleTimes qualified
import FakeCompositorTest qualified
import FaultsTest qualified
import FloatTest qualified
import FocusTest qualified
import FrameTest qualified
import FrontDoorTest qualified
import GuardTest qualified
import HelloTest qualified
import IndexedMapTest qualified
import KeymapTest qualified
import KeysTest qualified
import LayoutCommandsTest qualified
import LayoutTest qualified
import LoadTest qualified
import LogQueueTest qualified
import LogTest qualified
import ManageTest qualified
import ModelTest qualified
import PointerTest qualified
import ProtocolTest qualified
import PublicKeysTest qualified
import PublicLayoutTest qualified
import RunTest qualified
import SavedStateTest qualified
import SocketTest qualified
import StartTest qualified
import System.Environment (lookupEnv)
import Test.Tasty (defaultMain, testGroup)
import VectorsTest qualified
import VersionTest qualified
import WMonad.Cli.Control.InternalTest qualified as ControlInternalTest
import WMonad.Core.Log.InternalTest qualified as LogInternalTest
import WMonad.Test.StandIn (capOpenFiles, roleVariable)
import WMonad.Test.SupportTest qualified as SupportTest

{- | Run every test of the package. Some tests start this program again
as a stand-in WM ("WMonad.Test.StandIn"), which the role variable selects.
The same variable selects the cycle measurement ("CycleTimes"), run by
hand.
-}
main :: IO ()
main = do
    capOpenFiles
    selected <- lookupEnv roleVariable
    case selected >>= (`lookup` standIns) of
        Just standIn -> standIn
        Nothing ->
            defaultMain
                ( testGroup
                    "wmonad"
                    [ ActTest.tests
                    , ConfigCodeTest.tests
                    , CoreTest.tests
                    , LayoutTest.tests
                    , LayoutCommandsTest.tests
                    , FocusTest.tests
                    , FloatTest.tests
                    , PointerTest.tests
                    , LogTest.tests
                    , LogQueueTest.tests
                    , ManageTest.tests
                    , FaultsTest.tests
                    , SavedStateTest.tests
                    , LogInternalTest.tests
                    , PublicLayoutTest.tests
                    , PublicKeysTest.tests
                    , ProtocolTest.tests
                    , FakeCompositorTest.tests
                    , FrameTest.tests
                    , FrontDoorTest.tests
                    , GuardTest.tests
                    , HelloTest.tests
                    , IndexedMapTest.tests
                    , KeysTest.tests
                    , KeymapTest.tests
                    , LoadTest.tests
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
                    , CycleTimes.tests
                    ]
                )

-- | Each role of this program, and what it runs: the stand-in WMs and the cycle measurement.
standIns :: [(String, IO ())]
standIns = (SocketTest.childRole, SocketTest.childMain) : ControlTest.standIns <> RunTest.standIns <> LoadTest.standIns <> FrontDoorTest.standIns <> VersionTest.standIns <> StartTest.standIns <> SupportTest.standIns <> CycleTimes.standIns
