{-# LANGUAGE RequiredTypeArguments #-}

-- | Tests of the control socket client: paths, codecs and one exchange.
module ControlTest (tests, standIns) where

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, putTMVar, readTMVar)
import Control.Exception (IOException, bracket, finally, try)
import Control.Monad ((>=>))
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
import System.Environment (unsetEnv, withArgs)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (takeDirectory, (<.>), (</>))
import System.IO.Error (doesNotExistErrorType, mkIOError, permissionErrorType)
import System.Posix.Files (createSymbolicLink)
import System.Posix.Files.ByteString qualified as FilesByteString
import Test.Assert (Hint, assertContains, assertLeft_, assertLength, assertMatch, assertNotContains, assertNothing, matching, withDetail)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Cli.Build (Message (Message), Severity (Failure))
import WMonad.Cli.Console (showMessage)
import WMonad.Cli.Control
import WMonad.Cli.Main qualified as Cli
import WMonad.Test.Socket (connectAt, listenAt, recvLine, withShortTempDirectory)
import WMonad.Test.StandIn (runRole)

tests :: TestTree
tests =
    testGroup
        "Control"
        [ testGroup
            "socketPath"
            [ testCase "the display names the socket" socketFromDisplay
            , testCase "a display path is treated as unset" displayPathIsUnset
            , testCase "the runtime dir is set and absolute" runtimeDirNeeded
            , testCase "an empty, path or dot display is treated as unset" unnamedDisplayIsUnset
            , testCase "with no display the only live socket is used" onlyLiveWithoutDisplay
            , testCase "with no live socket there is an error" noLiveSocket
            , testCase "with several live sockets there is an error" severalLiveSockets
            , testCase "a display whose socket is not live falls back" displayNotLiveFallsBack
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
            [ testCase "an exchange error shows no socket number" exchangeMessage
            , testCase "no live session says how to start one" noLiveMessage
            , testCase "several live sessions name them and say to set the display" severalMessage
            , testCase "an unreadable folder names it and says what to do" unreadableFolderMessage
            , testCase "a socket that cannot be probed names it and says what to do" cannotProbeMessage
            , testCase "a probed socket path that is too long says to shorten it" cannotProbeTooLongMessage
            , testCase "a permission error on a socket path at the socket limit says to check its owner" cannotProbeAtLimitPermissionMessage
            , testCase "a socket probed for another reason says to try again" cannotProbeOtherMessage
            , testCase "a non-ASCII socket path past the byte limit says to shorten it" nonAsciiTooLongMessage
            ]
        , localOption (mkTimeout 5_000_000) $
            testGroup
                "findSession"
                [ testCase "an unset or relative runtime dir is an error" noRuntimeDir
                , testCase "the only live socket is found with no display" oneLiveSocket
                , testCase "no live socket is an error" noLiveSession
                , testCase "several live sockets are an error" severalLiveSessions
                , testCase "the display wins even with others live" displayWins
                , testCase "a dead socket beside a live one finds the live one" deadBesideLive
                , testCase "a display naming a missing socket finds the live one" missingDisplaySocket
                , testCase "a display that names no socket is treated as unset" unnamedDisplayFindsOnly
                , testCase "live listeners with non-socket names are ignored" nonSocketNamesIgnored
                , testCase "a missing control folder is no session" missingControlFolder
                , testCase "a control folder that cannot be listed is an error" unlistableControlFolder
                , testCase "a socket that cannot be probed is an error" cannotProbe
                , testCase "a scanned socket that cannot be probed is an error" scannedCannotProbe
                , testCase "a display that is a path to a live socket elsewhere is treated as unset" slashDisplayFindsFolderSocket
                , testCase "a named socket path at the socket limit is an error" longNamedSocket
                , testCase "a scanned socket path at the socket limit is an error" longScannedSocket
                , testCase "the only live socket with a non-ASCII name is found" nonAsciiSocketFound
                , testCase "a non-ASCII socket path at the byte limit is an error" nonAsciiSocketAtLimit
                ]
        , localOption (mkTimeout 5_000_000) $
            testGroup
                "sendRequestOn"
                [ testCase "sends the request and reads the reply" sendRequestOnAnswered
                , testCase "reads a refusal" sendRequestOnRefused
                , testCase "a close before the reply is an error" sendRequestOnClosedEarly
                , testCase "an unconnected socket fails the exchange" sendRequestOnUnconnected
                ]
        , -- It runs @wmonad msg@ as a stand-in.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "wmonad msg"
                [ testCase "wmonad msg version prints the compositor's reply" msgVersionPrints
                , testCase "wmonad msg version finds the only session with no WAYLAND_DISPLAY" msgVersionFindsOnlySession
                , testCase "wmonad msg errors prints the ring as one line, a hostile message escaped" msgErrorsEscapes
                , testCase "wmonad msg with no runtime dir prints one line" msgNoRuntimeDirPrintsOneLine
                , testCase "a wrong command line prints the teaching on two lines" usageErrorPrintsTeaching
                , testCase "wmonad msg several live sessions escape a name stderr cannot encode" msgSeveralEscapesBadName
                , testCase "wmonad msg a socket that cannot be probed escapes a name stderr cannot encode" msgCannotProbeEscapesBadName
                ]
        , -- It runs the cli's console as a stand-in.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "console"
                [ testCase "showMessage escapes a name stderr cannot encode and a control character" showMessageEscapesBadName
                , testCase "showMessage keeps newlines and tabs in another tool's output" showMessageKeepsLines
                ]
        ]

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns =
    [ ("msg-version", withArgs ["msg", "version"] Cli.main)
    , ("msg-errors", withArgs ["msg", "errors"] Cli.main)
    , ("msg-version-unset-display", msgVersionUnsetDisplay)
    , ("msg-no-runtime-dir", msgNoRuntimeDir)
    , ("usage-error", withArgs ["msg", "bogus"] Cli.main)
    , ("show-message", showMessage (Message Failure "bad\xFF and \ESC[31mred"))
    , ("show-message-lines", showMessage (Message Failure "wmonad-compositor --version failed with exit code 1: first line\nsecond\tline \ESC[31mred \xFF"))
    ]

{- | @wmonad msg version@ with @WAYLAND_DISPLAY@ unset, whatever the
environment inherited.
-}
msgVersionUnsetDisplay :: IO ()
msgVersionUnsetDisplay = unsetEnv "WAYLAND_DISPLAY" *> withArgs ["msg", "version"] Cli.main

{- | @wmonad msg version@ with @XDG_RUNTIME_DIR@ and @WAYLAND_DISPLAY@
unset, whatever the environment inherited.
-}
msgNoRuntimeDir :: IO ()
msgNoRuntimeDir = unsetEnv "XDG_RUNTIME_DIR" *> unsetEnv "WAYLAND_DISPLAY" *> withArgs ["msg", "version"] Cli.main

-- socketPath ---------------------------------------------------------------

socketFromDisplay :: IO ()
socketFromDisplay =
    socketPath (Just "/run/user/1000") (Just "wayland-1") ["wayland-2.sock", "wayland-1.sock"]
        @?= Right "/run/user/1000/wmonad/wayland-1.sock"

displayPathIsUnset :: IO ()
displayPathIsUnset = do
    socketPath (Just "/run/user/1000") (Just "/run/user/1000/wayland-2") ["wayland-2.sock"]
        @?= Right "/run/user/1000/wmonad/wayland-2.sock"
    socketPath (Just "/run/user/1000") (Just "/run/user/1000/wayland-2") ["wayland-3.sock", "wayland-2.sock"]
        @?= Left (SeveralLiveSessions "/run/user/1000/wmonad" ["wayland-2", "wayland-3"])

runtimeDirNeeded :: IO ()
runtimeDirNeeded = do
    socketPath Nothing (Just "wayland-1") ["wayland-1.sock"] @?= Left NoRuntimeDir
    socketPath (Just "run/user") (Just "wayland-1") ["wayland-1.sock"] @?= Left NoRuntimeDir
    socketPath (Just "/run") (Just "wayland-1") ["wayland-1.sock"]
        @?= Right "/run/wmonad/wayland-1.sock"

unnamedDisplayIsUnset :: IO ()
unnamedDisplayIsUnset = do
    mapM_ check ["", "wayland-1/", "/", "/run/user/1000/wayland-2", "..", ".hidden"]
    -- A live socket under the name an empty or dot display would
    -- wrongly name does not win over the other live socket.
    socketPath (Just "/run") (Just "") [".sock", "wayland-1.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" ["", "wayland-1"])
    socketPath (Just "/run") (Just ".hidden") [".hidden.sock", "wayland-1.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" [".hidden", "wayland-1"])
    socketPath (Just "/run") (Just "wayland-1") ["wayland-1.sock"]
        @?= Right "/run/wmonad/wayland-1.sock"
  where
    check :: (HasCallStack) => String -> IO ()
    check display = do
        socketPath (Just "/run") (Just display) ["wayland-1.sock"]
            @?= Right "/run/wmonad/wayland-1.sock"
        socketPath (Just "/run") (Just display) ["wayland-3.sock", "wayland-2.sock"]
            @?= Left (SeveralLiveSessions "/run/wmonad" ["wayland-2", "wayland-3"])

onlyLiveWithoutDisplay :: IO ()
onlyLiveWithoutDisplay = do
    socketPath (Just "/run") Nothing ["wayland-2.sock"]
        @?= Right "/run/wmonad/wayland-2.sock"
    socketPath (Just "/run") Nothing ["wayland-2.sock", "wayland-2.sock"]
        @?= Right "/run/wmonad/wayland-2.sock"

noLiveSocket :: IO ()
noLiveSocket = do
    socketPath (Just "/run") Nothing [] @?= Left (NoLiveSession "/run/wmonad")
    socketPath (Just "/run") (Just "wayland-1") [] @?= Left (NoLiveSession "/run/wmonad")
    socketPath (Just "/run") Nothing ["wayland-2.sock"]
        @?= Right "/run/wmonad/wayland-2.sock"

severalLiveSockets :: IO ()
severalLiveSockets = do
    socketPath (Just "/run") Nothing ["wayland-3.sock", "wayland-2.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" ["wayland-2", "wayland-3"])
    socketPath (Just "/run") Nothing ["wayland.sock", "wayland-1.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" ["wayland", "wayland-1"])
    socketPath (Just "/run") Nothing ["wayland-1.sock", "wayland.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" ["wayland", "wayland-1"])
    socketPath (Just "/run") (Just "wayland-1") ["wayland-3.sock", "wayland-2.sock"]
        @?= Left (SeveralLiveSessions "/run/wmonad" ["wayland-2", "wayland-3"])
    socketPath (Just "/run") (Just "wayland-2") ["wayland-3.sock", "wayland-2.sock"]
        @?= Right "/run/wmonad/wayland-2.sock"

displayNotLiveFallsBack :: IO ()
displayNotLiveFallsBack =
    socketPath (Just "/run") (Just "wayland-1") ["wayland-2.sock"]
        @?= Right "/run/wmonad/wayland-2.sock"

-- codecs -------------------------------------------------------------------

namesRoundTrip :: IO ()
namesRoundTrip = do
    map requestNamed ["version", "quit", "dump-state", "log-level", "settled", "dump-trace", "errors"]
        @?= map Just [Version, Quit, DumpState, LogLevel ShowLevels, Settled, DumpTrace, Errors]
    map requestName [Version, Quit, DumpState, LogLevel ResetLevels, Settled, DumpTrace, Errors]
        @?= ["version", "quit", "dump-state", "log-level", "settled", "dump-trace", "errors"]
    requestNames @?= ["version", "quit", "dump-state", "log-level", "settled", "dump-trace", "errors"]
    assertNothing "the request of a name that is no request" (requestNamed "exec")

requestLine :: IO ()
requestLine = do
    encodeRequest Version @?= BC.pack "{\"request\":\"version\"}\n"
    encodeRequest DumpState @?= BC.pack "{\"request\":\"dump-state\"}\n"
    encodeRequest Settled @?= BC.pack "{\"request\":\"settled\"}\n"
    encodeRequest DumpTrace @?= BC.pack "{\"request\":\"dump-trace\"}\n"
    encodeRequest Errors @?= BC.pack "{\"request\":\"errors\"}\n"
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

exchangeMessage :: IO ()
exchangeMessage = do
    let err = mkIOError doesNotExistErrorType "Network.Socket.sendAll: <socket: 6>" Nothing Nothing
        message = describeControlError "/run/wmonad/wayland-1.sock" (ExchangeFailed err)
    assertContains "the message for a failed exchange" "the socket does not exist" message
    assertNotContains "the message for a failed exchange" "<socket" message

noLiveMessage :: IO ()
noLiveMessage = do
    message <- describeSocketPathError (NoLiveSession "/run/user/1000/wmonad")
    assertContains "the message for no live session" "no running wmonad session was found" message
    assertContains "the message for no live session" "/run/user/1000/wmonad" message
    assertContains "the message for no live session" "wmonad --nested" message
    assertNotContains "the message for no live session" "WAYLAND_DISPLAY" message

severalMessage :: IO ()
severalMessage = do
    message <- describeSocketPathError (SeveralLiveSessions "/run/wmonad" ["wayland-2", "wayland-3"])
    assertContains "the message for several live sessions" "wayland-2, wayland-3" message
    assertContains "the message for several live sessions" "Set WAYLAND_DISPLAY to one of them." message

unreadableFolderMessage :: IO ()
unreadableFolderMessage = do
    message <- describeSocketPathError (UnreadableFolder "/run/user/1000/wmonad" (mkIOError permissionErrorType "raw" Nothing Nothing))
    assertContains "the message for an unreadable folder" "/run/user/1000/wmonad" message
    assertContains "the message for an unreadable folder" "permission denied" message
    assertContains "the message for an unreadable folder" "Check that the folder can be listed" message
    assertContains "the message for an unreadable folder" "set WAYLAND_DISPLAY" message

cannotProbeMessage :: IO ()
cannotProbeMessage = do
    message <- describeSocketPathError (CannotProbe "/run/user/1000/wmonad/wayland-9.sock" (mkIOError permissionErrorType "raw" Nothing Nothing))
    assertContains "the message for a socket that cannot be probed" "/run/user/1000/wmonad/wayland-9.sock" message
    assertContains "the message for a socket that cannot be probed" "permission denied" message
    assertContains "the message for a socket that cannot be probed" "Check the socket's owner and mode." message
    assertNotContains "the message for a socket that cannot be probed" "Try again" message

cannotProbeTooLongMessage :: IO ()
cannotProbeTooLongMessage = do
    let path = "/run/user/1000/wmonad/" <> replicate 100 'a' <> ".sock"
    message <- describeSocketPathError (CannotProbe path (userError "the path is too long for a socket"))
    assertContains "the message for a socket path that is too long" path message
    assertContains "the message for a socket path that is too long" "the path is too long for a socket" message
    assertContains "the message for a socket path that is too long" "Use a shorter XDG_RUNTIME_DIR or display name." message
    assertNotContains "the message for a socket path that is too long" "Try again" message

{- | A permission error on a path of 107 bytes, the largest
accepted length, is a permission error, not a path that is too
long.
-}
cannotProbeAtLimitPermissionMessage :: IO ()
cannotProbeAtLimitPermissionMessage = do
    let path = "/run/user/1000/wmonad/" <> replicate 80 'a' <> ".sock"
    message <- describeSocketPathError (CannotProbe path (mkIOError permissionErrorType "raw" Nothing Nothing))
    assertContains "the message for a permission error at the socket limit" path message
    assertContains "the message for a permission error at the socket limit" "permission denied" message
    assertContains "the message for a permission error at the socket limit" "Check the socket's owner and mode." message
    assertNotContains "the message for a permission error at the socket limit" "Use a shorter XDG_RUNTIME_DIR or display name." message
    assertNotContains "the message for a permission error at the socket limit" "Try again" message

cannotProbeOtherMessage :: IO ()
cannotProbeOtherMessage = do
    message <- describeSocketPathError (CannotProbe "/run/user/1000/wmonad/wayland-9.sock" (userError "too many levels of symbolic links"))
    assertContains "the message for a socket probed for another reason" "/run/user/1000/wmonad/wayland-9.sock" message
    assertContains "the message for a socket probed for another reason" "too many levels of symbolic links" message
    assertContains "the message for a socket probed for another reason" "Try again, and check the compositor's log if it keeps happening." message

{- | A path of 60 @é@ characters is 87 characters but 147 bytes in
the file system's encoding, past the socket limit, so its advice
says to shorten it, not to try again.
-}
nonAsciiTooLongMessage :: IO ()
nonAsciiTooLongMessage = do
    let path = "/run/user/1000/wmonad/" <> replicate 60 'é' <> ".sock"
    message <- describeSocketPathError (CannotProbe path (userError "the path is too long for a socket"))
    assertContains "the message for a non-ASCII socket path past the byte limit" path message
    assertContains "the message for a non-ASCII socket path past the byte limit" "Use a shorter XDG_RUNTIME_DIR or display name." message
    assertNotContains "the message for a non-ASCII socket path past the byte limit" "Try again" message

-- sendRequestOn ------------------------------------------------------------

{- | Connect to the server at @path@, send one request over the connection
with 'sendRequestOn', and close the connection.
-}
sendOn :: FilePath -> Request -> IO (Either ControlError Reply)
sendOn path request = bracket (connectAt path) close $ \sock -> sendRequestOn sock request

{- | Run a fake compositor that reads one request line, hands it over, and
answers with the given bytes, if any. Gives the body the socket's path and
a way to get the request the server read.
-}
withServer :: Maybe [ByteString] -> (FilePath -> IO ByteString -> IO a) -> IO a
withServer answer body =
    -- Where 'socketPath' looks for the display wayland-test, with dir as
    -- the runtime folder.
    withRuntime $ \dir -> do
        let path = dir </> "wmonad" </> "wayland-test.sock"
        received <- newEmptyTMVarIO
        bracket (listenAt path) close $ \listener -> do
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

sendRequestOnAnswered :: IO ()
sendRequestOnAnswered =
    -- The reply is longer than one read, so the client must join reads.
    withServer (Just [BC.pack ("{\"reply\":\"version\",\"compositor\":\"" <> long <> "\"}\n")]) $ \path request -> do
        reply <- sendOn path Version
        request >>= (@?= encodeRequest Version)
        fields <- answered reply
        KeyMap.lookup (Key.fromString "compositor") fields
            @?= Just (Aeson.String (T.pack long))
  where
    long = replicate 10_000 'x'

sendRequestOnRefused :: IO ()
sendRequestOnRefused =
    withServer (Just [BC.pack "{\"error\":\"busy\",\"message\":\"close one\"}\n"]) $ \path _ -> do
        reply <- sendOn path Quit
        reply @?= Right (Refused (Refusal (T.pack "busy") (T.pack "close one")))

sendRequestOnClosedEarly :: IO ()
sendRequestOnClosedEarly =
    withServer Nothing $ \path _ -> do
        reply <- sendOn path DumpState
        reply @?= Left ClosedEarly

sendRequestOnUnconnected :: IO ()
sendRequestOnUnconnected =
    bracket (socket AF_UNIX Stream defaultProtocol) close $ \sock -> do
        reply <- sendRequestOn sock Version
        assertMatch
            "the reply from an unconnected socket"
            (matching "an ExchangeFailed error" (\case Left (ExchangeFailed _) -> Just (); _ -> Nothing))
            reply

-- findSession --------------------------------------------------------------

{- | Run @body@ with a runtime folder holding live listeners for the
given displays and dead socket files for the other given displays. A
dead socket is a socket bound and then closed, so its file stays and
nothing listens on it. The body gets the runtime folder.
-}
withSockets :: ([String], [String]) -> (FilePath -> IO a) -> IO a
withSockets (liveDisplays, deadDisplays) body =
    withRuntime $ \dir -> do
        listeners <- mapM (listenOn dir) liveDisplays
        mapM_ (listenOn dir >=> close) deadDisplays
        finally (body dir) (mapM_ close listeners)
  where
    listenOn dir display = listenNamed dir (display <.> "sock")

{- | Run @body@ with a runtime folder holding live listeners for the
given socket file names, exactly as written. The body gets the runtime
folder.
-}
withNamedSockets :: [String] -> (FilePath -> IO a) -> IO a
withNamedSockets names body =
    withRuntime $ \dir -> do
        listeners <- mapM (listenNamed dir) names
        finally (body dir) (mapM_ close listeners)

{- | Run @body@ with a fresh runtime folder holding the empty session
folder @wmonad@, where 'socketPath' and 'findSession' look. The body gets
the runtime folder.
-}
withRuntime :: (FilePath -> IO a) -> IO a
withRuntime body =
    withShortTempDirectory $ \dir -> do
        createDirectory (dir </> "wmonad")
        body dir

listenNamed :: FilePath -> String -> IO Socket
listenNamed dir name = listenAt (dir </> "wmonad" </> name)

-- | The path of the session 'findSession' found, closing its connection.
foundPath :: (HasCallStack) => Either SocketPathError (Socket, FilePath) -> IO FilePath
foundPath result = do
    (sock, path) <-
        assertMatch
            "the session found"
            (matching "a live session" (\case Right found -> Just found; _ -> Nothing))
            result
    close sock
    pure path

noRuntimeDir :: IO ()
noRuntimeDir = do
    findSession Nothing Nothing >>= (@?= Left NoRuntimeDir)
    findSession (Just "run/user") Nothing >>= (@?= Left NoRuntimeDir)
    oneLiveFound

oneLiveSocket :: IO ()
oneLiveSocket =
    withSockets (["wayland-2"], []) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-2.sock"

noLiveSession :: IO ()
noLiveSession = do
    withSockets ([], []) $ \dir ->
        findSession (Just dir) Nothing >>= (@?= Left (NoLiveSession (dir </> "wmonad")))
    oneLiveFound

severalLiveSessions :: IO ()
severalLiveSessions = do
    withSockets (["wayland-3", "wayland-2"], []) $ \dir ->
        findSession (Just dir) Nothing
            >>= (@?= Left (SeveralLiveSessions (dir </> "wmonad") ["wayland-2", "wayland-3"]))
    withSockets (["wayland-2"], []) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-2.sock"

displayWins :: IO ()
displayWins = do
    withSockets (["wayland-1", "wayland-2"], []) $ \dir -> do
        findSession (Just dir) Nothing
            >>= (@?= Left (SeveralLiveSessions (dir </> "wmonad") ["wayland-1", "wayland-2"]))
        path <- foundPath =<< findSession (Just dir) (Just "wayland-1")
        path @?= dir </> "wmonad" </> "wayland-1.sock"

deadBesideLive :: IO ()
deadBesideLive = do
    withSockets (["wayland-2"], ["wayland-1"]) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-2.sock"
        byDisplay <- foundPath =<< findSession (Just dir) (Just "wayland-1")
        byDisplay @?= dir </> "wmonad" </> "wayland-2.sock"
    withSockets ([], ["wayland-1"]) $ \dir ->
        findSession (Just dir) Nothing >>= (@?= Left (NoLiveSession (dir </> "wmonad")))

missingDisplaySocket :: IO ()
missingDisplaySocket =
    withSockets (["wayland-2"], []) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) (Just "wayland-1")
        path @?= dir </> "wmonad" </> "wayland-2.sock"

unnamedDisplayFindsOnly :: IO ()
unnamedDisplayFindsOnly = do
    mapM_ one ["", "/run/user/1000/wayland-2", ".hidden"]
    mapM_ several ["", "/run/user/1000/wayland-2", ".hidden"]
    -- A live listener under the name an empty or dot display would
    -- wrongly name is not a session, so the other live socket is found.
    withNamedSockets [".sock", "wayland-1.sock"] $ \dir -> do
        path <- foundPath =<< findSession (Just dir) (Just "")
        path @?= dir </> "wmonad" </> "wayland-1.sock"
    withNamedSockets [".hidden.sock", "wayland-1.sock"] $ \dir -> do
        path <- foundPath =<< findSession (Just dir) (Just ".hidden")
        path @?= dir </> "wmonad" </> "wayland-1.sock"
  where
    one :: (HasCallStack) => String -> IO ()
    one display =
        withSockets (["wayland-2"], []) $ \dir -> do
            path <- foundPath =<< findSession (Just dir) (Just display)
            path @?= dir </> "wmonad" </> "wayland-2.sock"
    several :: (HasCallStack) => String -> IO ()
    several display =
        withSockets (["wayland-3", "wayland-2"], []) $ \dir ->
            findSession (Just dir) (Just display)
                >>= (@?= Left (SeveralLiveSessions (dir </> "wmonad") ["wayland-2", "wayland-3"]))

nonSocketNamesIgnored :: IO ()
nonSocketNamesIgnored =
    withNamedSockets [".wayland-9.sock", "wayland-1.sock", "wayland-9.sock.new"] $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-1.sock"

missingControlFolder :: IO ()
missingControlFolder = do
    withShortTempDirectory $ \dir ->
        findSession (Just dir) Nothing >>= (@?= Left (NoLiveSession (dir </> "wmonad")))
    oneLiveFound

{- | The positive control for the no-session cases: one live socket with
no display is found.
-}
oneLiveFound :: (HasCallStack) => IO ()
oneLiveFound =
    withSockets (["wayland-1"], []) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-1.sock"

unlistableControlFolder :: IO ()
unlistableControlFolder = do
    withShortTempDirectory $ \dir -> do
        writeFile (dir </> "wmonad") ""
        found <- findSession (Just dir) Nothing
        assertMatch
            "the search with a control folder that is a file"
            (matching "an UnreadableFolder error for the folder" (\case Left (UnreadableFolder folder _) | folder == dir </> "wmonad" -> Just (); _ -> Nothing))
            found
    withSockets (["wayland-1"], []) $ \dir -> do
        path <- foundPath =<< findSession (Just dir) Nothing
        path @?= dir </> "wmonad" </> "wayland-1.sock"

{- | A symbolic link named @wayland-9.sock@ that points to itself gives
"too many levels of symbolic links" when probed, for every user.
'findSession' reports it instead of using the live socket beside it.
-}
cannotProbe :: IO ()
cannotProbe = expectCannotProbe (Just "wayland-9") (cannotProbeCheck "the search naming a socket that cannot be probed")

{- | With no display, a scanned symbolic link named @wayland-9.sock@ that
points to itself gives "too many levels of symbolic links" when probed.
'findSession' reports it instead of using the live socket beside it.
-}
scannedCannotProbe :: IO ()
scannedCannotProbe = expectCannotProbe Nothing (cannotProbeCheck "the search scanning a socket that cannot be probed")

cannotProbeCheck :: forall hint -> (HasCallStack, Hint hint) => FilePath -> Either SocketPathError (Socket, FilePath) -> IO ()
cannotProbeCheck hint dir =
    assertMatch
        hint
        (matching "a CannotProbe error for that socket" (\case Left (CannotProbe path _) | path == dir </> "wmonad" </> "wayland-9.sock" -> Just (); _ -> Nothing))

{- | A search by @display@ for a symbolic link named @wayland-9.sock@ that
points to itself, beside a live wayland-1 socket. The check takes the
runtime folder and the search's result. The live socket is then found
by naming it.
-}
expectCannotProbe :: (HasCallStack) => Maybe String -> (FilePath -> Either SocketPathError (Socket, FilePath) -> IO ()) -> IO ()
expectCannotProbe display check =
    withNamedSockets ["wayland-1.sock"] $ \dir -> do
        let unprobeable = dir </> "wmonad" </> "wayland-9.sock"
        createSymbolicLink unprobeable unprobeable
        found <- findSession (Just dir) display
        check dir found
        path <- foundPath =<< findSession (Just dir) (Just "wayland-1")
        path @?= dir </> "wmonad" </> "wayland-1.sock"

{- | A display that is a path to a live socket outside the folder names
no socket, so the scan finds the folder's own socket.
-}
slashDisplayFindsFolderSocket :: IO ()
slashDisplayFindsFolderSocket = do
    withRuntime $ \dir -> do
        inside <- listenNamed dir "wayland-1.sock"
        outside <- listenAt (dir </> "outside.sock")
        finally
            ( do
                path <- foundPath =<< findSession (Just dir) (Just (dir </> "outside"))
                path @?= dir </> "wmonad" </> "wayland-1.sock"
                byDisplay <- foundPath =<< findSession (Just dir) (Just "wayland-1")
                byDisplay @?= dir </> "wmonad" </> "wayland-1.sock"
            )
            (close inside >> close outside)

-- | A display whose socket path in @folder@ has the given length.
displayOfLength :: FilePath -> Int -> String
displayOfLength folder target = replicate (target - length folder - 6) 'a'

longNamedSocket :: IO ()
longNamedSocket = do
    withRuntime $ \dir -> do
        let folder = dir </> "wmonad"
        -- One byte under the limit: the probe tries, finds nothing, and
        -- the scan finds no live socket.
        findSession (Just dir) (Just (displayOfLength folder 107))
            >>= (@?= Left (NoLiveSession folder))
        found <- findSession (Just dir) (Just (displayOfLength folder 108))
        err <-
            assertMatch
                "the search naming a socket at the socket limit"
                (matching "a CannotProbe error for that socket" (\case Left err@(CannotProbe path _) | path == folder </> (displayOfLength folder 108 <.> "sock") -> Just err; _ -> Nothing))
                found
        message <- describeSocketPathError err
        assertContains "the message for a socket path at the limit" "the path is too long for a socket" message
        assertContains "the message for a socket path at the limit" "Use a shorter XDG_RUNTIME_DIR or display name." message
        assertContains "the message for a socket path at the limit" (folder </> (displayOfLength folder 108 <.> "sock")) message

longScannedSocket :: IO ()
longScannedSocket = do
    withRuntime $ \dir -> do
        let folder = dir </> "wmonad"
        -- One byte under the limit: a dead socket file is probed, refused,
        -- and the search finds no live socket.
        dead <- listenNamed dir (displayOfLength folder 107 <.> "sock")
        close dead
        findSession (Just dir) Nothing >>= (@?= Left (NoLiveSession folder))
    withRuntime $ \dir -> do
        let folder = dir </> "wmonad"
            name = displayOfLength folder 108 <.> "sock"
        writeFile (folder </> name) ""
        found <- findSession (Just dir) Nothing
        err <-
            assertMatch
                "the search scanning a socket at the socket limit"
                (matching "a CannotProbe error for that socket" (\case Left err@(CannotProbe path _) | path == folder </> name -> Just err; _ -> Nothing))
                found
        message <- describeSocketPathError err
        assertContains "the message for a scanned socket path at the limit" "the path is too long for a socket" message
        assertContains "the message for a scanned socket path at the limit" "Use a shorter XDG_RUNTIME_DIR or display name." message
        assertContains "the message for a scanned socket path at the limit" (folder </> name) message

{- | The only live socket in the folder, named @café.sock@ at its
bytes in the file system's encoding, is found with no display.
-}
nonAsciiSocketFound :: IO ()
nonAsciiSocketFound =
    withRuntime $ \dir -> do
        listener <- listenAt (dir </> "wmonad" </> "café.sock")
        finally
            ( do
                path <- foundPath =<< findSession (Just dir) Nothing
                path @?= dir </> "wmonad" </> "café.sock"
            )
            (close listener)

{- | A display whose socket path is 107 characters but 108 bytes,
because its first character is @é@, is past the socket limit in
bytes and is an error, not a missing socket.
-}
nonAsciiSocketAtLimit :: IO ()
nonAsciiSocketAtLimit =
    withRuntime $ \dir -> do
        let folder = dir </> "wmonad"
            display = 'é' : replicate (107 - length folder - 7) 'a'
        found <- findSession (Just dir) (Just display)
        err <-
            assertMatch
                "the search naming a non-ASCII socket at the byte limit"
                (matching "a CannotProbe error for that socket" (\case Left err@(CannotProbe path _) | path == folder </> (display <.> "sock") -> Just err; _ -> Nothing))
                found
        message <- describeSocketPathError err
        assertContains "the message for a non-ASCII socket path at the byte limit" "the path is too long for a socket" message
        assertContains "the message for a non-ASCII socket path at the byte limit" "Use a shorter XDG_RUNTIME_DIR or display name." message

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

{- | @wmonad msg errors@ sends the request and prints the ring as one
JSON line. A diagnostic's text that holds a newline and a terminal's
escape comes out as JSON escapes, so it cannot style the terminal or
break the line, and the line decodes to the reply the compositor sent.
-}
msgErrorsEscapes :: IO ()
msgErrorsEscapes = do
    let reply =
            "{\"reply\":\"errors\",\"diagnostics\":[{\"code\":\"WMONAD-0000\",\"severity\":\"error\",\"count\":2,"
                <> "\"what\":\"threw\\n\\u001b[2Jcleared\",\"next\":\"Fix it.\",\"subject\":\"a window's opening\"}],\"dropped\":3}"
    withServer (Just [BC.pack (reply <> "\n")]) $ \path request -> do
        (code, out, err) <-
            runRole
                "msg-errors"
                [ ("XDG_RUNTIME_DIR", takeDirectory (takeDirectory path))
                , ("WAYLAND_DISPLAY", "wayland-test")
                ]
        request >>= (@?= encodeRequest Errors)
        (code, err) @?= (ExitSuccess, "")
        assertLength "the lines wmonad msg printed" 1 (lines out)
        assertNotContains "the line wmonad msg printed" "\ESC" out
        assertContains "the line wmonad msg printed" "\\u001b[2J" out
        Aeson.decode @Aeson.Value (BLC.pack out) @?= Aeson.decode (BLC.pack reply)

{- | @wmonad msg version@ with no @WAYLAND_DISPLAY@ sends the request to
the only session in the runtime folder and prints its reply.
-}
msgVersionFindsOnlySession :: IO ()
msgVersionFindsOnlySession = do
    let reply = "{\"reply\":\"version\",\"compositor\":\"0.0.0\",\"wm\":{\"protocol\":\"1.0\",\"build\":\"wmonad 0.1.0\"}}"
    withServer (Just [BC.pack (reply <> "\n")]) $ \path request -> do
        (code, out, err) <-
            runRole
                "msg-version-unset-display"
                [("XDG_RUNTIME_DIR", takeDirectory (takeDirectory path))]
        (code, err) @?= (ExitSuccess, "")
        request >>= (@?= encodeRequest Version)
        assertLength "the lines wmonad msg printed" 1 (lines out)
        Aeson.decode @Aeson.Value (BLC.pack out) @?= Aeson.decode (BLC.pack reply)

{- | @wmonad msg version@ with no @XDG_RUNTIME_DIR@ exits 3 and prints
the error on one line, with one trailing newline and no escape.
-}
msgNoRuntimeDirPrintsOneLine :: IO ()
msgNoRuntimeDirPrintsOneLine = do
    (code, out, err) <- runRole "msg-no-runtime-dir" []
    code @?= ExitFailure 3
    out @?= ""
    err @?= "wmonad msg: error: XDG_RUNTIME_DIR is unset or not an absolute path, so the control socket cannot be found. Run wmonad msg inside the wmonad session.\n"

{- | @wmonad msg bogus@ exits 2 and prints the error, then the two-line
usage teaching, each line as written.
-}
usageErrorPrintsTeaching :: IO ()
usageErrorPrintsTeaching = do
    (code, out, err) <- runRole "usage-error" []
    code @?= ExitFailure 2
    out @?= ""
    err @?= "wmonad: error: unknown request \"bogus\"; the requests are: version, quit, dump-state, log-level, settled, dump-trace, errors.\nUsage: wmonad msg [OPTIONS] REQUEST [DIRECTIVES...]\nRun `wmonad msg --help` for more.\n"

{- | @wmonad msg@ with live sessions named @bad\xFF.sock@ and
@good.sock@ and no display exits 3 and shows the bad name as escapes
and the good name as written, on a stderr whose encoding is ASCII.
The name's bytes in the file system's encoding are @C3 BF@, and
listing the folder decodes them as @U+DCC3@ and @U+DCBF@, which that
encoding cannot encode.
-}
msgSeveralEscapesBadName :: IO ()
msgSeveralEscapesBadName =
    withNamedSockets ["bad\xFF.sock", "good.sock"] $ \dir -> do
        (code, out, err) <-
            runRole
                "msg-version-unset-display"
                [ ("XDG_RUNTIME_DIR", dir)
                , ("LC_ALL", "C")
                , ("LANG", "C")
                ]
        code @?= ExitFailure 3
        out @?= ""
        assertContains "the error naming the sessions" "bad\\u{dcc3}\\u{dcbf}, good." err

{- | @wmonad msg@ scanning a self-pointing symlink named
@bad\xFF.sock@ exits 3 and shows its name as an escape, on a stderr
whose encoding is ASCII. Listing the folder decodes the byte @0xFF@ as
@U+DCFF@, which that encoding cannot encode.
-}
msgCannotProbeEscapesBadName :: IO ()
msgCannotProbeEscapesBadName =
    withRuntime $ \dir -> do
        -- The name as bytes, so the file holds the byte 0xFF itself.
        let unprobeable = BC.pack (dir </> "wmonad" </> "bad\xFF.sock")
        FilesByteString.createSymbolicLink unprobeable unprobeable
        (code, _, err) <-
            runRole
                "msg-version-unset-display"
                [ ("XDG_RUNTIME_DIR", dir)
                , ("LC_ALL", "C")
                , ("LANG", "C")
                ]
        code @?= ExitFailure 3
        assertContains "the stderr for a socket that cannot be probed" "cannot check whether the control socket at" err
        assertContains "the stderr for a socket that cannot be probed" "bad\\u{dcff}.sock" err

{- | The cli's @showMessage@ on a stderr whose encoding is ASCII shows a
name it cannot encode and a control character as escapes, and the rest
as written.
-}
showMessageEscapesBadName :: IO ()
showMessageEscapesBadName = do
    (code, _, err) <- runRole "show-message" [("LC_ALL", "C"), ("LANG", "C")]
    code @?= ExitSuccess
    assertContains "the message with a name and a control character" "bad\\u{00ff} and \\u{001b}[31mred" err

{- | The cli's @showMessage@ on a stderr whose encoding is ASCII keeps
the newlines and tabs of another tool's output as written, and shows
its other control characters and a name it cannot encode as escapes.
-}
showMessageKeepsLines :: IO ()
showMessageKeepsLines = do
    (code, _, err) <- runRole "show-message-lines" [("LC_ALL", "C"), ("LANG", "C")]
    code @?= ExitSuccess
    err @?= "wmonad: error: wmonad-compositor --version failed with exit code 1: first line\nsecond\tline \\u{001b}[31mred \\u{00ff}\n"
