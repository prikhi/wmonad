-- | Tests of the @wmonad@ command line's parser.
module CliTest (tests) where

import Data.Either (isLeft)
import Data.Text qualified as T
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (assertBool, testCase, (@?=))
import WMonad.Cli
import WMonad.Runtime.Control (
    LevelChange (ResetLevels, SetLevels, ShowLevels),
    Request (DumpState, LogLevel, Quit, Version),
 )
import WMonad.Test.Assert (assertInfix)

tests :: TestTree
tests =
    testGroup
        "Cli"
        [ testCase "each request parses by its name" requestsParse
        , testCase "help comes from bare wmonad and from --help" helpFlags
        , testCase "a wrong command line is refused with its reason" refusals
        , testCase "each help names what it covers" helpTexts
        , testCase "a refusal teaches the command it stopped in" teaching
        ]

requestsParse :: IO ()
requestsParse = do
    parseCommand ["msg", "version"] @?= Right (Send Version)
    parseCommand ["msg", "quit"] @?= Right (Send Quit)
    parseCommand ["msg", "dump-state"] @?= Right (Send DumpState)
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
    parseCommand [] @?= Right (ShowHelp TopHelp)
    parseCommand ["--help"] @?= Right (ShowHelp TopHelp)
    parseCommand ["msg", "--help"] @?= Right (ShowHelp MsgHelp)

refusals :: IO ()
refusals = do
    refused ["msg"] "needs a REQUEST"
    refused ["msg", "bogus"] "unknown request \"bogus\""
    refused ["msg", "version", "quit"] "takes one REQUEST"
    refused ["msg", "log-level", "comp=debug", "--reset"] "DIRECTIVES or --reset, not both"
    refused ["msg", "quit", "--reset"] "--reset is for wmonad msg log-level only, not quit"
    refused ["msg", "version", "comp=debug"] "version takes no DIRECTIVES"
    refused ["msg", "--reset"] "needs a REQUEST"
    assertBool "an unknown subcommand" (isLeft (parseCommand ["frobnicate"]))
  where
    refused args fragment = case parseCommand args of
        Left message -> assertInfix fragment message
        Right command -> assertBool ("parsed: " <> show command) False

helpTexts :: IO ()
helpTexts = do
    assertInfix "msg" (helpFor TopHelp)
    assertInfix "version, quit, dump-state, log-level" (helpFor MsgHelp)
    assertInfix "--reset" (helpFor MsgHelp)

teaching :: IO ()
teaching = do
    assertInfix "Usage: wmonad msg [OPTIONS] REQUEST" (refusalTeaching ["msg", "bogus"])
    assertInfix "wmonad msg --help" (refusalTeaching ["msg", "bogus"])
    assertInfix "Usage: wmonad [COMMAND]" (refusalTeaching ["frobnicate"])
    assertInfix "Run `wmonad --help`" (refusalTeaching ["frobnicate"])
