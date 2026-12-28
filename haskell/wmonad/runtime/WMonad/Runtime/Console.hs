{-# LANGUAGE OverloadedStrings #-}

{- | The WM's own stdout and stderr, which the compositor reads into its
log as @wm.stderr@ lines. The WM itself writes only the line that says
why it exits when its socket cannot carry a log record: before the hello
is agreed, or once its socket fails (@docs\/agents\/logging.md@).
Everything else the WM logs.

The @wmonad@ command line, which prints to a person's terminal, shares
'writeEscaped' from here: both write foreign text on stderr, and both
must not throw for a character in it.
-}
module WMonad.Runtime.Console (
    lineBuffered,
    sayWhyItExits,
    writeEscaped,
    writeEscapedLines,
) where

import Control.Exception (IOException, try)
import Data.Char (intToDigit, isControl)
import Data.Text (Text)
import Data.Text qualified as Text
import System.IO (BufferMode (LineBuffering), hPutChar, hPutStr, hSetBuffering, stderr, stdout)

{- | Make stdout send each line as it ends. GHC buffers stdout into a pipe
by the block, so a config's own output would reach the log late, and be
lost when the WM is killed.
-}
lineBuffered :: IO ()
lineBuffered = hSetBuffering stdout LineBuffering

{- | Write @reason@ on stderr as one error line, with each control
character, a newline among them, shown as a space, and each character
stderr's encoding cannot encode shown as an escape. A stderr that
cannot take the line drops it: the WM exits either way.
-}
sayWhyItExits :: Text -> IO ()
sayWhyItExits reason = do
    written <- try (writeEscapedWith (const False) (const (hPutChar stderr ' ')) ("wmonad: error: " <> Text.unpack reason) *> hPutChar stderr '\n')
    case written of
        Left (_ :: IOException) -> pure ()
        Right () -> pure ()

{- | Write @text@ on stderr, with each control character, and each
character stderr's encoding cannot encode, shown as @\\u{XXXX}@, its
code point in hex with at least four digits. The rest prints as written,
so writing never throws for a character in @text@. A newline in @text@
shows as an escape, so the text stays on one line.
-}
writeEscaped :: String -> IO ()
writeEscaped = writeEscapedWith (const False) escapeControl

{- | Write @text@ on stderr, with each control character other than a
newline, and each character stderr's encoding cannot encode, shown as
@\\u{XXXX}@, its code point in hex with at least four digits. A newline
in @text@ prints as a newline, and nothing is added. The rest prints as
written, so writing never throws for a character in @text@.
-}
writeEscapedLines :: String -> IO ()
writeEscapedLines = writeEscapedWith (== '\n') escapeControl

{- | Write @text@ on stderr, keeping each character @keep@ accepts as
written, turning each other control character with @onControl@, and
showing each character stderr's encoding cannot encode as an escape.
Writing never throws for a character in @text@.
-}
writeEscapedWith :: (Char -> Bool) -> (Char -> IO ()) -> String -> IO ()
writeEscapedWith keep onControl = mapM_ writeChar
  where
    writeChar :: Char -> IO ()
    writeChar c
        | keep c = hPutChar stderr c
        | isControl c = onControl c
        | otherwise = do
            written <- try (hPutChar stderr c)
            case written of
                Right () -> pure ()
                Left (_ :: IOException) -> escapeControl c

{- | Write @c@ on stderr as @\\u{XXXX}@, its code point in hex with at
least four digits.
-}
escapeControl :: Char -> IO ()
escapeControl c = hPutStr stderr (escape c)
  where
    escape :: Char -> String
    escape ch = "\\u{" <> padded (hex (fromEnum ch)) <> "}"
      where
        padded digits = if length digits < 4 then replicate (4 - length digits) '0' <> digits else digits
        hex :: Int -> String
        hex 0 = "0"
        hex n = reverse (digits n)
          where
            digits 0 = ""
            digits m = intToDigit (m `mod` 16) : digits (m `div` 16)
