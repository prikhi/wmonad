{- | The front door's build, carried out: read the config folder, run the
route's steps with their output in the build log, and move a build that
made a WM into the generation slot (ADR 0035). "WMonad.Cli.Build" holds
the decisions.
-}
module WMonad.Cli.Build.Run (
    Environment (..),
    readEnvironment,
    layoutOf,
    searchPath,
    inspect,
    build,
) where

import Control.Exception (IOException, try)
import Control.Monad (when)
import Data.Foldable (foldlM)
import Data.Kind (Type)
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
    removePathForcibly,
    renameDirectory,
 )
import System.Environment (getEnvironment)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (splitSearchPath, takeDirectory, (</>))
import System.IO (IOMode (AppendMode), withFile)
import System.Process.Typed (
    nullStream,
    proc,
    runProcess,
    setEnv,
    setStderr,
    setStdin,
    setStdout,
    setWorkingDir,
    useHandleOpen,
 )
import WMonad.Cli.Build (
    BuildEvent (Building, ScriptSkipped, StepSucceeded),
    BuildFailure (MissingConfig, MissingTool, NoBinary, StepFailed),
    BuildScript (BuildScriptExecutable, BuildScriptNotExecutable, NoBuildScript),
    Folder (Folder, folderBuildScript),
    Layout (layoutConfig, layoutFresh, layoutSlot),
    NoConfig (NoConfig),
    Step (stepArgs, stepTool),
    Tool (BuildScriptTool),
    buildLog,
    choose,
    layoutFor,
    slotBinary,
    stepLine,
    steps,
    toolName,
 )

-- | What the build reads from the world it runs in.
type Environment :: Type
data Environment = Environment
    { envHome :: FilePath
    -- ^ The home folder, which messages show as @~@.
    , envConfig :: FilePath
    -- ^ The config folder, @$XDG_CONFIG_HOME/wmonad@.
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
readEnvironment =
    Environment
        <$> getHomeDirectory
        <*> getXdgDirectory XdgConfig "wmonad"
        <*> getXdgDirectory XdgState "wmonad"
        <*> getEnvironment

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
the slot, or why the build made none. A failed build leaves the slot as
it was.
-}
build :: Environment -> (BuildEvent -> IO ()) -> IO (Either BuildFailure FilePath)
build env report = do
    folder <- inspect (layoutConfig layout)
    when (folderBuildScript folder == BuildScriptNotExecutable) (report ScriptSkipped)
    case choose folder of
        Left NoConfig -> pure (Left MissingConfig)
        Right route -> do
            report (Building route)
            removePathForcibly (layoutFresh layout)
            createDirectoryIfMissing True (layoutFresh layout)
            ran <- foldlM (runStep route) (Right ()) (steps route layout)
            either (pure . Left) (const (finish route)) ran
  where
    layout = layoutOf env
    runStep route ran step = case ran of
        Left failure -> pure (Left failure)
        Right () -> do
            found <- findTool (stepTool step)
            case found of
                Nothing -> pure (Left (MissingTool route (stepTool step)))
                Just program -> do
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
        appendFile (buildLog (layoutFresh layout)) ("$ " <> stepLine step <> "\n")
        result <- withFile (buildLog (layoutFresh layout)) AppendMode (try . runProcess . stepProcess program step)
        case result of
            Right code -> pure code
            -- The program could not start: its reason goes in the log.
            Left (err :: IOException) -> ExitFailure 127 <$ appendFile (buildLog (layoutFresh layout)) (show err <> "\n")
    stepProcess program step output =
        setWorkingDir (layoutConfig layout)
            . setEnv (envVariables env)
            . setStdin nullStream
            . setStdout (useHandleOpen output)
            . setStderr (useHandleOpen output)
            $ proc program (stepArgs step)
    finish route = do
        made <- doesFileExist (slotBinary (layoutFresh layout))
        if made then Right <$> replaceSlot layout else pure (Left (NoBinary route))

{- | Move the fresh build into the slot, and give the WM binary's new
path. The slot's old build goes.
-}
replaceSlot :: Layout -> IO FilePath
replaceSlot layout = do
    let slot = layoutSlot layout
        old = takeDirectory slot </> "old"
    removePathForcibly old
    hadSlot <- doesDirectoryExist slot
    when hadSlot (renameDirectory slot old)
    renameDirectory (layoutFresh layout) slot
    when hadSlot (removePathForcibly old)
    pure (slotBinary slot)
