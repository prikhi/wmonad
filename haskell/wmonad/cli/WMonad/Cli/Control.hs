{- | The client side of the compositor's control socket, which @wmonad msg@
uses. It finds the socket of the session, sends one request and reads its
reply.

Requests and replies are JSON lines. docs/architecture.md, section 13,
lists them.
-}
module WMonad.Cli.Control (
    -- * Requests
    Request (..),
    LevelChange (..),
    requestName,
    requestNamed,
    requestNames,
    encodeRequest,

    -- * Finding the socket
    SocketPathError (..),
    socketPath,
    describeSocketPathError,
    findSession,

    -- * Replies
    Reply (..),
    Refusal (..),
    decodeReply,

    -- * Sending a request
    ControlError (..),
    sendRequestOn,
    describeControlError,
) where

import Control.Exception (IOException, try)
import Data.Aeson (Object, Value (Object, String), (.=))
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Lazy qualified as BL
import Data.Kind (Type)
import Data.List (intercalate, isPrefixOf, isSuffixOf, nub, sort)
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import Data.Text qualified as T
import Foreign.C.Error (Errno (Errno), eCONNREFUSED)
import GHC.IO.Exception (ioe_errno)
import Network.Socket (
    Family (AF_UNIX),
    SockAddr (SockAddrUnix),
    Socket,
    SocketType (Stream),
    close,
    connect,
    defaultProtocol,
    socket,
 )
import Network.Socket.ByteString (recv, sendAll)
import System.Directory (getDirectoryContents)
import System.FilePath (dropExtension, isAbsolute, takeFileName, (<.>), (</>))
import System.IO.Error (ioeGetErrorString, isDoesNotExistError, isPermissionError)
import System.OsPath (encodeFS, toChar, unpack)
import System.Timeout (timeout)
import WMonad.Cli.Control.Internal (
    LineError (LineTooLong, SourceEnded),
    maxReply,
    newline,
    readReplyLine,
    readSize,
 )

-- | A request the compositor answers.
type Request :: Type
data Request
    = -- | The running compositor's version, and its WM's, as their hello agreed.
      Version
    | -- | End the session.
      Quit
    | -- | The outputs and windows the compositor holds.
      DumpState
    | -- | Show the live log filter, or change it.
      LogLevel !LevelChange
    | -- | Wait until nothing the WM decides is pending.
      Settled
    | -- | Write the flight recorder's ring to a trace file.
      DumpTrace
    deriving stock (Eq, Show)

-- | What a @log-level@ request does to the live log filter.
type LevelChange :: Type
data LevelChange
    = -- | Change nothing, and show the filter.
      ShowLevels
    | -- | Apply these directives, such as @comp.input=debug@, over the filter.
      SetLevels !Text
    | -- | Go back to the filter the session started with.
      ResetLevels
    deriving stock (Eq, Show)

{- | Which request, without what it carries. 'kindOf' names one for each
request, so a new request cannot be left out of 'requestNames'.
-}
type RequestKind :: Type
data RequestKind = VersionKind | QuitKind | DumpStateKind | LogLevelKind | SettledKind | DumpTraceKind
    deriving stock (Eq, Show, Enum, Bounded)

-- | The kind of a request.
kindOf :: Request -> RequestKind
kindOf = \case
    Version -> VersionKind
    Quit -> QuitKind
    DumpState -> DumpStateKind
    LogLevel _ -> LogLevelKind
    Settled -> SettledKind
    DumpTrace -> DumpTraceKind

-- | The name of a kind of request on the wire and on the command line.
kindName :: RequestKind -> String
kindName = \case
    VersionKind -> "version"
    QuitKind -> "quit"
    DumpStateKind -> "dump-state"
    LogLevelKind -> "log-level"
    SettledKind -> "settled"
    DumpTraceKind -> "dump-trace"

-- | The request a name alone asks for: a @log-level@ shows the filter.
bare :: RequestKind -> Request
bare = \case
    VersionKind -> Version
    QuitKind -> Quit
    DumpStateKind -> DumpState
    LogLevelKind -> LogLevel ShowLevels
    SettledKind -> Settled
    DumpTraceKind -> DumpTrace

-- | The name of a request on the wire and on the command line.
requestName :: Request -> String
requestName = kindName . kindOf

{- | The request with this name, if there is one. A @log-level@ request
shows the filter.
-}
requestNamed :: String -> Maybe Request
requestNamed name = lookup name [(kindName kind, bare kind) | kind <- [minBound .. maxBound]]

-- | Every request's name, in the order help lists them.
requestNames :: [String]
requestNames = map kindName [minBound .. maxBound]

-- | The request as one JSON line, with its newline.
encodeRequest :: Request -> ByteString
encodeRequest request =
    BL.toStrict (Aeson.encode (Aeson.object fields)) <> BS.singleton newline
  where
    fields = Key.fromString "request" .= requestName request : change
    change = case request of
        LogLevel (SetLevels directives) -> [Key.fromString "set" .= directives]
        LogLevel ResetLevels -> [Key.fromString "reset" .= True]
        _ -> []

-- | Why the socket of the session cannot be found.
type SocketPathError :: Type
data SocketPathError
    = -- | @XDG_RUNTIME_DIR@ is unset or not an absolute path.
      NoRuntimeDir
    | {- | No socket in the control socket folder accepts a connection.
      The folder.
      -}
      NoLiveSession FilePath
    | {- | Several sockets in the control socket folder accept a connection,
      and @WAYLAND_DISPLAY@ names none of them. The folder, then the
      displays of the live sessions, sorted.
      -}
      SeveralLiveSessions FilePath [String]
    | {- | The control socket folder cannot be listed. The folder, then
      why.
      -}
      UnreadableFolder FilePath IOException
    | {- | A control socket cannot be checked for a reason other than
      that nothing listens on it. The socket's path, then why.
      -}
      CannotProbe FilePath IOException
    deriving stock (Eq, Show)

{- | The control socket of the session, from @XDG_RUNTIME_DIR@,
@WAYLAND_DISPLAY@ and the live socket file names. A display that is
empty, contains a slash, or starts with a dot names no socket, as with
no display. The display's socket wins when it is live. With no display,
or a display whose socket is not live, the only live socket is used.
With none live, or several live, there is no socket to use.
-}
socketPath :: Maybe FilePath -> Maybe String -> [String] -> Either SocketPathError FilePath
socketPath runtimeDir display live = do
    folder <- controlDir runtimeDir
    case namedSocket display of
        Just name | name `elem` live -> Right (folder </> name)
        _ -> case nub (sort live) of
            [] -> Left (NoLiveSession folder)
            [only] -> Right (folder </> only)
            names -> Left (SeveralLiveSessions folder (sort (map dropExtension names)))

-- | The control socket folder, from @XDG_RUNTIME_DIR@.
controlDir :: Maybe FilePath -> Either SocketPathError FilePath
controlDir = \case
    Just path | isAbsolute path -> Right (path </> "wmonad")
    _ -> Left NoRuntimeDir

{- | The socket file name @WAYLAND_DISPLAY@ names, or 'Nothing' when it
is unset, empty, contains a slash, or starts with a dot.
-}
namedSocket :: Maybe String -> Maybe String
namedSocket = \case
    Just display@(_ : _) | not ("." `isPrefixOf` display), '/' `notElem` display -> Just (display <.> "sock")
    _ -> Nothing

{- | Whether @name@ is a control socket's file name: @<display>.sock@,
not starting with a dot.
-}
isSocketName :: String -> Bool
isSocketName name =
    length name > length ".sock" && not ("." `isPrefixOf` name) && ".sock" `isSuffixOf` name

{- | Find the session's control socket and connect to it, giving the open
connection and the socket's path. The display's socket is tried first.
An empty, path or dot display counts as unset. With no display, or a
display whose socket refuses a connection or is missing, the only live
socket in the folder is used. Any other failure to connect to a socket,
named or scanned, is an error naming that socket. The caller closes the
connection.
-}
findSession :: Maybe FilePath -> Maybe String -> IO (Either SocketPathError (Socket, FilePath))
findSession runtimeDir display =
    case controlDir runtimeDir of
        Left err -> pure (Left err)
        Right folder -> findNamed folder (namedSocket display)
  where
    findNamed :: FilePath -> Maybe String -> IO (Either SocketPathError (Socket, FilePath))
    findNamed folder (Just name) = do
        probed <- probe (folder </> name)
        case probed of
            Right (Just sock) -> pure (Right (sock, folder </> name))
            Right Nothing -> findOthers folder (Just name)
            Left err -> pure (Left err)
    findNamed folder Nothing = findOthers folder Nothing

    findOthers :: FilePath -> Maybe String -> IO (Either SocketPathError (Socket, FilePath))
    findOthers folder named = do
        listed <- try (getDirectoryContents folder)
        case listed of
            Left err | isDoesNotExistError err -> pure (Left (NoLiveSession folder))
            Left err -> pure (Left (UnreadableFolder folder err))
            Right entries ->
                probeMore folder [] [name | name <- sort entries, isSocketName name, Just name /= named]

    probeMore :: FilePath -> [(String, Socket)] -> [String] -> IO (Either SocketPathError (Socket, FilePath))
    probeMore folder live [] = choose live
      where
        choose :: [(String, Socket)] -> IO (Either SocketPathError (Socket, FilePath))
        choose live' = case socketPath runtimeDir display (map fst live') of
            Left err -> closeAll live' >> pure (Left err)
            Right path -> case lookup (takeFileName path) live' of
                Just sock -> closeExcept live' sock >> pure (Right (sock, path))
                -- 'socketPath' only names a socket from the live list,
                -- so this cannot happen. Close what was probed and say
                -- no live session was found rather than leak connections.
                Nothing -> closeAll live' >> pure (Left (NoLiveSession folder))
    probeMore folder live (name : rest) = do
        probed <- probe (folder </> name)
        case probed of
            Right (Just sock) -> probeMore folder ((name, sock) : live) rest
            Right Nothing -> probeMore folder live rest
            Left err -> closeAll live >> pure (Left err)

    closeAll :: [(String, Socket)] -> IO ()
    closeAll = mapM_ (close . snd)

    closeExcept :: [(String, Socket)] -> Socket -> IO ()
    closeExcept live sock = mapM_ (close . snd) [pair | pair <- live, snd pair /= sock]

{- | The largest socket path 'Network.Socket' accepts, in bytes.
'Network.Socket' counts one byte for each character of a
@SockAddrUnix@, and rejects a path longer than this.
-}
maxSocketPath :: Int
maxSocketPath = 107

{- | The string a 'SockAddrUnix' for @path@ needs: each byte of
@path@ in the file system's encoding as one character.
'Network.Socket' keeps one byte per character of a @SockAddrUnix@,
so a character past ASCII, such as @é@ in @café.sock@, keeps its
bytes instead of collapsing to one. Its length is the path's
length in bytes.
-}
socketAddressPath :: FilePath -> IO String
socketAddressPath path = map toChar . unpack <$> encodeFS path

{- | Whether the string a socket address needs is past the largest
socket path. Its length counts one byte for each character, as
'socketAddressPath' gives it.
-}
socketAddressTooLong :: String -> Bool
socketAddressTooLong = (> maxSocketPath) . length

{- | Connect to the socket at @path@, giving the connection when one is
accepted. 'Nothing' when nothing listens there: the file is gone, or
the connection is refused. A path too long for a socket is a
'CannotProbe' error.
-}
probe :: FilePath -> IO (Either SocketPathError (Maybe Socket))
probe path = do
    address <- socketAddressPath path
    if socketAddressTooLong address
        then pure (Left (CannotProbe path (userError "the path is too long for a socket")))
        else do
            created <- try (socket AF_UNIX Stream defaultProtocol)
            case created of
                Left err -> pure (Left (CannotProbe path err))
                Right sock -> do
                    connected <- try (connect sock (SockAddrUnix address))
                    case connected of
                        Right () -> pure (Right (Just sock))
                        Left err
                            | isDoesNotExistError err || isConnectionRefused err -> close sock >> pure (Right Nothing)
                            | otherwise -> close sock >> pure (Left (CannotProbe path err))

-- | Whether the connection was refused, by its error number.
isConnectionRefused :: IOException -> Bool
isConnectionRefused err = case eCONNREFUSED of
    Errno code -> ioe_errno err == Just code

-- | What went wrong and what to do, for a user.
describeSocketPathError :: SocketPathError -> IO String
describeSocketPathError = \case
    NoRuntimeDir ->
        pure
            ( "XDG_RUNTIME_DIR is unset or not an absolute path, so the control socket"
                <> " cannot be found. Run wmonad msg inside the wmonad session."
            )
    NoLiveSession folder ->
        pure
            ( "no running wmonad session was found in "
                <> folder
                <> ". Start one with wmonad --nested."
            )
    SeveralLiveSessions folder displays ->
        pure
            ( "several running wmonad sessions were found in "
                <> folder
                <> ": "
                <> intercalate ", " displays
                <> ". Set WAYLAND_DISPLAY to one of them."
            )
    UnreadableFolder folder err ->
        pure
            ( "cannot list the control socket folder "
                <> folder
                <> ": "
                <> ioReason err
                <> ". Check that the folder can be listed, or set WAYLAND_DISPLAY"
                <> " to a session's display, such as wayland-1."
            )
    CannotProbe path err -> do
        advice <- probeAdvice path err
        pure
            ( "cannot check whether the control socket at "
                <> path
                <> " is running: "
                <> ioReason err
                <> ". "
                <> advice
            )

{- | What to do next when a control socket cannot be probed. A path
past the socket limit and a permission error each need their own
next step. Any other cause keeps the general advice. The limit is
measured on the path's bytes in the file system's encoding, as
'probe' measures it.
-}
probeAdvice :: FilePath -> IOException -> IO String
probeAdvice path err = do
    tooLong <- socketAddressTooLong <$> socketAddressPath path
    pure
        ( if tooLong
            then "Use a shorter XDG_RUNTIME_DIR or display name."
            else
                if isPermissionError err
                    then "Check the socket's owner and mode."
                    else "Try again, and check the compositor's log if it keeps happening."
        )

-- | The compositor's answer to a request.
type Reply :: Type
data Reply
    = -- | The request was carried out. The object is the whole reply.
      Answered Object
    | -- | The compositor refused the request.
      Refused Refusal
    deriving stock (Eq, Show)

-- | A refusal from the compositor.
type Refusal :: Type
data Refusal = Refusal
    { refusalKind :: Text
    -- ^ What kind of refusal, such as @unknown-request@ or @busy@.
    , refusalMessage :: Text
    -- ^ The compositor's explanation.
    }
    deriving stock (Eq, Show)

-- | Read one reply line, without its newline.
decodeReply :: ByteString -> Either ControlError Reply
decodeReply line = case Aeson.decodeStrict line of
    Just (Object fields) -> case KeyMap.lookup (Key.fromString "error") fields of
        Just (String kind) -> Right (Refused (Refusal kind (textField "message" fields)))
        Just _ -> Left (MalformedReply "its error field is not a string")
        Nothing
            | KeyMap.member (Key.fromString "reply") fields -> Right (Answered fields)
            | otherwise -> Left (MalformedReply "it has neither a reply nor an error field")
    Just _ -> Left (MalformedReply "it is not a JSON object")
    Nothing -> Left (MalformedReply "it is not JSON")

-- | A string field of a reply, empty when it is missing.
textField :: String -> Object -> Text
textField name fields = case KeyMap.lookup (Key.fromString name) fields of
    Just (String text) -> text
    _ -> T.empty

-- | Why a request got no reply.
type ControlError :: Type
data ControlError
    = -- | Sending the request or reading the reply failed.
      ExchangeFailed IOException
    | -- | The compositor closed the connection before a whole reply.
      ClosedEarly
    | -- | The reply is longer than wmonad msg reads.
      ReplyTooLong
    | -- | No reply came in time.
      TimedOut
    | -- | The reply is not a reply the protocol knows, and why.
      MalformedReply String
    deriving stock (Eq, Show)

-- | How long to wait for the whole exchange, in microseconds.
replyTimeout :: Int
replyTimeout = 5_000_000

{- | Send one request over an open connection and read its reply. The
caller closes the connection. Gives up after five seconds.
-}
sendRequestOn :: Socket -> Request -> IO (Either ControlError Reply)
sendRequestOn sock request =
    fromMaybe (Left TimedOut) <$> timeout replyTimeout (exchangeOn sock request)

-- | Send the request over an open connection and read one reply line.
exchangeOn :: Socket -> Request -> IO (Either ControlError Reply)
exchangeOn sock request = do
    line <- try (sendAll sock (encodeRequest request) *> readReplyLine (recv sock readSize))
    pure (either (Left . ExchangeFailed) (either (Left . fromLineError) Right) line >>= decodeReply)

-- | Why a reply line could not be read, as a reason the request failed.
fromLineError :: LineError -> ControlError
fromLineError = \case
    SourceEnded -> ClosedEarly
    LineTooLong -> ReplyTooLong

{- | Why an IO action failed, in words, without the socket's file
descriptor that GHC's own message names.
-}
ioReason :: IOException -> String
ioReason err
    | isDoesNotExistError err = "the socket does not exist"
    | isPermissionError err = "permission denied"
    | otherwise = ioeGetErrorString err

-- | What went wrong and what to do, for a user, given the socket's path.
describeControlError :: FilePath -> ControlError -> String
describeControlError path = \case
    ExchangeFailed err ->
        "the connection to " <> path <> " failed: " <> ioReason err <> ". Try again."
    ClosedEarly ->
        "the compositor closed the connection before it replied. Try again,"
            <> " and check the compositor's log if it keeps happening."
    ReplyTooLong ->
        "the reply is longer than wmonad msg reads, "
            <> show maxReply
            <> " bytes. Report this as a bug."
    TimedOut ->
        "no reply within five seconds. Check that the compositor is not stuck."
    MalformedReply why ->
        "the reply is not one wmonad msg knows: "
            <> why
            <> ". Check that wmonad msg and the compositor are the same version."
