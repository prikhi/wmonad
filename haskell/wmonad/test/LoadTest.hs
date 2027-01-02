{-# LANGUAGE OverloadedStrings #-}

{- | The config's load (#51): before the WM serves its session, it forces
the config's values and checks its keymap. Each error is a diagnostic:
a plain string that is no key, a keysym name xkbcommon does not have, a
key bound twice, a reserved chord and a value that throws or never ends.
A config that fails to load answers its first cycle with them and exits
as a failed start, and @--check@ prints them and exits 1. Stand-ins run
'runWm', so the WM's own argument and exit code are what the tests see.
-}
module LoadTest (tests, standIns) where

import Control.Exception (throw)
import Control.Monad (void)
import Data.Bits ((.|.))
import Data.Foldable (for_, toList)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (fromMaybe)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import Effectful (runEff)
import GHC.Stack (HasCallStack)
import Network.Socket (close)
import System.Directory (getPermissions, setOwnerWritable, setPermissions)
import System.Environment (lookupEnv, withArgs)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath ((</>))
import System.IO.Temp (withSystemTempDirectory)
import System.Process.Typed (waitExitCode)
import Test.Assert (assertContains, assertLeft, assertLength, assertNotContains, assertOne, assertRight, assertRight_)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core (Config (configKeys, configLayouts, configStepBudget, configTags), defaultConfig)
import WMonad.Core.Budget (StepBudget, stepBudget)
import WMonad.Core.Key (Key, ctrl, modKey, shift, (#))
import WMonad.Core.Keymap (Binding (bindingAction), bind)
import WMonad.Core.Keysyms (xK_Escape, xK_b, xK_q, xK_x)
import WMonad.Core.Layout (named, tall)
import WMonad.Core.Model.Tag (defaultTagNames)
import WMonad.Protocol.Generated.Log (LogLocation (LogLocation))
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Runtime.Check (readCheckReport)
import WMonad.Runtime.Diagnostic (
    Code (CodeConfigValueRanPast, CodeConfigValueThrew, CodeKeyBoundTwice, CodeKeyNotAKey, CodeKeyReserved, CodeKeyUnknownName),
    Diagnostic (diagnosticCode, diagnosticLocation, diagnosticNext, diagnosticSubject, diagnosticWhat),
 )
import WMonad.Runtime.Load (loadConfig)
import WMonad.Runtime.Run (runWm)
import WMonad.Runtime.StepTimer (Budgeted (Ended, PastBudget), runStepsScripted, runStepsTaking)
import WMonad.Test (madeAt, valid)
import WMonad.Test.FakeCompositor (joinFake, manageCycle, setLogFilter)
import WMonad.Test.Session (connected, opened)
import WMonad.Test.StandIn (runRole, withStandIn)

tests :: TestTree
tests =
    testGroup
        "Load"
        [ testCase "a config with distinct keys loads" cleanLoads
        , testCase "a plain string that is no key fails to load, naming the string and its binding's place" notAKey
        , testCase "a keysym name xkbcommon does not have has a code of its own" unknownName
        , testCase "a key bound twice fails to load once, at its first binding, naming the other" boundTwice
        , testCase "a key bound three times fails to load once, naming each binding's place" boundThrice
        , testCase "a reserved chord bound twice fails to load as reserved and as bound twice, at its first binding" reservedTwice
        , testCase "a reserved chord bound twice says to give every binding another key" reservedTwiceNext
        , testCase "a reserved chord fails to load" reserved
        , testCase "every error of the keys comes in one pass" onePass
        , testCase "a value of the config that throws fails to load, naming the value" valueThrows
        , testCase "a binding's field that throws fails to load at the binding's place" fieldThrows
        , testCase "a binding whose action, description or group throws still has its key checked" failedFieldKeyChecked
        , testCase "a layout's name that throws fails to load, naming the layouts" layoutThrows
        , testCase "a list of keys that throws fails to load, naming the keys" keysThrow
        , testCase "a value that runs past the step budget fails to load" valueRunsPast
        , testCase "a config that throws when it is forced fails to load whole" configThrows
        , -- These start stand-ins and wait on them.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "run"
                [ testCase "a WM whose keymap fails to load answers its first cycle with each diagnostic, and exits 1" badKeysAnswer
                , testCase "a WM whose value fails to load answers its first cycle with its diagnostic, and exits 1" badValueAnswer
                , testCase "--check on a config that loads reports no diagnostic and exits 0" checkClean
                , testCase "--check on a config that fails to load reports each diagnostic and exits 1" checkBadKeys
                , testCase "--check on a value that fails to load reports its diagnostic and exits 1" checkBadValue
                , testCase "--check whose report cannot be written says why in words, and exits as the config loads" checkReportNotWritten
                ]
        ]

-- | The stand-ins of this module: their roles, and what each runs.
standIns :: [(String, IO ())]
standIns =
    [ ("load-bad-keys", runWm badKeys)
    , ("load-bad-value", runWm badValue)
    , ("check-clean", checking clean)
    , ("check-bad-keys", checking badKeys)
    , ("check-bad-value", checking badValue)
    ]

-- | The variable that names the report of a checking stand-in.
reportVariable :: String
reportVariable = "WMONAD_TEST_REPORT"

-- | Run the WM with the config as @--check@ runs it, with the report that 'reportVariable' names.
checking :: Config -> IO ()
checking config = do
    report <- fromMaybe "report" <$> lookupEnv reportVariable
    withArgs ["--check", report] (runWm config)

{- | Run the checking stand-in of @role@, and give its exit code, the text
of its report, and what it printed on stdout.
-}
runCheck :: (HasCallStack) => String -> IO (ExitCode, String, String)
runCheck role = withSystemTempDirectory "wmonad-check" $ \folder -> do
    let report = folder </> "report"
    (code, out, _) <- runRole role [(reportVariable, report)]
    written <- readFile report
    pure (code, length written `seq` written, out)

-- | A step budget of an hour, so no stall of a busy machine stops a value.
anHour :: StepBudget
anHour = valid (stepBudget 3_600_000)

-- | The default config with these keys, each a binding that does nothing, and a step budget of an hour.
keyed :: [(Key, Text)] -> Config
keyed keys = defaultConfig{configKeys = [bind bound description "a group" (pure ()) | (bound, description) <- keys], configStepBudget = anHour}

-- | A config whose keys load.
clean :: Config
clean = keyed [(modKey # xK_x, "x"), (modKey .|. shift # xK_x, "shifted x"), (ctrl # xK_b, "b")]

-- | The line of each binding of 'badKeys', in its order.
badKeyLines :: [Word32]

{- | A config with one binding of each error of the keys: a string that is
no key, an unknown name, a key bound twice and a reserved chord.
-}
badKeys :: Config
(badKeys, badKeyLines) = (defaultConfig{configKeys = map fst made, configStepBudget = anHour}, map snd made)
  where
    made =
        [ madeAt (bind "M-Q-x" "bad string" "a group" (pure ()))
        , madeAt (bind "M-<Rteurn>" "misspelt name" "a group" (pure ()))
        , madeAt (bind (modKey # xK_b) "first b" "a group" (pure ()))
        , madeAt (bind "M-b" "second b" "a group" (pure ()))
        , madeAt (bind (ctrl .|. modKey # xK_Escape) "revert" "a group" (pure ()))
        ]

-- | A config whose tags hold a name that throws.
badValue :: Config
badValue = defaultConfig{configTags = NonEmpty.head defaultTagNames :| [throw (userError "a tag that throws")], configStepBudget = anHour}

-- | The file of this module, as the places of its bindings name it.
here :: Text
here = "test/LoadTest.hs"

-- | The config's load, with every value forced at once.
loaded :: Config -> IO (Either (NonEmpty Diagnostic) ())
loaded config = fmap void (runEff (runStepsTaking 0 (loadConfig config)))

-- | The diagnostics of a config that fails to load.
failures :: (HasCallStack) => Config -> IO [Diagnostic]
failures config = toList <$> (assertLeft "the load of the config" =<< loaded config)

-- | The code, subject and location of a diagnostic.
summary :: Diagnostic -> (Code, Maybe Text, Maybe LogLocation)
summary d = (diagnosticCode d, diagnosticSubject d, diagnosticLocation d)

-- | The place of the binding at the line of this module.
at :: Word32 -> Maybe LogLocation
at = Just . LogLocation here

cleanLoads :: Assertion
cleanLoads = assertRight_ "the load of distinct keys" =<< loaded clean

notAKey :: Assertion
notAKey = do
    let (config, line) = madeAt (keyed' (bind "M-Q-x" "bad string" "a group" (pure ())))
    found <- failures config
    map summary found @?= [(CodeKeyNotAKey, Just "\"M-Q-x\" (bad string)", at line)]
    d <- assertOne' found
    assertContains "the diagnostic's text" ("the binding at test/LoadTest.hs:" <> show line) (textOf (diagnosticWhat d))
    assertContains "the diagnostic's text" "not a key: \"M-Q-x\" (more than one character" (textOf (diagnosticWhat d))
    assertContains "the diagnostic's next step" "then rebuild the config" (textOf (diagnosticNext d))
  where
    keyed' binding = defaultConfig{configKeys = [binding], configStepBudget = anHour}

unknownName :: Assertion
unknownName = do
    let (binding, line) = madeAt (bind "M-<Rteurn>" "misspelt" "a group" (pure ()))
    found <- failures defaultConfig{configKeys = [binding]}
    map summary found @?= [(CodeKeyUnknownName, Just "\"M-<Rteurn>\" (misspelt)", at line)]
    d <- assertOne' found
    assertContains "the diagnostic's text" "not a key name: \"Rteurn\"" (textOf (diagnosticWhat d))

boundTwice :: Assertion
boundTwice = do
    let (first, firstLine) = madeAt (bind "M-B" "capital b" "a group" (pure ()))
        (again, againLine) = madeAt (bind (modKey .|. shift # xK_b) "shifted b" "a group" (pure ()))
    found <- failures defaultConfig{configKeys = [first, again]}
    map summary found @?= [(CodeKeyBoundTwice, Just "\"M-B\" (capital b)", at firstLine)]
    d <- assertOne' found
    -- The text names the key as the first binding wrote it, then as the check compares it,
    -- and the key of a later binding that wrote it in another way.
    assertContains "the diagnostic's text" ("The key M-B, which is M-S-b, is bound more than once, so the config fails to load: by the binding at test/LoadTest.hs:" <> show firstLine <> ", then by the binding at test/LoadTest.hs:" <> show againLine <> " as M-S-b.") (textOf (diagnosticWhat d))
    assertContains "the diagnostic's next step" "Keep one of the key's bindings" (textOf (diagnosticNext d))

boundThrice :: Assertion
boundThrice = do
    let (one, oneLine) = madeAt (bind (modKey # xK_b) "one" "a group" (pure ()))
        (two, twoLine) = madeAt (bind "M-b" "two" "a group" (pure ()))
        (three, threeLine) = madeAt (bind (modKey # xK_b) "three" "a group" (pure ()))
    found <- failures defaultConfig{configKeys = [one, two, three]}
    map summary found @?= [(CodeKeyBoundTwice, Just "\"M-b\" (one)", at oneLine)]
    d <- assertOne' found
    assertContains "the diagnostic's text" ("by the binding at test/LoadTest.hs:" <> show oneLine <> ", then by the binding at test/LoadTest.hs:" <> show twoLine <> " and the binding at test/LoadTest.hs:" <> show threeLine <> ".") (textOf (diagnosticWhat d))

reservedTwice :: Assertion
reservedTwice = do
    let (restart, restartLine) = madeAt (bind (modKey # xK_q) "restart" "a group" (pure ()))
        (again, againLine) = madeAt (bind "M-q" "restart again" "a group" (pure ()))
    found <- failures defaultConfig{configKeys = [restart, again]}
    map summary found
        @?= [ (CodeKeyReserved, Just "\"M-q\" (restart)", at restartLine)
            , (CodeKeyBoundTwice, Just "\"M-q\" (restart)", at restartLine)
            ]
    twice <- assertOne "the bound-twice error" [d | d <- found, diagnosticCode d == CodeKeyBoundTwice]
    assertContains "the bound-twice text" ("then by the binding at test/LoadTest.hs:" <> show againLine) (textOf (diagnosticWhat twice))

reservedTwiceNext :: Assertion
reservedTwiceNext = do
    let restart = bind (modKey # xK_q) "restart" "a group" (pure ())
        again = bind "M-q" "restart again" "a group" (pure ())
    found <- failures defaultConfig{configKeys = [restart, again]}
    twice <- assertOne "the bound-twice error" [d | d <- found, diagnosticCode d == CodeKeyBoundTwice]
    -- Keeping any binding of a reserved chord still fails the load.
    assertContains "the bound-twice next step" "Give every binding of the key another key" (textOf (diagnosticNext twice))
    assertNotContains "the bound-twice next step" "Keep one" (textOf (diagnosticNext twice))

reserved :: Assertion
reserved = do
    let (restart, restartLine) = madeAt (bind (modKey # xK_q) "restart" "a group" (pure ()))
        (quit, quitLine) = madeAt (bind "M-S-q" "quit" "a group" (pure ()))
        (revert, revertLine) = madeAt (bind "C-M-<Escape>" "revert" "a group" (pure ()))
    found <- failures defaultConfig{configKeys = [restart, quit, revert]}
    map summary found
        @?= [ (CodeKeyReserved, Just "\"M-q\" (restart)", at restartLine)
            , (CodeKeyReserved, Just "\"M-S-q\" (quit)", at quitLine)
            , (CodeKeyReserved, Just "\"M-C-<Escape>\" (revert)", at revertLine)
            ]
    assertContains "the restart chord's text" "it rebuilds the config and restarts the WM" (concatMap (textOf . diagnosticWhat) found)

onePass :: Assertion
onePass = do
    found <- failures badKeys
    map summary found
        @?= zipWith
            (\(code, subject) line -> (code, Just subject, at line))
            [ (CodeKeyNotAKey, "\"M-Q-x\" (bad string)")
            , (CodeKeyUnknownName, "\"M-<Rteurn>\" (misspelt name)")
            , (CodeKeyBoundTwice, "\"M-b\" (first b)")
            , (CodeKeyReserved, "\"M-C-<Escape>\" (revert)")
            ]
            failingLines

{- | The lines of the bindings of 'badKeys' that fail: each but the second
of the two bindings of one key, whose error is at the first.
-}
failingLines :: [Word32]
failingLines = [line | (index, line) <- zip [0 :: Int ..] badKeyLines, index /= 3]

valueThrows :: Assertion
valueThrows = do
    found <- failures badValue
    map summary found @?= [(CodeConfigValueThrew, Just "the config's tags", Nothing)]
    d <- assertOne' found
    assertContains "the diagnostic's text" "The config's tags threw when the WM loaded the config, so the config fails to load: user error (a tag that throws)" (textOf (diagnosticWhat d))
    -- A config whose other values load is no error of the keys.
    assertRight_ "the load of the config's own tags" =<< loaded defaultConfig

fieldThrows :: Assertion
fieldThrows = do
    let (binding, line) = madeAt (bind (throw (userError "a key that throws")) (throw (userError "a description that throws")) (throw (userError "a group that throws")) (pure ()))
    found <- failures defaultConfig{configKeys = [binding]}
    map summary found
        @?= [ (CodeConfigValueThrew, Just "the description of the binding", at line)
            , (CodeConfigValueThrew, Just "the group of the binding", at line)
            , (CodeConfigValueThrew, Just "the key of the binding", at line)
            ]

failedFieldKeyChecked :: Assertion
failedFieldKeyChecked = do
    let (restart, restartLine) = madeAt (bind (modKey # xK_q) (throw (userError "a description that throws")) "a group" (pure ()))
        (first, firstLine) = madeAt (bind (modKey # xK_b) "first b" (throw (userError "a group that throws")) (pure ()))
        (again, againLine) = madeAt (bind "M-b" "second b" "a group" (pure ()))
        quit = (bind "M-S-q" "quit" "a group" (pure ())){bindingAction = throw (userError "an action that throws")}
    found <- failures defaultConfig{configKeys = [restart, first, again, quit]}
    -- The field's error and the key's come in the one pass: the values'
    -- first, then the keymap's, each at its binding's place.
    map summary found
        @?= [ (CodeConfigValueThrew, Just "the description of the binding", at restartLine)
            , (CodeConfigValueThrew, Just "the group of the binding", at firstLine)
            , (CodeConfigValueThrew, Just "a binding of the config's keys", Nothing)
            , (CodeKeyReserved, Just "\"M-q\"", at restartLine)
            , (CodeKeyBoundTwice, Just "\"M-b\" (first b)", at firstLine)
            , (CodeKeyReserved, Just "\"M-S-q\" (quit)", Nothing)
            ]
    twice <- assertOne "the bound-twice error" [d | d <- found, diagnosticCode d == CodeKeyBoundTwice]
    assertContains "the bound-twice text" ("then by the binding at test/LoadTest.hs:" <> show againLine) (textOf (diagnosticWhat twice))

layoutThrows :: Assertion
layoutThrows = do
    found <- failures defaultConfig{configLayouts = tall :| [named (throw (userError "a name that throws")) tall]}
    map summary found @?= [(CodeConfigValueThrew, Just "the config's layouts", Nothing)]

keysThrow :: Assertion
keysThrow = do
    found <- failures defaultConfig{configKeys = throw (userError "keys that throw")}
    map summary found @?= [(CodeConfigValueThrew, Just "the config's keys", Nothing)]

valueRunsPast :: Assertion
valueRunsPast = do
    -- The config forces, then its tags run past the budget, then the rest forces.
    outcome <- runEff (runStepsScripted [Ended (), PastBudget Nothing] (loadConfig defaultConfig))
    found <- toList <$> assertLeft "the load of tags that run past the budget" (void outcome)
    -- A run past the budget has a code of its own, apart from a throw.
    map summary found @?= [(CodeConfigValueRanPast, Just "the config's tags", Nothing)]
    d <- assertOne' found
    assertContains "the diagnostic's text" "The config's tags ran past the step budget of 50ms" (textOf (diagnosticWhat d))

configThrows :: Assertion
configThrows = do
    found <- failures (throw (userError "no config"))
    map summary found @?= [(CodeConfigValueThrew, Just "the config", Nothing)]

-- | The events of a cycle that connects an output and opens a window.
placing :: [S.Event]
placing = [connected, opened 1]

-- | The codes and subjects of the diagnostics among the commands.
diagnosticsOf :: [S.Command] -> [(Code, Maybe Text)]
diagnosticsOf commands = [(diagnosticCode d, diagnosticSubject d) | S.CommandDiagnostic d <- commands]

badKeysAnswer :: Assertion
badKeysAnswer = withStandIn "load-bad-keys" $ \socket wm -> do
    fake <- joinFake socket
    -- A compositor sends its log filter right after the hello.
    setLogFilter fake (L.LogFilterSet 1 L.ThresholdInfo [])
    answer <- assertRight "the answer to the first cycle" =<< manageCycle fake placing
    -- Each diagnostic and no other command: no config runs.
    assertLength "the commands of the answer" 4 answer
    map fst (diagnosticsOf answer) @?= [CodeKeyNotAKey, CodeKeyUnknownName, CodeKeyBoundTwice, CodeKeyReserved]
    waitExitCode wm >>= (@?= ExitFailure 1)
    close socket

badValueAnswer :: Assertion
badValueAnswer = withStandIn "load-bad-value" $ \socket wm -> do
    fake <- joinFake socket
    answer <- assertRight "the answer to the first cycle" =<< manageCycle fake placing
    diagnosticsOf answer @?= [(CodeConfigValueThrew, Just "the config's tags")]
    waitExitCode wm >>= (@?= ExitFailure 1)
    close socket

checkClean :: Assertion
checkClean = do
    (code, report, out) <- runCheck "check-clean"
    code @?= ExitSuccess
    assertRight "the report of the check" (readCheckReport report) >>= (@?= [])
    -- The check writes nothing on stdout.
    out @?= ""

checkBadKeys :: Assertion
checkBadKeys = do
    (code, report, out) <- runCheck "check-bad-keys"
    code @?= ExitFailure 1
    out @?= ""
    reported <- assertRight "the report of the check" (readCheckReport report)
    map diagnosticCode reported @?= [CodeKeyNotAKey, CodeKeyUnknownName, CodeKeyBoundTwice, CodeKeyReserved]
    map diagnosticLocation reported @?= map at failingLines

checkBadValue :: Assertion
checkBadValue = do
    (code, report, _) <- runCheck "check-bad-value"
    code @?= ExitFailure 1
    reported <- assertRight "the report of the check" (readCheckReport report)
    map diagnosticSubject reported @?= [Just "the config's tags"]

{- | A report the check cannot write over: the WM says why in words on
stderr, never GHC's form of the error with the function that raised it,
and its exit code still says that the config loads.
-}
checkReportNotWritten :: Assertion
checkReportNotWritten = withSystemTempDirectory "wmonad-check" $ \folder -> do
    let report = folder </> "report"
    writeFile report ""
    getPermissions report >>= setPermissions report . setOwnerWritable False
    (code, _, err) <- runRole "check-clean" [(reportVariable, report)]
    code @?= ExitSuccess
    assertContains "the stderr of the check" ("the check could not write its report to " <> report <> ": permission denied") err
    for_ ["withFile", "openFile", "(Permission denied)"] $ \shown ->
        assertNotContains "the stderr of the check" shown err

-- | The only diagnostic.
assertOne' :: (HasCallStack) => [Diagnostic] -> IO Diagnostic
assertOne' = assertOne "the diagnostics of the load"

-- | A text as a string, for the text assertions.
textOf :: Text -> String
textOf = Text.unpack
