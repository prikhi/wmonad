{- | The @wmonad@ command. Today it has one subcommand, @wmonad msg@, which
sends a request to the running compositor and prints its reply.
-}
module Main (main) where

import Data.Aeson qualified as Aeson
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Kind (Type)
import Data.List (intercalate)
import Data.Text qualified as T
import Options.Applicative (
    Parser,
    ParserInfo,
    argument,
    command,
    eitherReader,
    execParser,
    failureCode,
    fullDesc,
    header,
    helper,
    hsubparser,
    info,
    metavar,
    progDesc,
    (<**>),
 )
import System.Environment (lookupEnv)
import System.Exit (ExitCode (ExitFailure), exitWith)
import System.IO (hPutStrLn, stderr)
import WMonad ()
import WMonad.Core ()
import WMonad.Runtime.Control (
    Refusal (Refusal),
    Reply (Answered, Refused),
    Request,
    describeControlError,
    describeSocketPathError,
    requestName,
    requestNamed,
    sendRequest,
    socketPath,
 )

-- | A subcommand of @wmonad@.
type Command :: Type
newtype Command
    = -- | Send a request to the running compositor.
      Msg Request

-- | Run the @wmonad@ command.
main :: IO ()
main = do
    Msg request <- execParser commandLine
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

-- | Print an error for @wmonad msg@ and exit with the code.
failWith :: Int -> String -> IO a
failWith code message = do
    hPutStrLn stderr ("wmonad msg: error: " <> message)
    exitWith (ExitFailure code)

-- | The command line, with help.
commandLine :: ParserInfo Command
commandLine =
    info
        (commands <**> helper)
        (fullDesc <> header "wmonad - a tiling window manager for Wayland" <> failureCode usage)

-- | The subcommands.
commands :: Parser Command
commands =
    hsubparser
        ( command
            "msg"
            ( info
                (Msg <$> argument (eitherReader readRequest) (metavar "REQUEST"))
                ( progDesc
                    ( "Send REQUEST to the running compositor and print its reply"
                        <> " as one JSON line. REQUEST is one of: "
                        <> knownRequests
                        <> ". Exits 1 when the compositor refuses it, 2 on a"
                        <> " wrong command line, and 3 when no reply comes."
                    )
                )
            )
        )

-- | Read a request name from the command line.
readRequest :: String -> Either String Request
readRequest name =
    maybe
        (Left ("unknown request " <> show name <> "; the requests are: " <> knownRequests))
        Right
        (requestNamed name)

-- | Every request name, for help and errors.
knownRequests :: String
knownRequests = intercalate ", " (map requestName [minBound .. maxBound])
