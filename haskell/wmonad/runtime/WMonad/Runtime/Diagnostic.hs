{-# LANGUAGE OverloadedStrings #-}

{- | Diagnostics: failures a user must see, each with a stable code, what
went wrong and what to do next (@docs\/adr\/0044@).

The codes live in one place, the schema's @wmonad.diagnostics.v1.Code@,
which the generator writes for both languages. This module gives the
codes and the diagnostic type from there, a code's rendering as
@WMONAD-@ and its number in four digits, and the diagnostics the WM's
runtime raises itself. The WM sends each one to the compositor in its
cycle's answer, which keeps it in its diagnostic ring.
-}
module WMonad.Runtime.Diagnostic (
    -- * Diagnostics
    Diagnostic (..),
    Code (..),
    Severity (..),
    Location (..),

    -- * Showing a code
    renderCode,

    -- * The runtime's own
    stepThrew,
    whatCap,
) where

import Data.Text (Text)
import Data.Text qualified as Text
import WMonad.Protocol.Generated.Diagnostics (
    Code (CodeHelloRefused, CodeStepThrew, CodeWmExited),
    Diagnostic (Diagnostic, diagnosticCode, diagnosticLocation, diagnosticNext, diagnosticOutput, diagnosticSeverity, diagnosticSubject, diagnosticWhat),
    Location (Location, locationFile, locationLine),
    Severity (SeverityError, SeverityWarning),
 )
import WMonad.Protocol.Wire (Numbered (number))

{- | A code as a user sees it: @WMONAD-@ and its number, padded to four
digits, such as @WMONAD-0002@. A number of five digits or more shows
whole.
-}
renderCode :: Code -> Text
renderCode code = "WMONAD-" <> Text.justifyRight 4 '0' (Text.pack (show (number code)))

{- | The most characters of an error's text that a diagnostic's
description carries. A longer text is cut, and ends in @...@, so that
one diagnostic stays small in its cycle's answer.
-}
whatCap :: Int
whatCap = 1000

{- | The error diagnostic for a step that threw: the step's name as its
subject, then the error's text, cut to 'whatCap' characters.
-}
stepThrew :: Text -> Text -> Diagnostic
stepThrew step err =
    Diagnostic
        { diagnosticCode = CodeStepThrew
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The WM's step for " <> step <> " threw, so the WM dropped it and went on without it: " <> cut err
        , diagnosticNext = "Fix the config code that threw, then press mod+q. Run wmonad log --last 300 to see the error with the records around it."
        , diagnosticLocation = Nothing
        , diagnosticSubject = Just step
        , diagnosticOutput = Nothing
        }
  where
    cut text
        | Text.length text > whatCap = Text.take whatCap text <> "..."
        | otherwise = text
