{-# LANGUAGE RoleAnnotations #-}
{-# LANGUAGE TypeFamilies #-}

{- | The WM's end of its socket to the compositor.

The compositor starts the WM with this socket as its standard input.
'adoptSocket' takes it over at the start of @main@: it moves the socket to
a new file descriptor that no program the WM starts inherits, and puts
@\/dev\/null@ in its place. The runtime then reads and writes it through
the 'WmSocket' effect, and 'forkReader' reads it on a thread of its own,
ending the WM when the compositor closes its end or exits.

@docs\/adr\/0019-wm-socket-on-stdin-without-a-death-signal.md@ records
the design.
-}
module WMonad.Runtime.Socket (
    -- * Taking the socket over
    AdoptError (..),
    adoptSocket,

    -- * The socket as an effect
    WmSocket,
    receive,
    sendBytes,
    runWmSocket,
    runQueuedSocket,
    Chunks,
    newChunks,
    offerChunk,
    runScriptedSocket,

    -- * The reader thread
    forkReader,
) where

import Control.Concurrent (ThreadId)
import Control.Concurrent.STM (TBQueue, TQueue, TVar, atomically, modifyTVar', newTQueueIO, newTVarIO, readTQueue, readTVar, writeTBQueue, writeTQueue, writeTVar)
import Control.Exception (IOException, SomeException)
import Control.Exception qualified as Exception
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.Kind (Type)
import Effectful (Dispatch (Dynamic), DispatchOf, Eff, Effect, IOE, liftIO, (:>))
import Effectful.Concurrent (Concurrent, forkIO)
import Effectful.Dispatch.Dynamic (interpret_, reinterpret_, send)
import Effectful.Exception (try)
import Effectful.State.Static.Local (State, modify, runState, state)
import Network.Socket (Socket, mkSocket, setNonBlockIfNeeded)
import Network.Socket.ByteString (recv, sendAll)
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
    status <- Exception.try (getFdStatus stdInput)
    case status of
        Left err -> pure (Left (CannotInspect err))
        Right st
            | isSocket st -> either (Left . CannotMove) Right <$> Exception.try move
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

-- | The WM's socket to the compositor: bytes in, bytes out.
type WmSocket :: Effect

type role WmSocket phantom nominal
data WmSocket m a where
    Receive :: WmSocket m (Maybe ByteString)
    SendBytes :: ByteString -> WmSocket m ()

type instance DispatchOf WmSocket = 'Dynamic

{- | The next bytes the compositor sent, as many as have come, or 'Nothing'
once it has closed its end. It waits while nothing has come.
-}
receive :: (WmSocket :> es) => Eff es (Maybe ByteString)
receive = send Receive

-- | Send the bytes to the compositor, all of them.
sendBytes :: (WmSocket :> es) => ByteString -> Eff es ()
sendBytes = send . SendBytes

-- | Run the effect on the socket.
runWmSocket :: (IOE :> es) => Socket -> Eff (WmSocket ': es) a -> Eff es a
runWmSocket socket = interpret_ $ \case
    Receive -> liftIO $ do
        bytes <- recv socket chunkSize
        pure (if BS.null bytes then Nothing else Just bytes)
    SendBytes bytes -> liftIO (sendAll socket bytes)

-- | The chunks a reader thread has read and the loop has not, with their size in bytes.
type Chunks :: Type
data Chunks = Chunks
    { chunksQueue :: !(TQueue ByteString)
    , chunksBytes :: !(TVar Int)
    , chunksBudget :: !Int
    }

-- | An empty queue of chunks that holds at most this many bytes.
newChunks :: Int -> IO Chunks
newChunks budget = Chunks <$> newTQueueIO <*> newTVarIO 0 <*> pure budget

{- | Put a chunk on the queue, or say 'False' without waiting when it would
pass the budget. A reader that never waits always sees the end of file.
-}
offerChunk :: Chunks -> ByteString -> IO Bool
offerChunk Chunks{chunksQueue, chunksBytes, chunksBudget} chunk = atomically $ do
    held <- readTVar chunksBytes
    if held + BS.length chunk > chunksBudget
        then pure False
        else do
            writeTVar chunksBytes (held + BS.length chunk)
            writeTQueue chunksQueue chunk
            pure True

{- | Run the effect on queues, for code that runs beside a reader thread
and a writer thread: each 'receive' takes the next chunk the reader put on
@chunks@, waiting while there is none, and each 'sendBytes' puts its bytes
on @replies@ for the writer, waiting while it is full. 'receive' never
gives 'Nothing': the reader ends the WM at end of file.
-}
runQueuedSocket :: (IOE :> es) => Chunks -> TBQueue ByteString -> Eff (WmSocket ': es) a -> Eff es a
runQueuedSocket Chunks{chunksQueue, chunksBytes} replies = interpret_ $ \case
    Receive -> liftIO . atomically $ do
        chunk <- readTQueue chunksQueue
        modifyTVar' chunksBytes (subtract (BS.length chunk))
        pure (Just chunk)
    SendBytes bytes -> liftIO (atomically (writeTBQueue replies bytes))

{- | Run the effect on a script, for tests: each 'receive' takes the
script's next chunk, and gets 'Nothing' once the script is used up. The
result comes with what was sent, one entry per 'sendBytes', in order.
-}
runScriptedSocket :: forall es a. [ByteString] -> Eff (WmSocket ': es) a -> Eff es (a, [ByteString])
runScriptedSocket script program = do
    (result, end) <- reinterpret_ (runState (Script script [])) handle program
    pure (result, reverse (scriptSent end))
  where
    handle :: WmSocket m b -> Eff (State Script ': es) b
    handle = \case
        Receive -> state $ \now -> case scriptChunks now of
            chunk : rest -> (Just chunk, now{scriptChunks = rest})
            [] -> (Nothing, now)
        SendBytes bytes -> modify (\now -> now{scriptSent = bytes : scriptSent now})

-- | Where a script stands: the chunks still to come, and what was sent.
type Script :: Type
data Script = Script
    { scriptChunks :: ![ByteString]
    , scriptSent :: ![ByteString]
    -- ^ Newest first.
    }

{- | Start a thread that reads the socket and hands each chunk it reads to
the handler, in order.

When the compositor closes its end, or exits, the thread ends the whole
WM process at once, even while other threads still run. The exit code is
0 on end of file, and 1 when the read fails or the handler throws, so the
WM never keeps running without its reader.
-}
forkReader ::
    (Concurrent :> es, IOE :> es, WmSocket :> es) =>
    (ByteString -> Eff es ()) ->
    Eff es ThreadId
forkReader handle =
    forkIO (try loop >>= liftIO . exitImmediately . either failed id)
  where
    failed :: SomeException -> ExitCode
    failed _ = ExitFailure 1
    loop = receive >>= maybe (pure ExitSuccess) (\bytes -> handle bytes *> loop)

-- | The most bytes one read takes from the socket.
chunkSize :: Int
chunkSize = 65536
