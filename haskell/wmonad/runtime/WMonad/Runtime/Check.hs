{- | The report of the WM's @--check@ run (@docs\/architecture.md@,
section 2.6): a built WM binary run with 'checkFlag' loads its config's
values, prints the diagnostic of each error on stdout, and exits without
joining a session. The front door runs it before a new WM replaces the
old one, and reads the report back with 'readCheckReport'.

Each diagnostic is one line: 'reportPrefix', then the diagnostic's CBOR
in hexadecimal. A line without the prefix is no part of the report, so a
config that prints to stdout does not spoil it.
-}
module WMonad.Runtime.Check (
    checkFlag,
    reportPrefix,
    checkExitCode,
    reportLine,
    readCheckReport,
    Unreadable (..),
    unreadableMessage,
) where

import Data.Char (isSpace)
import Data.Kind (Type)
import Data.List (dropWhileEnd, stripPrefix)
import Data.List.NonEmpty (NonEmpty)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import WMonad.Protocol.Generated.Diagnostics (Diagnostic)
import WMonad.Protocol.Wire (DecodeError, fromBytes, toBytes)
import WMonad.Runtime.Hex (BadHex, hex, parseHex)

-- | The argument that makes a built WM check its config and exit.
checkFlag :: String
checkFlag = "--check"

-- | What starts each line of the report that holds a diagnostic.
reportPrefix :: String
reportPrefix = "wmonad-diagnostic "

{- | The check's exit code: 0 for a config that loads, and 1 for one that
fails to load, whose report then holds each error.
-}
checkExitCode :: Either (NonEmpty Diagnostic) a -> ExitCode
checkExitCode = either (const (ExitFailure 1)) (const ExitSuccess)

-- | The line of the report for a diagnostic, without its newline.
reportLine :: Diagnostic -> String
reportLine diagnostic = reportPrefix <> hex (toBytes diagnostic)

-- | Why the check's output holds no report that the front door can read.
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

{- | Each diagnostic that the check's output reports, in its order, or why
a line of the report cannot be read.
-}
readCheckReport :: String -> Either Unreadable [Diagnostic]
readCheckReport output = traverse readLine [(line, digits) | line <- lines output, Just digits <- [stripPrefix reportPrefix line]]
  where
    readLine :: (String, String) -> Either Unreadable Diagnostic
    readLine (line, digits) = do
        bytes <- either (Left . NotHex line) Right (parseHex (dropWhileEnd isSpace digits))
        either (Left . NotADiagnostic line) Right (fromBytes bytes)
