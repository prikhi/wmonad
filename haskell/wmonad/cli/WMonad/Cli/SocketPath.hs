{- | The Unix socket path cap, as 'Network.Socket' counts it. The
control client and the tests that bind sockets check a path against
it before 'Network.Socket' can fail with @pokeSockAddr@.
-}
module WMonad.Cli.SocketPath (
    maxSocketPath,
    filesystemByteChars,
    socketAddressPath,
    socketAddressTooLong,
) where

import System.OsPath (encodeFS, toChar, unpack)

{- | The largest socket path 'Network.Socket' accepts, in bytes.
'Network.Socket' counts one byte for each character of a
@SockAddrUnix@, and rejects a path longer than this.
-}
maxSocketPath :: Int
maxSocketPath = 107

{- | The string of @path@ in the file system's encoding: one character
for each byte, so a character past ASCII, such as @é@ in @café.sock@,
keeps its bytes instead of collapsing to one. Its length is the path's
length in bytes.
-}
filesystemByteChars :: FilePath -> IO String
filesystemByteChars path = map toChar . unpack <$> encodeFS path

{- | The string a 'SockAddrUnix' for @path@ needs: each byte of
@path@ in the file system's encoding as one character.
'Network.Socket' keeps one byte per character of a @SockAddrUnix@,
so a character past ASCII, such as @é@ in @café.sock@, keeps its
bytes instead of collapsing to one. Its length is the path's
length in bytes.
-}
socketAddressPath :: FilePath -> IO String
socketAddressPath = filesystemByteChars

{- | Whether the string a socket address needs is past the largest
socket path. Its length counts one byte for each character, as
'socketAddressPath' gives it.
-}
socketAddressTooLong :: String -> Bool
socketAddressTooLong = (> maxSocketPath) . length
