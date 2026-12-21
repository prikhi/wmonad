-- | Tests of the @wmonad@ command line's parser.
module CliTest (tests) where

import Data.Either (isLeft)
import Data.List (isInfixOf)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (assertBool, testCase, (@?=))
import WMonad.Cli
import WMonad.Runtime.Control (Request (DumpState, Quit, Version))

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
    assertBool "an unknown subcommand" (isLeft (parseCommand ["frobnicate"]))
  where
    refused args fragment = case parseCommand args of
        Left message -> assertBool message (fragment `isInfixOf` message)
        Right command -> assertBool ("parsed: " <> show command) False

helpTexts :: IO ()
helpTexts = do
    assertBool "top help names msg" ("msg" `isInfixOf` helpFor TopHelp)
    assertBool "msg help lists the requests" ("version, quit, dump-state" `isInfixOf` helpFor MsgHelp)

teaching :: IO ()
teaching = do
    assertBool "msg usage" ("Usage: wmonad msg [OPTIONS] REQUEST" `isInfixOf` refusalTeaching ["msg", "bogus"])
    assertBool "msg help" ("wmonad msg --help" `isInfixOf` refusalTeaching ["msg", "bogus"])
    assertBool "top usage" ("Usage: wmonad [COMMAND]" `isInfixOf` refusalTeaching ["frobnicate"])
    assertBool "top help" ("Run `wmonad --help`" `isInfixOf` refusalTeaching ["frobnicate"])
