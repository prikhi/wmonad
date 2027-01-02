{- | @wmonad version@: its parse, the front door's own lines, and the
compositor's line read from a fake compositor on the search path.
-}
module VersionTest (tests, standIns) where

import Data.Foldable (for_)
import System.Directory (createDirectoryIfMissing)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath ((</>))
import System.IO.Temp (withSystemTempDirectory)
import Test.Assert (assertContains, assertLeft, assertNotContains, assertRight)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Cli (Command (ShowVersion), parseCommand)
import WMonad.Cli.Version
import WMonad.Protocol.Generated.Version (major, minor)
import WMonad.Test.FakeTool (Call (callArgs), fakeToolCalls, writeExecutable, writeFakeTool)
import WMonad.Test.StandIn (runRole)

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
                , testCase "a compositor that prints nothing is refused" silent
                , testCase "a compositor that cannot start is refused with why, in words" cannotStart
                , testCase "a compositor that does not answer is stopped and refused" hangs
                , testCase "wmonad version prints every line and exits 0" printsAll
                , testCase "wmonad version without a compositor prints its own lines, then exits 1" exitsWithoutCompositor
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
    assertContains "the library line" ", built into this wmonad" (ownLines !! 1)
    assertContains "the ghc line" ", which built this wmonad" (ownLines !! 2)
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
    version <- readCompositorVersion 5 [bin]
    version @?= CompositorLine "wmonad-compositor 9.9.9, protocol 1.0"
    assertRight "the shown line" (describeCompositorVersion version)
        >>= (@?= "wmonad-compositor 9.9.9, protocol 1.0")
    fakeToolCalls compositor >>= (@?= [["--version"]]) . map callArgs

missing :: Assertion
missing = withPath $ \bin -> do
    version <- readCompositorVersion 5 [bin]
    version @?= NoCompositor
    assertLeft "the refusal" (describeCompositorVersion version)
        >>= assertContains "the refusal" "wmonad-compositor is not on PATH"

failing :: Assertion
failing = withPath $ \bin -> do
    _ <- writeFakeTool bin "wmonad-compositor" "echo 'unknown flag' >&2; exit 2"
    version <- readCompositorVersion 5 [bin]
    version @?= CompositorFailed 2 "unknown flag"
    assertLeft "the refusal" (describeCompositorVersion version)
        >>= assertContains "the refusal" "--version failed with exit code 2: unknown flag"

silent :: Assertion
silent = withPath $ \bin -> do
    _ <- writeFakeTool bin "wmonad-compositor" "exit 0"
    readCompositorVersion 5 [bin] >>= (@?= CompositorSilent)

{- | A compositor whose interpreter is missing cannot start: the refusal
says why in words, never GHC's form of the error with the functions that
raised it.
-}
cannotStart :: Assertion
cannotStart = withPath $ \bin -> do
    let compositor = bin </> "wmonad-compositor"
    writeExecutable compositor "#!/nonexistent/interpreter\n"
    version <- readCompositorVersion 5 [bin]
    version @?= CompositorFailed 127 "does not exist"
    refusal <- assertLeft "the refusal" (describeCompositorVersion version)
    assertContains "the refusal" "--version failed with exit code 127: does not exist" refusal
    for_ ["posix_spawn", "exec", "(No such file"] $ \shown ->
        assertNotContains "the refusal" shown refusal

hangs :: Assertion
hangs = withPath $ \bin -> do
    -- It ignores SIGTERM, so only a kill ends it.
    _ <- writeFakeTool bin "wmonad-compositor" "trap '' TERM; exec sleep 60"
    version <- readCompositorVersion 1 [bin]
    version @?= CompositorTimedOut 1
    assertLeft "the refusal" (describeCompositorVersion version)
        >>= assertContains "the refusal" "no answer within 1 s, so it was killed"

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns = [("version", versions)]

{- | Run @wmonad version@ as a stand-in with the search path, and give its
exit code, stdout and stderr.
-}
runVersion :: FilePath -> IO (ExitCode, String, String)
runVersion bin = runRole "version" [("PATH", bin)]

printsAll :: Assertion
printsAll = withPath $ \bin -> do
    _ <- writeFakeTool bin "wmonad-compositor" "echo 'wmonad-compositor 9.9.9, protocol 1.0'"
    (code, out, err) <- runVersion bin
    code @?= ExitSuccess
    lines out @?= ownLines <> ["wmonad-compositor 9.9.9, protocol 1.0"]
    err @?= ""

exitsWithoutCompositor :: Assertion
exitsWithoutCompositor = withPath $ \bin -> do
    (code, out, err) <- runVersion bin
    code @?= ExitFailure 1
    lines out @?= ownLines
    assertContains "the stderr" "wmonad: error: wmonad-compositor is not on PATH" err
