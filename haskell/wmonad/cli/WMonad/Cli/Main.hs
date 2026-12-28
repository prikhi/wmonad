{- | The @wmonad@ command. @wmonad --nested@ builds the config and starts
the compositor with it, bare @wmonad@ does the same where the environment
calls for a nested session, @wmonad msg@ sends a request to the running
compositor and prints its reply, @wmonad log@ shows the session's log,
and @wmonad build@ builds the config, as the compositor asks on mod+q. The
hidden @wmonad stock-wm@ is the stock
WM, which the front door starts when there is no config.
-}
module WMonad.Cli.Main (main) where

import Control.Exception (finally)
import Data.Aeson qualified as Aeson
import Data.Text qualified as T
import Network.Socket (close)
import System.Environment (getArgs, lookupEnv)
import System.Exit (ExitCode (ExitFailure), exitSuccess, exitWith)
import WMonad (defaultConfig, wmonad)
import WMonad.Cli (Command (BuildConfig, RunStockWm, Send, ShowHelp, ShowLog, ShowVersion, Start, StartFromEnvironment), backendFromEnvironment, helpFor, parseCommand, refusalTeaching)
import WMonad.Cli.Build (Message (Message), Severity (Failure))
import WMonad.Cli.Console (showError, showHelp, showMessage, showReply)
import WMonad.Cli.Control (
    Refusal (Refusal),
    Reply (Answered, Refused),
    Request,
    describeControlError,
    describeSocketPathError,
    findSession,
    sendRequestOn,
 )
import WMonad.Cli.Log (showLog)
import WMonad.Cli.Start (buildOnly, start)
import WMonad.Cli.Version (versions)

-- | Run the @wmonad@ command.
main :: IO ()
main = do
    args <- getArgs
    case parseCommand args of
        Left err -> usageError args err
        Right (ShowHelp for) -> showHelp (helpFor for) *> exitSuccess
        Right (Send request) -> send request
        Right (Start backend) -> start backend
        Right StartFromEnvironment -> startFromEnvironment
        Right ShowVersion -> versions
        Right RunStockWm -> wmonad defaultConfig
        Right (ShowLog flags) -> showLog flags
        Right (BuildConfig output) -> buildOnly output

{- | Start on the backend the environment calls for, or say why there is
none yet and exit 1.
-}
startFromEnvironment :: IO ()
startFromEnvironment = do
    display <- lookupEnv "DISPLAY"
    waylandDisplay <- lookupEnv "WAYLAND_DISPLAY"
    case backendFromEnvironment display waylandDisplay of
        Right backend -> start backend
        Left reason -> do
            showMessage (Message Failure reason)
            exitWith (ExitFailure 1)

-- | Send the request to the session's compositor and print its reply.
send :: Request -> IO ()
send request = do
    runtimeDir <- lookupEnv "XDG_RUNTIME_DIR"
    display <- lookupEnv "WAYLAND_DISPLAY"
    found <- findSession runtimeDir display
    case found of
        Left err -> do
            message <- describeSocketPathError err
            failWith unreachable message
        Right (sock, path) -> do
            reply <- sendRequestOn sock request `finally` close sock
            case reply of
                Right (Answered fields) -> showReply (Aeson.encode fields)
                Right (Refused (Refusal kind message)) ->
                    failWith refused ("the compositor refused it (" <> T.unpack kind <> "): " <> T.unpack message)
                Left err -> failWith unreachable (describeControlError path err)

-- | The exit code when the compositor refused the request.
refused :: Int
refused = 1

-- | The exit code when the command line is wrong.
usage :: Int
usage = 2

-- | The exit code when the session cannot be found or no reply came.
unreachable :: Int
unreachable = 3

{- | Report a wrong command line with the usage of the command it named,
and exit.
-}
usageError :: [String] -> String -> IO a
usageError args message = do
    showError ("wmonad: error: " <> message <> ".\n")
    showError (refusalTeaching args)
    exitWith (ExitFailure usage)

-- | Print an error for @wmonad msg@ and exit with the code.
failWith :: Int -> String -> IO a
failWith code message = do
    showError ("wmonad msg: error: " <> message <> "\n")
    exitWith (ExitFailure code)
