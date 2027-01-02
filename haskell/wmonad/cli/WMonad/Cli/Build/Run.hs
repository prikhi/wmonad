{- | The front door's build, carried out: read the config folder, run the
route's steps with their output in the build log, and move a build that
made a WM into the generation slot (ADR 0035). "WMonad.Cli.Build" holds
the decisions.
-}
module WMonad.Cli.Build.Run (
    Environment (..),
    readEnvironment,
    configDirVariable,
    layoutOf,
    searchPath,
    inspect,
    build,
    buildWithin,
    ioReason,
) where

import Control.Exception (IOException, onException, try)
import Control.Monad (when)
import Data.ByteString qualified as BS
import Data.Foldable (foldlM, traverse_)
import Data.Kind (Type)
import Data.Text qualified as T
import Data.Text.Encoding qualified as TE
import GHC.Clock (getMonotonicTime)
import System.Directory (
    XdgDirectory (XdgConfig, XdgState),
    createDirectoryIfMissing,
    doesDirectoryExist,
    doesFileExist,
    executable,
    findExecutablesInDirectories,
    getHomeDirectory,
    getPermissions,
    getXdgDirectory,
    makeAbsolute,
    removeFile,
    removePathForcibly,
    renameDirectory,
    renameFile,
 )
import System.Environment (getEnvironment)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (splitSearchPath, takeDirectory, (</>))
import System.IO (IOMode (AppendMode), withFile)
import System.IO.Error (ioeGetErrorString, isPermissionError)
import System.Posix.Signals (sigKILL, signalProcess)
import System.Process.Typed (
    ProcessConfig,
    getPid,
    nullStream,
    proc,
    runProcess,
    setEnv,
    setStderr,
    setStdin,
    setStdout,
    setWorkingDir,
    useHandleOpen,
    waitExitCode,
    withProcessTerm,
 )
import System.Timeout (timeout)
import WMonad.Cli.Build (
    BuildEvent (Building, CheckFailedAfter, CheckSlow, CheckStarted, CheckSucceeded, LogNotKept, LogPathTaken, OldLogNotRemoved, ScriptSkipped, StepStarted, StepSucceeded),
    BuildFailure (CannotWrite, CheckFailed, MissingConfig, MissingTool, NoBinary, StepFailed),
    BuildScript (BuildScriptExecutable, BuildScriptNotExecutable, NoBuildScript),
    CheckFailure (CheckGaveNoReport, CheckTimedOut),
    Failed (Failed),
    Folder (Folder, folderBuildScript),
    Layout (layoutConfig, layoutFailedLog, layoutFresh, layoutSlot),
    NoConfig (NoConfig),
    NotKept (LogPathIsFolder, LogsFolderIsFile, MoveFailed),
    Step (stepArgs, stepTool),
    Tool (BuildScriptTool),
    buildLog,
    checkIsSlow,
    checkReport,
    checkTimeLimit,
    choose,
    judgeCheck,
    keepsLog,
    layoutFor,
    slotBinary,
    stepLine,
    steps,
    toolName,
 )
import WMonad.Runtime.Check (checkFlag)

-- | What the build reads from the world it runs in.
type Environment :: Type
data Environment = Environment
    { envHome :: FilePath
    -- ^ The home folder, which messages show as @~@.
    , envConfig :: FilePath
    {- ^ The config folder: @$WMONAD_CONFIG_DIR@ when it is set, else
    @$XDG_CONFIG_HOME/wmonad@.
    -}
    , envState :: FilePath
    -- ^ wmonad's state folder, @$XDG_STATE_HOME/wmonad@.
    , envVariables :: [(String, String)]
    {- ^ The environment each step runs with. Its @PATH@ is where tools are
    found.
    -}
    }
    deriving stock (Eq, Show)

-- | The environment of this process.
readEnvironment :: IO Environment
readEnvironment = do
    variables <- getEnvironment
    config <- case lookup configDirVariable variables of
        Just folder | not (null folder) -> makeAbsolute folder
        _ -> getXdgDirectory XdgConfig "wmonad"
    Environment
        <$> getHomeDirectory
        <*> pure config
        <*> getXdgDirectory XdgState "wmonad"
        <*> pure variables

{- | The variable that names the config folder in place of
@$XDG_CONFIG_HOME/wmonad@, as xmonad's @XMONAD_CONFIG_DIR@ does. A
relative folder is taken from the working folder.
-}
configDirVariable :: String
configDirVariable = "WMONAD_CONFIG_DIR"

-- | The folders the environment's build uses.
layoutOf :: Environment -> Layout
layoutOf env = layoutFor (envConfig env) (envState env)

-- | The folders the environment's @PATH@ names, where programs are found.
searchPath :: Environment -> [FilePath]
searchPath env = maybe [] splitSearchPath (lookup "PATH" (envVariables env))

-- | What the config folder holds.
inspect :: FilePath -> IO Folder
inspect config = do
    let script = config </> "build"
    hasScript <- doesFileExist script
    runnable <- if hasScript then executable <$> getPermissions script else pure False
    Folder (scriptState hasScript runnable)
        <$> doesFileExist (config </> "stack.yaml")
        <*> doesFileExist (config </> "wmonad.hs")
  where
    scriptState hasScript runnable
        | not hasScript = NoBuildScript
        | runnable = BuildScriptExecutable
        | otherwise = BuildScriptNotExecutable

{- | Build the config, telling @report@ each event. Give the WM binary in
the slot, or why the build made none. Before the new WM binary replaces
the slot's, it checks its config's values with @--check@, in the config
folder, and one whose config fails to load is a failed build, whose log
holds what the check wrote on stderr. A failed build leaves the slot as
it was. A build whose step fails, or whose steps leave no WM binary,
moves its build log to the layout's 'layoutFailedLog'. So the next build
does not empty it. A build that succeeds removes that log. A log that
cannot move stays in the fresh folder, and a log that cannot be removed
stays. Each is a warning event, and the build's own result stands. A
check that runs past 'checkTimeLimit' is stopped, and the build fails.
-}
build :: Environment -> (BuildEvent -> IO ()) -> IO (Either Failed FilePath)
build = buildWithin checkTimeLimit

{- | 'build', with the check stopped after this many seconds in place of
'checkTimeLimit'.
-}
buildWithin :: Double -> Environment -> (BuildEvent -> IO ()) -> IO (Either Failed FilePath)
buildWithin limit env report = do
    folder <- inspect (layoutConfig layout)
    when (folderBuildScript folder == BuildScriptNotExecutable) (report ScriptSkipped)
    built <- case choose folder of
        Left NoConfig -> pure (Left MissingConfig)
        Right route -> do
            report (Building route)
            prepared <- writing (layoutFresh layout) (freshFolder layout)
            ran <- foldlM (runStep route) prepared (steps route layout)
            either (pure . Left) (const (finish route)) ran
    either keepLog (\wm -> Right wm <$ removeOldLog) built
  where
    layout = layoutOf env
    runStep route ran step = case ran of
        Left failure -> pure (Left failure)
        Right () -> do
            found <- findTool (stepTool step)
            case found of
                Nothing -> pure (Left (MissingTool route (stepTool step)))
                Just program -> do
                    report (StepStarted step)
                    started <- getMonotonicTime
                    code <- runLogged program step
                    seconds <- subtract started <$> getMonotonicTime
                    case code of
                        ExitSuccess -> Right () <$ report (StepSucceeded step seconds)
                        ExitFailure n -> pure (Left (StepFailed step n seconds))
    findTool = \case
        BuildScriptTool -> pure (Just (layoutConfig layout </> "build"))
        tool -> do
            found <- findExecutablesInDirectories (searchPath env) (toolName tool)
            pure (case found of first : _ -> Just first; [] -> Nothing)
    runLogged program step = do
        logLine ("$ " <> stepLine step)
        result <- withFile (buildLog (layoutFresh layout)) AppendMode (try . runProcess . stepProcess program step)
        case result of
            Right code -> pure code
            -- The program could not start: its reason goes in the log.
            Left (err :: IOException) -> ExitFailure 127 <$ logLine (show err)
    -- The log holds UTF-8, as the tools write it, whatever the locale.
    logLine line = BS.appendFile (buildLog (layoutFresh layout)) (TE.encodeUtf8 (T.pack (line <> "\n")))
    stepProcess program step output =
        setWorkingDir (layoutConfig layout)
            . setEnv (envVariables env)
            . setStdin nullStream
            . setStdout (useHandleOpen output)
            . setStderr (useHandleOpen output)
            $ proc program (stepArgs step)
    finish route = do
        made <- doesFileExist (slotBinary (layoutFresh layout))
        if made
            then check (slotBinary (layoutFresh layout)) >>= maybe (writing (layoutSlot layout) (replaceSlot layout)) (pure . Left . CheckFailed (slotBinary (layoutFresh layout)))
            else pure (Left (NoBinary route))
    -- The new WM's check of its config, with its report in a file of its
    -- own and its stdout and stderr in the build log. It reports its time,
    -- and a warning when it took more than half of its limit.
    check binary = do
        report (CheckStarted binary)
        let written = checkReport (layoutFresh layout)
        logLine ("$ " <> binary <> " " <> checkFlag <> " " <> written)
        started <- getMonotonicTime
        result <- withFile (buildLog (layoutFresh layout)) AppendMode (try . runWithin limit . checkProcess binary written)
        seconds <- subtract started <$> getMonotonicTime
        verdict <- case result of
            Right (Just code) -> judgeCheck code <$> readReport written
            -- It ran past its limit, and was killed.
            Right Nothing -> pure (Just (CheckTimedOut limit))
            -- The binary could not start: its reason goes in the log.
            Left (err :: IOException) -> Just (CheckGaveNoReport 127 "it could not start") <$ logLine (show err)
        removeQuietly written
        case verdict of
            Nothing -> report (CheckSucceeded binary seconds)
            -- Its failure names the limit it ran to.
            Just (CheckTimedOut _) -> pure ()
            Just _ -> report (CheckFailedAfter binary seconds)
        when (checkIsSlow limit seconds) (report (CheckSlow binary seconds limit))
        pure verdict
    checkProcess binary written output =
        setWorkingDir (layoutConfig layout)
            . setEnv (envVariables env)
            . setStdin nullStream
            . setStdout (useHandleOpen output)
            . setStderr (useHandleOpen output)
            $ proc binary [checkFlag, written]
    kept = layoutFailedLog layout
    keepLog failure
        | keepsLog failure = do
            folderIsFile <- doesFileExist (takeDirectory kept)
            logIsFolder <- doesDirectoryExist kept
            moved <-
                case (folderIsFile, logIsFolder) of
                    (True, _) -> pure (Left LogsFolderIsFile)
                    (_, True) -> pure (Left LogPathIsFolder)
                    _ -> either (Left . MoveFailed . ioReason) Right <$> try (createDirectoryIfMissing True (takeDirectory kept) *> renameFile (buildLog (layoutFresh layout)) kept)
            case moved of
                Right () -> pure (Left (Failed failure (Just kept)))
                Left why -> do
                    report (LogNotKept kept why)
                    pure (Left (Failed failure (Just (buildLog (layoutFresh layout)))))
        | otherwise = pure (Left (Failed failure Nothing))
    -- Only a log that is there is one to remove. A folder there is a
    -- person's or a script's, so it stays.
    removeOldLog = do
        there <- doesFileExist kept
        taken <- doesDirectoryExist kept
        when taken (report (LogPathTaken kept))
        when there (try (removePathForcibly kept) >>= either (report . OldLogNotRemoved kept . ioReason) pure)

-- | Run the action that writes the folder, or say why it could not.
writing :: FilePath -> IO a -> IO (Either BuildFailure a)
writing folder action = either (Left . CannotWrite folder . ioReason) Right <$> try action

{- | Run the process until it exits, and give its exit code, or kill it
once it runs past this many seconds, wait for it, and give nothing.
-}
runWithin :: Double -> ProcessConfig () () () -> IO (Maybe ExitCode)
runWithin limit config = withProcessTerm config $ \process -> do
    ended <- timeout (round (limit * 1_000_000)) (waitExitCode process)
    case ended of
        Just code -> pure (Just code)
        Nothing -> do
            getPid process >>= traverse_ (signalProcess sigKILL)
            Nothing <$ waitExitCode process

{- | The text of the check's report at the path, or why it could not be
read.
-}
readReport :: FilePath -> IO (Either String String)
readReport path = either (Left . ioReason) (Right . T.unpack . TE.decodeUtf8Lenient) <$> try (BS.readFile path)

{- | Remove the file at the path, if it is there. A file that cannot go
stays: the next build empties its folder.
-}
removeQuietly :: FilePath -> IO ()
removeQuietly path = either (\(_ :: IOException) -> ()) id <$> try (removeFile path)

-- | Why an IO action failed, in a person's words.
ioReason :: IOException -> String
ioReason err
    | isPermissionError err = "permission denied"
    | otherwise = ioeGetErrorString err

{- | Empty the fresh build folder, making it if it is missing. A slot that
a stopped run left in @old@ goes back first.
-}
freshFolder :: Layout -> IO ()
freshFolder layout = do
    hasSlot <- doesDirectoryExist (layoutSlot layout)
    stranded <- doesDirectoryExist (oldSlot layout)
    when (stranded && not hasSlot) (renameDirectory (oldSlot layout) (layoutSlot layout))
    removePathForcibly (layoutFresh layout)
    createDirectoryIfMissing True (layoutFresh layout)

{- | Move the fresh build into the slot, and give the WM binary's new
path. The slot's old build goes. A run that stopped between the two
moves left the old build in @old@ and no slot: 'freshFolder' puts it
back before the next build.
-}
replaceSlot :: Layout -> IO FilePath
replaceSlot layout = do
    removePathForcibly (oldSlot layout)
    hadSlot <- doesDirectoryExist slot
    when hadSlot (renameDirectory slot (oldSlot layout))
    renameDirectory (layoutFresh layout) slot
        `onException` when hadSlot (renameDirectory (oldSlot layout) slot)
    when hadSlot (removePathForcibly (oldSlot layout))
    pure (slotBinary slot)
  where
    slot = layoutSlot layout

-- | Where the slot's old build waits while a new one moves in.
oldSlot :: Layout -> FilePath
oldSlot layout = takeDirectory (layoutSlot layout) </> "old"
