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
) where

import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import WMonad.Core.Budget (FaultBudget, StepBudget, faultBudgetDrops, faultBudgetWindow, stepBudgetMillis)
import WMonad.Protocol.Generated.Diagnostics (
    Code (CodeFaultBudgetSpent, CodeHelloRefused, CodeLogRecordThrew, CodeStepOverBudget, CodeStepThrew, CodeWmExited),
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

{- | The error diagnostic for a step that threw: the step's name as its
subject, then the error's text, cut to 'whatCap' characters. The WM went
on from the model before the step.
-}
stepThrew :: Text -> Text -> Diagnostic
stepThrew step err = threwDiagnostic step ("The WM's step for " <> step <> " threw, so the WM dropped it and went on without it: " <> cut err)

{- | The error diagnostic for the cycle's window commands that threw, in
a cycle in which no step ran: the cycle sent no commands.
-}
commandsThrew :: Text -> Diagnostic
commandsThrew err = threwDiagnostic commandsStep ("The WM's step for " <> commandsStep <> " threw, so the cycle sent no commands: " <> cut err)

{- | The name of the step that gives the window commands of a cycle in
which no other step ran.
-}
commandsStep :: Text
commandsStep = "the cycle's window commands"

-- | A step's error diagnostic about @step@, saying @what@.
threwDiagnostic :: Text -> Text -> Diagnostic
threwDiagnostic step what =
    Diagnostic
        { diagnosticCode = CodeStepThrew
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = what
        , diagnosticNext = "Fix the config code that threw, then press mod+q. Run wmonad log --last 300 to see the error with the records around it."
        , diagnosticLocation = Nothing
        , diagnosticSubject = Just step
        , diagnosticOutput = Nothing
        }

{- | The error diagnostic for a step that ran past its time budget: the
step's name as its subject. The WM stopped the step and went on from the
model before it.
-}
stepOverBudget :: Text -> StepBudget -> Diagnostic
stepOverBudget step budget = overBudgetDiagnostic step budget "so the WM stopped it and went on without it."

{- | The error diagnostic for the cycle's window commands that ran past
their time budget, in a cycle in which no step ran: the cycle sent no
commands.
-}
commandsOverBudget :: StepBudget -> Diagnostic
commandsOverBudget budget = overBudgetDiagnostic commandsStep budget "so the WM stopped it, and the cycle sent no commands."

-- | The error diagnostic for @step@ past the budget, saying what followed.
overBudgetDiagnostic :: Text -> StepBudget -> Text -> Diagnostic
overBudgetDiagnostic step budget followed =
    Diagnostic
        { diagnosticCode = CodeStepOverBudget
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The WM's step for " <> step <> " ran past its time budget of " <> millisText (stepBudgetMillis budget) <> ", " <> followed
        , diagnosticNext = "Make the config code of this step faster, or give the config a larger step budget, then press mod+q. Run wmonad log --last 300 to see the records around it."
        , diagnosticLocation = Nothing
        , diagnosticSubject = Just step
        , diagnosticOutput = Nothing
        }

{- | The warning diagnostic for a step whose drops spent the fault budget:
the step's name as its subject. The WM skips the step until the window
that the first drop started ends.
-}
faultBudgetSpent :: Text -> FaultBudget -> Diagnostic
faultBudgetSpent step budget =
    Diagnostic
        { diagnosticCode = CodeFaultBudgetSpent
        , diagnosticSeverity = SeverityWarning
        , diagnosticWhat = "The WM dropped its step for " <> step <> " " <> Text.pack (show (faultBudgetDrops budget)) <> " times within " <> window <> ", so it skips that step until " <> window <> " have passed since the first drop."
        , diagnosticNext = "Fix the config code of this step, then press mod+q. Until then, the WM runs the step again once the " <> window <> " have passed."
        , diagnosticLocation = Nothing
        , diagnosticSubject = Just step
        , diagnosticOutput = Nothing
        }
  where
    window = millisText (faultBudgetWindow budget)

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

-- | Milliseconds as a person reads them: whole seconds as @s@, any other time as @ms@.
millisText :: Word32 -> Text
millisText millis
    | millis `mod` 1000 == 0 = Text.pack (show (millis `div` 1000)) <> " s"
    | otherwise = Text.pack (show millis) <> " ms"

-- | An error's text, cut to 'whatCap' characters with @...@.
cut :: Text -> Text
cut text
    | Text.length text > whatCap = Text.take whatCap text <> "..."
    | otherwise = text
