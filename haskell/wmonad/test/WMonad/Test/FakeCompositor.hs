{-# LANGUAGE OverloadedStrings #-}

{- | A fake compositor for the WM runtime's tests (#29). It plays the
compositor's end of a WM's socket: it sends manage cycles and checks that
each reply is legal for what it sent so far. A command may name only a
window it opened and has not closed, and an answer must be to the cycle in
flight. It counts the log records the WM sends. With it, the runtime's tests
run without the Rust compositor.

'withFakeCompositor' runs the runtime's 'serve' in this process, over a
socket pair. 'joinFake' takes over a WM process's socket, such as a
stand-in's, by answering its hello.

The fake sends a whole cycle before it reads, so a WM that has filled the
socket with unread batches and a cycle of megabytes would both wait on a
full buffer; the tests' cycles are far smaller.
-}
module WMonad.Test.FakeCompositor (
    -- * Starting
    FakeCompositor,
    Served (..),
    withFakeCompositor,
    withFakeCompositorAt,
    joinFake,
    fakeOn,

    -- * Driving the WM
    Violation (..),
    manageCycle,
    manageCycleHanding,
    manageCyclePointer,
    setLogFilter,
    finishFake,

    -- * What the WM saved
    wmSavedState,

    -- * What the WM logged
    logRecords,
    logDropped,

    -- * The frames a WM sends
    WmFrame (..),
    wmFrame,
    windowsOf,
) where

import Control.Concurrent (forkIO, killThread)
import Control.Concurrent.MVar (newEmptyMVar, putMVar, takeMVar)
import Control.Exception (finally, onException)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.IORef (IORef, atomicModifyIORef', modifyIORef', newIORef, readIORef)
import Data.Kind (Type)
import Data.Proxy (Proxy (Proxy))
import Data.Set (Set)
import Data.Set qualified as Set
import Data.Word (Word32, Word64)
import Effectful (runEff)
import GHC.Stack (HasCallStack)
import Network.Socket (Family (AF_UNIX), ShutdownCmd (ShutdownSend), Socket, SocketType (Stream), close, defaultProtocol, shutdown, socketPair)
import Network.Socket.ByteString (recv, sendAll)
import Test.Tasty.HUnit ((@?=))
import WMonad.Core (Config)
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Version qualified as Version
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (Framed (frameType))
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError, encodeFrame, frameMessage, magic, takeFrame)
import WMonad.Runtime.Hello (Agreed (Agreed), helloBytes)
import WMonad.Runtime.Manage (ServeEnd, serve)
import WMonad.Runtime.Socket (runWmSocket)
import WMonad.Runtime.StepTimer (runStepsTaking)
import WMonad.Test.Deadline (withinDeadline)
import WMonad.Test.Session (sessionStart)
import WMonad.Test.Socket (recvExactly)

-- | The compositor's end of one WM's socket, and what it has seen.
type FakeCompositor :: Type
data FakeCompositor = FakeCompositor
    { fakeSocket :: !Socket
    , fakeSeen :: !(IORef Seen)
    }

-- | What the fake compositor has sent and read so far.
type Seen :: Type
data Seen = Seen
    { seenWindows :: !(Set Word64)
    -- ^ The windows it opened and has not closed.
    , seenLastCycle :: !Word64
    -- ^ The number of the last cycle it sent, 0 before the first.
    , seenUnread :: !ByteString
    -- ^ What it has read of the next frame.
    , seenRecords :: !Int
    -- ^ How many log records the WM sent.
    , seenDropped :: !Word64
    -- ^ How many records the WM said it dropped.
    , seenSaved :: !(Maybe ByteString)
    -- ^ The newest state the WM saved, as a compositor keeps it.
    }

-- | What the WM sent that the compositor would refuse.
type Violation :: Type
data Violation
    = -- | A command names a window that is not open.
      UnknownWindow !Word64 !S.Command
    | -- | An answer to a cycle that is not in flight, with its number.
      AnswerOutsideCycle !Word64
    | -- | A frame of a type the WM may not send, with its type number.
      UnexpectedFrame !Word32
    | -- | Bytes that are not a frame of a message.
      BadFrame !FrameError
    | -- | The WM closed its socket while a cycle was in flight.
      ClosedInCycle
    deriving stock (Eq, Show)

-- | How a test with 'withFakeCompositor' went.
type Served :: Type -> Type

type role Served representational
data Served a = Served
    { servedResult :: a
    -- ^ What the test gave.
    , servedLeftover :: !(Either Violation ())
    {- ^ What the WM sent after the test, read to the end of its socket: an
    answer there is outside every cycle.
    -}
    , servedEnd :: !ServeEnd
    -- ^ How 'serve' ended.
    }

{- | Run 'serve' with the config in this process, on one end of a fresh
socket pair, and the test with a fake compositor on the other end. The
session is already agreed at the schema's version with
"WMonad.Test.Session"'s start, so no hello passes. Every step takes no
time on the step timer's stand-in, so no step passes its budget on a
loaded machine. After the test the fake
reads what the WM still sends, as 'finishFake' does. A test that throws
stops 'serve' too.
-}
withFakeCompositor :: Config -> (FakeCompositor -> IO a) -> IO (Served a)
withFakeCompositor = withFakeCompositorAt Version.minor

{- | 'withFakeCompositor', with the session agreed at this minor version of
the schema's major, as with an older compositor.
-}
withFakeCompositorAt :: Word32 -> Config -> (FakeCompositor -> IO a) -> IO (Served a)
withFakeCompositorAt agreedMinor config test = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    ended <- newEmptyMVar
    server <- forkIO ((runEff (runWmSocket theirs (runStepsTaking 0 (serve config (Agreed Version.major agreedMinor sessionStart) ""))) >>= putMVar ended) `finally` close theirs)
    fake <- fakeOn ours
    flip finally (close ours) $ do
        result <- test fake `onException` killThread server
        leftover <- finishFake fake
        end <- withinDeadline (pure "waiting for serve to end") (takeMVar ended)
        pure Served{servedResult = result, servedLeftover = leftover, servedEnd = end}

{- | Read a WM's hello from the socket, answer it with an Ack of the
schema's version and "WMonad.Test.Session"'s start, and give the fake
compositor on it.
-}
joinFake :: (HasCallStack) => Socket -> IO FakeCompositor
joinFake socket = do
    hello <- withinDeadline (pure "waiting for the hello") (recvExactly (ByteString.length helloBytes) socket)
    hello @?= helloBytes
    sendAll socket (magic <> encodeFrame (S.HelloAck Version.major Version.minor) <> encodeFrame sessionStart)
    fakeOn socket

-- | The fake compositor on a socket whose session is already agreed.
fakeOn :: Socket -> IO FakeCompositor
fakeOn socket = FakeCompositor socket <$> newIORef (Seen Set.empty 0 "" 0 0 Nothing)

{- | Send the next cycle with the events, and read until its answer: the
answer's commands, or what the WM sent that it may not. Log batches on the
way are counted. A window an event opens may be named from this cycle on,
and one an event closes no longer. The cycle's clock reading counts on
from the session start's, a millisecond a cycle.
-}
manageCycle :: FakeCompositor -> [S.Event] -> IO (Either Violation [S.Command])
manageCycle fake = manageCycleHanding fake Nothing

{- | 'manageCycle', handing the WM the state a WM before it saved, as a
compositor does in a joining WM's first cycle.
-}
manageCycleHanding :: FakeCompositor -> Maybe ByteString -> [S.Event] -> IO (Either Violation [S.Command])
manageCycleHanding fake handed = sendCycle fake handed Nothing

-- | 'manageCycle', saying the pointer is at this point when the cycle starts.
manageCyclePointer :: FakeCompositor -> I.Point -> [S.Event] -> IO (Either Violation [S.Command])
manageCyclePointer fake pointer = sendCycle fake Nothing (Just pointer)

-- | Send the next cycle and read until its answer, as 'manageCycle' says.
sendCycle :: FakeCompositor -> Maybe ByteString -> Maybe I.Point -> [S.Event] -> IO (Either Violation [S.Command])
sendCycle fake@FakeCompositor{fakeSocket, fakeSeen} handed pointer events = do
    number <- atomicModifyIORef' fakeSeen $ \seen ->
        let next = seenLastCycle seen + 1
         in (seen{seenLastCycle = next, seenWindows = foldl track (seenWindows seen) events}, next)
    sendAll fakeSocket (encodeFrame (S.ManageStart number (S.clockMonotonic (S.sessionStartClock sessionStart) + number) events handed pointer))
    withinDeadline (pure ("waiting for the answer to cycle " <> show number)) (answer number)
  where
    answer number =
        nextFrame fake >>= \case
            Left violation -> pure (Left violation)
            Right Nothing -> pure (Left ClosedInCycle)
            Right (Just (WmFinish finish))
                | S.manageFinishSeq finish /= number -> pure (Left (AnswerOutsideCycle (S.manageFinishSeq finish)))
                | otherwise -> do
                    for_ (S.manageFinishSavedState finish) $ \saved -> modifyIORef' fakeSeen (\seen -> seen{seenSaved = Just saved})
                    checked (S.manageFinishCommands finish)
            Right (Just (WmBatch _)) -> answer number
    checked commands = do
        open <- seenWindows <$> readIORef fakeSeen
        pure $ case [(named, command) | command <- commands, named <- windowsOf command, named `Set.notMember` open] of
            (named, command) : _ -> Left (UnknownWindow named command)
            [] -> Right commands

-- | The open windows after an event.
track :: Set Word64 -> S.Event -> Set Word64
track open = \case
    S.EventWindowOpened opened -> Set.insert (W.openedWindow opened) open
    S.EventWindowClosed closed -> Set.delete (W.closedWindow closed) open
    _ -> open

-- | The windows a command names: one, or none.
windowsOf :: S.Command -> [Word64]
windowsOf = \case
    S.CommandSetGeometry command -> [W.setGeometryWindow command]
    S.CommandSetBorder command -> [W.setBorderWindow command]
    S.CommandRaise command -> [W.raiseWindow command]
    S.CommandFocus command -> maybe [] pure (I.focusWindow command)
    S.CommandWarpPointer _ -> []
    S.CommandDiagnostic _ -> []

-- | Send the WM a log filter.
setLogFilter :: FakeCompositor -> L.LogFilterSet -> IO ()
setLogFilter FakeCompositor{fakeSocket} filterSet = sendAll fakeSocket (encodeFrame filterSet)

{- | Close our sending side, so the WM sees the end of its socket, and read
what it sends until it closes too. Log batches are counted; an answer is
outside every cycle, since none is in flight. The reading ends only once
every copy of the WM's end is closed: a test that started a WM process
closes the socket and waits for the process instead.
-}
finishFake :: FakeCompositor -> IO (Either Violation ())
finishFake fake@FakeCompositor{fakeSocket} = do
    shutdown fakeSocket ShutdownSend
    let drain =
            nextFrame fake >>= \case
                Left violation -> pure (Left violation)
                Right Nothing -> pure (Right ())
                Right (Just (WmFinish finish)) -> pure (Left (AnswerOutsideCycle (S.manageFinishSeq finish)))
                Right (Just (WmBatch _)) -> drain
    withinDeadline (pure "waiting for the WM to close its socket") drain

-- | The newest state the WM saved, if it saved one.
wmSavedState :: FakeCompositor -> IO (Maybe ByteString)
wmSavedState FakeCompositor{fakeSeen} = seenSaved <$> readIORef fakeSeen

{- | How many log records the batches read so far hold. A cycle's batches
follow its answer, so they are read with the next cycle's answer, or by
'finishFake'.
-}
logRecords :: FakeCompositor -> IO Int
logRecords FakeCompositor{fakeSeen} = seenRecords <$> readIORef fakeSeen

-- | How many records the batches read so far say the WM dropped.
logDropped :: FakeCompositor -> IO Word64
logDropped FakeCompositor{fakeSeen} = seenDropped <$> readIORef fakeSeen

-- | A frame a WM may send after its hello.
type WmFrame :: Type
data WmFrame
    = -- | The answer to a cycle.
      WmFinish !S.ManageFinish
    | -- | Log records.
      WmBatch !L.LogBatch
    deriving stock (Eq, Show)

{- | The message of a frame a WM may send after its hello, or 'Nothing' for
a frame of another type.
-}
wmFrame :: Frame -> Maybe (Either FrameError WmFrame)
wmFrame frame
    | frameNumber frame == frameType (Proxy @S.ManageFinish) = Just (WmFinish <$> frameMessage frame)
    | frameNumber frame == frameType (Proxy @L.LogBatch) = Just (WmBatch <$> frameMessage frame)
    | otherwise = Nothing

{- | The next frame the WM sent, with a log batch counted. 'Nothing' at the
end of the socket.
-}
nextFrame :: FakeCompositor -> IO (Either Violation (Maybe WmFrame))
nextFrame FakeCompositor{fakeSocket, fakeSeen} = go
  where
    go = do
        unread <- seenUnread <$> readIORef fakeSeen
        case takeFrame S.frameCap unread of
            Left err -> pure (Left (BadFrame err))
            Right Nothing -> do
                chunk <- recv fakeSocket 4096
                if ByteString.null chunk
                    then pure (Right Nothing)
                    else modifyIORef' fakeSeen (\seen -> seen{seenUnread = unread <> chunk}) >> go
            Right (Just (frame, rest)) -> do
                modifyIORef' fakeSeen (\seen -> seen{seenUnread = rest})
                case wmFrame frame of
                    Nothing -> pure (Left (UnexpectedFrame (frameNumber frame)))
                    Just (Left err) -> pure (Left (BadFrame err))
                    Just (Right message) -> do
                        case message of
                            WmBatch batch -> modifyIORef' fakeSeen (count batch)
                            WmFinish _ -> pure ()
                        pure (Right (Just message))
    count batch seen = seen{seenRecords = seenRecords seen + length (L.logBatchRecords batch), seenDropped = seenDropped seen + L.logBatchDropped batch}
