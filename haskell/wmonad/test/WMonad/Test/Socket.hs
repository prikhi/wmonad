-- | Reading from a socket in tests, where a short read must not hang.
module WMonad.Test.Socket (
    recvUntil,
    recvLine,
    recvExactly,
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Socket)
import Network.Socket.ByteString (recv)

{- | Read until the bytes so far satisfy the test, asking for at most the
given number of bytes at a time. Returns what it read, which falls short
when the peer closes first. It never fails, so a server thread that calls
it never throws where no test sees it; the caller compares the result.
-}
recvUntil :: (ByteString -> Bool) -> (ByteString -> Int) -> Socket -> IO ByteString
recvUntil done chunkFor socket = go BS.empty
  where
    go acc
        | done acc = pure acc
        | otherwise = do
            chunk <- recv socket (chunkFor acc)
            if BS.null chunk then pure acc else go (acc <> chunk)

-- | Read up to and with the first newline, or to the end.
recvLine :: Socket -> IO ByteString
recvLine = recvUntil (BC.elem '\n') (const 4096)

-- | Read exactly this many bytes, or fewer when the peer closes first.
recvExactly :: Int -> Socket -> IO ByteString
recvExactly n = recvUntil ((>= n) . BS.length) (\acc -> n - BS.length acc)
