{- | @wmonad --nested@: build the config, then become the compositor
with the built WM (@docs/architecture.md@ 2.2, ADR 0035). A build that
fails starts the last WM that built, when there is one. With no config to
build, the compositor starts the stock WM: this program, as
@wmonad stock-wm@.
-}
module WMonad.Cli.Start (
    start,
    compositorName,
    compositorArgs,
    findCompositor,
) where

import Data.ByteString qualified as BS
import Data.Text qualified as T
import Data.Text.Encoding qualified as TE
import System.Directory (doesFileExist, findExecutablesInDirectories)
import System.Environment (getExecutablePath)
import System.Exit (ExitCode (ExitFailure), exitWith)
import System.Posix.Process (executeFile)
import WMonad.Cli (Backend (Nested), stockWmRole)
import WMonad.Cli.Build (
    BuildEvent (StartingLastGood, StartingStockWm),
    BuildFailure (MissingConfig, NoBinary, StepFailed),
    Layout (layoutFresh, layoutSlot),
    Message (Message),
    Severity (Failure),
    buildLog,
    describeEvent,
    describeFailure,
    framedOutput,
    slotBinary,
 )
import WMonad.Cli.Build.Run (Environment (envHome, envVariables), build, layoutOf, readEnvironment, searchPath)
import WMonad.Cli.Console (showMessage, showOutput)

-- | The compositor's program, found on @PATH@.
compositorName :: String
compositorName = "wmonad-compositor"

{- | The compositor's arguments that start it on the backend with the WM:
its program, then the program's arguments.
-}
compositorArgs :: Backend -> [String] -> [String]
compositorArgs backend wm = case backend of
    Nested -> "--nested" : "--wm" : wm

{- | Build the config and become the compositor with the WM. Exit 1 when
the compositor is not on @PATH@, or no WM can start.
-}
start :: Backend -> IO a
start backend = do
    env <- readEnvironment
    let layout = layoutOf env
        home = envHome env
        say = showMessage . describeEvent home layout
    compositor <- findCompositor env
    built <- build env say
    wm <- case built of
        Right wm -> pure [wm]
        Left MissingConfig -> do
            say StartingStockWm
            self <- getExecutablePath
            pure [self, stockWmRole]
        Left failure -> do
            showLogOf env failure
            showMessage (describeFailure home layout failure)
            let lastGood = slotBinary (layoutSlot layout)
            hasLastGood <- doesFileExist lastGood
            if hasLastGood then [lastGood] <$ say StartingLastGood else exitWith (ExitFailure 1)
    executeFile compositor False (compositorArgs backend wm) (Just (envVariables env))

{- | The compositor on the search path of the environment. Exit 1 with a
message that says where to find it when it is not there.
-}
findCompositor :: Environment -> IO FilePath
findCompositor env = do
    found <- findExecutablesInDirectories (searchPath env) compositorName
    case found of
        compositor : _ -> pure compositor
        [] -> do
            showMessage
                ( Message
                    Failure
                    ( compositorName
                        <> " is not on PATH, so wmonad cannot start it."
                        <> " It comes with wmonad: put the folder that holds both programs on PATH."
                    )
                )
            exitWith (ExitFailure 1)

-- | The build log of a failure that ran a tool, framed.
showLogOf :: Environment -> BuildFailure -> IO ()
showLogOf env = \case
    StepFailed{} -> showLog
    NoBinary{} -> showLog
    _ -> pure ()
  where
    layout = layoutOf env
    showLog = do
        let path = buildLog (layoutFresh layout)
            (before, after) = framedOutput (envHome env) layout
        exists <- doesFileExist path
        output <- if exists then BS.readFile path else pure BS.empty
        showOutput (encode (before <> "\n") <> output <> encode (after <> "\n"))
    encode = TE.encodeUtf8 . T.pack
