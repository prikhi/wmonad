{-# LANGUAGE OverloadedStrings #-}

{- | The WM's own stdout and stderr, which the compositor reads into its
log as @wm.stderr@ lines. The WM itself writes only the line that says
why it exits when its socket cannot carry a log record: before the hello
is agreed, or once its socket fails (@docs\/agents\/logging.md@).
Everything else the WM logs.
-}
module WMonad.Runtime.Console (
    lineBuffered,
    sayWhyItExits,
) where

import Control.Exception (IOException, try)
import Data.Char (isControl)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Text.IO qualified as Text
import System.IO (BufferMode (LineBuffering), hSetBuffering, stderr, stdout)

{- | Make stdout send each line as it ends. GHC buffers stdout into a pipe
by the block, so a config's own output would reach the log late, and be
lost when the WM is killed.
-}
lineBuffered :: IO ()
lineBuffered = hSetBuffering stdout LineBuffering

{- | Write @reason@ on stderr as one error line, with each control
character, a newline among them, shown as a space. A stderr that cannot
take the line drops it: the WM exits either way.
-}
sayWhyItExits :: Text -> IO ()
sayWhyItExits reason = do
    written <- try (Text.hPutStrLn stderr ("wmonad: error: " <> Text.map plain reason))
    case written of
        Left (_ :: IOException) -> pure ()
        Right () -> pure ()
  where
    plain :: Char -> Char
    plain c = if isControl c then ' ' else c
