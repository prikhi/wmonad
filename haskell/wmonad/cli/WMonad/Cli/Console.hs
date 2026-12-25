{- | Everything the @wmonad@ command shows a person: help, replies and
errors. Only this module writes to stdout and stderr. Everything else
logs (docs/agents/logging.md).
-}
module WMonad.Cli.Console (
    showHelp,
    showReply,
    showError,
    showMessage,
    showOutput,
    showLines,
) where

import Data.ByteString qualified as BS
import Data.ByteString.Lazy (ByteString)
import Data.ByteString.Lazy.Char8 qualified as BLC
import System.IO (hFlush, hPutStr, hPutStrLn, stderr, stdout)
import WMonad.Cli.Build (Message (Message), Severity (Failure, Notice, Success, Warning))

-- | Print help text on stdout.
showHelp :: String -> IO ()
showHelp = putStr

{- | Print a reply on stdout, as one line, at once: a reader on a pipe,
such as the compositor reading @wmonad build --json@, gets each line as it
comes.
-}
showReply :: ByteString -> IO ()
showReply reply = BLC.putStrLn reply *> hFlush stdout

-- | Print an error on stderr, as written.
showError :: String -> IO ()
showError = hPutStr stderr

{- | Print a message of the front door on stderr, as one line that starts
with the program's name and, for a failure or a warning, the severity.
-}
showMessage :: Message -> IO ()
showMessage (Message severity text) = hPutStrLn stderr ("wmonad: " <> label <> text)
  where
    label = case severity of
        Failure -> "error: "
        Warning -> "warning: "
        Notice -> ""
        Success -> ""

-- | Print another tool's output on stderr, byte for byte.
showOutput :: BS.ByteString -> IO ()
showOutput = BS.hPut stderr

-- | Print lines on stdout, at once, so they come before a later error.
showLines :: [String] -> IO ()
showLines text = putStr (unlines text) *> hFlush stdout
