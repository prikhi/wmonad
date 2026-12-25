-- | Tests of the control socket client: paths, codecs and one exchange.
module ControlTest (tests, standIns) where

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, putTMVar, readTMVar)
import Control.Exception (IOException, bracket, try)
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString (ByteString)
import Data.ByteString.Char8 qualified as BC
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Text qualified as T
import GHC.Stack (HasCallStack)
import Network.Socket
import Network.Socket.ByteString (sendAll)
import System.Directory (createDirectory)
import System.Environment (withArgs)
import System.Exit (ExitCode (ExitSuccess))
import System.FilePath (takeDirectory, (</>))
import System.IO.Error (doesNotExistErrorType, isDoesNotExistError, mkIOError)
import System.IO.Temp (withSystemTempDirectory)
import Test.Assert (assertContains, assertLeft_, assertLength, assertMatch, assertNotContains, assertNothing, assertPredicate, matching, satisfying, withDetail)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Cli.Main qualified as Cli
import WMonad.Runtime.Control
import WMonad.Test.Socket (recvLine)
import WMonad.Test.StandIn (runRole)

tests :: TestTree
tests =
    testGroup
        "Control"
        [ testGroup
            "socketPath"
            [ testCase "the display names the socket" socketFromDisplay
            , testCase "a display path names its file" socketFromDisplayPath
            , testCase "the runtime dir is set and absolute" runtimeDirNeeded
            , testCase "the display is set and plain" displayNeeded
            ]
        , testGroup
            "codecs"
            [ testCase "every request has a name" namesRoundTrip
            , testCase "a request is one JSON line" requestLine
            , testCase "a reply is answered or refused" replies
            , testCase "a reply that is neither is malformed" malformedReplies
            ]
        , testGroup
            "messages"
            [testCase "a connect error shows no socket number" connectMessage]
        , localOption (mkTimeout 5_000_000) $
            testGroup
                "sendRequest"
                [ testCase "sends the request and reads the reply" exchangeAnswered
                , testCase "reads a refusal" exchangeRefused
                , testCase "a close before the reply is an error" exchangeClosedEarly
                , testCase "a missing socket cannot be reached" exchangeNoSocket
                ]
        , -- It runs @wmonad msg@ as a stand-in.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "wmonad msg"
                [testCase "wmonad msg version prints the compositor's reply" msgVersionPrints]
        ]

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns = [("msg-version", withArgs ["msg", "version"] Cli.main)]

-- socketPath ---------------------------------------------------------------

socketFromDisplay :: IO ()
socketFromDisplay =
    socketPath (Just "/run/user/1000") (Just "wayland-1")
        @?= Right "/run/user/1000/wmonad/wayland-1.sock"

socketFromDisplayPath :: IO ()
socketFromDisplayPath =
    socketPath (Just "/run/user/1000") (Just "/run/user/1000/wayland-2")
        @?= Right "/run/user/1000/wmonad/wayland-2.sock"

runtimeDirNeeded :: IO ()
runtimeDirNeeded = do
    socketPath Nothing (Just "wayland-1") @?= Left NoRuntimeDir
    socketPath (Just "run/user") (Just "wayland-1") @?= Left NoRuntimeDir

displayNeeded :: IO ()
displayNeeded = do
    socketPath (Just "/run") Nothing @?= Left NoWaylandDisplay
    socketPath (Just "/run") (Just "") @?= Left NoWaylandDisplay
    socketPath (Just "/run") (Just "..") @?= Left (BadDisplayName "..")
    socketPath (Just "/run") (Just ".hidden") @?= Left (BadDisplayName ".hidden")

-- codecs -------------------------------------------------------------------

namesRoundTrip :: IO ()
namesRoundTrip = do
    map requestNamed ["version", "quit", "dump-state", "log-level", "settled"]
        @?= map Just [Version, Quit, DumpState, LogLevel ShowLevels, Settled]
    map requestName [Version, Quit, DumpState, LogLevel ResetLevels, Settled]
        @?= ["version", "quit", "dump-state", "log-level", "settled"]
    requestNames @?= ["version", "quit", "dump-state", "log-level", "settled"]
    assertNothing "the request of a name that is no request" (requestNamed "exec")

requestLine :: IO ()
requestLine = do
    encodeRequest Version @?= BC.pack "{\"request\":\"version\"}\n"
    encodeRequest DumpState @?= BC.pack "{\"request\":\"dump-state\"}\n"
    encodeRequest Settled @?= BC.pack "{\"request\":\"settled\"}\n"
    -- The shapes the compositor reads (docs/architecture.md, section 13).
    encodeRequest (LogLevel ShowLevels) @?= BC.pack "{\"request\":\"log-level\"}\n"
    encodeRequest (LogLevel (SetLevels (T.pack "comp.input=debug")))
        @?= BC.pack "{\"request\":\"log-level\",\"set\":\"comp.input=debug\"}\n"
    encodeRequest (LogLevel ResetLevels) @?= BC.pack "{\"request\":\"log-level\",\"reset\":true}\n"

replies :: IO ()
replies = do
    fields <- answered (decodeReply (BC.pack "{\"reply\":\"version\",\"compositor\":\"0.0.0\",\"wm\":{\"protocol\":\"1.0\",\"build\":null}}"))
    KeyMap.lookup (Key.fromString "compositor") fields @?= Just (Aeson.String (T.pack "0.0.0"))
    KeyMap.lookup (Key.fromString "wm") fields
        @?= Just (Aeson.object [Key.fromString "protocol" Aeson..= T.pack "1.0", Key.fromString "build" Aeson..= Aeson.Null])
    decodeReply (BC.pack "{\"error\":\"busy\",\"message\":\"close one\"}")
        @?= Right (Refused (Refusal (T.pack "busy") (T.pack "close one")))

malformedReplies :: IO ()
malformedReplies =
    mapM_
        (\line -> withDetail line (assertLeft_ "the reply decoded from the line" (decodeReply (BC.pack line))))
        ["not json", "[1]", "{\"error\":7}", "{\"compositor\":\"0.0.0\"}"]

-- messages -----------------------------------------------------------------

connectMessage :: IO ()
connectMessage = do
    let err = mkIOError doesNotExistErrorType "Network.Socket.connect: <socket: 6>" Nothing Nothing
        message = describeControlError "/run/wmonad/wayland-1.sock" (CannotConnect err)
    assertContains "the message for a missing socket" "the socket does not exist" message
    assertNotContains "the message for a missing socket" "<socket" message

-- sendRequest --------------------------------------------------------------

{- | Run a fake compositor that reads one request line, hands it over, and
answers with the given bytes, if any. Gives the body the socket's path and
a way to get the request the server read.
-}
withServer :: Maybe [ByteString] -> (FilePath -> IO ByteString -> IO a) -> IO a
withServer answer body =
    withSystemTempDirectory "wmonad-control" $ \dir -> do
        -- Where 'socketPath' looks for the display wayland-test, with dir as
        -- the runtime folder.
        createDirectory (dir </> "wmonad")
        let path = dir </> "wmonad" </> "wayland-test.sock"
        received <- newEmptyTMVarIO
        bracket (socket AF_UNIX Stream defaultProtocol) close $ \listener -> do
            bind listener (SockAddrUnix path)
            listen listener 1
            let serve = do
                    (conn, _) <- accept listener
                    line <- recvLine conn
                    atomically (putTMVar received line)
                    _ <- try @IOException (mapM_ (mapM_ (sendAll conn)) answer)
                    close conn
            bracket (forkIO serve) killThread $ \_ ->
                body path (atomically (readTMVar received))

-- | The fields of an answer; any other result fails the test.
answered :: (HasCallStack) => Either ControlError Reply -> IO Aeson.Object
answered =
    assertMatch "the reply" $ matching "an answer" $ \case
        Right (Answered fields) -> Just fields
        _ -> Nothing

exchangeAnswered :: IO ()
exchangeAnswered =
    -- The reply is longer than one read, so the client must join reads.
    withServer (Just [BC.pack ("{\"reply\":\"version\",\"compositor\":\"" <> long <> "\"}\n")]) $ \path request -> do
        reply <- sendRequest path Version
        request >>= (@?= encodeRequest Version)
        fields <- answered reply
        KeyMap.lookup (Key.fromString "compositor") fields
            @?= Just (Aeson.String (T.pack long))
  where
    long = replicate 10_000 'x'

exchangeRefused :: IO ()
exchangeRefused =
    withServer (Just [BC.pack "{\"error\":\"busy\",\"message\":\"close one\"}\n"]) $ \path _ -> do
        reply <- sendRequest path Quit
        reply @?= Right (Refused (Refusal (T.pack "busy") (T.pack "close one")))

exchangeClosedEarly :: IO ()
exchangeClosedEarly =
    withServer Nothing $ \path _ -> do
        reply <- sendRequest path DumpState
        reply @?= Left ClosedEarly

exchangeNoSocket :: IO ()
exchangeNoSocket =
    withSystemTempDirectory "wmonad-control" $ \dir -> do
        reply <- sendRequest (dir </> "missing.sock") Version
        err <- assertMatch "the reply from a missing socket" (matching "a CannotConnect error" (\case Left (CannotConnect err) -> Just err; _ -> Nothing)) reply
        assertPredicate "the connect error" (satisfying "an error that says the socket does not exist" isDoesNotExistError) err

-- wmonad msg ---------------------------------------------------------------

{- | @wmonad msg version@ sends the request to the display's socket and
prints the reply's fields as one JSON line, the WM's part included.
-}
msgVersionPrints :: IO ()
msgVersionPrints = do
    let reply = "{\"reply\":\"version\",\"compositor\":\"0.0.0\",\"wm\":{\"protocol\":\"1.0\",\"build\":\"wmonad 0.1.0\"}}"
    withServer (Just [BC.pack (reply <> "\n")]) $ \path request -> do
        (code, out, err) <-
            runRole
                "msg-version"
                [ ("XDG_RUNTIME_DIR", takeDirectory (takeDirectory path))
                , ("WAYLAND_DISPLAY", "wayland-test")
                ]
        request >>= (@?= encodeRequest Version)
        (code, err) @?= (ExitSuccess, "")
        assertLength "the lines wmonad msg printed" 1 (lines out)
        Aeson.decode @Aeson.Value (BLC.pack out) @?= Aeson.decode (BLC.pack reply)
