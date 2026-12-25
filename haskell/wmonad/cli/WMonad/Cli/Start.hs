{-# LANGUAGE OverloadedStrings #-}

{- | @wmonad --nested@: build the config, then become the compositor
with the built WM (@docs/architecture.md@ 2.2, ADR 0035). A build that
fails starts the last WM that built, when there is one. With no config to
build, the compositor starts the stock WM: this program, as
@wmonad stock-wm@. @wmonad build@ builds the config alone, as the
compositor asks on mod+q (section 6.2).
-}
module WMonad.Cli.Start (
    start,
    buildOnly,
    buildResult,
    compositorName,
    compositorArgs,
    findCompositor,
) where

import Data.Aeson ((.=))
import Data.Aeson qualified as Aeson
import Data.ByteString qualified as BS
import Data.Text qualified as T
import Data.Text.Encoding qualified as TE
import System.Directory (doesFileExist, findExecutablesInDirectories)
import System.Environment (getExecutablePath)
import System.Exit (ExitCode (ExitFailure, ExitSuccess), exitWith)
import System.Posix.Process (executeFile)
import WMonad.Cli (Backend (Nested), BuildOutput (BuildJson, BuildText), stockWmRole)
import WMonad.Cli.Build (
    BuildEvent (StartingLastGood, StartingStockWm),
    BuildFailure (MissingConfig, NoBinary, StepFailed),
    Layout (layoutFresh, layoutSlot),
    Message (Message, messageSeverity, messageText),
    Severity (Failure, Notice, Success, Warning),
    buildLog,
    describeEvent,
    describeFailure,
    framedOutput,
    slotBinary,
 )
import WMonad.Cli.Build.Run (Environment (envHome, envVariables), build, layoutOf, readEnvironment, searchPath)
import WMonad.Cli.Console (showMessage, showOutput, showReply)

-- | The compositor's program, found on @PATH@.
compositorName :: String
compositorName = "wmonad-compositor"

{- | The compositor's arguments that start it on the backend with the WM,
its program then the program's arguments, and with this front door, whose
`build` the compositor runs on mod+q.
-}
compositorArgs :: Backend -> FilePath -> [String] -> [String]
compositorArgs backend frontDoor wm = case backend of
    Nested -> "--nested" : "--build" : frontDoor : "--wm" : wm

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
    self <- getExecutablePath
    wm <- case built of
        Right wm -> pure [wm]
        Left MissingConfig -> do
            say StartingStockWm
            pure [self, stockWmRole]
        Left failure -> do
            showLogOf env failure
            showMessage (describeFailure home layout failure)
            let lastGood = slotBinary (layoutSlot layout)
            hasLastGood <- doesFileExist lastGood
            if hasLastGood then [lastGood] <$ say StartingLastGood else exitWith (ExitFailure 1)
    executeFile compositor False (compositorArgs backend self wm) (Just (envVariables env))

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

{- | @wmonad build@: build the config into the slot, as mod+q asks, and
report each event and the result as `output` says. Exit 0 when the WM
built, and 1 when the build failed or there is no config to build: then
the slot keeps the WM that built last.
-}
buildOnly :: BuildOutput -> IO a
buildOnly output = do
    env <- readEnvironment
    let layout = layoutOf env
        home = envHome env
        say = case output of
            BuildText -> showMessage
            BuildJson -> showReply . Aeson.encode . messageObject
    built <- build env (say . describeEvent home layout)
    self <- getExecutablePath
    case output of
        BuildText -> case built of
            Right _ -> pure ()
            Left failure -> do
                showLogOf env failure
                say (describeFailure home layout failure)
        BuildJson ->
            let described = either (\failure -> Left (failure, describeFailure home layout failure)) Right built
             in showReply (Aeson.encode (buildResult (buildLog (layoutFresh layout)) [self, stockWmRole] described))
    exitWith (either (const (ExitFailure 1)) (const ExitSuccess) built)

{- | The last line of @wmonad build --json@: the WM that built, as the
compositor's `--wm` takes it, or why none did, with the build log's
path when a tool ran. With no config, it names @stock@, the stock WM's
program and arguments, for the compositor to start in its place.
-}
buildResult :: FilePath -> [String] -> Either (BuildFailure, Message) FilePath -> Aeson.Value
buildResult logPath stock = \case
    Right wm -> Aeson.object ["result" .= ("built" :: String), "wm" .= [wm]]
    Left (MissingConfig, message) ->
        Aeson.object ["result" .= ("no-config" :: String), "message" .= messageText message, "wm" .= stock]
    Left (failure, message) ->
        Aeson.object
            ( ["result" .= ("failed" :: String), "message" .= messageText message]
                <> ["log" .= logPath | ranTool failure]
            )
  where
    ranTool = \case
        StepFailed{} -> True
        NoBinary{} -> True
        _ -> False

-- | A build message as one JSON object, with its severity.
messageObject :: Message -> Aeson.Value
messageObject message =
    Aeson.object
        [ "event" .= severityWord (messageSeverity message)
        , "message" .= messageText message
        ]
  where
    severityWord = \case
        Failure -> "failure" :: String
        Warning -> "warning"
        Notice -> "notice"
        Success -> "success"
