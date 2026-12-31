-- | Tests of the shared test helpers, so a helper that stops failing shows.
module WMonad.Test.SupportTest (tests, standIns) where

import Control.Concurrent.STM (TVar, atomically, check, newTVarIO, readTVar, readTVarIO, writeTVar)
import Control.Exception (ErrorCall, IOException, evaluate)
import Control.Monad (void, when)
import Data.ByteString.Char8 qualified as BC
import GHC.Stack (HasCallStack)
import Network.Socket (Family (AF_UNIX), Socket, SocketType (Stream), close, defaultProtocol, mkSocket, socketPair)
import Network.Socket.ByteString (sendAll)
import System.Directory (createDirectory)
import System.Environment (lookupEnv)
import System.Exit (ExitCode (ExitFailure, ExitSuccess))
import System.FilePath (takeDirectory, (</>))
import System.IO.Error (ioeGetErrorString)
import System.Posix.Signals (Handler (Ignore), installHandler, sigTERM)
import System.Process.Typed (Process, getExitCode)
import Test.Assert (assertContains, assertJust, assertNotContains, assertNothing, assertStartsWith, assertThrows)
import Test.Tasty (TestTree, localOption, mkTimeout, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure, testCase, (@?=))
import WMonad.Test (unhex)
import WMonad.Test.Bytes (BadHex (NotHexPair, OddDigits), hex, parseHex)
import WMonad.Test.Console (sayLine)
import WMonad.Test.Deadline (abandonAfter, within)
import WMonad.Test.Golden (differs)
import WMonad.Test.Socket (checkSocketPath, connectAt, listenAt, recvExactly, recvLine, recvUntil, withShortTempDirectory)
import WMonad.Test.StandIn (runRoleWithin, withStandInWithin)

tests :: TestTree
tests =
    -- A reader that stops too late waits on the socket forever.
    localOption (mkTimeout 5_000_000) $
        testGroup
            "test support"
            [ testCase "a typed golden fails on another value and on a file that does not parse" goldenDiffers
            , testCase "the readers stop at their end" readersStop
            , testCase "the readers return a short read when the peer closes" readersShort
            , testCase "recvExactly takes no more than asked" exactlyNoMore
            , testCase "hex and unhex undo each other" hexBytes
            , testCase "unhex refuses a pair that is not hex and an odd count of digits" hexRefuses
            , testCase "a wait past its deadline fails with its progress" deadlinePassed
            , -- These two give a stand-in's start room under load ('answerDeadline').
              localOption (mkTimeout 15_000_000) (testCase "a stand-in that will not stop fails at its deadline, naming the step" standInPastDeadline)
            , localOption (mkTimeout 15_000_000) (testCase "a test past its deadline stops a stand-in that ignores SIGTERM" standInDeadlineInTest)
            , testCase "a role past its deadline stops a stand-in that ignores SIGTERM" roleDeadline
            , testCase "a stand-in writes its coverage nowhere" standInCoverage
            , testCase "a socket path at the cap passes and past it names the path and the cap" socketPathCap
            , testCase "listenAt refuses a socket path past the cap with the cap, not pokeSockAddr" listenAtPastCap
            , testCase "connectAt refuses a socket path past the cap with the cap, not pokeSockAddr" connectAtPastCap
            , testCase "a short socket folder stays under /tmp and binds and connects" shortSocketFolder
            ]

deadlinePassed :: Assertion
deadlinePassed = do
    -- Positive control: a wait that ends gives its value.
    within 1_000_000 (pure "unused") (pure 'a') >>= (@?= 'a')
    -- The gate stays reachable, so the runtime never calls the wait deadlocked.
    gate <- newTVarIO False
    failure <- assertThrows @HUnitFailure "a wait that never ends" (within 1_000 (pure "two of three") (atomically (readTVar gate >>= check)))
    assertContains "the failure of a wait past its deadline" "two of three" (show failure)
    atomically (writeTVar gate True)

hexBytes :: Assertion
hexBytes = do
    hex (unhex "00a1ff") @?= "00a1ff"
    unhex "0a" @?= BC.pack "\n"
    unhex "" @?= BC.pack ""

hexRefuses :: Assertion
hexRefuses = do
    parseHex "zz0b" @?= Left (NotHexPair "zz" "zz0b")
    parseHex "0a1" @?= Left (OddDigits "0a1")
    -- The pair is refused before the count.
    parseHex "zz1" @?= Left (NotHexPair "zz" "zz1")
    notHex <- assertThrows @ErrorCall "the bytes of a text with a pair that is not hex" (evaluate (unhex "zz0b"))
    assertContains "the refusal of a pair that is not hex" "\"zz\" in \"zz0b\" is not two hexadecimal digits" (show notHex)
    oddCount <- assertThrows @ErrorCall "the bytes of a text with an odd count of digits" (evaluate (unhex "0a1"))
    assertContains "the refusal of an odd count of digits" "\"0a1\" has 3 digits" (show oddCount)

{- | The cap counts bytes in the file system's encoding, not
characters: 107 bytes passes, 108 fails, and 49 @é@ characters are
108 bytes. The failure names the path and the 107-byte cap, not
@pokeSockAddr@.
-}
socketPathCap :: Assertion
socketPathCap = do
    checkSocketPath ("/tmp/" <> replicate 97 'a' <> ".sock")
    checkSocketPath ("/tmp/" <> replicate 48 'é' <> ".sock")
    let tooLong = "/tmp/" <> replicate 98 'a' <> ".sock"
    failure <- assertThrows @IOException "the check of a socket path of 108 bytes" (checkSocketPath tooLong)
    assertContains "the failure of a socket path of 108 bytes" tooLong (ioeGetErrorString failure)
    assertContains "the failure of a socket path of 108 bytes" "107" (ioeGetErrorString failure)
    assertNotContains "the failure of a socket path of 108 bytes" "pokeSockAddr" (ioeGetErrorString failure)
    let nonAsciiTooLong = "/tmp/" <> replicate 49 'é' <> ".sock"
    nonAsciiFailure <- assertThrows @IOException "the check of a socket path of 59 characters and 108 bytes" (checkSocketPath nonAsciiTooLong)
    assertContains "the failure of a non-ASCII socket path past the cap" nonAsciiTooLong (ioeGetErrorString nonAsciiFailure)
    assertContains "the failure of a non-ASCII socket path past the cap" "108 bytes" (ioeGetErrorString nonAsciiFailure)
    assertContains "the failure of a non-ASCII socket path past the cap" "107" (ioeGetErrorString nonAsciiFailure)
    assertNotContains "the failure of a non-ASCII socket path past the cap" "pokeSockAddr" (ioeGetErrorString nonAsciiFailure)

listenAtPastCap :: Assertion
listenAtPastCap = do
    let tooLong = "/tmp/" <> replicate 98 'a' <> ".sock"
    failure <- assertThrows @IOException "a listener at a socket path of 108 bytes" (listenAt tooLong)
    assertContains "the failure of a listener past the cap" tooLong (ioeGetErrorString failure)
    assertContains "the failure of a listener past the cap" "107" (ioeGetErrorString failure)
    assertNotContains "the failure of a listener past the cap" "pokeSockAddr" (ioeGetErrorString failure)

{- | The same refusal from 'connectAt', before it looks for a
listener.
-}
connectAtPastCap :: Assertion
connectAtPastCap = do
    let tooLong = "/tmp/" <> replicate 98 'a' <> ".sock"
    failure <- assertThrows @IOException "a connection to a socket path of 108 bytes" (connectAt tooLong)
    assertContains "the failure of a connection past the cap" tooLong (ioeGetErrorString failure)
    assertContains "the failure of a connection past the cap" "107" (ioeGetErrorString failure)
    assertNotContains "the failure of a connection past the cap" "pokeSockAddr" (ioeGetErrorString failure)

{- | The short folder is under @\/tmp@ however long @TMPDIR@ is, so a
socket under it binds and connects. This is the positive control
for 'socketPathCap', 'listenAtPastCap' and 'connectAtPastCap'.
-}
shortSocketFolder :: Assertion
shortSocketFolder =
    withShortTempDirectory $ \dir -> do
        -- Directly under /tmp, not under a TMPDIR that is itself in /tmp.
        takeDirectory dir @?= "/tmp"
        createDirectory (dir </> "wmonad")
        let path = dir </> "wmonad" </> "wayland-1.sock"
        checkSocketPath path
        listener <- listenAt path
        conn <- connectAt path
        close conn
        close listener

goldenDiffers :: Assertion
goldenDiffers = do
    assertNothing "the difference between two equal values" (differs "file" (Just 'a') (Just 'a'))
    assertJust "the difference from another value" (differs "file" (Just 'a') (Just 'b')) >>= assertContains "the difference from another value" "differs"
    assertJust "the difference from a file that does not parse" (differs "file" Nothing (Just 'b')) >>= assertContains "the difference from a file that does not parse" "does not parse"

readersStop :: Assertion
readersStop = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "one\ntwo")
    line <- recvLine ours
    assertStartsWith "the line the reader stopped at" "one\n" (BC.unpack line)
    close theirs
    close ours

readersShort :: Assertion
readersShort = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "ab")
    close theirs
    recvExactly 4 ours >>= (@?= BC.pack "ab")
    close ours

exactlyNoMore :: Assertion
exactlyNoMore = do
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    sendAll theirs (BC.pack "abcdef")
    close theirs
    recvExactly 4 ours >>= (@?= BC.pack "abcd")
    recvExactly 4 ours >>= (@?= BC.pack "ef")
    close ours

-- | Each stand-in role of these tests, and what it runs.
standIns :: [(String, IO ())]
standIns = [(stopsRole, holdsStdin False True), (deafRole, holdsStdin True True), (muteRole, holdsStdin True False), (hangsRole, hangs), (tixFileRole, printTixFile)]

-- | A stand-in that prints where its coverage goes.
tixFileRole :: String
tixFileRole = "support-prints-tix-file"

-- | Print the tix file the runtime writes this program's coverage to, or nothing.
printTixFile :: IO ()
printTixFile = lookupEnv "HPCTIXFILE" >>= sayLine . concat

-- | A stand-in writes no coverage over the test program's ('roleProcess').
standInCoverage :: Assertion
standInCoverage = runRoleWithin answerDeadline tixFileRole [] >>= (@?= (ExitSuccess, "/dev/null\n", ""))

-- | A stand-in that stops at SIGTERM.
stopsRole :: String
stopsRole = "support-stops"

-- | A stand-in that ignores SIGTERM, so only the end of its stdin ends it.
deafRole :: String
deafRole = "support-ignores-sigterm"

-- | A stand-in that ignores SIGTERM and never says so on its socket.
muteRole :: String
muteRole = "support-ignores-sigterm-silently"

-- | A stand-in that ignores SIGTERM and never ends on its own.
hangsRole :: String
hangsRole = "support-hangs"

-- | Ignore SIGTERM, then wait on a socket whose other end it holds open.
hangs :: IO ()
hangs = do
    void (installHandler sigTERM Ignore Nothing)
    (ours, theirs) <- socketPair AF_UNIX Stream defaultProtocol
    void (recvUntil (const False) (const 4096) ours)
    close theirs

{- | Ignore SIGTERM if asked, say so with one byte on the socket that is
stdin if asked, then read it to its end.
-}
holdsStdin :: Bool -> Bool -> IO ()
holdsStdin deaf answers = do
    when deaf (void (installHandler sigTERM Ignore Nothing))
    socket <- mkSocket 0
    when answers (sendAll socket (BC.pack "r"))
    void (recvUntil (const False) (const 4096) socket)

standInPastDeadline :: Assertion
standInPastDeadline = do
    -- Positive control: a stand-in that stops at SIGTERM ends in time.
    withStandInWithin answerDeadline stopsRole (\socket _ -> recvExactly 1 socket) >>= (@?= BC.pack "r")
    held <- newTVarIO Nothing
    failure <- unhung answerDeadline (assertThrows @HUnitFailure "a stand-in that will not stop" (withStandInWithin answerDeadline deafRole (holding held)))
    assertContains "the failure of a stand-in that will not stop" "stopping the stand-in" (show failure)
    assertKilled held

standInDeadlineInTest :: Assertion
standInDeadlineInTest = do
    -- The deadline passes while the test waits on a stand-in that ignores
    -- SIGTERM: stopping it must not wait for it forever.
    held <- newTVarIO Nothing
    failure <- unhung answerDeadline (assertThrows @HUnitFailure "a test that waits past its deadline" (withStandInWithin answerDeadline muteRole (holding held)))
    assertContains "the failure of a test past its deadline" "running the test against the stand-in" (show failure)
    assertKilled held

roleDeadline :: Assertion
roleDeadline = do
    failure <- unhung 1_000_000 (assertThrows @HUnitFailure "a stand-in that never ends" (runRoleWithin 1_000_000 hangsRole []))
    assertContains "the failure of a stand-in that never ends" ("running the test against the stand-in of " <> hangsRole) (show failure)

{- | A stand-in helper with a deadline of @micros@, which must have failed 3 s
after it: a helper whose stop hangs again fails here, where the test's
timeout could not end it.
-}
unhung :: (HasCallStack) => Int -> IO a -> IO a
unhung micros = abandonAfter (micros + 3_000_000) "the stand-in helper, which should have failed at its own deadline"

{- | The deadline of a test that must get past a stand-in's start: about
0.1 s alone, but over 2 s seen on a loaded CI runner.
-}
answerDeadline :: Int
answerDeadline = 5_000_000

-- | Keep the stand-in in @held@, then wait for its first byte.
holding :: TVar (Maybe (Process () () ())) -> Socket -> Process () () () -> IO BC.ByteString
holding held socket standIn = atomically (writeTVar held (Just standIn)) >> recvExactly 1 socket

-- | The stand-in kept in @held@ was killed with SIGKILL and reaped.
assertKilled :: (HasCallStack) => TVar (Maybe (Process () () ())) -> Assertion
assertKilled held = do
    standIn <- assertJust "the stand-in the test kept" =<< readTVarIO held
    getExitCode standIn >>= (@?= Just (ExitFailure (-9)))
