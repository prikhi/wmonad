{- | Everything the @wmonad@ command shows a person: help, replies and
errors. Only this module writes to stdout and stderr. Everything else
logs (docs/agents/logging.md).
-}
module WMonad.Cli.Console (
    showHelp,
    showReply,
    showError,
) where

import Data.ByteString.Lazy (ByteString)
import Data.ByteString.Lazy.Char8 qualified as BLC
import System.IO (hPutStr, stderr)

-- | Print help text on stdout.
showHelp :: String -> IO ()
showHelp = putStr

-- | Print a reply on stdout, as one line.
showReply :: ByteString -> IO ()
showReply = BLC.putStrLn

-- | Print an error on stderr, as written.
showError :: String -> IO ()
showError = hPutStr stderr
