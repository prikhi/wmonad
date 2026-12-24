{-# LANGUAGE OverloadedStrings #-}

{- | What the WM writes on its own stderr: only the line that says why it
exits when its socket cannot carry a log record, before the hello is
agreed (@docs\/agents\/logging.md@). The compositor reads the WM's stderr
into its log as @wm.stderr@ lines. Everything else the WM logs.
-}
module WMonad.Runtime.Console (
    sayWhyItExits,
) where

import Control.Exception (IOException, try)
import Data.Char (isControl)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Text.IO qualified as Text
import System.IO (stderr)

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
