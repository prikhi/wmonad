{- | The report of the WM's @--check@ run (@docs\/architecture.md@,
section 2.6): a built WM binary run with 'checkFlag' and the path of a
report loads its config's values, writes the diagnostic of each error in
the report, and exits without joining a session. The front door runs it
before a new WM replaces the old one, names the report, and reads it back
with 'readCheckReport'.

The report is a file of its own, so nothing the config prints on its
stdout or stderr can spoil it. Each diagnostic is one line: its CBOR in
hexadecimal.
-}
module WMonad.Runtime.Check (
    checkFlag,
    checkReportPath,
    checkExitCode,
    reportLine,
    writeReport,
    readCheckReport,
    Unreadable (..),
    unreadableMessage,
) where

import Control.Exception (IOException, try)
import Data.Char (isSpace)
import Data.Kind (Type)
import Data.List (dropWhileEnd)
import Data.List.NonEmpty (NonEmpty)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import WMonad.Protocol.Generated.Diagnostics (Diagnostic)
import WMonad.Protocol.Wire (DecodeError, fromBytes, toBytes)
import WMonad.Runtime.Hex (BadHex, hex, parseHex)

-- | The argument that makes a built WM check its config and exit.
checkFlag :: String
checkFlag = "--check"

{- | The path of the report that the WM's arguments ask for: the two
arguments 'checkFlag' and the path. Any other arguments ask for none, and
the WM joins its session.
-}
checkReportPath :: [String] -> Maybe FilePath
checkReportPath = \case
    [flag, path] | flag == checkFlag -> Just path
    _ -> Nothing

{- | The check's exit code: 0 for a config that loads, and 1 for one that
fails to load, whose report then holds each error.
-}
checkExitCode :: Either (NonEmpty Diagnostic) a -> ExitCode
checkExitCode = either (const (ExitFailure 1)) (const ExitSuccess)

-- | The line of the report for a diagnostic, without its newline.
reportLine :: Diagnostic -> String
reportLine = hex . toBytes

{- | Write the report at the path: a line for each diagnostic, in its
order. An empty report is a config that loads. Give why the file could
not be written, if it could not.
-}
writeReport :: FilePath -> [Diagnostic] -> IO (Either IOException ())
writeReport path = try . writeFile path . unlines . map reportLine

-- | Why the check's report cannot be read.
type Unreadable :: Type
data Unreadable
    = -- | A line of the report, this one, is not hexadecimal.
      NotHex String BadHex
    | -- | A line of the report, this one, holds no diagnostic this schema reads.
      NotADiagnostic String DecodeError
    deriving stock (Eq, Show)

-- | Why the report cannot be read, in a person's words.
unreadableMessage :: Unreadable -> String
unreadableMessage = \case
    NotHex line _ -> "the line " <> show line <> " is not hexadecimal"
    NotADiagnostic _ err -> "a line holds no diagnostic that this wmonad reads: " <> show err

{- | Each diagnostic that the report's text holds, a line each, in its
order, or why a line of it cannot be read.
-}
readCheckReport :: String -> Either Unreadable [Diagnostic]
readCheckReport = traverse readLine . lines
  where
    readLine :: String -> Either Unreadable Diagnostic
    readLine line = do
        bytes <- either (Left . NotHex line) Right (parseHex (dropWhileEnd isSpace line))
        either (Left . NotADiagnostic line) Right (fromBytes bytes)
