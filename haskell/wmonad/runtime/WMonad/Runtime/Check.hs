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
import WMonad.Protocol.Wire (DecodeError (MapKeyTwice, NotCbor, Refused, Trailing), fromBytes, toBytes)
import WMonad.Runtime.Hex (BadHex (NotHexPair, OddDigits), hex, parseHex)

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
    = -- | The line of the report with this number, from 1, is not hexadecimal.
      NotHex Int BadHex
    | {- | The line of the report with this number, from 1, holds no
      diagnostic that this schema reads.
      -}
      NotADiagnostic Int DecodeError
    deriving stock (Eq, Show)

{- | Why the report cannot be read, in a person's words: the number of
the line, and why it does not read. It never holds the line itself, so
its length does not grow with the line's.
-}
unreadableMessage :: Unreadable -> String
unreadableMessage = \case
    NotHex number bad -> lineWords number <> " " <> badHexWords bad
    NotADiagnostic number err ->
        lineWords number
            <> " holds no diagnostic that this wmonad reads, since "
            <> decodeWords err
  where
    lineWords :: Int -> String
    lineWords number = "line " <> show number <> " of the report"
    badHexWords :: BadHex -> String
    badHexWords = \case
        NotHexPair{} -> "holds a character that is not a hexadecimal digit"
        OddDigits{} -> "has an odd count of hexadecimal digits"
    decodeWords :: DecodeError -> String
    decodeWords = \case
        NotCbor{} -> "its bytes are not the CBOR of a diagnostic"
        Refused{} -> "its diagnostic breaks the schema's rules"
        MapKeyTwice -> "its diagnostic holds a key twice"
        Trailing{} -> "more bytes follow its diagnostic"

{- | Each diagnostic that the report's text holds, a line each, in its
order, or why a line of it cannot be read.
-}
readCheckReport :: String -> Either Unreadable [Diagnostic]
readCheckReport = traverse readLine . zip [1 ..] . lines
  where
    readLine :: (Int, String) -> Either Unreadable Diagnostic
    readLine (number, line) = do
        bytes <- either (Left . NotHex number) Right (parseHex (dropWhileEnd isSpace line))
        either (Left . NotADiagnostic number) Right (fromBytes bytes)
