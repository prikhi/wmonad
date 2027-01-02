{-# LANGUAGE OverloadedStrings #-}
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
    adoptMessage,
    adoptSocket,

    -- * The socket as an effect
    WmSocket,
    receive,
    sendBytes,
    offerBytes,
    runWmSocket,
    Replies,
    newReplies,
    repliesQueue,
    runQueuedSocket,
    Chunks,
    newChunks,
    offerChunk,
    runScriptedSocket,
    runScriptedSocketWithRoom,

    -- * The reader thread
    forkReader,
) where

import Control.Concurrent (ThreadId)
import Control.Concurrent.STM (TBQueue, TQueue, TVar, atomically, lengthTBQueue, modifyTVar', newTBQueueIO, newTQueueIO, newTVarIO, readTQueue, readTVar, writeTBQueue, writeTQueue, writeTVar)
import Control.Exception (IOException, SomeException)
import Control.Exception qualified as Exception
import Control.Monad ((<=<))
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.Functor (($>))
import Data.Kind (Type)
import Data.Text (Text)
import Data.Text qualified as Text
import Effectful (Dispatch (Dynamic), DispatchOf, Eff, Effect, IOE, liftIO, (:>))
import Effectful.Concurrent (Concurrent, forkIO)
import Effectful.Dispatch.Dynamic (interpret_, reinterpret_, send)
import Effectful.Exception (try)
import Effectful.State.Static.Local (State, modify, runState, state)
import Network.Socket (Socket, mkSocket, setNonBlockIfNeeded)
import Network.Socket.ByteString (recv, sendAll)
import Numeric.Natural (Natural)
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
import WMonad.Runtime.Console (ioReason, sayWhyItExits)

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

{- | What a WM that could not take its socket over reports before it exits:
the fact, and what to do next.
-}
adoptMessage :: AdoptError -> Text
adoptMessage err = case err of
    StdinNotASocket -> "standard input is not the compositor's socket: this program is a wmonad WM, which the compositor starts. Start a session with `wmonad --nested` on X11, and it starts this WM."
    CannotInspect why -> "standard input could not be inspected: " <> exception why <> ". Restart the session if it happens again."
    CannotMove why -> "the compositor's socket could not be moved off standard input: " <> exception why <> ". Restart the session if it happens again."
  where
    exception :: IOException -> Text
    exception = Text.pack . ioReason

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
    OfferBytes :: ByteString -> WmSocket m Bool

type instance DispatchOf WmSocket = 'Dynamic

{- | The next bytes the compositor sent, as many as have come, or 'Nothing'
once it has closed its end. It waits while nothing has come.
-}
receive :: (WmSocket :> es) => Eff es (Maybe ByteString)
receive = send Receive

-- | Send the bytes to the compositor, all of them.
sendBytes :: (WmSocket :> es) => ByteString -> Eff es ()
sendBytes = send . SendBytes

{- | Send the bytes only when that leaves room for a 'sendBytes' after
them, and say whether they went. It never waits for room: what may wait,
such as a log batch, is offered, and only a cycle's answer is sent.
-}
offerBytes :: (WmSocket :> es) => ByteString -> Eff es Bool
offerBytes = send . OfferBytes

{- | Run the effect on the socket. It holds no queue, so 'offerBytes' sends
like 'sendBytes' and says 'True': this runs the writer thread and the
hello, never the loop of cycles.
-}
runWmSocket :: (IOE :> es) => Socket -> Eff (WmSocket ': es) a -> Eff es a
runWmSocket socket = interpret_ $ \case
    Receive -> liftIO $ do
        bytes <- recv socket chunkSize
        pure (if BS.null bytes then Nothing else Just bytes)
    SendBytes bytes -> liftIO (sendAll socket bytes)
    OfferBytes bytes -> liftIO (sendAll socket bytes) $> True

-- | The frames the loop queued for the writer thread, in a queue of a fixed number of slots.
type Replies :: Type
data Replies = Replies
    { repliesQueue :: !(TBQueue ByteString)
    -- ^ The frames, oldest first, for the writer to take.
    , repliesSlots :: !Natural
    }

-- | An empty queue of replies with this many slots.
newReplies :: Natural -> IO Replies
newReplies slots = (`Replies` slots) <$> newTBQueueIO slots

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
on @replies@ for the writer, waiting while it is full. 'offerBytes' puts
its bytes there only while a slot stays free after them, and says 'False'
at once otherwise, so the next 'sendBytes' always finds a slot without
waiting on what was offered. 'receive' never gives 'Nothing': the reader
ends the WM at end of file.
-}
runQueuedSocket :: (IOE :> es) => Chunks -> Replies -> Eff (WmSocket ': es) a -> Eff es a
runQueuedSocket Chunks{chunksQueue, chunksBytes} Replies{repliesQueue, repliesSlots} = interpret_ $ \case
    Receive -> liftIO . atomically $ do
        chunk <- readTQueue chunksQueue
        modifyTVar' chunksBytes (subtract (BS.length chunk))
        pure (Just chunk)
    SendBytes bytes -> liftIO (atomically (writeTBQueue repliesQueue bytes))
    OfferBytes bytes -> liftIO . atomically $ do
        held <- lengthTBQueue repliesQueue
        if held + 1 < repliesSlots
            then writeTBQueue repliesQueue bytes $> True
            else pure False

{- | Run the effect on a script, for tests: each 'receive' takes the
script's next chunk, and gets 'Nothing' once the script is used up. The
result comes with what was sent, one entry per 'sendBytes' or
'offerBytes', in order; every offer finds room.
-}
runScriptedSocket :: [ByteString] -> Eff (WmSocket ': es) a -> Eff es (a, [ByteString])
runScriptedSocket = runScriptedSocketWithRoom []

{- | 'runScriptedSocket', where each 'offerBytes' finds room as @room@
says, in order, and every offer past its end finds room. A refused offer
is not in what was sent.
-}
runScriptedSocketWithRoom :: forall es a. [Bool] -> [ByteString] -> Eff (WmSocket ': es) a -> Eff es (a, [ByteString])
runScriptedSocketWithRoom room script program = do
    (result, end) <- reinterpret_ (runState (Script script room [])) handle program
    pure (result, reverse (scriptSent end))
  where
    handle :: WmSocket m b -> Eff (State Script ': es) b
    handle = \case
        Receive -> state $ \now -> case scriptChunks now of
            chunk : rest -> (Just chunk, now{scriptChunks = rest})
            [] -> (Nothing, now)
        SendBytes bytes -> modify (\now -> now{scriptSent = bytes : scriptSent now})
        OfferBytes bytes -> state $ \now -> case scriptRoom now of
            False : rest -> (False, now{scriptRoom = rest})
            True : rest -> (True, now{scriptRoom = rest, scriptSent = bytes : scriptSent now})
            [] -> (True, now{scriptSent = bytes : scriptSent now})

-- | Where a script stands: the chunks still to come, the room the next offers find, and what was sent.
type Script :: Type
data Script = Script
    { scriptChunks :: ![ByteString]
    , scriptRoom :: ![Bool]
    , scriptSent :: ![ByteString]
    -- ^ Newest first.
    }

{- | Start a thread that reads the socket and hands each chunk it reads to
the handler, in order.

When the compositor closes its end, or exits, the thread ends the whole
WM process at once, even while other threads still run. The exit code is
0 on end of file, and 1 when the read fails or the handler throws, after
one stderr line that says why, so the WM never keeps running without its
reader.
-}
forkReader ::
    (Concurrent :> es, IOE :> es, WmSocket :> es) =>
    (ByteString -> Eff es ()) ->
    Eff es ThreadId
forkReader handle =
    forkIO (try loop >>= liftIO . (exitImmediately <=< either failed pure))
  where
    failed :: SomeException -> IO ExitCode
    failed err = sayWhyItExits ("reading the compositor's socket failed: " <> Text.pack (reason err) <> ". `wmonad log` shows what the compositor did next.") $> ExitFailure 1
    -- A failed read, in words. Only the handler can throw anything else.
    reason :: SomeException -> String
    reason err = maybe (Exception.displayException err) ioReason (Exception.fromException err)
    loop = receive >>= maybe (pure ExitSuccess) (\bytes -> handle bytes *> loop)

-- | The most bytes one read takes from the socket.
chunkSize :: Int
chunkSize = 65536
