-- | Tests of the control socket client: paths, codecs and one exchange.
module ControlTest (tests) where

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, putTMVar, readTMVar)
import Control.Exception (IOException, bracket, try)
import Control.Monad (join)
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Data.Either (isLeft)
import Data.IORef (atomicModifyIORef', newIORef, readIORef, writeIORef)
import Data.List (intercalate, isInfixOf)
import Data.Maybe (isJust)
import Data.Text qualified as T
import Network.Socket
import Network.Socket.ByteString (recv, sendAll)
import System.FilePath ((</>))
import System.IO.Error (doesNotExistErrorType, isDoesNotExistError, mkIOError)
import System.IO.Temp (withSystemTempDirectory)
import System.Timeout (timeout)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (assertBool, assertFailure, testCase, (@?=))
import WMonad.Runtime.Control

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
            [ testCase "every request has a name" requestNames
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
                , localOption (mkTimeout 10_000_000) $
                    testCase "a reply over 16 MiB is refused" exchangeTooLong
                , testCase "a missing socket cannot be reached" exchangeNoSocket
                ]
        ]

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

requestNames :: IO ()
requestNames = do
    [requestNamed (requestName r) | r <- [minBound .. maxBound]]
        @?= map Just [minBound .. maxBound]
    requestNamed "exec" @?= Nothing

requestLine :: IO ()
requestLine = do
    encodeRequest Version @?= BC.pack "{\"request\":\"version\"}\n"
    encodeRequest DumpState @?= BC.pack "{\"request\":\"dump-state\"}\n"

replies :: IO ()
replies = do
    case decodeReply (BC.pack "{\"reply\":\"version\",\"compositor\":\"0.0.0\"}") of
        Right (Answered fields) ->
            KeyMap.lookup (Key.fromString "compositor") fields @?= Just (Aeson.String (T.pack "0.0.0"))
        other -> assertFailure ("not answered: " <> show other)
    decodeReply (BC.pack "{\"error\":\"busy\",\"message\":\"close one\"}")
        @?= Right (Refused (Refusal (T.pack "busy") (T.pack "close one")))

malformedReplies :: IO ()
malformedReplies =
    mapM_
        (\line -> assertBool line (isLeft (decodeReply (BC.pack line))))
        ["not json", "[1]", "{\"error\":7}", "{\"compositor\":\"0.0.0\"}"]

-- messages -----------------------------------------------------------------

connectMessage :: IO ()
connectMessage = do
    let err = mkIOError doesNotExistErrorType "Network.Socket.connect: <socket: 6>" Nothing Nothing
        message = describeControlError "/run/wmonad/wayland-1.sock" (CannotConnect err)
    assertBool message ("the socket does not exist" `isInfixOf` message)
    assertBool message (not ("<socket" `isInfixOf` message))

-- sendRequest --------------------------------------------------------------

{- | Run a fake compositor that reads one request line, hands it over, and
answers with the given bytes, if any. Gives the body the socket's path and
a way to get the request the server read.
-}
withServer :: Maybe [ByteString] -> (FilePath -> IO ByteString -> IO a) -> IO a
withServer answer body = withTracedServer answer (\path request _ -> body path request)

{- | 'withServer', whose body also gets the server's progress so far, in
words: the bytes it sent and each step it reached. A test that can stall
puts this in its failure message.
-}
withTracedServer ::
    Maybe [ByteString] -> (FilePath -> IO ByteString -> IO String -> IO a) -> IO a
withTracedServer answer body =
    withSystemTempDirectory "wmonad-control" $ \dir -> do
        let path = dir </> "wayland-test.sock"
        received <- newEmptyTMVarIO
        steps <- newIORef []
        sent <- newIORef (0 :: Int)
        let step what = atomicModifyIORef' steps (\done -> (what : done, ()))
            progress = do
                bytes <- readIORef sent
                done <- readIORef steps
                pure ("the server sent " <> show bytes <> " bytes; its steps: " <> intercalate ", " (reverse done))
            send conn chunk = sendAll conn chunk *> atomicModifyIORef' sent (\n -> (n + BS.length chunk, ()))
        bracket (socket AF_UNIX Stream defaultProtocol) close $ \listener -> do
            bind listener (SockAddrUnix path)
            listen listener 1
            let serve = do
                    (conn, _) <- accept listener
                    step "accepted"
                    line <- readUntilNewline conn BS.empty
                    step "read the request"
                    atomically (putTMVar received line)
                    -- The client may hang up first, as on a too-long reply.
                    answered <- try @IOException (mapM_ (mapM_ (send conn)) answer)
                    step (either (\err -> "stopped sending: " <> show err) (const "sent all") answered)
                    close conn
                    step "closed"
            bracket (forkIO serve) killThread $ \_ ->
                body path (atomically (readTMVar received)) progress

-- | Read from a socket up to and with the first newline.
readUntilNewline :: Socket -> ByteString -> IO ByteString
readUntilNewline conn acc
    | BC.elem '\n' acc = pure acc
    | otherwise = do
        chunk <- recv conn 4096
        if BS.null chunk then pure acc else readUntilNewline conn (acc <> chunk)

exchangeAnswered :: IO ()
exchangeAnswered =
    -- The reply is longer than one read, so the client must join reads.
    withServer (Just [BC.pack ("{\"reply\":\"version\",\"compositor\":\"" <> long <> "\"}\n")]) $ \path request -> do
        reply <- sendRequest path Version
        request >>= (@?= encodeRequest Version)
        case reply of
            Right (Answered fields) ->
                KeyMap.lookup (Key.fromString "compositor") fields
                    @?= Just (Aeson.String (T.pack long))
            other -> assertFailure ("not answered: " <> show other)
  where
    long = replicate 10_000 'x'

exchangeTooLong :: IO ()
exchangeTooLong = do
    -- 17 MiB with no newline, in 64 KiB writes: the client stops at 16 MiB.
    -- The test's own deadline outlasts the client's, so a client that gives
    -- up, a slow transfer and a stalled server each fail with what the
    -- server got to. tasty's timeout only backs this deadline up.
    progress <- newIORef (pure "the server has not started")
    finished <- timeout tooLongDeadline $
        withTracedServer (Just (replicate (17 * 16) (BC.replicate (64 * 1024) ' '))) $ \path _ serverProgress -> do
            writeIORef progress serverProgress
            reply <- sendRequest path Version
            told <- serverProgress
            assertBool ("the reply was " <> show reply <> "; " <> told) (reply == Left ReplyTooLong)
    told <- join (readIORef progress)
    assertBool ("no result within " <> show tooLongDeadline <> " us; " <> told) (isJust finished)

-- | The 16 MiB test's own deadline: past the client's five seconds.
tooLongDeadline :: Int
tooLongDeadline = 8_000_000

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
        case reply of
            Left (CannotConnect err) -> assertBool (show err) (isDoesNotExistError err)
            other -> assertFailure ("connected: " <> show other)
