{- | Tests of how the control client reads one reply line, from a stub
source of bytes in place of a socket.
-}
module WMonad.Runtime.Control.InternalTest (tests) where

import Control.Concurrent.STM (atomically, newTVarIO, stateTVar)
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Runtime.Control.Internal

tests :: TestTree
tests =
    testGroup
        "readReplyLine"
        [ testCase "a line of exactly 16 MiB is read" lineAtTheCap
        , testCase "a line that runs past 16 MiB is refused" lineOverTheCap
        , testCase "a line that ends one byte past 16 MiB is refused" lineEndsOverTheCap
        , testCase "a line split across reads is joined" lineAcrossReads
        , testCase "a source that ends before the newline is an error" sourceEndsEarly
        ]

{- | A source of bytes that gives the chunks in order, then the empty
string that ends it.
-}
fromChunks :: [ByteString] -> IO (IO ByteString)
fromChunks chunks = do
    left <- newTVarIO chunks
    pure $ atomically $ stateTVar left $ \case
        [] -> (BS.empty, [])
        next : rest -> (next, rest)

-- | Spaces, 64 KiB at a time, to the given length.
spaces :: Int -> [ByteString]
spaces size =
    replicate full block <> [BC.replicate rest ' ' | rest > 0]
  where
    block = BC.replicate (64 * 1024) ' '
    (full, rest) = size `divMod` (64 * 1024)

-- | Read one reply line from the chunks.
readFrom :: [ByteString] -> IO (Either LineError ByteString)
readFrom chunks = fromChunks chunks >>= readReplyLine

lineAtTheCap :: IO ()
lineAtTheCap = do
    line <- readFrom (spaces maxReply <> [BC.pack "\n"])
    fmap BS.length line @?= Right maxReply

lineOverTheCap :: IO ()
lineOverTheCap = do
    -- A length, not the line: a failure shows a number, not 16 MiB of
    -- spaces.
    endless <- readFrom (spaces (maxReply + 1))
    fmap BS.length endless @?= Left LineTooLong

lineEndsOverTheCap :: IO ()
lineEndsOverTheCap = do
    -- The newline comes in the same read as the byte past the cap.
    over <- readFrom (spaces maxReply <> [BC.pack " \n"])
    fmap BS.length over @?= Left LineTooLong

lineAcrossReads :: IO ()
lineAcrossReads = do
    line <- readFrom (map BC.pack ["{\"a\"", ":", "1}\nnext"])
    line @?= Right (BC.pack "{\"a\":1}")

sourceEndsEarly :: IO ()
sourceEndsEarly = do
    line <- readFrom [BC.pack "{\"a\""]
    line @?= Left SourceEnded
