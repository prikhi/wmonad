{- | The front door's build (ADR 0035): the route a config folder picks,
the steps it runs, the build into the generation slot with fake tools on
@PATH@, and @wmonad --nested@ up to the moment it becomes the compositor.
-}
module FrontDoorTest (tests, standIns) where

import Control.Concurrent.STM (atomically, modifyTVar', newTVarIO, readTVarIO)
import Control.Exception (IOException, finally)
import Data.Aeson qualified as Aeson
import Data.Aeson.Key qualified as Key
import Data.Aeson.KeyMap qualified as KeyMap
import Data.ByteString qualified as BS
import Data.ByteString.Lazy qualified as BL
import Data.ByteString.Lazy.Char8 qualified as BLC
import Data.Char (chr, ord)
import Data.Foldable (for_)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.String (fromString)
import Data.Text qualified as T
import Data.Text.Encoding qualified as TE
import Data.Word (Word8)
import GHC.Stack (HasCallStack, SrcLoc (SrcLoc), fromCallSiteList)
import System.Directory (createDirectoryIfMissing, createFileLink, doesDirectoryExist, doesFileExist, findExecutable, getPermissions, removeFile, setOwnerWritable, setPermissions)
import System.Environment (getExecutablePath, lookupEnv, setEnv, unsetEnv, withArgs)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (takeDirectory, (</>))
import System.IO (hGetLine)
import System.IO.Temp (withSystemTempDirectory)
import System.Posix.Files (createNamedPipe)
import System.Posix.IO (OpenMode (WriteOnly), closeFd, defaultFileFlags, fdWrite, openFd)
import System.Posix.Signals (nullSignal, signalProcess)
import System.Posix.Types (CPid)
import System.Process.Typed (createPipe, getStdout, readProcessStdout, setStdout, setWorkingDir, waitExitCode, withProcessTerm)
import Test.Assert (assertAll, assertContains, assertJust, assertLeft, assertLeft_, assertLength, assertMatch, assertMatch_, assertNotContains, assertNothing, assertOne, assertPredicate, assertRight, assertRight_, assertThrows, matching, satisfying)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import Text.Read (readMaybe)
import WMonad.Cli (Backend (Nested), Command (Start), parseCommand, stockWmRole)
import WMonad.Cli.Build
import WMonad.Cli.Build.Run (Environment (..), buildWithin, configDirVariable, layoutOf)
import WMonad.Cli.Main qualified as Cli
import WMonad.Cli.Start (asciiLine, buildResult, compositorName, messageObject, start)
import WMonad.Core (Config (configKeys, configStepBudget), defaultConfig)
import WMonad.Core.Budget (stepBudget)
import WMonad.Core.ConfigCode (configCode)
import WMonad.Core.Key (KeyError (KeyError), KeyProblem (NotOneKey, UnknownName), modKey, (#))
import WMonad.Core.Keymap (Binding (Binding, bindingAction, bindingDescription, bindingGroup, bindingKey), bind)
import WMonad.Core.Keysyms (xK_x)
import WMonad.Core.Log (Location (Location))
import WMonad.Protocol.Wire (toBytes)
import WMonad.Runtime.Check (reportLine)
import WMonad.Runtime.Diagnostic (Diagnostic, keyNotAKey)
import WMonad.Runtime.Hello (helloBytes)
import WMonad.Runtime.Hex (hex)
import WMonad.Runtime.Run (runWm)
import WMonad.Test (valid)
import WMonad.Test.Console (sayLine)
import WMonad.Test.Deadline (withinDeadline)
import WMonad.Test.FakeTool (Call (Call, callArgs, callFolder), fakeToolCalls, writeExecutable, writeFakeTool, writesFakeAfterFlag, writesFakeToFirstArgument)
import WMonad.Test.Golden (typedGoldenIO)
import WMonad.Test.Socket (recvExactly)
import WMonad.Test.StandIn (roleProcess, runRole, withStandIn)

tests :: TestTree
tests =
    testGroup
        "FrontDoor"
        [ testCase "wmonad --nested asks for a nested start" parses
        , testCase "a build script wins, then stack.yaml, then ghc" routes
        , testCase "a folder with nothing to build has no route" noRoute
        , testCase "each route's steps build into the fresh folder with -threaded and -fno-omit-yields, and a build script gets no flags" routeSteps
        , testCase "paths under the home folder show as ~" homePaths
        , testCase "each kind of failure has a word of its own, and only a failed step or steps that leave no WM binary keep a log" failureWords
        , testCase "a failed step's message gives its time as wmonad log --since takes one, and names the kept log" failedStepMessage
        , testCase "a failed check's message gives each diagnostic, and says why a check gave no report" failedCheckMessage
        , -- These run fake tools as child processes.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "build"
                [ testCase "ghc builds wmonad.hs into slot 1, with its log" ghcBuild
                , testCase "stack builds, then compiles with stack ghc" stackBuild
                , testCase "a build script gets the output path" scriptBuild
                , testCase "a build script that is not executable is skipped with a warning" scriptSkipped
                , testCase "a missing tool is refused by name" missingTool
                , testCase "a failed step keeps the slot and logs the tool's output" failedStep
                , testCase "a tool that cannot start fails its step, and its log says why in words" toolCannotStart
                , testCase "a failed build's log stays at its fixed path through a build that runs no tool, until a build succeeds" keptLog
                , testCase "a failed build whose log cannot be kept keeps its own failure, with its log in the fresh folder" logNotKept
                , testCase "a good build whose old kept log cannot be removed still gives its WM" oldLogNotRemoved
                , testCase "a good build with no earlier kept log warns of none, even where the logs folder is a file" noOldLog
                , testCase "a folder where the kept log goes is left, and both builds say what to do" folderAtLogPath
                , testCase "a build that leaves no binary is refused" noBinary
                , testCase "a folder with nothing to build is refused" missingConfig
                , testCase "a new build replaces the slot's old one" replaces
                , testCase "a state folder that cannot be written is refused" cannotWrite
                , testCase "a slot that a stopped run left behind comes back" strandedSlot
                , testCase "stack missing is refused with the stack route's advice" missingStack
                , testCase "a new WM whose config fails its check keeps the old WM, with each diagnostic and the check's stderr kept" checkFinds
                , testCase "a new WM whose check crashes keeps the old WM" checkCrashes
                , testCase "a new WM killed during its check keeps the old WM" checkKilled
                , testCase "a new WM that cannot start its check keeps the old WM, and its log says why in words" checkCannotStart
                , testCase "a new WM whose check report cannot be read keeps the old WM" checkUnreadable
                , testCase "a new WM that reports no error but exits 1 keeps the old WM" checkReportsNothing
                , testCase "a new WM whose check exits 0 but writes no report keeps the old WM" checkPassesWithoutReport
                , testCase "a new WM whose check exits 0 but lists errors keeps the old WM, with each error" checkPassesListingErrors
                , testCase "a config that prints before its check still reports each error" checkAfterPrinting
                , testCase "a new WM whose check never ends is stopped at its time limit, and the old WM stays" checkNeverEnds
                ]
        , localOption (mkTimeout 10_000_000) $
            testGroup
                "start"
                [ testCase "wmonad --nested becomes the compositor with the built WM" startsBuilt
                , testCase "bare wmonad under X11 starts nested" (bareStartsNested "BARE_DISPLAY" ":7")
                , testCase "bare wmonad under Wayland starts nested" (bareStartsNested "BARE_WAYLAND_DISPLAY" "wayland-7")
                , testCase "bare wmonad on a bare terminal exits 1 before any build" bareRefusesTerminal
                , testCase "a failed build starts the last WM that built" startsLastGood
                , testCase "a failed build from a home past ASCII starts the last WM, with its log uncorrupted" startsLastGoodUtf8Home
                , testCase "a failed build from a home past ASCII starts the last WM under the C locale, with its log uncorrupted" startsLastGoodCLocale
                , testCase "a result under the C locale names its log, message and WM paths as written, as ASCII" buildResultUnderCLocale
                , testCase "an ASCII line escapes a character past the BMP as a surrogate pair" asciiLineEscapesAstral
                , testCase "a missing config starts the stock WM, with no build" startsStock
                , testCase "wmonad stock-wm runs the stock WM, which says its hello" runsStock
                , testCase "a failed build with no WM before exits 1" exitsWithoutWm
                , testCase "a log that is not ASCII shows under the C locale" showsUtf8Log
                , testCase "a missing compositor exits 1 before any build" exitsWithoutCompositor
                , testCase "wmonad build --json reports each step, then the WM that built" buildJsonBuilt
                , testCase "wmonad build --json reports a failed build with its log, and exits 1" buildJsonFailed
                , testCase "wmonad build --json reports a failed check with each diagnostic, and exits 1" buildJsonCheckFailed
                , testCase "wmonad build --json reports a check that exits 0 with no report as one that gave none" buildJsonCheckWithoutReport
                , testCase "wmonad build --json keeps a report line too long for the compositor out of its result" buildJsonLongUnreadableLine
                , buildJsonHundredErrors
                , testCase "a failed check at the session's start starts the last WM that built" startsLastGoodAfterCheck
                , testCase "a check at the session's start that finds a hundred errors hands the compositor each" startHandsOverEachCheckError
                , testCase "a check report that the session's start cannot write gets a warning that says why in words" startReportNotWritten
                , testCase "wmonad build --json with no config says so, names the stock WM, and exits 1" buildJsonNoConfig
                , testCase "wmonad build --json writes each step as it happens" buildJsonStreams
                , testCase "WMONAD_CONFIG_DIR names the config folder in place of XDG's" configDirNamesFolder
                , testCase "a relative WMONAD_CONFIG_DIR is taken from the starting folder" relativeConfigDir
                , testCase "an empty WMONAD_CONFIG_DIR leaves the XDG config folder" emptyConfigDir
                , testCase "wmonad log becomes the compositor's log with its flags" showsLog
                , testCase "wmonad log without a compositor exits 1" logWithoutCompositor
                ]
        ]

parses :: Assertion
parses = parseCommand ["--nested"] @?= Right (Start Nested)

-- | A folder with these parts.
folder :: BuildScript -> Bool -> Bool -> Folder
folder script stack config =
    Folder{folderBuildScript = script, folderHasStackYaml = stack, folderHasConfig = config}

routes :: Assertion
routes = do
    choose (folder BuildScriptExecutable True True) @?= Right ScriptRoute
    -- A build script needs no wmonad.hs.
    choose (folder BuildScriptExecutable False False) @?= Right ScriptRoute
    choose (folder BuildScriptNotExecutable True True) @?= Right StackRoute
    choose (folder NoBuildScript True True) @?= Right StackRoute
    choose (folder BuildScriptNotExecutable False True) @?= Right GhcRoute
    choose (folder NoBuildScript False True) @?= Right GhcRoute

noRoute :: Assertion
noRoute = do
    choose (folder NoBuildScript False False) @?= Left NoConfig
    choose (folder NoBuildScript True False) @?= Left NoConfig
    choose (folder BuildScriptNotExecutable True False) @?= Left NoConfig

-- | The folders of a build in @/s@, for a config in @/c@.
sample :: Layout
sample = layoutFor "/c" "/s"

routeSteps :: Assertion
routeSteps = do
    let ghcFlags =
            ["--make", "wmonad.hs", "-threaded", "-fno-omit-yields", "-outputdir", "/s/generations/new/build", "-o", "/s/generations/new/wmonad"]
    steps GhcRoute sample @?= Step GhcTool ghcFlags :| []
    steps StackRoute sample
        @?= Step StackTool ["build", "--stack-yaml", "stack.yaml"]
            :| [Step StackTool (["ghc", "--stack-yaml", "stack.yaml", "--"] <> ghcFlags)]
    steps ScriptRoute sample @?= Step BuildScriptTool ["/s/generations/new/wmonad"] :| []
    layoutSlot sample @?= "/s/generations/1"

homePaths :: Assertion
homePaths = do
    shortPath "/home/u" "/home/u/.config/wmonad" @?= "~/.config/wmonad"
    shortPath "/home/u" "/home/u" @?= "~"
    shortPath "/home/u" "/home/user/x" @?= "/home/user/x"
    shortPath "" "/x" @?= "/x"

{- | A scratch home with a config folder, a state folder and a folder of
fake tools, which is the whole @PATH@.
-}
type Scratch :: Type
type Scratch = (Environment, FilePath)

withScratch :: (HasCallStack) => (Scratch -> IO a) -> IO a
withScratch test = withSystemTempDirectory "wmonad-front-door" $ \home -> do
    let env =
            Environment
                { envHome = home
                , envConfig = home </> "config"
                , envState = home </> "state"
                , envVariables = [("PATH", home </> "bin")]
                }
    mapM_ (createDirectoryIfMissing True) [envConfig env, home </> "bin"]
    -- A fake build tool makes its fake WM executable with the test's own chmod.
    chmod <- assertJust "chmod on the test's PATH" =<< findExecutable "chmod"
    createFileLink chmod (home </> "bin" </> "chmod")
    test (env, home </> "bin")

-- | Write a config file into the scratch config folder.
configFile :: Environment -> FilePath -> String -> IO ()
configFile env name = writeFile (envConfig env </> name)

-- | Build, and give the result with every event reported.
buildIn :: Environment -> IO (Either Failed FilePath, [BuildEvent])
buildIn = buildInWithin checkTimeLimit

-- | 'buildIn', with the check stopped after this many seconds.
buildInWithin :: Double -> Environment -> IO (Either Failed FilePath, [BuildEvent])
buildInWithin limit env = do
    events <- newTVarIO []
    result <- buildWithin limit env (\event -> atomically (modifyTVar' events (event :)))
    (,) result . reverse <$> readTVarIO events

-- | Each event, without the seconds a step took.
withoutTimes :: [BuildEvent] -> [BuildEvent]
withoutTimes = map (\case StepSucceeded step _ -> StepSucceeded step 0; CheckSucceeded binary _ -> CheckSucceeded binary 0; CheckFailedAfter binary _ -> CheckFailedAfter binary 0; event -> event)

-- | A fake ghc that writes a WM where @-o@ says.
fakeGhc :: FilePath -> IO FilePath
fakeGhc bin = writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (fakeWm "new wm"))

{- | The body of a fake WM named @name@: a comment that names it, then an
exit with 0, so its check of its config passes, with an empty report.
-}
fakeWm :: String -> String
fakeWm name = "# " <> name <> "\nif [ \"$1\" = --check ]; then : > \"$2\"; fi\nexit 0"

-- | The WM binary at the path is the fake WM named @name@.
isWm :: (HasCallStack) => String -> FilePath -> Assertion
isWm name path = readFile path >>= assertContains "the WM binary" ("# " <> name <> "\n")

ghcBuild :: Assertion
ghcBuild = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    ghc <- fakeGhc bin
    (result, events) <- buildIn env
    let layout = layoutOf env
        slot = layoutSlot layout
    built <- assertRight "the ghc build" result
    built @?= slotBinary slot
    isWm "new wm" built
    calls <- fakeToolCalls ghc
    calls @?= map (Call (envConfig env) . stepArgs) (NonEmpty.toList (steps GhcRoute layout))
    -- The new WM checked its config in the config folder, before it moved
    -- into the slot, with a report in the fresh folder, which then went.
    fakeToolCalls built >>= (@?= [Call (envConfig env) ["--check", checkReport (layoutFresh layout)]])
    doesFileExist (checkReport slot) >>= (@?= False)
    let step = NonEmpty.head (steps GhcRoute layout)
        fresh = slotBinary (layoutFresh layout)
    -- A quick check reports its time, and no warning that it was slow.
    withoutTimes events @?= [Building GhcRoute, StepStarted step, StepSucceeded step 0, CheckStarted fresh, CheckSucceeded fresh 0]
    readFile (buildLog slot) >>= assertContains "the slot's build log" "$ ghc --make wmonad.hs -threaded -fno-omit-yields"
    doesDirectoryExist (layoutFresh layout) >>= (@?= False)

stackBuild :: Assertion
stackBuild = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    configFile env "stack.yaml" "snapshot: lts"
    stack <- writeFakeTool bin "stack" (writesFakeAfterFlag "-o" (fakeWm "stack wm"))
    ghc <- fakeGhc bin
    (result, _) <- buildIn env
    built <- assertRight "the stack build" result
    isWm "stack wm" built
    calls <- fakeToolCalls stack
    calls @?= map (Call (envConfig env) . stepArgs) (NonEmpty.toList (steps StackRoute (layoutOf env)))
    fakeToolCalls ghc >>= (@?= [])

scriptBuild :: Assertion
scriptBuild = withScratch $ \(env, bin) -> do
    configFile env "stack.yaml" "snapshot: lts"
    script <- writeFakeTool (envConfig env) "build" (writesFakeToFirstArgument (fakeWm "script wm"))
    ghc <- fakeGhc bin
    (result, events) <- buildIn env
    built <- assertRight "the script build" result
    isWm "script wm" built
    fakeToolCalls script >>= (@?= [Call (envConfig env) [slotBinary (layoutFresh (layoutOf env))]])
    fakeToolCalls ghc >>= (@?= [])
    take 1 events @?= [Building ScriptRoute]

scriptSkipped :: Assertion
scriptSkipped = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    configFile env "build" "#!/bin/sh\nexit 1\n"
    _ <- fakeGhc bin
    (result, events) <- buildIn env
    assertRight_ "the build past a script that is not executable" result
    take 2 events @?= [ScriptSkipped, Building GhcRoute]
    assertContains
        "the warning"
        "chmod u+x "
        (messageText (describeEvent (envHome env) (layoutOf env) ScriptSkipped))

missingTool :: Assertion
missingTool = withScratch $ \(env, _) -> do
    configFile env "wmonad.hs" "main = pure ()"
    (result, _) <- buildIn env
    failure <- assertLeft "the build without ghc" result
    failure @?= Failed (MissingTool GhcRoute GhcTool) Nothing
    let message = describeFailure (envHome env) (layoutOf env) failure
    messageSeverity message @?= Failure
    assertContains "the refusal" "ghc is not on PATH" (messageText message)
    assertContains "the refusal" "Install GHC" (messageText message)

-- | Put a WM that an earlier build made into the slot.
earlierWm :: Environment -> IO FilePath
earlierWm env = do
    let slot = layoutSlot (layoutOf env)
    createDirectoryIfMissing True slot
    writeFile (slotBinary slot) "old wm"
    pure (slotBinary slot)

failedStep :: Assertion
failedStep = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = oops"
    old <- earlierWm env
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs:1:8: error: Variable not in scope: oops'\nexit 1"
    (result, _) <- buildIn env
    failure <- assertLeft "the failed build" result
    assertMatch "the failure" (matching "a failed step that exited 1" (\case StepFailed _ 1 _ -> Just (); _ -> Nothing)) (failedWhy failure)
    failedLog failure @?= Just (layoutFailedLog (layoutOf env))
    readFile old >>= (@?= "old wm")
    readFile (layoutFailedLog (layoutOf env))
        >>= assertContains "the kept build log" "Variable not in scope: oops"
    doesFileExist (buildLog (layoutFresh (layoutOf env))) >>= (@?= False)

{- | A tool whose interpreter is missing cannot start: its step fails with
127, and the kept log says why in words, never GHC's form of the error
with the functions that raised it.
-}
toolCannotStart :: Assertion
toolCannotStart = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    let ghc = bin </> "ghc"
    writeExecutable ghc "#!/nonexistent/interpreter\n"
    (result, _) <- buildIn env
    failure <- assertLeft "the build whose tool cannot start" result
    assertMatch "the failure" (matching "a failed step that exited 127" (\case StepFailed _ 127 _ -> Just (); _ -> Nothing)) (failedWhy failure)
    kept <- readFile (layoutFailedLog (layoutOf env))
    assertContains "the kept build log" (ghc <> " could not start: does not exist") kept
    for_ ["posix_spawn", "exec", "(No such file"] $ \shown ->
        assertNotContains "the kept build log" shown kept

{- | A failed build's log outlives the next build that runs no tool, whose
fresh folder is emptied, and the next build that succeeds removes it.
-}
keptLog :: Assertion
keptLog = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = oops"
    ghc <- writeFakeTool bin "ghc" "echo 'wmonad.hs:1:8: error: Variable not in scope: oops'\nexit 1"
    let kept = layoutFailedLog (layoutOf env)
    (failed, _) <- buildIn env
    assertLeft_ "the failed build" failed
    removeFile ghc
    (missing, _) <- buildIn env
    assertLeft "the build without ghc" missing >>= (@?= Failed (MissingTool GhcRoute GhcTool) Nothing)
    readFile kept >>= assertContains "the log kept through a build that ran no tool" "Variable not in scope: oops"
    _ <- fakeGhc bin
    (built, _) <- buildIn env
    assertRight_ "the build that succeeds" built
    doesFileExist kept >>= (@?= False)

{- | The kept log's folder is a file, so the log cannot move there: the
build's failure stays what it was, and its log stays in the fresh folder.
-}
logNotKept :: Assertion
logNotKept = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = oops"
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs:1:8: error: Variable not in scope: oops'\nexit 1"
    createDirectoryIfMissing True (envState env)
    writeFile (takeDirectory (layoutFailedLog (layoutOf env))) "a file where the logs folder goes"
    (result, events) <- buildIn env
    failure <- assertLeft "the failed build" result
    assertMatch "the failure" (matching "the failed step" (\case StepFailed _ 1 _ -> Just (); _ -> Nothing)) (failedWhy failure)
    let fresh = buildLog (layoutFresh (layoutOf env))
    failedLog failure @?= Just fresh
    readFile fresh >>= assertContains "the fresh build's log" "Variable not in scope: oops"
    [path | LogNotKept path _ <- events] @?= [layoutFailedLog (layoutOf env)]
    -- The warning says what is in the way, and what to do.
    let warnings = [messageText (describeEvent (envHome env) (layoutOf env) event) | event@LogNotKept{} <- events]
    for_ ["~/state/logs is a file, not a folder", "Move that file away", "stays in ~/state/generations/new/build.log"] $ \fragment ->
        assertContains "the warning of the log not kept" fragment (concat warnings)
    assertContains
        "the failure's message"
        "Its output is in ~/state/generations/new/build.log."
        (messageText (describeFailure (envHome env) (layoutOf env) failure))

{- | The kept log's folder cannot be written, so a good build cannot remove
the log an earlier failure kept: the new WM is in the slot all the same.
-}
oldLogNotRemoved :: Assertion
oldLogNotRemoved = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = oops"
    ghc <- writeFakeTool bin "ghc" "echo 'wmonad.hs:1:8: error: Variable not in scope: oops'\nexit 1"
    (failed, _) <- buildIn env
    assertLeft_ "the failed build" failed
    removeFile ghc
    _ <- fakeGhc bin
    let logs = takeDirectory (layoutFailedLog (layoutOf env))
    writable <- getPermissions logs
    setPermissions logs (setOwnerWritable False writable)
    (built, events) <- buildIn env `finally` setPermissions logs writable
    wm <- assertRight "the build that succeeds" built
    isWm "new wm" wm
    [path | OldLogNotRemoved path _ <- events] @?= [layoutFailedLog (layoutOf env)]
    -- Positive control: writable again, the next good build removes it.
    (again, _) <- buildIn env
    assertRight_ "the next build" again
    doesFileExist (layoutFailedLog (layoutOf env)) >>= (@?= False)

{- | The kept log's folder is a file and no earlier failure kept a log, so
a good build has nothing to remove and warns of nothing.
-}
noOldLog :: Assertion
noOldLog = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    _ <- fakeGhc bin
    createDirectoryIfMissing True (envState env)
    writeFile (takeDirectory (layoutFailedLog (layoutOf env))) "a file where the logs folder goes"
    (built, events) <- buildIn env
    assertRight_ "the build that succeeds" built
    [path | OldLogNotRemoved path _ <- events] @?= []

{- | A folder is where the kept log goes. A good build leaves it, as a
folder the person made, and says so, and a failed build says what is in
the way. Both say what to do.
-}
folderAtLogPath :: Assertion
folderAtLogPath = withScratch $ \(env, bin) -> do
    let kept = layoutFailedLog (layoutOf env)
        warnings events = concat [messageText (describeEvent (envHome env) (layoutOf env) event) | event <- events]
    createDirectoryIfMissing True kept
    configFile env "wmonad.hs" "main = pure ()"
    _ <- fakeGhc bin
    (built, goodEvents) <- buildIn env
    assertRight_ "the build that succeeds" built
    doesDirectoryExist kept >>= (@?= True)
    for_ ["~/state/logs/build-error.log is a folder", "Move that folder away"] $ \fragment ->
        assertContains "the good build's warning" fragment (warnings goodEvents)
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs:1:8: error: Variable not in scope: oops'\nexit 1"
    (failed, failedEvents) <- buildIn env
    assertLeft_ "the failed build" failed
    for_ ["~/state/logs/build-error.log, because it is a folder, not a log", "Move that folder away"] $ \fragment ->
        assertContains "the failed build's warning" fragment (warnings failedEvents)

failedStepMessage :: Assertion
failedStepMessage = do
    let layout = layoutFor "/home/u/.config/wmonad" "/home/u/.local/state/wmonad"
        kept = Just (layoutFailedLog layout)
        message = describeFailure "/home/u" layout (Failed (StepFailed (Step GhcTool ["--make", "wmonad.hs"]) 1 2.3) kept)
    messageText message @?= "ghc --make wmonad.hs: failed with exit code 1 after 2s300ms. Its output is in ~/.local/state/wmonad/logs/build-error.log."
    let noWm = describeFailure "/home/u" layout (Failed (NoBinary GhcRoute) kept)
    assertContains "the refusal of a build whose steps left no WM binary" "Its output is in ~/.local/state/wmonad/logs/build-error.log." (messageText noWm)
    messageText (describeEvent "/home/u" layout (StepSucceeded (Step GhcTool []) 0.0504)) @?= "ghc: done in 50ms"
    messageText (describeEvent "/home/u" layout (LogNotKept "/home/u/.local/state/wmonad/logs/build-error.log" (MoveFailed "permission denied")))
        @?= "could not keep the build log at ~/.local/state/wmonad/logs/build-error.log: permission denied. Check that you can write ~/.local/state/wmonad/logs and that the disk has room. This build's log stays in ~/.local/state/wmonad/generations/new/build.log until the next build."
    messageSeverity (describeEvent "/home/u" layout (OldLogNotRemoved "/l" "permission denied")) @?= Warning

failureWords :: Assertion
failureWords = do
    let failures =
            [ MissingConfig
            , MissingTool GhcRoute GhcTool
            , StepFailed (Step GhcTool []) 1 0
            , NoBinary GhcRoute
            , CannotWrite "/f" "full"
            , CheckFailed "/wm" (CheckFound checkErrors)
            , CheckFailed "/wm" (CheckUnreadable "a line is not hexadecimal")
            , CheckFailed "/wm" (CheckGaveNoReport 3 "it exited with code 3")
            , CheckFailed "/wm" (CheckTimedOut 10)
            ]
    map failureWord failures @?= ["missing-config", "tool-missing", "step-failed", "left-no-wm", "cannot-write", "check-found-errors", "check-unreadable", "check-gave-no-report", "check-timed-out"]
    map keepsLog failures @?= [False, False, True, True, False, True, True, True, True]

noBinary :: Assertion
noBinary = withScratch $ \(env, _) -> do
    _ <- writeFakeTool (envConfig env) "build" "exit 0"
    (result, _) <- buildIn env
    failure <- assertLeft "a script build that made nothing" result
    failure @?= Failed (NoBinary ScriptRoute) (Just (layoutFailedLog (layoutOf env)))
    assertContains
        "the refusal"
        "must leave the WM binary"
        (messageText (describeFailure (envHome env) (layoutOf env) failure))

missingConfig :: Assertion
missingConfig = withScratch $ \(env, bin) -> do
    ghc <- fakeGhc bin
    (result, events) <- buildIn env
    assertLeft "the build of an empty folder" result >>= (@?= Failed MissingConfig Nothing)
    events @?= []
    fakeToolCalls ghc >>= (@?= [])
    assertContains
        "the refusal"
        "~/config has no wmonad.hs"
        (messageText (describeFailure (envHome env) (layoutOf env) (Failed MissingConfig Nothing)))
    assertContains
        "the refusal"
        "import WMonad (defaultConfig, wmonad)"
        (messageText (describeFailure (envHome env) (layoutOf env) (Failed MissingConfig Nothing)))

replaces :: Assertion
replaces = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    old <- earlierWm env
    _ <- fakeGhc bin
    (result, _) <- buildIn env
    assertRight "the second build" result >>= (@?= old)
    isWm "new wm" old
    doesDirectoryExist (envState env </> "generations" </> "old") >>= (@?= False)

cannotWrite :: Assertion
cannotWrite = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    -- A file where the generations folder should be.
    createDirectoryIfMissing True (envState env)
    writeFile (envState env </> "generations") ""
    ghc <- fakeGhc bin
    (result, _) <- buildIn env
    failure <- assertLeft "the build into a state folder that is a file" result
    assertMatch
        "the failure"
        (matching "a refusal to write the fresh folder" (\case CannotWrite written _ -> Just written; _ -> Nothing))
        (failedWhy failure)
        >>= (@?= layoutFresh (layoutOf env))
    fakeToolCalls ghc >>= (@?= [])
    assertContains
        "the refusal"
        "cannot write ~/state/generations/new: "
        (messageText (describeFailure (envHome env) (layoutOf env) failure))

strandedSlot :: Assertion
strandedSlot = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = oops"
    let generations = envState env </> "generations"
    createDirectoryIfMissing True (generations </> "old")
    writeFile (slotBinary (generations </> "old")) "old wm"
    _ <- writeFakeTool bin "ghc" "exit 1"
    (result, _) <- buildIn env
    assertLeft_ "the failed build" result
    readFile (slotBinary (layoutSlot (layoutOf env))) >>= (@?= "old wm")

missingStack :: Assertion
missingStack = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    configFile env "stack.yaml" "snapshot: lts"
    _ <- fakeGhc bin
    (result, _) <- buildIn env
    failure <- assertLeft "the build without stack" result
    failure @?= Failed (MissingTool StackRoute StackTool) Nothing
    assertContains
        "the refusal"
        "remove stack.yaml to build with plain ghc"
        (messageText (describeFailure (envHome env) (layoutOf env) failure))

-- | Two diagnostics a check reports: a string that is no key, and a reserved chord.
checkErrors :: NonEmpty Diagnostic
checkErrors =
    keyNotAKey (T.pack "bad string") (Just (Location (T.pack "wmonad.hs") 3)) (KeyError (T.pack "M-Q-x") NotOneKey)
        :| [keyNotAKey (T.pack "misspelt") (Just (Location (T.pack "wmonad.hs") 4)) (KeyError (T.pack "M-<Rteurn>") (UnknownName (T.pack "Rteurn")))]

{- | The body of a fake WM whose check writes @report@, each line of it,
in the report its second argument names, a line on stdout and a line on
stderr, and exits with @code@. Any other run exits with 0.
-}
checkingWm :: [String] -> Int -> String
checkingWm report code =
    unlines
        [ "# checking wm"
        , "if [ \"$1\" = --check ]; then"
        , "  : > \"$2\""
        , concatMap (\line -> "  echo '" <> line <> "' >> \"$2\"\n") report <> "  echo 'the check printed this'\n  echo 'the check says why' >&2"
        , "  exit " <> show code
        , "fi"
        , "exit 0"
        ]

{- | Build with a fake ghc that makes a WM of the body, over an earlier WM,
and give the failure, the old WM and the kept log's text.
-}
buildChecking :: (HasCallStack) => String -> Scratch -> IO (Failed, FilePath, String)
buildChecking body (env, bin) = do
    configFile env "wmonad.hs" "main = pure ()"
    old <- earlierWm env
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" body)
    (result, events) <- buildIn env
    failure <- assertLeft "the build whose check fails" result
    -- A check that ended reports its time, as one that passes does.
    let fresh = slotBinary (layoutFresh (layoutOf env))
    assertOne "the time of the check" [binary | CheckFailedAfter binary _ <- events] >>= (@?= fresh)
    -- The old WM stays in the slot.
    readFile old >>= (@?= "old wm")
    failedLog failure @?= Just (layoutFailedLog (layoutOf env))
    kept <- readFile (layoutFailedLog (layoutOf env))
    assertContains "the kept build log" ("$ " <> slotBinary (layoutFresh (layoutOf env)) <> " --check") kept
    pure (failure, old, kept)

checkFinds :: Assertion
checkFinds = withScratch $ \scratch@(env, _) -> do
    (failure, _, kept) <- buildChecking (checkingWm (map reportLine (NonEmpty.toList checkErrors)) 1) scratch
    failedWhy failure @?= CheckFailed (slotBinary (layoutFresh (layoutOf env))) (CheckFound checkErrors)
    -- Its stdout and stderr go in the build log.
    for_ ["the check printed this", "the check says why"] $ \line -> assertContains "the kept build log" line kept

checkCrashes :: Assertion
checkCrashes = withScratch $ \scratch@(env, _) -> do
    (failure, _, _) <- buildChecking (checkingWm [] 3) scratch
    failedWhy failure @?= CheckFailed (slotBinary (layoutFresh (layoutOf env))) (CheckGaveNoReport 3 "it exited with code 3")

checkKilled :: Assertion
checkKilled = withScratch $ \scratch@(env, _) -> do
    (failure, _, _) <- buildChecking "if [ \"$1\" = --check ]; then kill -9 $$; fi\nexit 0" scratch
    failedWhy failure @?= CheckFailed (slotBinary (layoutFresh (layoutOf env))) (CheckGaveNoReport (-9) "it was killed by signal 9")

{- | A new WM that is not executable cannot start its check: the old WM
stays, and the kept log says why in words, never GHC's form of the error
with the functions that raised it.
-}
checkCannotStart :: Assertion
checkCannotStart = withScratch $ \(env, bin) -> do
    configFile env "wmonad.hs" "main = pure ()"
    old <- earlierWm env
    -- The fake ghc makes the WM, then takes its execute bit away.
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" "exit 0" <> "chmod u-x \"$out\"\n")
    (result, _) <- buildIn env
    failure <- assertLeft "the build whose check cannot start" result
    let fresh = slotBinary (layoutFresh (layoutOf env))
    failedWhy failure @?= CheckFailed fresh (CheckGaveNoReport 127 "it could not start")
    readFile old >>= (@?= "old wm")
    kept <- readFile (layoutFailedLog (layoutOf env))
    assertContains "the kept build log" (fresh <> " could not start: permission denied") kept
    for_ ["posix_spawn", "exec", "(Permission denied)"] $ \shown ->
        assertNotContains "the kept build log" shown kept

checkUnreadable :: Assertion
checkUnreadable = withScratch $ \scratch -> do
    -- Each message names the line by its number and says why in words,
    -- never the line itself or how the code shows the error.
    let cases =
            [ (["zz"], "line 1 of the report holds a character that is not a hexadecimal digit", "zz")
            , ([reportLine (NonEmpty.head checkErrors), "abc"], "line 2 of the report has an odd count of hexadecimal digits", "abc")
            , ([reportLine (NonEmpty.head checkErrors), "00"], "line 2 of the report holds no diagnostic that this wmonad reads, since its bytes are not the CBOR of a diagnostic", "NotCbor")
            , (["a0"], "line 1 of the report holds no diagnostic that this wmonad reads, since its diagnostic breaks the schema's rules", "Refused")
            , ([reportLine (NonEmpty.head checkErrors) <> "00"], "since more bytes follow its diagnostic", "Trailing")
            ]
    for_ cases $ \(report, said, unsaid) -> do
        (failure, _, _) <- buildChecking (checkingWm report 1) scratch
        why <-
            assertMatch
                "the failure"
                (matching "a report that does not read" (\case CheckFailed _ (CheckUnreadable why) -> Just why; _ -> Nothing))
                (failedWhy failure)
        assertContains "why the report does not read" said why
        assertNotContains "why the report does not read" unsaid why

checkReportsNothing :: Assertion
checkReportsNothing = withScratch $ \scratch@(env, _) -> do
    -- What the check printed on stdout is no part of the report.
    (failure, _, _) <- buildChecking (checkingWm [] 1) scratch
    failedWhy failure @?= CheckFailed (slotBinary (layoutFresh (layoutOf env))) (CheckGaveNoReport 1 "it reported no error")
    -- A check that wrote no report at all gave none either.
    (missing, _, _) <- buildChecking "if [ \"$1\" = --check ]; then exit 1; fi\nexit 0" scratch
    assertMatch
        "the failure"
        (matching "a check that gave no report" (\case CheckFailed _ (CheckGaveNoReport 1 why) -> Just why; _ -> Nothing))
        (failedWhy missing)
        >>= assertContains "why the check gave no report" "its report could not be read"

{- | A main that exits 0 before it reaches wmonad, or a program that is no
wmonad WM, loads no config, so its check passes only with a report.
-}
checkPassesWithoutReport :: Assertion
checkPassesWithoutReport = withScratch $ \scratch@(env, _) -> do
    (failure, _, _) <- buildChecking "if [ \"$1\" = --check ]; then exit 0; fi\nexit 0" scratch
    assertMatch
        "the failure"
        (matching "a check that exited 0 and gave no report" (\case CheckFailed binary (CheckGaveNoReport 0 why) | binary == slotBinary (layoutFresh (layoutOf env)) -> Just why; _ -> Nothing))
        (failedWhy failure)
        >>= assertContains "why the check gave no report" "its report could not be read"

-- | A report that lists errors fails the check, whatever its exit code.
checkPassesListingErrors :: Assertion
checkPassesListingErrors = withScratch $ \scratch@(env, _) -> do
    (failure, _, _) <- buildChecking (checkingWm (map reportLine (NonEmpty.toList checkErrors)) 0) scratch
    failedWhy failure @?= CheckFailed (slotBinary (layoutFresh (layoutOf env))) (CheckFound checkErrors)
    (unreadable, _, _) <- buildChecking (checkingWm ["zz"] 0) scratch
    assertMatch_
        "the failure of a report that does not read"
        (matching "a report that does not read" (\case CheckFailed _ (CheckUnreadable _) -> Just (); _ -> Nothing))
        (failedWhy unreadable)

checkNeverEnds :: Assertion
checkNeverEnds = withScratch $ \(env, bin) -> do
    exe <- getExecutablePath
    configFile env "wmonad.hs" "main = pure ()"
    old <- earlierWm env
    -- The WM writes its pid, then becomes the stand-in, which keeps it.
    let pidFile = envHome env </> "check.pid"
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" ("echo $$ > '" <> pidFile <> "'\n" <> standInWm exe neverEndsRole))
    -- A check the build fails to stop fails the test at its own deadline.
    (result, events) <- withinDeadline (("the check wrote its pid: " <>) . show <$> doesFileExist pidFile) (buildInWithin 1 env)
    failure <- assertLeft "the build whose check never ends" result
    let fresh = slotBinary (layoutFresh (layoutOf env))
    failedWhy failure @?= CheckFailed fresh (CheckTimedOut 1)
    -- It ran past half its limit, so a warning names its time and the limit.
    (binary, seconds, limit) <- assertOne "the warning of a slow check" [(slow, took, of') | CheckSlow slow took of' <- events]
    (binary, limit) @?= (fresh, 1)
    assertPredicate "the slow check's time" (satisfying "at least its limit" (>= 1)) seconds
    readFile old >>= (@?= "old wm")
    -- The check is gone: the build killed it and waited for it.
    pid <- assertJust "the check's pid" . readMaybe =<< readFile pidFile
    _ :: IOException <- assertThrows "a signal to the check's pid" (signalProcess nullSignal (pid :: CPid))
    -- Its message says what to look for.
    let message = messageText (describeFailure (envHome env) (layoutOf env) failure)
    for_ ["did not finish within 1s", "a config value that never ends", "a main that waits before it calls wmonad"] $ \fragment ->
        assertContains "the message of a check that did not finish" fragment message

checkAfterPrinting :: Assertion
checkAfterPrinting = withScratch $ \scratch -> do
    exe <- getExecutablePath
    -- The config's main prints a part of a line before it calls wmonad.
    (failure, _, kept) <- buildChecking ("printf 'printed first'\n" <> standInWm exe hundredErrorsRole) scratch
    found <- assertMatch "the failure" (matching "a check that found errors" (\case CheckFailed _ (CheckFound errors) -> Just errors; _ -> Nothing)) (failedWhy failure)
    assertLength "the errors the check found" 100 found
    -- What the config printed goes in the build log.
    assertContains "the kept build log" "printed first" kept

failedCheckMessage :: Assertion
failedCheckMessage = do
    let layout = layoutFor "/home/u/.config/wmonad" "/home/u/.local/state/wmonad"
        kept = Just (layoutFailedLog layout)
        binary = slotBinary (layoutFresh layout)
        failed = Failed (CheckFailed binary (CheckFound checkErrors)) kept
        found = messageText (describeFailure "/home/u" layout failed)
    found @?= "~/.local/state/wmonad/generations/new/wmonad --check: the config fails to load, with 2 errors, so the WM that built before stays. Its output is in ~/.local/state/wmonad/logs/build-error.log."
    -- Each error is a message of its own, in its order.
    let errors = describeCheckErrors failed
    assertLength "the messages of the check's errors" 2 errors
    for_ (zip errors ["WMONAD-0015 at wmonad.hs:3: The key of the binding at wmonad.hs:3 is not a key: \"M-Q-x\"", "WMONAD-0016 at wmonad.hs:4: "]) $ \(message, fragment) -> do
        messageSeverity message @?= Failure
        assertContains "the message of an error the check found" fragment (messageText message)
    describeCheckErrors (Failed (NoBinary GhcRoute) kept) @?= []
    let crashed = messageText (describeFailure "/home/u" layout (Failed (CheckFailed binary (CheckGaveNoReport 3 "it exited with code 3")) kept))
    assertContains "the message of a check that crashed" "ended without a report, because it exited with code 3, so the WM that built before stays." crashed
    let unreadable = messageText (describeFailure "/home/u" layout (Failed (CheckFailed binary (CheckUnreadable "a line is not hexadecimal")) kept))
    assertContains "the message of a report that does not read" "wrote a report that wmonad cannot read, because a line is not hexadecimal, so the WM that built before stays." unreadable
    messageText (describeEvent "/home/u" layout (CheckStarted binary)) @?= "checking the config's values: /home/u/.local/state/wmonad/generations/new/wmonad --check"
    messageText (describeEvent "/home/u" layout (CheckFailedAfter binary 0.25)) @?= "/home/u/.local/state/wmonad/generations/new/wmonad --check: ended in 250ms"
    let slow = describeEvent "/home/u" layout (CheckSlow binary 6.5 10)
    messageSeverity slow @?= Warning
    for_ ["--check: took 6s500ms, more than half of its 10s time limit", "a config value that is slow to compute"] $ \fragment ->
        assertContains "the warning of a slow check" fragment (messageText slow)
    -- Past half the limit, and only past it, a check is slow.
    map (checkIsSlow 10) [4.99, 5, 5.01] @?= [False, False, True]

-- | The stand-in role of a WM whose config is 'neverEnds'.
neverEndsRole :: String
neverEndsRole = "check-never-ends"

{- | A config whose keys never end: a binding again and again. The load
counts them in a loop that the step budget cannot stop, since it never
yields.
-}
neverEnds :: Config
neverEnds = defaultConfig{configKeys = repeat (bind (modKey # xK_x) (T.pack "x") (T.pack "a group") (pure ()))}

-- | The stand-in role of a WM whose config has 'hundredErrors' as its keys.
hundredErrorsRole :: String
hundredErrorsRole = "check-hundred-errors"

{- | A config with a hundred bindings whose keys are no keys, each at a
line of its own in @wmonad.hs@, with a description of its own. The ring
keeps each of their diagnostics apart, and the places do not move when
this module does.
-}
hundredErrors :: Config
hundredErrors = defaultConfig{configKeys = map badBinding [1 .. 100], configStepBudget = valid (stepBudget 3_600_000)}
  where
    badBinding :: Int -> Binding
    badBinding n =
        Binding
            { bindingKey = fromString ("M-bad" <> show n)
            , bindingDescription = T.pack ("binding " <> show n)
            , bindingGroup = T.pack "a group"
            , bindingAction = configCode (fromCallSiteList [("bind", SrcLoc "main" "Main" "wmonad.hs" n 5 n 40)]) (pure ())
            }

{- | The body of a fake WM that runs this test program as the stand-in of
@role@, with its arguments.
-}
standInWm :: FilePath -> String -> String
standInWm exe role = unlines ["export WMONAD_TEST_ROLE=" <> role <> " HPCTIXFILE=/dev/null", "exec '" <> exe <> "' \"$@\""]

{- | The output of @wmonad build --json@ for a new WM whose check finds the
hundred errors of 'hundredErrors'. The compositor's tests read the same
file (`crates/wmonad-comp/tests/control_errors.rs`), so it is the real
front door's output that they read.
-}
buildJsonHundredErrors :: TestTree
buildJsonHundredErrors =
    typedGoldenIO "wmonad build --json lists each of a hundred errors that a check finds" hundredErrorsGolden parseJsonLines renderJsonLines $
        withScratch $ \scratch@(env, bin) -> do
            standInConfigFile env
            _ <- earlierWm (standInEnv env)
            exe <- getExecutablePath
            _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (standInWm exe hundredErrorsRole))
            (code, json) <- runBuildJson scratch
            code @?= ExitFailure 1
            pure (map (withoutScratch (envHome env)) json)

-- | The golden file of 'buildJsonHundredErrors'.
hundredErrorsGolden :: FilePath
hundredErrorsGolden = "test/golden/build-json-check-found-errors.txt"

-- | Lines of JSON, one value each, or nothing when one is no JSON.
parseJsonLines :: String -> Maybe [Aeson.Value]
parseJsonLines = traverse (Aeson.decodeStrict . TE.encodeUtf8 . T.pack) . lines

-- | Values as lines of JSON, one each.
renderJsonLines :: [Aeson.Value] -> String
renderJsonLines = unlines . map (T.unpack . TE.decodeUtf8 . BL.toStrict . Aeson.encode)

{- | A value of @wmonad build --json@ as it would be for any scratch home:
the home as @\/home\/u@, and each time a step took as @0ms@.
-}
withoutScratch :: FilePath -> Aeson.Value -> Aeson.Value
withoutScratch home = \case
    Aeson.String text -> Aeson.String (zeroTimes (T.replace (T.pack home) (T.pack "/home/u") text))
    Aeson.Object object -> Aeson.Object (fmap (withoutScratch home) object)
    Aeson.Array values -> Aeson.Array (fmap (withoutScratch home) values)
    other -> other
  where
    zeroTimes text = foldr (zeroAfter . T.pack) text ["done in ", "ended in "]
    zeroAfter marker text = case T.breakOn marker text of
        (before, rest)
            | T.null rest -> before
            | otherwise -> before <> marker <> T.pack "0ms" <> zeroAfter marker (T.dropWhile (/= ' ') (T.drop (T.length marker) rest))

buildJsonCheckFailed :: Assertion
buildJsonCheckFailed = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (checkingWm (map reportLine (NonEmpty.toList checkErrors)) 1))
    (code, json) <- runBuildJson scratch
    code @?= ExitFailure 1
    let result = last json
    field "failure" result @?= textField "check-found-errors"
    field "log" result @?= Just (Aeson.String (T.pack (layoutFailedLog (layoutOf (standInEnv env)))))
    -- The result counts the diagnostics, and the lines before it list each.
    field "diagnostics" result @?= Just (Aeson.toJSON (2 :: Int))
    map (field "diagnostic") (drop (length json - 3) (init json)) @?= [Just (Aeson.String (T.pack (hex (toBytes d)))) | d <- NonEmpty.toList checkErrors]
    readFile old >>= (@?= "old wm")

buildJsonCheckWithoutReport :: Assertion
buildJsonCheckWithoutReport = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" "if [ \"$1\" = --check ]; then exit 0; fi\nexit 0")
    (code, json) <- runBuildJson scratch
    code @?= ExitFailure 1
    field "failure" (last json) @?= textField "check-gave-no-report"
    readFile old >>= (@?= "old wm")

{- | A report line far past the compositor's cap on a line, 16 KiB
(`MESSAGE_MAX` in `crates/wmonad-comp/src/log/record.rs`), that does not
read: the result says so, and no line of the output grows with it, so the
result still reaches the compositor whole.
-}
buildJsonLongUnreadableLine :: Assertion
buildJsonLongUnreadableLine = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    _ <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (checkingWm [replicate (64 * 1024) 'z'] 1))
    (code, out, _) <- runRole "front-door-build-json" (buildVariablesWith [] scratch)
    code @?= ExitFailure 1
    let outLines = filter (not . null) (lines out)
    assertAll "the length of each line of the output" (satisfying "at most 16 KiB" (<= 16 * 1024)) (map (BS.length . TE.encodeUtf8 . T.pack) outLines)
    result <- jsonLine (last outLines)
    field "failure" result @?= textField "check-unreadable"

startsLastGoodAfterCheck :: Assertion
startsLastGoodAfterCheck = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (checkingWm (map reportLine (NonEmpty.toList checkErrors)) 1))
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoor scratch
    code @?= ExitSuccess
    _ <- startedAfterFailure compositor [old]
    assertContains "the stderr" "the check says why" err
    assertContains "the stderr" "the config fails to load, with 2 errors" err
    assertContains "the stderr" "wmonad: warning: starting the last WM that built" err

{- | At the session's start, a new WM whose check finds a hundred errors
hands the compositor each of them: the failed result names a report that
lists each, as the WM's check writes it, in the order that
@wmonad build --json@ lists them ('hundredErrorsGolden').
-}
startHandsOverEachCheckError :: Assertion
startHandsOverEachCheckError = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    exe <- getExecutablePath
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (standInWm exe hundredErrorsRole))
    compositor <- fakeCompositor bin
    (code, _) <- runFrontDoor scratch
    code @?= ExitSuccess
    result <- startedAfterFailure compositor [old]
    field "failure" result @?= textField "check-found-errors"
    field "diagnostics" result @?= Just (Aeson.toJSON (100 :: Int))
    report <- assertMatch "the report the result names" (matching "a path" (\case Just (Aeson.String path) -> Just (T.unpack path); _ -> Nothing)) (field "report" result)
    golden <- assertJust "the golden lines" . parseJsonLines =<< readFile hundredErrorsGolden
    reported <- lines <$> readFile report
    reported @?= [T.unpack line | Just (Aeson.String line) <- map (field "diagnostic") golden]

{- | At the session's start, a report that cannot be written leaves the
result without one, and the warning says why in words, never as the code
shows the exception.
-}
startReportNotWritten :: Assertion
startReportNotWritten = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" (writesFakeAfterFlag "-o" (checkingWm (map reportLine (NonEmpty.toList checkErrors)) 1))
    -- The report of an earlier start, which cannot be written over.
    let report = layoutFailedReport (layoutOf (standInEnv env))
    createDirectoryIfMissing True (takeDirectory report)
    writeFile report ""
    getPermissions report >>= setPermissions report . setOwnerWritable False
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoor scratch
    code @?= ExitSuccess
    result <- startedAfterFailure compositor [old]
    assertNothing "the report the result names" (field "report" result)
    for_ ["could not write the check's report", "because permission denied, so wmonad msg errors"] $ \fragment ->
        assertContains "the stderr" fragment err
    for_ ["withFile", "openFile", "(Permission denied)"] $ \shown ->
        assertNotContains "the stderr" shown err

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns =
    [ ("front-door-nested", start Nested)
    , ("front-door-build-result", buildResultLines)
    , (hundredErrorsRole, runWm hundredErrors)
    , (neverEndsRole, runWm neverEnds)
    , ("front-door-build-json", withArgs ["build", "--json"] Cli.main)
    , ("front-door-stock-wm", withArgs [stockWmRole] Cli.main)
    , ("front-door-log", withArgs ("log" : logFlags) Cli.main)
    , ("front-door-bare", bareFrontDoor)
    ]

{- | Print an event line and the results @buildResult@ words, one ASCII
line each, as the test of the C locale runs it: an event whose message
holds a path past ASCII, a failed build with paths past ASCII in its
log and message, a failed build whose log and message hold a byte
that is not UTF-8, a failed build whose message holds a literal past
ASCII beside a path past ASCII, a built WM, and no config. Each path
is as a read under a filesystem encoding that is not UTF-8 gives it:
its UTF-8 bytes as surrogate escapes, or the byte itself.
-}
buildResultLines :: IO ()
buildResultLines = do
    messageObject (Message Notice ("building " <> cLocaleForm "/home/café/config" <> " with ghc")) >>= sayLine . asciiLine
    mapM_
        printLine
        [ Left
            ( Failed (NoBinary GhcRoute) (Just (cLocaleForm "/home/café/logs/build-error.log"))
            , Message Failure ("cannot write " <> cLocaleForm "/home/café/state" <> ": permission denied.")
            )
        , Left
            ( Failed (NoBinary GhcRoute) (Just ("/home/" <> [chr 0xDCFF] <> "/log"))
            , Message Failure ("cannot write /home/" <> [chr 0xDCFF] <> "/state: permission denied.")
            )
        , Right (cLocaleForm "/home/café/wm")
        , Left (Failed MissingConfig Nothing, Message Failure ("cannot build " <> cLocaleForm "/home/café/config" <> ": no config."))
        , Left
            ( Failed (NoBinary GhcRoute) (Just (cLocaleForm "/home/café/logs/build-error.log"))
            , Message Failure ("cannot write " <> cLocaleForm "/home/café/state" <> " — é: permission denied.")
            )
        ]
  where
    printLine input = buildResult [cLocaleForm "/home/café/front-door", "stock-wm"] input >>= sayLine . asciiLine

{- | A path as a read under an ASCII filesystem encoding gives it: each
UTF-8 byte past ASCII as a surrogate escape.
-}
cLocaleForm :: String -> String
cLocaleForm = map byte . BS.unpack . TE.encodeUtf8 . T.pack
  where
    byte :: Word8 -> Char
    byte b
        | b < 128 = chr (fromIntegral b)
        | otherwise = chr (0xDC00 + fromIntegral b)

{- | Bare @wmonad@, with @DISPLAY@ and @WAYLAND_DISPLAY@ set from
@BARE_DISPLAY@ and @BARE_WAYLAND_DISPLAY@, and unset when those are: a
test cannot unset a variable of the stand-in's environment otherwise.
-}
bareFrontDoor :: IO ()
bareFrontDoor = do
    for_ [("DISPLAY", "BARE_DISPLAY"), ("WAYLAND_DISPLAY", "BARE_WAYLAND_DISPLAY")] $ \(name, given) ->
        lookupEnv given >>= maybe (unsetEnv name) (setEnv name)
    withArgs [] Cli.main

-- | The flags the @wmonad log@ stand-in is given.
logFlags :: [String]
logFlags = ["--json", "--last", "2"]

{- | Run @wmonad log@ with 'logFlags' as a stand-in with the search path,
and give its exit code, stdout and stderr.
-}
runLog :: FilePath -> IO (ExitCode, String, String)
runLog bin = runRole "front-door-log" [("PATH", bin)]

showsLog :: Assertion
showsLog = withScratch $ \(_, bin) -> do
    compositor <- writeFakeTool bin compositorName "echo 'the log'"
    (code, out, err) <- runLog bin
    code @?= ExitSuccess
    fakeToolCalls compositor >>= (@?= [["log", "--json", "--last", "2"]]) . map callArgs
    out @?= "the log\n"
    err @?= ""

logWithoutCompositor :: Assertion
logWithoutCompositor = withScratch $ \(_, bin) -> do
    (code, _, err) <- runLog bin
    code @?= ExitFailure 1
    assertContains "the stderr" "wmonad: error: wmonad-compositor is not on PATH" err

{- | Run @wmonad --nested@ as a stand-in in the scratch home, and give its
exit code and stderr.
-}
runFrontDoor :: Scratch -> IO (ExitCode, String)
runFrontDoor = runFrontDoorWith []

-- | 'runFrontDoor', with more variables set.
runFrontDoorWith :: [(String, String)] -> Scratch -> IO (ExitCode, String)
runFrontDoorWith = runFrontDoorAs "front-door-nested"

-- | 'runFrontDoorWith', as the stand-in of another role.
runFrontDoorAs :: String -> [(String, String)] -> Scratch -> IO (ExitCode, String)
runFrontDoorAs role extra (env, bin) = do
    (code, _, err) <-
        runRole
            role
            ( [ ("HOME", envHome env)
              , ("XDG_CONFIG_HOME", envHome env)
              , ("XDG_STATE_HOME", envHome env </> "xdg-state")
              , (configDirVariable, "")
              , ("PATH", bin)
              ]
                <> extra
            )
    pure (code, err)

{- | Run @wmonad build --json@ as a stand-in in the scratch folders: its
exit code and each line it printed, as JSON.
-}
runBuildJson :: (HasCallStack) => Scratch -> IO (ExitCode, [Aeson.Value])
runBuildJson = runBuildJsonWith []

-- | 'runBuildJson', with these variables in place of the scratch ones.
runBuildJsonWith :: (HasCallStack) => [(String, String)] -> Scratch -> IO (ExitCode, [Aeson.Value])
runBuildJsonWith extra scratch = do
    (code, out, _) <- runRole "front-door-build-json" (buildVariablesWith extra scratch)
    decoded <- traverse jsonLine (filter (not . null) (lines out))
    pure (code, decoded)

{- | The variables the @wmonad build --json@ stand-in runs with. The
config folder is the XDG one, whatever the test's own environment says.
-}
buildVariables :: Scratch -> [(String, String)]
buildVariables (env, bin) =
    [ ("HOME", envHome env)
    , ("XDG_CONFIG_HOME", envHome env)
    , ("XDG_STATE_HOME", envHome env </> "xdg-state")
    , (configDirVariable, "")
    , ("PATH", bin)
    ]

-- | 'buildVariables', with these variables in place of the scratch ones.
buildVariablesWith :: [(String, String)] -> Scratch -> [(String, String)]
buildVariablesWith extra scratch = extra <> filter ((`notElem` map fst extra) . fst) (buildVariables scratch)

{- | With @WMONAD_CONFIG_DIR@ set, the build runs in the folder it names,
and the XDG config folder, which has no config, plays no part.
-}
configDirNamesFolder :: Assertion
configDirNamesFolder = withScratch $ \scratch@(env, bin) -> do
    let elsewhere = envHome env </> "elsewhere"
    createDirectoryIfMissing True elsewhere
    writeFile (elsewhere </> "wmonad.hs") "main = pure ()"
    ghc <- fakeGhc bin
    (code, json) <- runBuildJsonWith [(configDirVariable, elsewhere)] scratch
    code @?= ExitSuccess
    field "result" (last json) @?= textField "built"
    fakeToolCalls ghc >>= (@?= [elsewhere]) . map callFolder

{- | A relative @WMONAD_CONFIG_DIR@ is taken from the folder the front
door starts in, and its messages name the whole path.
-}
relativeConfigDir :: Assertion
relativeConfigDir = withScratch $ \scratch@(env, bin) -> do
    let elsewhere = envHome env </> "elsewhere"
    createDirectoryIfMissing True elsewhere
    writeFile (elsewhere </> "wmonad.hs") "main = pure ()"
    ghc <- fakeGhc bin
    config <- roleProcess "front-door-build-json" (buildVariablesWith [(configDirVariable, "elsewhere")] scratch)
    (code, out) <- withinDeadline (pure "waiting for wmonad build --json") (readProcessStdout (setWorkingDir (envHome env) config))
    code @?= ExitSuccess
    fakeToolCalls ghc >>= (@?= [elsewhere]) . map callFolder
    first <- jsonLine (takeWhile (/= '\n') (BLC.unpack out))
    field "message" first @?= textField "building ~/elsewhere with ghc, because it has no build script and no stack.yaml"

-- | An empty @WMONAD_CONFIG_DIR@ counts as unset: the XDG folder builds.
emptyConfigDir :: Assertion
emptyConfigDir = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    ghc <- fakeGhc bin
    (code, _) <- runBuildJsonWith [(configDirVariable, "")] scratch
    code @?= ExitSuccess
    fakeToolCalls ghc >>= (@?= [envConfig (standInEnv env)]) . map callFolder

-- | One line of @wmonad build --json@, as JSON.
jsonLine :: (HasCallStack) => String -> IO Aeson.Value
jsonLine = assertRight "a line of wmonad build --json" . Aeson.eitherDecodeStrict . TE.encodeUtf8 . T.pack

{- | Each step of @wmonad build --json@ reaches its reader as it happens:
the first comes while the build's tool still runs, held at a gate.
-}
buildJsonStreams :: Assertion
buildJsonStreams = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    let gate = bin </> "gate"
    createNamedPipe gate 0o600
    _ <- writeFakeTool bin "ghc" ("read _ <'" <> gate <> "'\nexit 1")
    config <- setStdout createPipe <$> roleProcess "front-door-build-json" (buildVariables scratch)
    withProcessTerm config $ \running -> do
        first <- withinDeadline (pure "waiting for the first step of wmonad build --json") (hGetLine (getStdout running)) >>= jsonLine
        field "event" first @?= textField "notice"
        -- A blocking open waits for the fake tool to open its end.
        withinDeadline (pure "opening the fake tool's gate") $ do
            end <- openFd gate WriteOnly defaultFileFlags
            _ <- fdWrite end "\n"
            closeFd end
        code <- withinDeadline (pure "waiting for wmonad build --json to end") (waitExitCode running)
        code @?= ExitFailure 1

buildJsonBuilt :: Assertion
buildJsonBuilt = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    _ <- fakeGhc bin
    (code, json) <- runBuildJson scratch
    code @?= ExitSuccess
    let wm = slotBinary (layoutSlot (layoutOf (standInEnv env)))
    last json @?= Aeson.object [Key.fromString "result" Aeson..= ("built" :: String), Key.fromString "wm" Aeson..= [wm]]
    map (field "event") (init json) @?= map textField ["notice", "notice", "success", "notice", "success"]
    isWm "new wm" wm

buildJsonFailed :: Assertion
buildJsonFailed = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs: parse error'\nexit 1"
    (code, json) <- runBuildJson scratch
    code @?= ExitFailure 1
    let result = last json
        logPath = layoutFailedLog (layoutOf (standInEnv env))
    field "result" result @?= textField "failed"
    field "failure" result @?= textField "step-failed"
    field "log" result @?= Just (Aeson.String (T.pack logPath))
    readFile logPath >>= assertContains "the kept build log" "wmonad.hs: parse error"
    case field "message" result of
        Just (Aeson.String message) -> do
            assertContains "the result's message" "ghc --make" (T.unpack message)
            -- Worded for the compositor, which shows no log above it, as for a terminal.
            assertContains "the result's message" "Its output is in ~/xdg-state/wmonad/logs/build-error.log." (T.unpack message)
            assertNotContains "the result's message" "above" (T.unpack message)
        other -> fail ("the result's message, as a text: Got " <> show other)
    readFile old >>= (@?= "old wm")

buildJsonNoConfig :: Assertion
buildJsonNoConfig = withScratch $ \scratch -> do
    (code, json) <- runBuildJson scratch
    code @?= ExitFailure 1
    self <- getExecutablePath
    field "result" (last json) @?= textField "no-config"
    field "wm" (last json) @?= Just (Aeson.toJSON [self, stockWmRole])

-- | A field of a JSON object, if it is one and has it.
field :: String -> Aeson.Value -> Maybe Aeson.Value
field name = \case
    Aeson.Object object -> KeyMap.lookup (Key.fromString name) object
    _ -> Nothing

-- | A field's value that is this text.
textField :: String -> Maybe Aeson.Value
textField = Just . Aeson.String . T.pack

-- | The scratch environment as the stand-in sees it: XDG folders under home.
standInEnv :: Environment -> Environment
standInEnv env = env{envConfig = envHome env </> "wmonad", envState = envHome env </> "xdg-state" </> "wmonad"}

-- | A fake compositor that only records how it was started.
fakeCompositor :: FilePath -> IO FilePath
fakeCompositor bin = writeFakeTool bin compositorName "exit 0"

-- | Write the stand-in's config, @wmonad.hs@.
standInConfigFile :: Environment -> IO ()
standInConfigFile env = do
    createDirectoryIfMissing True (envConfig (standInEnv env))
    writeFile (envConfig (standInEnv env) </> "wmonad.hs") "main = pure ()"

{- | The fake compositor ran once, started as the front door starts a
nested session with the WM @wm@, its program then its arguments, and
with the front door's own path for the rebuild on mod+q.
-}
startedNestedWith :: (HasCallStack) => FilePath -> [String] -> Assertion
startedNestedWith compositor wm = do
    -- The stand-in is this test program, so the front door's own path is ours.
    self <- getExecutablePath
    fakeToolCalls compositor >>= (@?= [["--nested", "--build", self, "--wm"] <> wm]) . map callArgs

startsBuilt :: Assertion
startsBuilt = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    _ <- fakeGhc bin
    compositor <- fakeCompositor bin
    (code, _) <- runFrontDoor scratch
    code @?= ExitSuccess
    let wm = slotBinary (layoutSlot (layoutOf (standInEnv env)))
    startedNestedWith compositor [wm]
    isWm "new wm" wm

{- | The fake compositor ran once, started as the front door starts a
nested session with the WM @wm@ after a failed build: the failed result,
as JSON, follows @--build-failed@ and precedes @--wm@. Its message
holds a measured duration, so the test decodes it and checks its fields.
-}
startedFailedWith :: (HasCallStack) => FilePath -> [String] -> FilePath -> Assertion
startedFailedWith compositor wm logPath = do
    result <- startedAfterFailure compositor wm
    field "failure" result @?= textField "step-failed"
    field "log" result @?= Just (Aeson.String (T.pack logPath))
    message <- assertMatch "the failed result's message" (matching "a text" (\case Just (Aeson.String message) -> Just message; _ -> Nothing)) (field "message" result)
    assertContains "the failed result's message" "ghc --make" (T.unpack message)

{- | The failed result that the fake compositor got, once it ran once,
started as the front door starts a nested session with the WM @wm@
after a failed build: the failed result, as JSON, follows
@--build-failed@ and precedes @--wm@.
-}
startedAfterFailure :: (HasCallStack) => FilePath -> [String] -> IO Aeson.Value
startedAfterFailure compositor wm = do
    self <- getExecutablePath
    call <- assertOne "the fake compositor's calls" =<< fakeToolCalls compositor
    let (headArgs, rest) = splitAt 4 (callArgs call)
        (lineAndWm, wmArgs) = splitAt 2 rest
    headArgs @?= ["--nested", "--build", self, "--build-failed"]
    line <- assertMatch "the failed result before --wm" (matching "the failed result and --wm" (\case [line, "--wm"] -> Just line; _ -> Nothing)) lineAndWm
    wmArgs @?= wm
    result <- jsonLine line
    field "result" result @?= textField "failed"
    pure result

{- | Bare @wmonad@ with the variable @given@ set to @value@, and the other
of the two unset, becomes the compositor with the built WM, as
@wmonad --nested@ does.
-}
bareStartsNested :: (HasCallStack) => String -> String -> Assertion
bareStartsNested given value = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    _ <- fakeGhc bin
    compositor <- fakeCompositor bin
    (code, _) <- runFrontDoorAs "front-door-bare" [(given, value)] scratch
    code @?= ExitSuccess
    startedNestedWith compositor [slotBinary (layoutSlot (layoutOf (standInEnv env)))]

bareRefusesTerminal :: Assertion
bareRefusesTerminal = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    ghc <- fakeGhc bin
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoorAs "front-door-bare" [] scratch
    code @?= ExitFailure 1
    assertContains "the stderr" "wmonad: error: neither DISPLAY nor WAYLAND_DISPLAY is set" err
    assertContains "the stderr" "milestone M4a" err
    fakeToolCalls compositor >>= (@?= [])
    fakeToolCalls ghc >>= (@?= [])

startsLastGood :: Assertion
startsLastGood = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs: parse error'\nexit 1"
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoor scratch
    code @?= ExitSuccess
    startedFailedWith compositor [old] (layoutFailedLog (layoutOf (standInEnv env)))
    assertContains "the stderr" "wmonad.hs: parse error" err
    assertContains "the stderr" "wmonad: error: ghc --make" err
    assertContains "the stderr" "wmonad: warning: starting the last WM that built" err

{- | A failed build from a home past ASCII starts the last WM that
built, with the failed result's log as written: the @--build-failed@
line is a @String@ for @executeFile@, so its JSON bytes must decode as
UTF-8, not as Latin-1, or every non-ASCII byte doubles on the way out.
-}
startsLastGoodUtf8Home :: Assertion
startsLastGoodUtf8Home = startsLastGoodPastAscii []

{- | A failed build from a home past ASCII under the C locale starts
the last WM that built, with the failed result's log as written. Under
the C locale the filesystem encoding is ASCII, so the home read from the
environment holds surrogate escapes for its non-ASCII bytes. The
@--build-failed@ line must still encode for @executeFile@, and its
@log@ must decode to the real path.
-}
startsLastGoodCLocale :: Assertion
startsLastGoodCLocale = startsLastGoodPastAscii [("LC_ALL", "C"), ("LANG", "C")]

{- | A failed build from a home past ASCII, with these variables set,
starts the last WM that built, with the failed result's log as written.
-}
startsLastGoodPastAscii :: (HasCallStack) => [(String, String)] -> Assertion
startsLastGoodPastAscii extra = withScratch $ \(env, bin) -> do
    let home = envHome env </> "café"
        homeEnv = env{envHome = home}
    createDirectoryIfMissing True home
    standInConfigFile homeEnv
    old <- earlierWm (standInEnv homeEnv)
    _ <- writeFakeTool bin "ghc" "echo 'wmonad.hs: parse error'\nexit 1"
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoorWith extra (homeEnv, bin)
    code @?= ExitSuccess
    startedFailedWith compositor [old] (layoutFailedLog (layoutOf (standInEnv homeEnv)))
    assertContains "the stderr" "wmonad: warning: starting the last WM that built" err

{- | An event line and the results @buildResult@ words under the C
locale, whose filesystem encoding is ASCII: a path past ASCII in the
event's @message@, in the @log@, the @message@ and the @wm@ comes
back as written, a byte that is not UTF-8 shows as U+FFFD, a literal
past ASCII in a @message@ beside a path past ASCII comes back as
written, and each line for @executeFile@ is ASCII.
-}
buildResultUnderCLocale :: Assertion
buildResultUnderCLocale = do
    (code, out, _) <- runRole "front-door-build-result" [("LC_ALL", "C"), ("LANG", "C")]
    code @?= ExitSuccess
    (eventLine, cafeLine, untextLine, builtLine, noConfigLine, literalLine) <- assertMatch "the build-result lines" (matching "six lines" (\case [event, cafe, untext, built, noConfig, literal] -> Just (event, cafe, untext, built, noConfig, literal); _ -> Nothing)) (lines out)
    event <- asciiResult eventLine
    field "event" event @?= textField "notice"
    field "message" event @?= textField "building /home/café/config with ghc"
    cafe <- asciiResult cafeLine
    field "result" cafe @?= textField "failed"
    field "log" cafe @?= textField "/home/café/logs/build-error.log"
    field "message" cafe @?= textField "cannot write /home/café/state: permission denied."
    untext <- asciiResult untextLine
    field "log" untext @?= textField "/home/\xFFFD/log"
    field "message" untext @?= textField "cannot write /home/\xFFFD/state: permission denied."
    built <- asciiResult builtLine
    field "result" built @?= textField "built"
    field "wm" built @?= Just (Aeson.toJSON ["/home/café/wm" :: String])
    noConfig <- asciiResult noConfigLine
    field "result" noConfig @?= textField "no-config"
    field "message" noConfig @?= textField "cannot build /home/café/config: no config."
    field "wm" noConfig @?= Just (Aeson.toJSON ["/home/café/front-door", "stock-wm" :: String])
    literal <- asciiResult literalLine
    field "result" literal @?= textField "failed"
    field "log" literal @?= textField "/home/café/logs/build-error.log"
    field "message" literal @?= textField "cannot write /home/café/state — é: permission denied."
  where
    -- A line is ASCII, and decodes to the value it words.
    asciiResult :: (HasCallStack) => String -> IO Aeson.Value
    asciiResult line = do
        assertAll "the line" (satisfying "an ASCII character" (\c -> ord c < 128)) line
        jsonLine line

asciiLineEscapesAstral :: Assertion
asciiLineEscapesAstral =
    asciiLine (Aeson.String (T.pack ['a', chr 0x1F600, 'b']))
        @?= "\"a\\ud83d\\ude00b\""

startsStock :: Assertion
startsStock = withScratch $ \scratch@(_, bin) -> do
    ghc <- fakeGhc bin
    compositor <- fakeCompositor bin
    self <- getExecutablePath
    (code, err) <- runFrontDoor scratch
    code @?= ExitSuccess
    startedNestedWith compositor [self, stockWmRole]
    fakeToolCalls ghc >>= (@?= [])
    assertContains "the stderr" "~/wmonad has no wmonad.hs and no executable build script, so wmonad is starting the stock WM" err
    assertContains "the stderr" "import WMonad (defaultConfig, wmonad)" err

-- | The front door's own main as the compositor starts the stock WM: it joins with its hello.
runsStock :: Assertion
runsStock = withStandIn "front-door-stock-wm" $ \socket _ -> do
    hello <- withinDeadline (pure "waiting for the stock WM's hello") (recvExactly (BS.length helloBytes) socket)
    hello @?= helloBytes

exitsWithoutWm :: Assertion
exitsWithoutWm = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    _ <- writeFakeTool bin "ghc" "exit 1"
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoor scratch
    code @?= ExitFailure 1
    fakeToolCalls compositor >>= (@?= [])
    assertContains "the stderr" "wmonad: error: ghc --make" err
    assertNotContains "the stderr" "starting the last WM" err

showsUtf8Log :: Assertion
showsUtf8Log = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    old <- earlierWm (standInEnv env)
    -- GHC quotes names in UTF-8: \226\128\152 and \226\128\153 are its quotes.
    _ <- writeFakeTool bin "ghc" "printf 'Not in scope: \\342\\200\\230oops\\342\\200\\231\\n'\nexit 1"
    compositor <- fakeCompositor bin
    (code, err) <- runFrontDoorWith [("LANG", "C"), ("LC_ALL", "C")] scratch
    code @?= ExitSuccess
    startedFailedWith compositor [old] (layoutFailedLog (layoutOf (standInEnv env)))
    assertContains "the stderr" "Not in scope: \226\128\152oops" err

exitsWithoutCompositor :: Assertion
exitsWithoutCompositor = withScratch $ \scratch@(env, bin) -> do
    standInConfigFile env
    ghc <- fakeGhc bin
    (code, err) <- runFrontDoor scratch
    code @?= ExitFailure 1
    fakeToolCalls ghc >>= (@?= [])
    assertContains "the stderr" "wmonad-compositor is not on PATH" err
    doesFileExist (slotBinary (layoutSlot (layoutOf (standInEnv env)))) >>= (@?= False)
