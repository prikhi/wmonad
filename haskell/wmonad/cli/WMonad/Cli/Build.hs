{- | How the front door builds a config into the WM binary (ADR 0035):
the route the config folder picks, the commands each route runs, where
the build goes, and what the build tells the person who started it.
Nothing here does IO. "WMonad.Cli.Build.Run" gathers the facts and
carries the plan out.
-}
module WMonad.Cli.Build (
    -- * The config folder
    Folder (..),
    BuildScript (..),
    NoConfig (..),
    Route (..),
    choose,

    -- * Where builds go
    Layout (..),
    layoutFor,
    slotBinary,
    buildLog,
    checkReport,

    -- * Steps
    Step (..),
    Tool (..),
    toolName,
    steps,
    stepLine,

    -- * What the build reports
    Severity (..),
    Message (..),
    BuildEvent (..),
    BuildFailure (..),
    CheckFailure (..),
    judgeCheck,
    checkTimeLimit,
    checkIsSlow,
    Failed (..),
    NotKept (..),
    keepsLog,
    failureWord,
    describeEvent,
    describeFailure,
    describeCheckErrors,
    framedOutput,
    shortPath,
) where

import Data.Kind (Type)
import Data.List (isPrefixOf)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Text qualified as Text
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (takeDirectory, (</>))
import WMonad.Protocol.Generated.Log (LogLocation (LogLocation))
import WMonad.Runtime.Check (readCheckReport, unreadableMessage)
import WMonad.Runtime.Diagnostic (Diagnostic (diagnosticCode, diagnosticLocation, diagnosticNext, diagnosticWhat), renderCode, spanText)

-- | Whether the config folder has a @build@ script, and if it may run.
type BuildScript :: Type
data BuildScript
    = -- | The folder has no @build@.
      NoBuildScript
    | -- | The folder has a @build@ that is not executable.
      BuildScriptNotExecutable
    | -- | The folder has an executable @build@.
      BuildScriptExecutable
    deriving stock (Eq, Show)

-- | What the config folder holds, as far as the choice of a route goes.
type Folder :: Type
data Folder = Folder
    { folderBuildScript :: BuildScript
    -- ^ The @build@ script, if any.
    , folderHasStackYaml :: Bool
    -- ^ Whether the folder has a @stack.yaml@.
    , folderHasConfig :: Bool
    -- ^ Whether the folder has a @wmonad.hs@.
    }
    deriving stock (Eq, Show)

-- | The folder has nothing the front door can build.
type NoConfig :: Type
data NoConfig = NoConfig
    deriving stock (Eq, Show)

-- | How a config is built.
type Route :: Type
data Route
    = -- | The folder's own @build@ script.
      ScriptRoute
    | -- | @stack build@, then @stack ghc@ on @wmonad.hs@.
      StackRoute
    | -- | Plain @ghc@ on @wmonad.hs@.
      GhcRoute
    deriving stock (Eq, Show)

{- | The route for the folder: an executable @build@, else a @stack.yaml@,
else plain @ghc@. The last two need a @wmonad.hs@.
-}
choose :: Folder -> Either NoConfig Route
choose folder
    | folderBuildScript folder == BuildScriptExecutable = Right ScriptRoute
    | not (folderHasConfig folder) = Left NoConfig
    | folderHasStackYaml folder = Right StackRoute
    | otherwise = Right GhcRoute

-- | The folders a build uses.
type Layout :: Type
data Layout = Layout
    { layoutConfig :: FilePath
    -- ^ The config folder, where every step runs.
    , layoutFresh :: FilePath
    {- ^ The folder a build writes to. It replaces the slot only when the
    build succeeds.
    -}
    , layoutSlot :: FilePath
    {- ^ The one generation slot, @generations/1@, that holds the WM the
    compositor starts.
    -}
    , layoutFailedLog :: FilePath
    {- ^ The build log of the last build whose step failed or whose steps
    left no WM binary. It is @logs\/build-error.log@ in the state folder,
    beside the session logs. The next build that succeeds removes it.
    -}
    , layoutFailedReport :: FilePath
    {- ^ The report of the last check at the session's start that found
    errors in the config, for the compositor to read: @logs\/check-report@
    in the state folder, as the WM's check writes one.
    -}
    }
    deriving stock (Eq, Show)

-- | The folders for a config folder and wmonad's state folder.
layoutFor :: FilePath -> FilePath -> Layout
layoutFor config state =
    Layout
        { layoutConfig = config
        , layoutFresh = state </> "generations" </> "new"
        , layoutSlot = state </> "generations" </> "1"
        , layoutFailedLog = state </> "logs" </> "build-error.log"
        , layoutFailedReport = state </> "logs" </> "check-report"
        }

-- | The WM binary inside a slot or a fresh build folder.
slotBinary :: FilePath -> FilePath
slotBinary folder = folder </> "wmonad"

-- | The build's log inside a slot or a fresh build folder.
buildLog :: FilePath -> FilePath
buildLog folder = folder </> "build.log"

{- | Where the new WM's check writes its report, in the folder a build
writes to. The build reads it, then removes it.
-}
checkReport :: FilePath -> FilePath
checkReport folder = folder </> "check-report"

-- | A program that a build step runs.
type Tool :: Type
data Tool
    = -- | The config folder's @build@ script.
      BuildScriptTool
    | -- | @stack@, found on @PATH@.
      StackTool
    | -- | @ghc@, found on @PATH@.
      GhcTool
    deriving stock (Eq, Show)

-- | The name a person knows the tool by.
toolName :: Tool -> String
toolName = \case
    BuildScriptTool -> "build"
    StackTool -> "stack"
    GhcTool -> "ghc"

-- | One command of a build, run in the config folder.
type Step :: Type
data Step = Step
    { stepTool :: Tool
    -- ^ The program.
    , stepArgs :: [String]
    -- ^ Its arguments.
    }
    deriving stock (Eq, Show)

{- | The commands of a route that builds into the fresh folder. Every
step that the front door writes itself links the threaded runtime, so
the WM ends while config code runs, and keeps GHC's yield points in
loops that do not allocate (@-fno-omit-yields@), so the step guard's
time budget can stop such a loop. A build script's own flags are its
own.
-}
steps :: Route -> Layout -> NonEmpty Step
steps route layout = case route of
    ScriptRoute -> Step BuildScriptTool [slotBinary fresh] :| []
    StackRoute ->
        Step StackTool ["build", "--stack-yaml", "stack.yaml"]
            :| [Step StackTool (["ghc", "--stack-yaml", "stack.yaml", "--"] <> ghcFlags)]
    GhcRoute -> Step GhcTool ghcFlags :| []
  where
    fresh = layoutFresh layout
    ghcFlags =
        ["--make", "wmonad.hs", "-threaded", "-fno-omit-yields", "-outputdir", fresh </> "build", "-o", slotBinary fresh]

-- | The step as a person would type it.
stepLine :: Step -> String
stepLine step = unwords (toolLine (stepTool step) : stepArgs step)
  where
    toolLine = \case
        BuildScriptTool -> "./build"
        tool -> toolName tool

-- | How much a message matters.
type Severity :: Type
data Severity
    = -- | Something failed.
      Failure
    | -- | Something is wrong, and the front door goes on.
      Warning
    | -- | What happens now.
      Notice
    | -- | Something finished well.
      Success
    deriving stock (Eq, Show)

-- | A message for the person who runs @wmonad@.
type Message :: Type
data Message = Message
    { messageSeverity :: Severity
    -- ^ How much it matters.
    , messageText :: String
    -- ^ What it says, without the program's name.
    }
    deriving stock (Eq, Show)

-- | What the build does, as it does it.
type BuildEvent :: Type
data BuildEvent
    = -- | The folder's @build@ is not executable, so another route builds.
      ScriptSkipped
    | -- | The build starts on this route.
      Building Route
    | -- | A step starts.
      StepStarted Step
    | -- | A step succeeded after this many seconds.
      StepSucceeded Step Double
    | -- | The new WM binary, at this path, starts to check its config's values.
      CheckStarted FilePath
    | -- | The new WM's check found no error, after this many seconds.
      CheckSucceeded FilePath Double
    | {- | The new WM's check ended, and the config fails it, after this
      many seconds.
      -}
      CheckFailedAfter FilePath Double
    | {- | The new WM's check ran this many seconds, more than half of its
      time limit, the last number ('checkIsSlow').
      -}
      CheckSlow FilePath Double Double
    | -- | The build failed, and the last good WM in the slot starts.
      StartingLastGood
    | -- | There is no config to build, and the stock WM starts.
      StartingStockWm
    | {- | A failed build's log could not move to this path, for this
      reason, so it stays in the fresh folder.
      -}
      LogNotKept FilePath NotKept
    | {- | A build that succeeded could not remove the log that an earlier
      failed build kept at this path, for this reason.
      -}
      OldLogNotRemoved FilePath String
    | {- | A build that succeeded left a folder at the kept log's path, this
      one, since a person or a script made it.
      -}
      LogPathTaken FilePath
    deriving stock (Eq, Show)

-- | Why a failed build's log could not move to the kept log's path.
type NotKept :: Type
data NotKept
    = -- | A file is where the kept log's folder goes.
      LogsFolderIsFile
    | -- | A folder is at the kept log's path.
      LogPathIsFolder
    | -- | Moving it failed, for this reason.
      MoveFailed String
    deriving stock (Eq, Show)

-- | Why a build made no WM.
type BuildFailure :: Type
data BuildFailure
    = -- | The folder has no executable @build@ and no @wmonad.hs@.
      MissingConfig
    | -- | The route's tool is not on @PATH@.
      MissingTool Route Tool
    | -- | A step exited with this code after this many seconds.
      StepFailed Step Int Double
    | -- | Every step succeeded, but no WM binary is where it should be.
      NoBinary Route
    | -- | The build could not write this folder, for this reason.
      CannotWrite FilePath String
    | {- | The new WM binary, at this path, failed its check of the config's
      values with @--check@, so it does not replace the WM that built
      before.
      -}
      CheckFailed FilePath CheckFailure
    deriving stock (Eq, Show)

-- | How the new WM's check of its config's values failed.
type CheckFailure :: Type
data CheckFailure
    = {- | The config fails to load, and the check reports each error, in
      its order.
      -}
      CheckFound (NonEmpty Diagnostic)
    | {- | The check exited 0 or 1, as a check that ends does, but a line
      of its report cannot be read, for this reason.
      -}
      CheckUnreadable String
    | {- | The check ended without a report: it exited with this code, or
      was killed by the signal of its negative, for this reason.
      -}
      CheckGaveNoReport Int String
    | {- | The check did not finish within this many seconds, so the build
      stopped it.
      -}
      CheckTimedOut Double
    deriving stock (Eq, Show)

{- | How long the new WM's check may run, in seconds, before the build
stops it: a config value that never ends, or a main that waits before
it calls wmonad, would hang the rebuild and the session's start. It is
fixed, not a config value: at the session's start no config has loaded
yet, and on mod+q the config under check would set its own guard.
-}
checkTimeLimit :: Double
checkTimeLimit = 10

{- | Whether a check that ran this many seconds, the second number, took
more than half of its time limit, the first.
-}
checkIsSlow :: Double -> Double -> Bool
checkIsSlow limit seconds = seconds > limit / 2

{- | How the new WM's check went, from its exit code and its report's
text, or why the report could not be read: nothing for a config that
loads, which exits 0 with an empty report, and the failure otherwise. A
check that exits 0 or 1 reports each error, and a line of its report
that cannot be read is a report that does not read. A report that lists
errors fails the check, whatever its exit code. A check that exits 0 or
1 with no report, one that exits 1 and reports no error, and any other
exit are checks that gave no report.
-}
judgeCheck :: ExitCode -> Either String String -> Maybe CheckFailure
judgeCheck code report = case code of
    ExitSuccess -> case readCheckReport <$> report of
        Right (Right []) -> Nothing
        _ -> Just (reported 0)
    ExitFailure 1 -> Just (reported 1)
    ExitFailure n
        | n < 0 -> Just (CheckGaveNoReport n ("it was killed by signal " <> show (negate n)))
        | otherwise -> Just (CheckGaveNoReport n ("it exited with code " <> show n))
  where
    reported :: Int -> CheckFailure
    reported exitCode = case readCheckReport <$> report of
        Right (Right found) -> maybe (CheckGaveNoReport exitCode "it reported no error") CheckFound (NonEmpty.nonEmpty found)
        Right (Left unreadable) -> CheckUnreadable (unreadableMessage unreadable)
        Left why -> CheckGaveNoReport exitCode ("its report could not be read: " <> why)

-- | A build that made no WM: why, and where its build log is.
type Failed :: Type
data Failed = Failed
    { failedWhy :: BuildFailure
    -- ^ Why it made no WM.
    , failedLog :: Maybe FilePath
    {- ^ Its build log, when its step failed or its steps left no WM
    binary. It is the layout's 'layoutFailedLog', or the fresh folder's log
    when it could not move there.
    -}
    }
    deriving stock (Eq, Show)

{- | Whether a failure keeps its build log at the layout's
'layoutFailedLog': a step that failed, or steps that left no WM binary.
Their log holds the output that says why.
-}
keepsLog :: BuildFailure -> Bool
keepsLog = \case
    StepFailed{} -> True
    NoBinary{} -> True
    CheckFailed{} -> True
    _ -> False

{- | The word that names the kind of a failure in the result of
@wmonad build --json@, such as @step-failed@. Each kind has a code of its
own in the compositor's diagnostic.
-}
failureWord :: BuildFailure -> String
failureWord = \case
    MissingConfig -> "missing-config"
    MissingTool{} -> "tool-missing"
    StepFailed{} -> "step-failed"
    NoBinary{} -> "left-no-wm"
    CannotWrite{} -> "cannot-write"
    CheckFailed _ failure -> case failure of
        CheckFound{} -> "check-found-errors"
        CheckUnreadable{} -> "check-unreadable"
        CheckGaveNoReport{} -> "check-gave-no-report"
        CheckTimedOut{} -> "check-timed-out"

{- | The message for an event. Paths under the home folder, the first
argument, show as @~@.
-}
describeEvent :: FilePath -> Layout -> BuildEvent -> Message
describeEvent home layout = \case
    ScriptSkipped ->
        Message
            Warning
            ( "not running "
                <> short (layoutConfig layout </> "build")
                <> ", because it is not executable. To build with it, run: chmod u+x "
                <> short (layoutConfig layout </> "build")
            )
    Building route ->
        Message Notice ("building " <> short (layoutConfig layout) <> " " <> routeWords route)
    StepStarted step -> Message Notice ("running " <> stepLine step)
    StepSucceeded step seconds ->
        Message Success (stepLine step <> ": done in " <> duration seconds)
    CheckStarted binary -> Message Notice ("checking the config's values: " <> checkLine binary)
    CheckSucceeded binary seconds -> Message Success (checkLine binary <> ": done in " <> duration seconds)
    CheckFailedAfter binary seconds -> Message Notice (checkLine binary <> ": ended in " <> duration seconds)
    CheckSlow binary seconds limit ->
        Message
            Warning
            ( checkLine binary
                <> ": took "
                <> duration seconds
                <> ", more than half of its "
                <> duration limit
                <> " time limit, past which the build fails. Look for a config value that is slow to compute."
            )
    StartingLastGood ->
        Message
            Warning
            ( "starting the last WM that built, "
                <> short (slotBinary (layoutSlot layout))
                <> ". Fix the problem above and run wmonad again to use your changes."
            )
    StartingStockWm ->
        Message
            Notice
            ( short (layoutConfig layout)
                <> " has no wmonad.hs and no executable build script, so wmonad is starting the stock WM."
                <> " To use your own, write a wmonad.hs there, such as: import WMonad (defaultConfig, wmonad) and main = wmonad defaultConfig"
            )
    LogNotKept kept why ->
        Message
            Warning
            ( "could not keep the build log at "
                <> short kept
                <> notKeptWhy (takeDirectory kept) why
                <> " This build's log stays in "
                <> short (buildLog (layoutFresh layout))
                <> " until the next build."
            )
    LogPathTaken kept ->
        Message
            Warning
            ( "left "
                <> short kept
                <> " as it is: "
                <> short kept
                <> " is a folder, not the log of a build that failed. "
                <> moveFolder
            )
    OldLogNotRemoved kept reason ->
        Message
            Warning
            ( "could not remove "
                <> short kept
                <> ", the log of an earlier build that failed: "
                <> reason
                <> ". Remove it by hand."
            )
  where
    short = shortPath home
    moveFolder = "Move that folder away, and a build whose step fails, or whose steps leave no WM binary, keeps its log there."
    notKeptWhy folder = \case
        LogPathIsFolder ->
            ", because it is a folder, not a log. " <> moveFolder
        LogsFolderIsFile ->
            ", because " <> short folder <> " is a file, not a folder. Move that file away, and a build whose step fails, or whose steps leave no WM binary, keeps its log there."
        MoveFailed reason ->
            ": " <> reason <> ". Check that you can write " <> short folder <> " and that the disk has room."
    routeWords = \case
        ScriptRoute -> "with its build script"
        StackRoute -> "with stack, because it has a stack.yaml"
        GhcRoute -> "with ghc, because it has no build script and no stack.yaml"

{- | The message for a failed build: what failed, where, and what to do
next. Paths under the home folder, the first argument, show as @~@. For
a check that found errors in the config, it says how many, and
'describeCheckErrors' gives each.
-}
describeFailure :: FilePath -> Layout -> Failed -> Message
describeFailure home layout Failed{failedWhy, failedLog} =
    Message Failure $ case failedWhy of
        MissingConfig ->
            "no config to build: "
                <> short config
                <> " has no wmonad.hs and no executable build script."
                <> " Write a wmonad.hs there, such as: import WMonad (defaultConfig, wmonad) and main = wmonad defaultConfig"
        MissingTool route tool ->
            "cannot build "
                <> short config
                <> ": "
                <> toolName tool
                <> " is not on PATH. "
                <> missingWhy route
        StepFailed step code seconds ->
            stepLine step
                <> ": failed with exit code "
                <> show code
                <> " after "
                <> duration seconds
                <> "."
                <> outputIn
        CannotWrite folder reason ->
            "cannot write "
                <> short folder
                <> ": "
                <> reason
                <> ". Check that you can write there and that the disk has room."
        NoBinary route ->
            "the build succeeded but left no WM at "
                <> short (slotBinary (layoutFresh layout))
                <> ". "
                <> noBinaryWhy route
                <> outputIn
        CheckFailed binary (CheckFound found) ->
            checkLine (short binary)
                <> ": the config fails to load, with "
                <> errorsWord (length found)
                <> ", so the WM that built before stays."
                <> outputIn
        CheckFailed binary (CheckUnreadable why) ->
            checkLine (short binary)
                <> ": the new WM's check of its config wrote a report that wmonad cannot read, because "
                <> why
                <> ", so the WM that built before stays."
                <> outputIn
        CheckFailed binary (CheckTimedOut limit) ->
            checkLine (short binary)
                <> ": the new WM's check of its config did not finish within "
                <> duration limit
                <> ", so wmonad stopped it, and the WM that built before stays."
                <> " Look for a config value that never ends, such as a list without end, or a main that waits before it calls wmonad."
                <> outputIn
        CheckFailed binary (CheckGaveNoReport _ why) ->
            checkLine (short binary)
                <> ": the new WM's check of its config ended without a report, because "
                <> why
                <> ", so the WM that built before stays."
                <> outputIn
  where
    outputIn = maybe "" (\logPath -> " Its output is in " <> short logPath <> ".") failedLog
    config = layoutConfig layout
    short = shortPath home
    missingWhy = \case
        StackRoute ->
            "The folder has a stack.yaml, so wmonad builds with stack."
                <> " Install stack, or remove stack.yaml to build with plain ghc."
        _ ->
            "With no build script and no stack.yaml, wmonad builds wmonad.hs with plain ghc."
                <> " Install GHC, or add a stack.yaml or a build script."
    noBinaryWhy = \case
        ScriptRoute -> "The build script must leave the WM binary at the path it gets as its argument."
        _ -> "Report this as a bug, with its build log."

{- | The frame around the build log at the path, which holds each tool's
output in its own words: the line before it, which names the log, and
the line after it.
-}
framedOutput :: FilePath -> FilePath -> (String, String)
framedOutput home logPath =
    ( "--- build log, " <> shortPath home logPath <> " ---"
    , "--- end of the build log ---"
    )

{- | A message for each error of the config that a failed check found,
in its order: its code, its place in the config, what is wrong and what
to do next. A failure of another kind has none.
-}
describeCheckErrors :: Failed -> [Message]
describeCheckErrors Failed{failedWhy} = case failedWhy of
    CheckFailed _ (CheckFound found) -> map (Message Failure . diagnosticWords) (NonEmpty.toList found)
    _ -> []

-- | The check of the WM binary at the path, as a person would type it.
checkLine :: FilePath -> String
checkLine binary = binary <> " --check"

-- | A count of errors in words, such as @1 error@ or @3 errors@.
errorsWord :: Int -> String
errorsWord = \case
    1 -> "1 error"
    n -> show n <> " errors"

{- | A diagnostic of the check as one sentence group: its code, its place
in the config, what is wrong and what to do next.
-}
diagnosticWords :: Diagnostic -> String
diagnosticWords diagnostic =
    Text.unpack (renderCode (diagnosticCode diagnostic))
        <> maybe "" (\(LogLocation file line) -> " at " <> Text.unpack file <> ":" <> show line) (diagnosticLocation diagnostic)
        <> ": "
        <> Text.unpack (diagnosticWhat diagnostic)
        <> " "
        <> Text.unpack (diagnosticNext diagnostic)

-- | A path, with the home folder as @~@.
shortPath :: FilePath -> FilePath -> FilePath
shortPath home path
    | not (null home), (home <> "/") `isPrefixOf` path = "~" <> drop (length home) path
    | path == home, not (null home) = "~"
    | otherwise = path

{- | Seconds as a time span that @wmonad log --since@ takes, to the
millisecond, such as @2s300ms@.
-}
duration :: Double -> String
duration seconds = Text.unpack (spanText (round (seconds * 1000)))
