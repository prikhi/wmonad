{- | Reading from a socket in tests, where a short read must not hang,
and listening on one.

A Unix socket path is capped by the @sun_path@ field, so a test that
binds or connects one must not let the path grow with @TMPDIR@: use
'withShortTempDirectory' for the folder, and 'listenAt' or 'connectAt'
for the socket. Both refuse a path past the cap with a message that
names the path and the cap, before 'Network.Socket' can fail with
@pokeSockAddr@.
-}
module WMonad.Test.Socket (
    recvUntil,
    recvLine,
    recvExactly,
    listenAt,
    connectAt,
    checkSocketPath,
    withShortTempDirectory,
) where

import Control.Exception (bracketOnError, throwIO)
import Control.Monad (void)
import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.ByteString.Char8 qualified as BC
import Network.Socket (Family (AF_UNIX), SockAddr (SockAddrUnix), Socket, SocketType (Stream), bind, connect, defaultProtocol, listen)
import Network.Socket qualified as NS
import Network.Socket.ByteString (recv)
import System.IO.Temp (withTempDirectory)
import System.OsPath (encodeFS, toChar, unpack)

{- | The largest Unix socket path, in bytes: @sun_path@ holds 108
bytes, including the terminating NUL, so a path of 108 bytes is past
the cap.
-}
maxSocketPathBytes :: Int
maxSocketPathBytes = 107

{- | A fresh folder under @\/tmp@ for a test's socket, however long
@TMPDIR@ is. The parent is fixed, not the caller's @TMPDIR@, so a
socket path under it is as long as the socket's name makes it, never
longer because of the caller's folder. 'listenAt' and 'connectAt'
still refuse a name that takes the path past 'maxSocketPathBytes'.
The folder is removed after use.
-}
withShortTempDirectory :: (FilePath -> IO a) -> IO a
withShortTempDirectory = withTempDirectory "/tmp" "wmonad-test"

{- | The string a 'SockAddrUnix' for @path@ needs: each byte of
@path@ in the file system's encoding as one character, so its length
counts bytes, not characters. A path past 'maxSocketPathBytes' fails
with a message naming the path and the cap, not @pokeSockAddr@.
-}
socketAddress :: FilePath -> IO String
socketAddress path = do
    address <- map toChar . unpack <$> encodeFS path
    if length address > maxSocketPathBytes
        then throwIO (userError (socketPathTooLongMessage path (length address)))
        else pure address

-- | Fail with the cap message for @path@, of this many bytes.
socketPathTooLongMessage :: FilePath -> Int -> String
socketPathTooLongMessage path size =
    "socket path \""
        <> path
        <> "\" is "
        <> show size
        <> " bytes, past the "
        <> show maxSocketPathBytes
        <> "-byte Unix socket path cap (sun_path holds 108 bytes, including the terminating NUL); use a shorter folder for the socket"

{- | Fail when @path@ is past the Unix socket path cap, naming the
path and the cap. A path inside the cap gives nothing.
-}
checkSocketPath :: FilePath -> IO ()
checkSocketPath = void . socketAddress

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
those bytes, not one byte per character. A path past the cap fails
with the cap message, not @pokeSockAddr@. The caller closes it.
-}
listenAt :: FilePath -> IO Socket
listenAt path = do
    address <- socketAddress path
    listener <- NS.socket AF_UNIX Stream defaultProtocol
    bind listener (SockAddrUnix address)
    listen listener 1
    pure listener

{- | A connection to the listener at @path@, at the path's bytes in
the file system's encoding. A path past the cap fails with the cap
message, not @pokeSockAddr@. The caller closes the connection.
-}
connectAt :: FilePath -> IO Socket
connectAt path = do
    address <- socketAddress path
    bracketOnError (NS.socket AF_UNIX Stream defaultProtocol) NS.close $ \sock -> do
        connect sock (SockAddrUnix address)
        pure sock
