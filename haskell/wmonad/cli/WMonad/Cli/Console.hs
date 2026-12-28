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
import System.IO (hFlush, hPutChar, stderr, stdout)
import WMonad.Cli.Build (Message (Message), Severity (Failure, Notice, Success, Warning))
import WMonad.Runtime.Console (writeEscapedLines)

-- | Print help text on stdout.
showHelp :: String -> IO ()
showHelp = putStr

{- | Print a reply on stdout, as one line, at once: a reader on a pipe,
such as the compositor reading @wmonad build --json@, gets each line as it
comes.
-}
showReply :: ByteString -> IO ()
showReply reply = BLC.putStrLn reply *> hFlush stdout

{- | Print an error on stderr, as written, with each control character
other than a newline or a tab, and each character stderr's encoding
cannot encode, shown as an escape. A newline or a tab in the error
prints as written, and nothing is added, so printing never throws for
a character in the error.
-}
showError :: String -> IO ()
showError = writeEscapedLines

{- | Print a message of the front door on stderr, starting with the
program's name and, for a failure or a warning, the severity, then one
trailing newline. A newline or a tab in the message prints as written,
so another tool's output keeps its lines. Other control characters and
characters stderr's encoding cannot encode show as escapes, so printing
never throws for a character in it.
-}
showMessage :: Message -> IO ()
showMessage (Message severity text) = writeEscapedLines ("wmonad: " <> label <> text) *> hPutChar stderr '\n'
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
