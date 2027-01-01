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
    LogLocation (..),

    -- * Showing a code
    renderCode,

    -- * The runtime's own
    stepThrew,
    commandsThrew,
    commandsStep,
    whatCap,
    errorThrew,
    stepOverBudget,
    commandsOverBudget,
    faultBudgetSpent,
    logRecordThrew,
    logRecordOverBudget,

    -- * Showing a time span
    spanText,
) where

import Data.List (mapAccumL)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import WMonad.Core.Budget (FaultBudget, StepBudget, faultBudgetDrops, faultBudgetWindow, stepBudgetMillis)
import WMonad.Core.ConfigCode (Blame (blameLocation, blameSubject), subjectText)
import WMonad.Core.Log (Location (Location, locationFile, locationLine))
import WMonad.Protocol.Generated.Diagnostics (
    Code (CodeFaultBudgetSpent, CodeHelloRefused, CodeLogRecordOverBudget, CodeLogRecordThrew, CodeStepOverBudget, CodeStepThrew, CodeWmExited),
    Diagnostic (Diagnostic, diagnosticCode, diagnosticLocation, diagnosticNext, diagnosticOutput, diagnosticSeverity, diagnosticSubject, diagnosticWhat),
    Severity (SeverityError, SeverityWarning),
 )
import WMonad.Protocol.Generated.Log (LogLocation (LogLocation, logLocationFile, logLocationLine))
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

{- | The text a diagnostic shows in place of an error's message that
threw when the guard forced it.
-}
errorThrew :: Text
errorThrew = "<the error's own message threw>"

{- | The error diagnostic for a step that threw, then the error's text, cut
to 'whatCap' characters. When config code threw, its subject is the
diagnostic's, with the place the config made it. Otherwise the step's
name is the subject. The WM went on from the model before the step.
-}
stepThrew :: Text -> Maybe Blame -> Text -> Diagnostic
stepThrew step by err = threwDiagnostic step by ("The WM's step for " <> step <> threwIn by <> ", so the WM dropped it and went on without it: " <> cut err)

{- | The error diagnostic for the cycle's window commands that threw, in
a cycle in which no step ran: the cycle sent no commands. Its subject is
as 'stepThrew' gives it.
-}
commandsThrew :: Maybe Blame -> Text -> Diagnostic
commandsThrew by err = threwDiagnostic commandsStep by ("The WM's step for " <> commandsStep <> threwIn by <> ", so the cycle sent no commands: " <> cut err)

-- | Where the step threw: in the subject's code, or nowhere it names.
threwIn :: Maybe Blame -> Text
threwIn = maybe " threw" (\by -> " threw in the config code of " <> subjectText (blameSubject by))

{- | The name of the step that gives the window commands of a cycle in
which no other step ran.
-}
commandsStep :: Text
commandsStep = "the cycle's window commands"

-- | A step's error diagnostic about @step@, blamed on config code or not, saying @what@.
threwDiagnostic :: Text -> Maybe Blame -> Text -> Diagnostic
threwDiagnostic step by what =
    Diagnostic
        { diagnosticCode = CodeStepThrew
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = what
        , diagnosticNext = "Fix the config code " <> maybe "that threw" (\blamed -> "of " <> subjectText (blameSubject blamed)) by <> ", then press mod+q. Run wmonad log --last 300 to see the error with the records around it."
        , diagnosticLocation = by >>= blameWireLocation
        , diagnosticSubject = Just (maybe step (subjectText . blameSubject) by)
        , diagnosticOutput = Nothing
        }

-- | Where the config made the blamed code, on the wire.
blameWireLocation :: Blame -> Maybe LogLocation
blameWireLocation = fmap (\Location{locationFile, locationLine} -> LogLocation locationFile locationLine) . blameLocation

{- | The error diagnostic for a step that ran past its time budget. When
the budget stopped it in config code, its subject is the diagnostic's,
with the place the config made it, as 'stepThrew' gives it. Otherwise
the step's name is the subject. The WM stopped the step and went on from
the model before it.
-}
stepOverBudget :: Text -> Maybe Blame -> StepBudget -> Diagnostic
stepOverBudget step by budget = overBudgetDiagnostic step by budget "so the WM stopped it and went on without it."

{- | The error diagnostic for the cycle's window commands that ran past
their time budget, in a cycle in which no step ran: the cycle sent no
commands. Its subject is as 'stepOverBudget' gives it.
-}
commandsOverBudget :: Maybe Blame -> StepBudget -> Diagnostic
commandsOverBudget by budget = overBudgetDiagnostic commandsStep by budget "so the WM stopped it, and the cycle sent no commands."

-- | The error diagnostic for @step@ past the budget, blamed on config code or not, saying what followed.
overBudgetDiagnostic :: Text -> Maybe Blame -> StepBudget -> Text -> Diagnostic
overBudgetDiagnostic step by budget followed =
    Diagnostic
        { diagnosticCode = CodeStepOverBudget
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The WM's step for " <> step <> " ran past its time budget of " <> spanText (stepBudgetMillis budget) <> maybe "" (\blamed -> " in the config code of " <> subjectText (blameSubject blamed)) by <> ", " <> followed
        , diagnosticNext = "Fix the config code " <> maybe ("that the WM runs for " <> step) (\blamed -> "of " <> subjectText (blameSubject blamed)) by <> ", so that it ends sooner, then press mod+q. Run wmonad log --last 300 to see the records around it."
        , diagnosticLocation = by >>= blameWireLocation
        , diagnosticSubject = Just (maybe step (subjectText . blameSubject) by)
        , diagnosticOutput = Nothing
        }

{- | The warning diagnostic for config code whose throws and steps past
the time budget spent the fault budget: its subject, and the place the
config made it. Until the window that the first drop started ends, a step
the code throws in or runs past the budget in is dropped without a
diagnostic.
-}
faultBudgetSpent :: Blame -> FaultBudget -> Diagnostic
faultBudgetSpent by budget =
    Diagnostic
        { diagnosticCode = CodeFaultBudgetSpent
        , diagnosticSeverity = SeverityWarning
        , diagnosticWhat = "The config code of " <> subject <> " threw or ran past the time budget in " <> Text.pack (show (faultBudgetDrops budget)) <> " of the WM's steps within " <> window <> ", so until " <> window <> " has passed since the first, the WM drops each step it does so in without telling you."
        , diagnosticNext = "Fix the config code of " <> subject <> ", then press mod+q. Until then, the WM tells you of its throws and its steps past the time budget again once " <> window <> " has passed."
        , diagnosticLocation = blameWireLocation by
        , diagnosticSubject = Just subject
        , diagnosticOutput = Nothing
        }
  where
    subject = subjectText (blameSubject by)
    window = spanText (faultBudgetWindow budget)

{- | The warning diagnostic for a log record whose message or field threw
when the WM forced it, at the record's place in the source, if it has one.
The record went out with a stand-in text, and its step kept its effects.
-}
logRecordThrew :: Maybe LogLocation -> Diagnostic
logRecordThrew location =
    Diagnostic
        { diagnosticCode = CodeLogRecordThrew
        , diagnosticSeverity = SeverityWarning
        , diagnosticWhat = "A log record's text threw when the WM forced it, so the record went out with a stand-in text in its place. The WM kept the step's other effects."
        , diagnosticNext = "Fix the config code that makes the record's text, then press mod+q. Run wmonad log --last 300 to see the record."
        , diagnosticLocation = location
        , diagnosticSubject = Nothing
        , diagnosticOutput = Nothing
        }

{- | The warning diagnostic for a log record whose message or field ran
past the step budget when the WM forced it, at the record's place in the
source, if it has one. The WM dropped the record, and its step kept its
effects.
-}
logRecordOverBudget :: Maybe LogLocation -> Diagnostic
logRecordOverBudget location =
    Diagnostic
        { diagnosticCode = CodeLogRecordOverBudget
        , diagnosticSeverity = SeverityWarning
        , diagnosticWhat = "A log record's text ran past the step budget when the WM forced it, so the WM dropped the record. The WM kept the step's other effects."
        , diagnosticNext = "Fix the config code that makes the record's text, so that it ends sooner, then press mod+q. Run wmonad log --last 300 to see the records around it."
        , diagnosticLocation = location
        , diagnosticSubject = Nothing
        , diagnosticOutput = Nothing
        }

{- | Milliseconds as a time span that @wmonad log --since@ takes: each
whole unit from the largest down, with no space, such as @50ms@, @1m@ or
@1s500ms@.
-}
spanText :: Word32 -> Text
spanText millis
    | millis == 0 = "0ms"
    | otherwise = mconcat (snd (mapAccumL part millis spanUnits))
  where
    part :: Word32 -> (Word32, Text) -> (Word32, Text)
    part left (size, unit)
        | left >= size = (left `mod` size, Text.pack (show (left `div` size)) <> unit)
        | otherwise = (left, "")

-- | The units of a time span, from the largest down, with their milliseconds.
spanUnits :: [(Word32, Text)]
spanUnits = [(86_400_000, "d"), (3_600_000, "h"), (60_000, "m"), (1000, "s"), (1, "ms")]

-- | An error's text, cut to 'whatCap' characters with @...@.
cut :: Text -> Text
cut text
    | Text.length text > whatCap = Text.take whatCap text <> "..."
    | otherwise = text
