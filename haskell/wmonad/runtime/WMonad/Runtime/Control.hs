{- | The client side of the compositor's control socket, which @wmonad msg@
uses. It finds the socket of the session, sends one request and reads its
reply.

Requests and replies are JSON lines. docs/architecture.md, section 13,
lists them.
-}
module WMonad.Runtime.Control (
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

    -- * Replies
    Reply (..),
    Refusal (..),
    decodeReply,

    -- * Sending a request
    ControlError (..),
    sendRequest,
    describeControlError,
) where

import Control.Exception (IOException, bracket, try)
import Data.Aeson (Object, Value (Object, String), (.=))
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Lazy qualified as BL
import Data.Kind (Type)
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import Data.Text qualified as T
import Network.Socket (
    Family (AF_UNIX),
    SockAddr (SockAddrUnix),
    SocketType (Stream),
    close,
    connect,
    defaultProtocol,
    socket,
 )
import Network.Socket.ByteString (recv, sendAll)
import System.FilePath (isAbsolute, takeFileName, (<.>), (</>))
import System.IO.Error (ioeGetErrorString, isDoesNotExistError, isPermissionError)
import System.Timeout (timeout)
import WMonad.Runtime.Control.Internal (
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
data RequestKind = VersionKind | QuitKind | DumpStateKind | LogLevelKind | SettledKind
    deriving stock (Eq, Show, Enum, Bounded)

-- | The kind of a request.
kindOf :: Request -> RequestKind
kindOf = \case
    Version -> VersionKind
    Quit -> QuitKind
    DumpState -> DumpStateKind
    LogLevel _ -> LogLevelKind
    Settled -> SettledKind

-- | The name of a kind of request on the wire and on the command line.
kindName :: RequestKind -> String
kindName = \case
    VersionKind -> "version"
    QuitKind -> "quit"
    DumpStateKind -> "dump-state"
    LogLevelKind -> "log-level"
    SettledKind -> "settled"

-- | The request a name alone asks for: a @log-level@ shows the filter.
bare :: RequestKind -> Request
bare = \case
    VersionKind -> Version
    QuitKind -> Quit
    DumpStateKind -> DumpState
    LogLevelKind -> LogLevel ShowLevels
    SettledKind -> Settled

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
    | -- | @WAYLAND_DISPLAY@ is unset or empty.
      NoWaylandDisplay
    | -- | @WAYLAND_DISPLAY@ names no usable socket file.
      BadDisplayName String
    deriving stock (Eq, Show)

{- | The control socket of the session, from the values of
@XDG_RUNTIME_DIR@ and @WAYLAND_DISPLAY@. A display given as a path names
its socket file.
-}
socketPath :: Maybe FilePath -> Maybe String -> Either SocketPathError FilePath
socketPath runtimeDir display = do
    dir <- case runtimeDir of
        Just path | isAbsolute path -> Right path
        _ -> Left NoRuntimeDir
    name <- case takeFileName <$> display of
        Nothing -> Left NoWaylandDisplay
        Just "" -> Left NoWaylandDisplay
        Just ('.' : _) -> Left (BadDisplayName (fromMaybe "" display))
        Just plain -> Right plain
    Right (dir </> "wmonad" </> name <.> "sock")

-- | What went wrong and what to do, for a user.
describeSocketPathError :: SocketPathError -> String
describeSocketPathError = \case
    NoRuntimeDir ->
        "XDG_RUNTIME_DIR is unset or not an absolute path, so the control socket"
            <> " cannot be found. Run wmonad msg inside the wmonad session."
    NoWaylandDisplay ->
        "WAYLAND_DISPLAY is unset, so wmonad msg cannot tell which session to ask."
            <> " Run it inside the session, or set WAYLAND_DISPLAY to its display,"
            <> " such as wayland-1."
    BadDisplayName display ->
        "WAYLAND_DISPLAY is "
            <> show display
            <> ", which names no socket. Set it to the session's display,"
            <> " such as wayland-1."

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
    = -- | The socket does not exist or refuses connections.
      CannotConnect IOException
    | -- | Sending the request or reading the reply failed.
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

{- | Send one request to the socket at the path and read its reply. Gives
up after five seconds.
-}
sendRequest :: FilePath -> Request -> IO (Either ControlError Reply)
sendRequest path request =
    fromMaybe (Left TimedOut) <$> timeout replyTimeout (exchange path request)

-- | Connect, send the request and read one reply line.
exchange :: FilePath -> Request -> IO (Either ControlError Reply)
exchange path request = bracket (socket AF_UNIX Stream defaultProtocol) close $ \sock -> do
    connected <- try (connect sock (SockAddrUnix path))
    case connected of
        Left err -> pure (Left (CannotConnect err))
        Right () -> do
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
    CannotConnect err ->
        "cannot connect to "
            <> path
            <> ": "
            <> ioReason err
            <> ". Check that wmonad runs in this session."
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
