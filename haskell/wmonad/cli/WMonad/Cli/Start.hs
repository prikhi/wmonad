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
    asciiLine,
    compositorName,
    compositorArgs,
    findCompositor,
    messageObject,
) where

import Control.Exception (IOException, throwIO, try)
import Data.Aeson ((.=))
import Data.Aeson qualified as Aeson
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString qualified as BS
import Data.ByteString.Lazy qualified as BL
import Data.Char (ord)
import Data.Foldable (toList)
import Data.Text qualified as T
import Data.Text.Encoding qualified as TE
import GHC.IO.Exception (IOErrorType (InvalidArgument))
import System.Directory (doesFileExist, findExecutablesInDirectories)
import System.Environment (getExecutablePath)
import System.Exit (ExitCode (ExitFailure, ExitSuccess), exitWith)
import System.IO.Error (ioeGetErrorType, ioeGetLocation)
import System.Posix.Process (executeFile)
import WMonad.Cli (Backend (Nested), BuildOutput (BuildJson, BuildText), stockWmRole)
import WMonad.Cli.Build (
    BuildEvent (StartingLastGood, StartingStockWm),
    BuildFailure (CheckFailed, MissingConfig),
    CheckFailure (CheckFound),
    Failed (Failed, failedLog, failedWhy),
    Layout (layoutFailedReport, layoutSlot),
    Message (Message, messageSeverity, messageText),
    Severity (Failure, Notice, Success, Warning),
    describeCheckErrors,
    describeEvent,
    describeFailure,
    failureWord,
    framedOutput,
    slotBinary,
 )
import WMonad.Cli.Build.Run (Environment (envHome, envVariables), build, layoutOf, readEnvironment, searchPath)
import WMonad.Cli.Console (showMessage, showOutput, showReply)
import WMonad.Cli.SocketPath (filesystemByteChars)
import WMonad.Runtime.Check (reportLine, writeReport)
import WMonad.Runtime.Console (ioReason)
import WMonad.Runtime.Hex (paddedHex)

-- | The compositor's program, found on @PATH@.
compositorName :: String
compositorName = "wmonad-compositor"

{- | The compositor's arguments that start it on the backend with the WM,
its program then the program's arguments, and with this front door, whose
`build` the compositor runs on mod+q. A failed build that starts the
last WM that built also hands the compositor the failed result, as
`buildResult` words it, with `--build-failed`, before `--wm`, which
takes every word after it.
-}
compositorArgs :: Backend -> FilePath -> Maybe String -> [String] -> [String]
compositorArgs backend frontDoor failed wm = case backend of
    Nested ->
        ["--nested", "--build", frontDoor]
            <> maybe [] (\line -> ["--build-failed", line]) failed
            <> ["--wm"]
            <> wm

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
    (wm, failed) <- case built of
        Right wm -> pure ([wm], Nothing)
        Left Failed{failedWhy = MissingConfig} -> do
            say StartingStockWm
            pure ([self, stockWmRole], Nothing)
        Left failure -> do
            showLogOf env failure
            let message = describeFailure home layout failure
            mapM_ showMessage (message : describeCheckErrors failure)
            let lastGood = slotBinary (layoutSlot layout)
            hasLastGood <- doesFileExist lastGood
            if hasLastGood
                then do
                    say StartingLastGood
                    result <- buildResult [self, stockWmRole] (Left (failure, message))
                    report <- startReport layout failure
                    pure ([lastGood], Just (asciiLine (withReport report result)))
                else exitWith (ExitFailure 1)
    executeFile compositor False (compositorArgs backend self failed wm) (Just (envVariables env))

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

-- | The build log of a failure that keeps one, framed.
showLogOf :: Environment -> Failed -> IO ()
showLogOf env = maybe (pure ()) showLog . failedLog
  where
    showLog path = do
        let (before, after) = framedOutput (envHome env) path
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
            BuildJson -> \message -> do
                object <- messageObject message
                showReply (Aeson.encode object)
    built <- build env (say . describeEvent home layout)
    self <- getExecutablePath
    case output of
        BuildText -> case built of
            Right _ -> pure ()
            Left failure -> do
                showLogOf env failure
                mapM_ say (describeFailure home layout failure : describeCheckErrors failure)
        BuildJson -> do
            mapM_ (showReply . Aeson.encode) (either diagnosticLines (const []) built)
            let described = either (\failure -> Left (failure, describeFailure home layout failure)) Right built
            result <- buildResult [self, stockWmRole] described
            showReply (Aeson.encode result)
    exitWith (either (const (ExitFailure 1)) (const ExitSuccess) built)

{- | The last line of @wmonad build --json@. For a build that succeeded, it
is the WM that built, as the compositor's `--wm` takes it. For a failed
build, it is the kind of the failure as 'failureWord' names it, and its
message. When the step failed, the steps left no WM binary or the new
WM's check failed, it also names the build log's path. A check that
found errors in the config gives how many, as 'diagnosticLines' lists
them before it. With no config, it names @stock@, the stock
WM's program and arguments, for the compositor to start in its place.
The paths it names are read as UTF-8, whatever the filesystem
encoding, so a home past ASCII gives the path as written. A literal
past ASCII in its message also reads as written, so the result never
throws under a locale whose encoding is ASCII.
-}
buildResult :: [String] -> Either (Failed, Message) FilePath -> IO Aeson.Value
buildResult stock = \case
    Right wm -> do
        wmText <- utf8Text wm
        pure (Aeson.object ["result" .= ("built" :: String), "wm" .= [wmText]])
    Left (Failed{failedWhy = MissingConfig}, message) -> do
        text <- utf8Text (messageText message)
        stockTexts <- traverse utf8Text stock
        pure (Aeson.object ["result" .= ("no-config" :: String), "message" .= text, "wm" .= stockTexts])
    Left (Failed{failedWhy, failedLog}, message) -> do
        text <- utf8Text (messageText message)
        logText <- traverse utf8Text failedLog
        pure
            ( Aeson.object
                ( ["result" .= ("failed" :: String), "failure" .= failureWord failedWhy, "message" .= text]
                    <> ["log" .= logPath | Just logPath <- [logText]]
                    <> ["diagnostics" .= length found | CheckFailed _ (CheckFound found) <- [failedWhy]]
                )
            )

{- | The report of a check that found errors in the config, written at
the session's start for the compositor: each diagnostic on a line of its
own, as the WM's check writes it, at the layout's 'layoutFailedReport'.
One argument cannot carry many errors, so the failed result names the
report ('withReport'). Give its path as UTF-8, as 'buildResult' gives
its paths. Any other failure has no report. A report that cannot be
written is none, with a warning that says so.
-}
startReport :: Layout -> Failed -> IO (Maybe T.Text)
startReport layout Failed{failedWhy} = case failedWhy of
    CheckFailed _ (CheckFound found) -> do
        let path = layoutFailedReport layout
        written <- writeReport path (toList found)
        case written of
            Right () -> Just <$> utf8Text path
            Left err -> do
                showMessage (Message Warning ("could not write the check's report " <> path <> " for the compositor, because " <> ioReason err <> ", so wmonad msg errors lists the check's errors as one. Run wmonad build in a terminal to see each."))
                pure Nothing
    _ -> pure Nothing

-- | A failed result that names the check's report, when there is one.
withReport :: Maybe T.Text -> Aeson.Value -> Aeson.Value
withReport report result = case (report, result) of
    (Just path, Aeson.Object fields) -> Aeson.Object (KeyMap.insert "report" (Aeson.String path) fields)
    _ -> result

{- | A JSON value as one ASCII string: each character past ASCII as a
@\uXXXX@ escape, which JSON readers decode back. The string encodes
under any filesystem encoding, so @executeFile@ takes it as an
argument under a locale whose encoding is ASCII.
-}
asciiLine :: Aeson.Value -> String
asciiLine = escapeNonAscii . T.unpack . TE.decodeUtf8 . BL.toStrict . Aeson.encode
  where
    escapeNonAscii :: String -> String
    escapeNonAscii = concatMap escape
    escape c
        | ord c < 0x80 = [c]
        | ord c <= 0xFFFF = "\\u" <> paddedHex (ord c)
        | otherwise =
            "\\u" <> paddedHex high <> "\\u" <> paddedHex low
      where
        value = ord c - 0x10000
        high = 0xD800 + value `div` 0x400
        low = 0xDC00 + value `mod` 0x400

{- | A string that holds paths read from the filesystem, as UTF-8 text.
A path read under a filesystem encoding that is not UTF-8 holds
surrogate escapes for bytes past ASCII. Encoding the string back with
the filesystem encoding recovers the bytes the kernel gave, and
decoding those bytes as UTF-8 gives the path as written. A message
also holds literals written in source, and a filesystem encoding
that cannot encode a literal gives no bytes for the string. Then
each character reads on its own: a surrogate escape gives its byte,
and any other character gives its UTF-8 bytes. A byte that is not
UTF-8 shows as U+FFFD, so the result never throws.
-}
utf8Text :: String -> IO T.Text
utf8Text string = TE.decodeUtf8Lenient <$> filesystemBytes string

{- | The bytes of a string as the filesystem encoding gives them, or
per character when that encoding cannot encode a character in it.
-}
filesystemBytes :: String -> IO BS.ByteString
filesystemBytes string = do
    encoded <- try (filesystemByteChars string)
    case encoded of
        Right chars -> pure (BS.pack . map (fromIntegral . ord) $ chars)
        Left err
            | encodingFailure err -> pure (perCharacterBytes string)
            | otherwise -> throwIO err

{- | Whether an @encodeFS@ failure is the filesystem encoding's refusal
of a character it cannot encode.
-}
encodingFailure :: IOException -> Bool
encodingFailure err = ioeGetErrorType err == InvalidArgument && ioeGetLocation err == "recoverEncode"

{- | The bytes of a string, one character at a time: a surrogate escape
for a byte past ASCII gives that byte, and any other character
gives its UTF-8 bytes.
-}
perCharacterBytes :: String -> BS.ByteString
perCharacterBytes = BS.concat . map characterByte
  where
    characterByte :: Char -> BS.ByteString
    characterByte c
        | 0xDC80 <= ord c && ord c <= 0xDCFF = BS.singleton (fromIntegral (ord c - 0xDC00))
        | otherwise = TE.encodeUtf8 (T.singleton c)

{- | The lines of @wmonad build --json@ before the result of a check that
found errors in the config: one for each diagnostic, in its order, with
its CBOR in hexadecimal, as 'reportLine' writes a line of the check's
report. Each diagnostic is a line of its own, so a
check with many errors passes the compositor's cap on a line.
-}
diagnosticLines :: Failed -> [Aeson.Value]
diagnosticLines Failed{failedWhy} = case failedWhy of
    CheckFailed _ (CheckFound found) -> [Aeson.object ["diagnostic" .= reportLine diagnostic] | diagnostic <- toList found]
    _ -> []

{- | A build message as one JSON object, with its severity. Its
@message@ is read as UTF-8, as @buildResult@ reads its paths, so a
path past ASCII in it comes back as written under a locale whose
encoding is ASCII.
-}
messageObject :: Message -> IO Aeson.Value
messageObject message = do
    text <- utf8Text (messageText message)
    pure $
        Aeson.object
            [ "event" .= severityWord (messageSeverity message)
            , "message" .= text
            ]
  where
    severityWord = \case
        Failure -> "failure" :: String
        Warning -> "warning"
        Notice -> "notice"
        Success -> "success"
