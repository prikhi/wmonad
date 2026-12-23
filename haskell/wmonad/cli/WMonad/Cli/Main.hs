{- | The @wmonad@ command. @wmonad --nested@ builds the config and starts
the compositor with it, and @wmonad msg@ sends a request to the running
compositor and prints its reply.
-}
module WMonad.Cli.Main (main) where

import Data.Aeson qualified as Aeson
import Data.Text qualified as T
import System.Environment (getArgs, lookupEnv)
import System.Exit (ExitCode (ExitFailure), exitSuccess, exitWith)
import System.FilePath (splitSearchPath)
import WMonad.Cli (Command (Send, ShowHelp, ShowVersion, Start), helpFor, parseCommand, refusalTeaching)
import WMonad.Cli.Build (Message (Message), Severity (Failure))
import WMonad.Cli.Console (showError, showHelp, showLines, showMessage, showReply)
import WMonad.Cli.Start (start)
import WMonad.Cli.Version (describeCompositorVersion, ownLines, readCompositorVersion)
import WMonad.Runtime.Control (
    Refusal (Refusal),
    Reply (Answered, Refused),
    Request,
    describeControlError,
    describeSocketPathError,
    sendRequest,
    socketPath,
 )

-- | Run the @wmonad@ command.
main :: IO ()
main = do
    args <- getArgs
    case parseCommand args of
        Left err -> usageError args err
        Right (ShowHelp for) -> showHelp (helpFor for) *> exitSuccess
        Right (Send request) -> send request
        Right (Start backend) -> start backend
        Right ShowVersion -> versions

-- | Send the request to the session's compositor and print its reply.
send :: Request -> IO ()
send request = do
    runtimeDir <- lookupEnv "XDG_RUNTIME_DIR"
    display <- lookupEnv "WAYLAND_DISPLAY"
    case socketPath runtimeDir display of
        Left err -> failWith unreachable (describeSocketPathError err)
        Right path -> do
            reply <- sendRequest path request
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

-- | The exit code when no reply came.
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

{- | Print the versions, the compositor's last. Exit 1 when the compositor
cannot say its version.
-}
versions :: IO ()
versions = do
    showLines ownLines
    path <- maybe [] splitSearchPath <$> lookupEnv "PATH"
    compositor <- describeCompositorVersion <$> readCompositorVersion path
    case compositor of
        Right line -> showLines [line]
        Left why -> showMessage (Message Failure why) *> exitWith (ExitFailure 1)
