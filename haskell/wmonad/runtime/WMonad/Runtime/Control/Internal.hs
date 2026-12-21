{- | How the control client reads one reply line: from any source of bytes,
up to a cap. 'WMonad.Runtime.Control' reads from the socket with it.
-}
module WMonad.Runtime.Control.Internal (
    LineError (..),
    maxReply,
    readSize,
    newline,
    readReplyLine,
) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as BS
import Data.Kind (Type)
import Data.Word (Word8)

-- | Why no reply line was read.
type LineError :: Type
data LineError
    = -- | The source ended before a newline.
      SourceEnded
    | -- | The line runs past 'maxReply' bytes.
      LineTooLong
    deriving stock (Eq, Show)

-- | The longest reply line read, in bytes, without its newline.
maxReply :: Int
maxReply = 16 * 1024 * 1024

-- | How many bytes one read asks for: a reply may run to 'maxReply'.
readSize :: Int
readSize = 64 * 1024

-- | The newline byte.
newline :: Word8
newline = 10

{- | Read one reply line, without its newline, from a source of bytes such
as a socket's reads. The source gives an empty string at its end.
-}
readReplyLine :: IO ByteString -> IO (Either LineError ByteString)
readReplyLine source = readLine source [] 0

{- | Read up to the first newline, given the chunks read so far, newest
first, and their length.
-}
readLine :: IO ByteString -> [ByteString] -> Int -> IO (Either LineError ByteString)
readLine source chunks size = do
    chunk <- source
    if BS.null chunk
        then pure (Left SourceEnded)
        else case BS.elemIndex newline chunk of
            Just end
                | size + end > maxReply -> pure (Left LineTooLong)
                | otherwise -> pure (Right (BS.concat (reverse (BS.take end chunk : chunks))))
            Nothing
                | size' > maxReply -> pure (Left LineTooLong)
                | otherwise -> readLine source (chunk : chunks) size'
              where
                size' = size + BS.length chunk
