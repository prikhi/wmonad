{- | @wmonad version@: its parse, the front door's own lines, and the
compositor's line read from a fake compositor on the search path.
-}
module VersionTest (tests) where

import System.Directory (createDirectoryIfMissing)
import System.FilePath ((</>))
import System.IO.Temp (withSystemTempDirectory)
import Test.Assert (assertContains, assertLeft, assertRight)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Cli (Command (ShowVersion), parseCommand)
import WMonad.Cli.Version
import WMonad.Protocol.Generated.Version (major, minor)
import WMonad.Test.FakeTool (Call (callArgs), fakeToolCalls, writeFakeTool)

tests :: TestTree
tests =
    testGroup
        "Version"
        [ testCase "wmonad version and wmonad --version ask for the versions" parses
        , testCase "the front door names its version, the library's, GHC's and the protocol's" own
        , -- These run a fake compositor.
          localOption (mkTimeout 10_000_000) $
            testGroup
                "compositor"
                [ testCase "the compositor's line is the first line it prints" compositorLine
                , testCase "a compositor missing from the search path is refused" missing
                , testCase "a compositor that fails --version is refused with its output" failing
                ]
        ]

parses :: Assertion
parses = do
    parseCommand ["version"] @?= Right ShowVersion
    parseCommand ["--version"] @?= Right ShowVersion
    _ <- assertLeft "the parse of version with an argument" (parseCommand ["version", "now"])
    pure ()

own :: Assertion
own = do
    map (takeWhile (/= ' ')) ownLines @?= ["wmonad", "library", "ghc", "protocol"]
    last ownLines @?= "protocol " <> show major <> "." <> show minor

-- | A scratch search path, the one folder a fake compositor goes in.
withPath :: (FilePath -> IO a) -> IO a
withPath test = withSystemTempDirectory "wmonad-version" $ \dir -> do
    let bin = dir </> "bin"
    createDirectoryIfMissing True bin
    test bin

compositorLine :: Assertion
compositorLine = withPath $ \bin -> do
    compositor <- writeFakeTool bin "wmonad-compositor" "echo 'wmonad-compositor 9.9.9, protocol 1.0'; echo more"
    version <- readCompositorVersion [bin]
    version @?= CompositorLine "wmonad-compositor 9.9.9, protocol 1.0"
    assertRight "the shown line" (describeCompositorVersion version)
        >>= (@?= "wmonad-compositor 9.9.9, protocol 1.0")
    fakeToolCalls compositor >>= (@?= [["--version"]]) . map callArgs

missing :: Assertion
missing = withPath $ \bin -> do
    version <- readCompositorVersion [bin]
    version @?= NoCompositor
    assertLeft "the refusal" (describeCompositorVersion version)
        >>= assertContains "the refusal" "wmonad-compositor is not on PATH"

failing :: Assertion
failing = withPath $ \bin -> do
    _ <- writeFakeTool bin "wmonad-compositor" "echo 'unknown flag' >&2; exit 2"
    version <- readCompositorVersion [bin]
    version @?= CompositorFailed 2 "unknown flag\n"
    assertLeft "the refusal" (describeCompositorVersion version)
        >>= assertContains "the refusal" "--version failed with exit code 2: unknown flag"
