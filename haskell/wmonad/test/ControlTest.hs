-- | Tests of the control socket client: paths, codecs and one exchange.
module ControlTest (tests) where

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.STM (atomically, newEmptyTMVarIO, newTVarIO, putTMVar, readTMVar, stateTVar)
import Control.Exception (IOException, bracket, try)
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Data.Either (isLeft)
import Data.List (isInfixOf)
import Data.Text qualified as T
import Network.Socket
import Network.Socket.ByteString (recv, sendAll)
import System.FilePath ((</>))
import System.IO.Error (doesNotExistErrorType, isDoesNotExistError, mkIOError)
import System.IO.Temp (withSystemTempDirectory)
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
            "readReplyLine"
            [ testCase "a line of exactly 16 MiB is read" lineAtTheCap
            , testCase "a line that runs past 16 MiB is refused" lineOverTheCap
            , testCase "a line split across reads is joined" lineAcrossReads
            , testCase "a source that ends before the newline is an error" sourceEndsEarly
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
withServer answer body =
    withSystemTempDirectory "wmonad-control" $ \dir -> do
        let path = dir </> "wayland-test.sock"
        received <- newEmptyTMVarIO
        bracket (socket AF_UNIX Stream defaultProtocol) close $ \listener -> do
            bind listener (SockAddrUnix path)
            listen listener 1
            let serve = do
                    (conn, _) <- accept listener
                    line <- readUntilNewline conn BS.empty
                    atomically (putTMVar received line)
                    _ <- try @IOException (mapM_ (mapM_ (sendAll conn)) answer)
                    close conn
            bracket (forkIO serve) killThread $ \_ ->
                body path (atomically (readTMVar received))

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

-- readReplyLine ------------------------------------------------------------

{- | A source of bytes that gives the chunks in order, then the empty
string that ends it.
-}
fromChunks :: [ByteString] -> IO (IO ByteString)
fromChunks chunks = do
    left <- newTVarIO chunks
    pure $ atomically $ stateTVar left $ \case
        [] -> (BS.empty, [])
        next : rest -> (next, rest)

-- | Spaces, 64 KiB at a time, to the given length.
spaces :: Int -> [ByteString]
spaces size =
    replicate full block <> [BC.replicate rest ' ' | rest > 0]
  where
    block = BC.replicate (64 * 1024) ' '
    (full, rest) = size `divMod` (64 * 1024)

-- | Read one reply line from the chunks.
readFrom :: [ByteString] -> IO (Either ControlError ByteString)
readFrom chunks = fromChunks chunks >>= readReplyLine

lineAtTheCap :: IO ()
lineAtTheCap = do
    line <- readFrom (spaces maxReply <> [BC.pack "\n"])
    fmap BS.length line @?= Right maxReply

lineOverTheCap :: IO ()
lineOverTheCap = do
    -- A length, not the line: a failure shows a number, not 16 MiB of
    -- spaces.
    endless <- readFrom (spaces (maxReply + 1))
    fmap BS.length endless @?= Left ReplyTooLong

lineAcrossReads :: IO ()
lineAcrossReads = do
    line <- readFrom (map BC.pack ["{\"a\"", ":", "1}\nnext"])
    line @?= Right (BC.pack "{\"a\":1}")

sourceEndsEarly :: IO ()
sourceEndsEarly = do
    line <- readFrom [BC.pack "{\"a\""]
    line @?= Left ClosedEarly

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
