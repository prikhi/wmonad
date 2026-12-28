{- | Reading from a socket in tests, where a short read must not hang,
and listening on one.
-}
module WMonad.Test.Socket (
    recvUntil,
    recvLine,
    recvExactly,
    listenAt,
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Family (AF_UNIX), SockAddr (SockAddrUnix), Socket, SocketType (Stream), bind, defaultProtocol, listen)
import Network.Socket qualified as NS
import Network.Socket.ByteString (recv)
import System.OsPath (encodeFS, toChar, unpack)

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

{- | A listener at @path@, bound at the path's bytes in the file
system's encoding, as the compositor binds a socket, and listening
with a queue of one. A name past ASCII, such as @café.sock@, holds
those bytes, not one byte per character. The caller closes it.
-}
listenAt :: FilePath -> IO Socket
listenAt path = do
    address <- map toChar . unpack <$> encodeFS path
    listener <- NS.socket AF_UNIX Stream defaultProtocol
    bind listener (SockAddrUnix address)
    listen listener 1
    pure listener
