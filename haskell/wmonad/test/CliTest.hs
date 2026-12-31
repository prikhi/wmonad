-- | Tests of the @wmonad@ command line's parser.
module CliTest (tests) where

import Data.Text qualified as T
import GHC.Stack (HasCallStack)
import Test.Assert (assertContains, assertLeft, assertLeft_, assertNotContains, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Cli
import WMonad.Cli.Control (
    LevelChange (ResetLevels, SetLevels, ShowLevels),
    Request (DumpState, DumpTrace, Errors, LogLevel, Quit, Settled, Version),
 )

tests :: TestTree
tests =
    testGroup
        "Cli"
        [ testCase "each request parses by its name" requestsParse
        , testCase "help comes from --help, and bare wmonad starts a session" helpFlags
        , testCase "bare wmonad starts nested under X11 or Wayland, and refuses a bare terminal" bareBackend
        , testCase "a wrong command line is refused with its reason" refusals
        , testCase "each help names what it covers" helpTexts
        , testCase "a refusal teaches the command it stopped in" teaching
        , testCase "stock-wm runs the stock WM and stays out of the help" stockWm
        , testCase "log hands every word after it to the compositor" logWords
        , testCase "build reads --json and nothing else" buildFlags
        ]

buildFlags :: IO ()
buildFlags = do
    parseCommand ["build"] @?= Right (BuildConfig BuildText)
    parseCommand ["build", "--json"] @?= Right (BuildConfig BuildJson)
    parseCommand ["build", "--help"] @?= Right (ShowHelp BuildHelp)
    assertLeft_ "build with a word" (parseCommand ["build", "now"])
    assertContains "the top help" "build" (helpFor TopHelp)
    assertContains "the help of build" "--json" (helpFor BuildHelp)

requestsParse :: IO ()
requestsParse = do
    parseCommand ["msg", "version"] @?= Right (Send Version)
    parseCommand ["msg", "quit"] @?= Right (Send Quit)
    parseCommand ["msg", "dump-state"] @?= Right (Send DumpState)
    parseCommand ["msg", "settled"] @?= Right (Send Settled)
    parseCommand ["msg", "dump-trace"] @?= Right (Send DumpTrace)
    parseCommand ["msg", "errors"] @?= Right (Send Errors)
    parseCommand ["msg", "log-level"] @?= Right (Send (LogLevel ShowLevels))
    parseCommand ["msg", "log-level", "comp.input=debug"] @?= sets "comp.input=debug"
    -- Directives given as several words join into one list.
    parseCommand ["msg", "log-level", "comp.input=debug", "wm=trace"]
        @?= sets "comp.input=debug,wm=trace"
    parseCommand ["msg", "log-level", "--reset"] @?= Right (Send (LogLevel ResetLevels))
    parseCommand ["msg", "--reset", "log-level"] @?= Right (Send (LogLevel ResetLevels))

-- | A @log-level@ request that sets these directives.
sets :: String -> Either String Command
sets = Right . Send . LogLevel . SetLevels . T.pack

helpFlags :: IO ()
helpFlags = do
    parseCommand [] @?= Right StartFromEnvironment
    parseCommand ["--help"] @?= Right (ShowHelp TopHelp)
    parseCommand ["msg", "--help"] @?= Right (ShowHelp MsgHelp)
    parseCommand ["version", "--help"] @?= Right (ShowHelp VersionHelp)

refusals :: IO ()
refusals = do
    refused ["msg"] "needs a REQUEST"
    refused ["msg", "bogus"] "unknown request \"bogus\""
    refused ["msg", "version", "quit"] "takes one REQUEST"
    refused ["msg", "log-level", "comp=debug", "--reset"] "DIRECTIVES or --reset, not both"
    refused ["msg", "quit", "--reset"] "--reset is for wmonad msg log-level only, not quit"
    refused ["msg", "version", "comp=debug"] "version takes no DIRECTIVES"
    refused ["msg", "--reset"] "needs a REQUEST"
    assertLeft_ "the parse of an unknown subcommand" (parseCommand ["frobnicate"])
  where
    refused :: (HasCallStack) => [String] -> String -> IO ()
    refused args fragment =
        withDetail (unwords args) (assertLeft "the parse of a refused command" (parseCommand args) >>= assertContains "the refusal of the command" fragment)

helpTexts :: IO ()
helpTexts = do
    assertContains "the top help" "msg" (helpFor TopHelp)
    assertContains "the top help" "version" (helpFor TopHelp)
    assertContains "the top help" "--nested" (helpFor TopHelp)
    assertContains "the top help" "With no command, wmonad builds the config" (helpFor TopHelp)
    assertContains "the top help" "when DISPLAY or WAYLAND_DISPLAY is set" (helpFor TopHelp)
    assertContains "the help of version" "the compositor on PATH" (helpFor VersionHelp)
    -- The help wraps at a column, so its words are checked with the
    -- breaks between them taken out.
    let msgHelp = unwords (words (helpFor MsgHelp))
    assertContains "the help of msg" "version, quit, dump-state, log-level" msgHelp
    assertContains "the help of msg" "--reset" msgHelp
    assertContains "the help of msg" "3 when the session cannot be found" msgHelp
    assertContains "the help of msg" "dump-trace writes the flight recorder's ring to a trace file" msgHelp
    assertContains "the help of msg" "errors prints the errors and warnings the compositor kept, newest last" msgHelp

bareBackend :: IO ()
bareBackend = do
    backendFromEnvironment (Just ":0") Nothing @?= Right Nested
    backendFromEnvironment Nothing (Just "wayland-1") @?= Right Nested
    backendFromEnvironment (Just ":0") (Just "wayland-1") @?= Right Nested
    reason <- assertLeft "the backend of a bare terminal" (backendFromEnvironment Nothing Nothing)
    assertContains "the reason" "neither DISPLAY nor WAYLAND_DISPLAY is set" reason
    assertContains "the reason" "milestone M4a" reason
    assertContains "the reason" "`wmonad --nested`" reason

teaching :: IO ()
teaching = do
    assertContains "what a refused msg teaches" "Usage: wmonad msg [OPTIONS] REQUEST" (refusalTeaching ["msg", "bogus"])
    assertContains "what a refused msg teaches" "wmonad msg --help" (refusalTeaching ["msg", "bogus"])
    assertContains "what a refused command teaches" "Usage: wmonad [COMMAND]" (refusalTeaching ["frobnicate"])
    assertContains "what a refused command teaches" "Run `wmonad --help`" (refusalTeaching ["frobnicate"])

stockWm :: IO ()
stockWm = do
    parseCommand [stockWmRole] @?= Right RunStockWm
    -- Only alone: with another word it is no command.
    assertLeft_ "the parse of stock-wm with a word after it" (parseCommand [stockWmRole, "now"])
    -- Positive control: the help names the commands it shows.
    assertContains "the help of wmonad" "msg" (helpFor TopHelp)
    assertNotContains "the help of wmonad" stockWmRole (helpFor TopHelp)

logWords :: IO ()
logWords = do
    parseCommand ["log"] @?= Right (ShowLog [])
    parseCommand ["log", "--json", "--last", "3", "--since", "5m"]
        @?= Right (ShowLog ["--json", "--last", "3", "--since", "5m"])
    -- The compositor prints the help of its log command, and refuses its own wrong flags.
    parseCommand ["log", "--help"] @?= Right (ShowLog ["--help"])
    parseCommand ["log", "--bogus"] @?= Right (ShowLog ["--bogus"])
    assertContains "the top help" "Show the running session's log, or the last session's" (helpFor TopHelp)
    -- A prefix of the subcommand reaches its mode: its words still pass on.
    parseCommand ["lo"] @?= Right (ShowLog [])
    parseCommand ["lo", "extra"] @?= Right (ShowLog ["extra"])
