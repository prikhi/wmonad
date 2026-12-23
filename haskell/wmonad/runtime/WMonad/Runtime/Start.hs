{- | How the WM joins its session: it takes its socket over, says hello,
and reads the compositor's answer. A WM that cannot join exits, since the
compositor decides and owns the fallback
(@docs\/adr\/0034-the-transport-and-a-frozen-hello.md@).
-}
module WMonad.Runtime.Start (
    Session (..),
    startSession,
    joinSession,
    cannotJoin,
) where

import Data.ByteString (ByteString)
import Data.Kind (Type)
import Effectful (runEff)
import Network.Socket (Socket)
import System.Exit (ExitCode (ExitFailure), exitWith)
import WMonad.Runtime.Hello (Agreed, exchangeHello)
import WMonad.Runtime.Socket (adoptSocket, runWmSocket)

-- | A session the WM has joined.
type Session :: Type
data Session = Session
    { sessionSocket :: !Socket
    -- ^ The WM's end of its socket.
    , sessionAgreed :: !Agreed
    -- ^ The version both sides speak, and the session the compositor sent.
    , sessionRest :: !ByteString
    -- ^ What the compositor sent after its answer, to read first.
    }

{- | Take the socket over from standard input and join the session on it.
Call it first thing in @main@. It exits with 'cannotJoin' when standard
input is not the compositor's socket or the hello fails.
-}
startSession :: IO Session
startSession = adoptSocket >>= either (const (exitWith cannotJoin)) joinSession

{- | Join the session on the socket: send the hello and read the answer.
It exits with 'cannotJoin' when the hello fails.
-}
joinSession :: Socket -> IO Session
joinSession socket = do
    answer <- runEff (runWmSocket socket exchangeHello)
    case answer of
        Left _ -> exitWith cannotJoin
        Right (agreed, rest) -> pure (Session socket agreed rest)

-- | The WM's exit code when it cannot join its session.
cannotJoin :: ExitCode
cannotJoin = ExitFailure 1
