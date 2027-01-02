{- | @wmonad version@: the versions of the front door, the library, the
GHC that built them, the protocol, and the compositor on @PATH@, read
without a running session (@docs/architecture.md@ 2.6).
-}
module WMonad.Cli.Version (
    ownLines,
    versions,
    CompositorVersion (..),
    readCompositorVersion,
    describeCompositorVersion,
) where

import Control.Concurrent.STM (STM, atomically)
import Control.Exception (IOException, try)
import Data.ByteString.Lazy qualified as BL
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Char (isSpace)
import Data.Foldable (traverse_)
import Data.Kind (Type)
import Data.List (dropWhileEnd)
import Data.Version (showVersion)
import Paths_wmonad (version)
import System.Directory (findExecutablesInDirectories)
import System.Environment (lookupEnv)
import System.Exit (ExitCode (ExitFailure, ExitSuccess), exitWith)
import System.FilePath (splitSearchPath)
import System.Info (fullCompilerVersion)
import System.Posix.Signals (sigKILL, signalProcess)
import System.Process.Typed (
    Process,
    byteStringOutput,
    getPid,
    getStderr,
    getStdout,
    nullStream,
    proc,
    setStderr,
    setStdin,
    setStdout,
    waitExitCodeSTM,
    withProcessTerm,
 )
import System.Timeout (timeout)
import WMonad.Cli.Build (Message (Message), Severity (Failure))
import WMonad.Cli.Console (showLines, showMessage)
import WMonad.Cli.Start (compositorName)
import WMonad.Protocol.Generated.Version (major, minor)
import WMonad.Runtime.Console (ioReason)

{- | The front door's own lines: its version, the version of the library
built into it, the GHC that built it, and the protocol version it speaks.
A config's own library and GHC are the ones its build uses.
-}
ownLines :: [String]
ownLines =
    [ "wmonad " <> showVersion version
    , "library " <> showVersion version <> ", built into this wmonad"
    , "ghc " <> showVersion fullCompilerVersion <> ", which built this wmonad"
    , "protocol " <> show major <> "." <> show minor
    ]

-- | What the compositor on @PATH@ says of its version.
type CompositorVersion :: Type
data CompositorVersion
    = -- | Its version line.
      CompositorLine String
    | -- | No compositor is on @PATH@.
      NoCompositor
    | -- | It did not answer @--version@: its exit code and what it wrote.
      CompositorFailed Int String
    | -- | It exited 0 but printed no version.
      CompositorSilent
    | -- | It had not answered after this many seconds, and was killed.
      CompositorTimedOut Int
    deriving stock (Eq, Show)

{- | Ask the first compositor on the search path for its version, and kill
it if it has not answered within the seconds given.
-}
readCompositorVersion :: Int -> [FilePath] -> IO CompositorVersion
readCompositorVersion seconds searchPath = do
    found <- findExecutablesInDirectories searchPath compositorName
    case found of
        [] -> pure NoCompositor
        compositor : _ -> do
            answered <- try (withProcessTerm (versionProcess compositor) (answer seconds))
            pure $ case answered of
                Left (err :: IOException) -> CompositorFailed 127 (ioReason err)
                Right Nothing -> CompositorTimedOut seconds
                Right (Just (ExitSuccess, out, _)) -> case takeWhile (/= '\n') (BLC.unpack out) of
                    "" -> CompositorSilent
                    line -> CompositorLine line
                Right (Just (ExitFailure code, out, err)) ->
                    CompositorFailed code (dropWhileEnd isSpace (BLC.unpack (out <> err)))
  where
    versionProcess compositor =
        setStdin nullStream
            . setStdout byteStringOutput
            . setStderr byteStringOutput
            $ proc compositor ["--version"]

{- | Wait the seconds for the process's exit and output. One that takes
longer gets SIGKILL here, before 'withProcessTerm' stops it: that stop
first waits for a wait on the process that only its exit ends.
-}
answer :: Int -> Process () (STM BL.ByteString) (STM BL.ByteString) -> IO (Maybe (ExitCode, BL.ByteString, BL.ByteString))
answer seconds process = do
    answered <- timeout (seconds * 1_000_000) (atomically ((,,) <$> waitExitCodeSTM process <*> getStdout process <*> getStderr process))
    case answered of
        Just done -> pure (Just done)
        Nothing -> do
            getPid process >>= traverse_ (signalProcess sigKILL)
            Nothing <$ atomically (waitExitCodeSTM process)

{- | The compositor's line to show on stdout, or the failure to show on
stderr.
-}
describeCompositorVersion :: CompositorVersion -> Either String String
describeCompositorVersion = \case
    CompositorLine line -> Right line
    NoCompositor ->
        Left
            ( compositorName
                <> " is not on PATH, so its version is unknown."
                <> " It comes with wmonad: put the folder that holds both programs on PATH."
            )
    CompositorFailed code output ->
        Left
            ( compositorName
                <> " --version failed with exit code "
                <> show code
                <> ": "
                <> output
            )
    CompositorSilent ->
        Left
            ( compositorName
                <> " --version printed no version. Check that "
                <> compositorName
                <> " on PATH is wmonad's."
            )
    CompositorTimedOut seconds ->
        Left
            ( compositorName
                <> " --version gave no answer within "
                <> show seconds
                <> " s, so it was killed. Check that "
                <> compositorName
                <> " on PATH is wmonad's."
            )

{- | Print the versions, the compositor's last. Exit 1 when the compositor
cannot say its version within five seconds.
-}
versions :: IO ()
versions = do
    showLines ownLines
    path <- maybe [] splitSearchPath <$> lookupEnv "PATH"
    compositor <- describeCompositorVersion <$> readCompositorVersion 5 path
    case compositor of
        Right line -> showLines [line]
        Left why -> showMessage (Message Failure why) *> exitWith (ExitFailure 1)
