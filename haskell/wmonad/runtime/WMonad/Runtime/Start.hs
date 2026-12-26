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

import Control.Exception (IOException, try)
import Data.ByteString (ByteString)
import Data.Kind (Type)
import Effectful (runEff)
import Network.Socket (Socket)
import System.Exit (ExitCode (ExitFailure), exitWith)
import WMonad.Runtime.Console (lineBuffered, sayWhyItExits)
import WMonad.Runtime.Hello (Agreed, HelloFailure (AnswerEnded), exchangeHello, failureMessage)
import WMonad.Runtime.Socket (AdoptError, adoptMessage, adoptSocket, runWmSocket)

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

{- | Make stdout line-buffered, take the socket over from standard input
and join the session on it. Call it first thing in @main@. It exits with
'cannotJoin' when standard input is not the compositor's socket or the
hello fails, after one stderr line that says why.
-}
startSession :: IO Session
startSession = lineBuffered *> adoptSocket >>= either cannotAdopt joinSession
  where
    cannotAdopt :: AdoptError -> IO Session
    cannotAdopt err = sayWhyItExits (adoptMessage err) *> exitWith cannotJoin

{- | Join the session on the socket: send the hello and read the answer.
When the hello fails it says why on stderr, since no log record can reach
the compositor yet, and exits with 'cannotJoin'.
-}
joinSession :: Socket -> IO Session
joinSession socket = do
    answer <- try (runEff (runWmSocket socket exchangeHello))
    case answer of
        -- A socket that fails during the hello has lost its compositor.
        Left (_ :: IOException) -> giveUp AnswerEnded
        Right (Left failure) -> giveUp failure
        Right (Right (agreed, rest)) -> pure (Session socket agreed rest)
  where
    giveUp :: HelloFailure -> IO Session
    giveUp failure = sayWhyItExits (failureMessage failure) *> exitWith cannotJoin

-- | The WM's exit code when it cannot join its session.
cannotJoin :: ExitCode
cannotJoin = ExitFailure 1
