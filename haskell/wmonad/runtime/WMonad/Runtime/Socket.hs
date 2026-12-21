{- | The WM's end of its socket to the compositor.

The compositor starts the WM with this socket as its standard input.
'adoptSocket' takes it over at the start of @main@: it moves the socket to
a new file descriptor that no program the WM starts inherits, and puts
@\/dev\/null@ in its place. 'forkReader' then reads the socket, and ends the
WM when the compositor closes its end or exits.

@docs\/adr\/0019-wm-socket-on-stdin-without-a-death-signal.md@ records
the design.
-}
module WMonad.Runtime.Socket (
    AdoptError (..),
    adoptSocket,
    forkReader,
) where

import Control.Concurrent (ThreadId, forkIO)
import Control.Exception (IOException, SomeException, try)
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.Kind (Type)
import Network.Socket (Socket, mkSocket, setNonBlockIfNeeded)
import Network.Socket.ByteString (recv)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.Posix.Files (getFdStatus, isSocket)
import System.Posix.IO (
    FdOption (CloseOnExec),
    OpenFileFlags (cloexec),
    OpenMode (ReadOnly),
    closeFd,
    defaultFileFlags,
    dup,
    dupTo,
    openFd,
    setFdOption,
    stdInput,
 )
import System.Posix.Process (exitImmediately)
import System.Posix.Types (Fd (Fd))

-- | Why the WM could not take over its socket.
type AdoptError :: Type
data AdoptError
    = {- | Standard input is not a socket, so the WM was not started by
      the compositor.
      -}
      StdinNotASocket
    | -- | Standard input could not be inspected.
      CannotInspect IOException
    | -- | The socket could not be moved off standard input.
      CannotMove IOException
    deriving stock (Show)

{- | Take over the compositor's socket from standard input. Call it once,
at the start of @main@, before any other code reads standard input or
starts a program.

Afterwards standard input reads @\/dev\/null@, and the socket sits on a
close-on-exec file descriptor whose number the caller never needs.
-}
adoptSocket :: IO (Either AdoptError Socket)
adoptSocket = do
    status <- try (getFdStatus stdInput)
    case status of
        Left err -> pure (Left (CannotInspect err))
        Right st
            | isSocket st -> either (Left . CannotMove) Right <$> try move
            | otherwise -> pure (Left StdinNotASocket)
  where
    move = do
        Fd fd <- dup stdInput
        setFdOption (Fd fd) CloseOnExec True
        devNull <- openFd "/dev/null" ReadOnly defaultFileFlags{cloexec = True}
        _ <- dupTo devNull stdInput
        closeFd devNull
        setNonBlockIfNeeded fd
        mkSocket fd

{- | Start a thread that reads the socket and hands each chunk it reads to
the handler, in order.

When the compositor closes its end, or exits, the thread ends the whole
WM process at once, even while other threads still run. The exit code is
0 on end of file, and 1 when the read fails or the handler throws, so the
WM never keeps running without its reader.
-}
forkReader :: Socket -> (ByteString -> IO ()) -> IO ThreadId
forkReader socket handle =
    forkIO (try loop >>= exitImmediately . either failed id)
  where
    failed :: SomeException -> ExitCode
    failed _ = ExitFailure 1
    loop = do
        bytes <- recv socket chunkSize
        if BS.null bytes then pure ExitSuccess else handle bytes *> loop

-- | The most bytes one read takes from the socket.
chunkSize :: Int
chunkSize = 65536
