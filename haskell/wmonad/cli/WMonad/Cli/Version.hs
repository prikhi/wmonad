{- | @wmonad version@: the versions of the front door, the library, the
GHC that built them, the protocol, and the compositor on @PATH@, read
without a running session (@docs/architecture.md@ 2.6).
-}
module WMonad.Cli.Version (
    ownLines,
    CompositorVersion (..),
    readCompositorVersion,
    describeCompositorVersion,
) where

import Control.Exception (IOException, try)
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Kind (Type)
import Data.Version (showVersion)
import Paths_wmonad (version)
import System.Directory (findExecutablesInDirectories)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.Info (fullCompilerVersion)
import System.Process.Typed (nullStream, proc, readProcess, setStdin)
import WMonad.Cli.Start (compositorName)
import WMonad.Protocol.Generated.Version (major, minor)

{- | The front door's own lines: its version, the library's, the GHC that
built them, and the protocol version the library speaks.
-}
ownLines :: [String]
ownLines =
    [ "wmonad " <> showVersion version
    , "library " <> showVersion version
    , "ghc " <> showVersion fullCompilerVersion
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
    deriving stock (Eq, Show)

-- | Ask the first compositor on the search path for its version.
readCompositorVersion :: [FilePath] -> IO CompositorVersion
readCompositorVersion searchPath = do
    found <- findExecutablesInDirectories searchPath compositorName
    case found of
        [] -> pure NoCompositor
        compositor : _ -> do
            result <- try (readProcess (setStdin nullStream (proc compositor ["--version"])))
            pure $ case result of
                Left (err :: IOException) -> CompositorFailed 127 (show err)
                Right (ExitSuccess, out, _) -> CompositorLine (takeWhile (/= '\n') (BLC.unpack out))
                Right (ExitFailure code, out, err) -> CompositorFailed code (BLC.unpack (out <> err))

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
