{- | The @wmonad@ command. Today it has one subcommand, @wmonad msg@, which
sends a request to the running compositor and prints its reply.
-}
module Main (main) where

import Cli (Command (Send, ShowHelp), helpFor, parseCommand, refusalTeaching)
import Data.Aeson qualified as Aeson
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Text qualified as T
import System.Environment (getArgs, lookupEnv)
import System.Exit (ExitCode (ExitFailure), exitSuccess, exitWith)
import System.IO (hPutStr, hPutStrLn, stderr)
import WMonad ()
import WMonad.Core ()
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
        Right (ShowHelp for) -> putStr (helpFor for) *> exitSuccess
        Right (Send request) -> send request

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
                Right (Answered fields) -> BLC.putStrLn (Aeson.encode fields)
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
    hPutStrLn stderr ("wmonad: error: " <> message <> ".")
    hPutStr stderr (refusalTeaching args)
    exitWith (ExitFailure usage)

-- | Print an error for @wmonad msg@ and exit with the code.
failWith :: Int -> String -> IO a
failWith code message = do
    hPutStrLn stderr ("wmonad msg: error: " <> message)
    exitWith (ExitFailure code)
