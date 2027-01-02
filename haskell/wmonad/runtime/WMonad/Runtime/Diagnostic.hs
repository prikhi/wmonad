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
    wireLocation,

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
    stoodInThrew,
    stoodInOverBudget,
    stockAttemptOverBudget,
    faultBudgetSpent,
    logRecordThrew,
    logRecordOverBudget,

    -- * The config's load
    ValueFailure (..),
    configValueFailed,
    keyNotAKey,
    keyBoundTwice,
    keyReserved,

    -- * Showing a time span
    spanText,
) where

import Data.Char (toUpper)
import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List (mapAccumL)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Word (Word32)
import WMonad.Core.Budget (FaultBudget, StepBudget, faultBudgetFailures, faultBudgetWindow, stepBudgetMillis)
import WMonad.Core.ConfigCode (Blame (blameLocation, blameSubject), Slot (ChoiceSlot, LayoutSlot), Subject, codePlace, subjectText)
import WMonad.Core.Key (KeyError (keyErrorProblem, keyErrorText), KeyProblem (UnknownName), keyErrorMessage, keyText)
import WMonad.Core.Keymap (
    Binding (bindingAction, bindingDescription, bindingKey),
    ReservedBinding (ReservedBinding, reservedBinding, reservedChord),
    ReservedChord (QuitChord, RestartChord, RevertChord),
    TwiceBound (TwiceBound, twiceAgain, twiceFirst, twiceKey),
    reservedChordOf,
 )
import WMonad.Core.Log (Location (Location, locationFile, locationLine))
import WMonad.Core.Model.Tag (TagId (tagName, tagOutput), outputIdText, tagNameText)
import WMonad.Protocol.Generated.Diagnostics (
    Code (CodeConfigValueRanPast, CodeConfigValueThrew, CodeFaultBudgetSpent, CodeHelloRefused, CodeKeyBoundTwice, CodeKeyNotAKey, CodeKeyReserved, CodeKeyUnknownName, CodeLogRecordOverBudget, CodeLogRecordThrew, CodeStepOverBudget, CodeStepThrew, CodeWmExited),
    Diagnostic (Diagnostic, diagnosticCode, diagnosticLocation, diagnosticNext, diagnosticOutput, diagnosticSeverity, diagnosticSubject, diagnosticWhat),
    Severity (SeverityError, SeverityWarning),
 )
import WMonad.Protocol.Generated.Log (LogLocation (LogLocation, logLocationFile, logLocationLine))
import WMonad.Protocol.Wire (Numbered (number))
import WMonad.Runtime.Faults (Failure (RanOver, Threw))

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
stepThrew step by err = threwDiagnostic step by "" ("The WM's step for " <> step <> threwIn by <> ", so the WM dropped it and went on without it: " <> cut err)

{- | The error diagnostic for the cycle's window commands that threw, in
a cycle in which no step ran: the cycle sent no commands. Its subject is
as 'stepThrew' gives it.
-}
commandsThrew :: Maybe Blame -> Text -> Diagnostic
commandsThrew by err = threwDiagnostic commandsStep by "" ("The WM's step for " <> commandsStep <> threwIn by <> ", so the cycle sent no commands: " <> cut err)

-- | Where the step threw: in the subject's code, or nowhere it names.
threwIn :: Maybe Blame -> Text
threwIn = maybe " threw" (\by -> " threw in the config code of " <> subjectText (blameSubject by))

{- | The name of the step that gives the window commands of a cycle in
which no other step ran.
-}
commandsStep :: Text
commandsStep = "the cycle's window commands"

{- | A step's error diagnostic about @step@, blamed on config code or not,
saying @what@. A blamed one's subject is the code's, then @at@: where the
code runs.
-}
threwDiagnostic :: Text -> Maybe Blame -> Text -> Text -> Diagnostic
threwDiagnostic step by at what =
    Diagnostic
        { diagnosticCode = CodeStepThrew
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = what
        , diagnosticNext = "Fix the config code " <> maybe "that threw" (\blamed -> "of " <> subjectText (blameSubject blamed)) by <> ", then press mod+q. Run wmonad log --last 300 to see the error with the records around it."
        , diagnosticLocation = by >>= blameWireLocation
        , diagnosticSubject = Just (maybe step (\blamed -> subjectText (blameSubject blamed) <> at) by)
        , diagnosticOutput = Nothing
        }

-- | Where the config made the blamed code, on the wire.
blameWireLocation :: Blame -> Maybe LogLocation
blameWireLocation = fmap wireLocation . blameLocation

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
overBudgetDiagnostic step by = overBudgetIn step by ""

{- | The error diagnostic for @step@ past the budget, blamed on config code
or not, saying where the code runs after its subject, and what followed.
A blamed one's subject says where the code runs too.
-}
overBudgetIn :: Text -> Maybe Blame -> Text -> StepBudget -> Text -> Diagnostic
overBudgetIn step by at budget followed =
    Diagnostic
        { diagnosticCode = CodeStepOverBudget
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The WM's step for " <> step <> " ran past its time budget of " <> spanText (stepBudgetMillis budget) <> maybe "" (\blamed -> " in the config code of " <> subjectText (blameSubject blamed) <> at) by <> ", " <> followed
        , diagnosticNext = "Fix the config code " <> maybe ("that the WM runs for " <> step) (\blamed -> "of " <> subjectText (blameSubject blamed)) by <> ", so that it ends sooner, then press mod+q. Run wmonad log --last 300 to see the records around it."
        , diagnosticLocation = by >>= blameWireLocation
        , diagnosticSubject = Just (maybe step (\blamed -> subjectText (blameSubject blamed) <> at) by)
        , diagnosticOutput = Nothing
        }

{- | The error diagnostic for a step that threw in config code that has
stock code, then the error's text, cut to 'whatCap' characters: the WM
ran the step again with that stock code in the place of the code that
threw. The code's subject and where it runs are the diagnostic's
subject, so that the compositor's ring keeps apart the diagnostics of
each layout on each tag, and of each choice. It has the place the config
made the code.
-}
stoodInThrew :: Text -> Blame -> Slot -> Subject -> Text -> Diagnostic
stoodInThrew step by slot standIn err =
    threwDiagnostic step (Just by) (slotText slot) ("The WM's step for " <> step <> " threw in the config code of " <> subjectText (blameSubject by) <> slotText slot <> ", so the WM ran the step again with " <> subjectText standIn <> " in its place: " <> cut err)

{- | The error diagnostic for a step that ran past its time budget in
config code that has stock code: the WM stopped it and tried it once
more with the stock config in the place of all config code. The code's
subject and where it runs are the diagnostic's subject, as
'stoodInThrew' gives it, with the place the config made it.
-}
stoodInOverBudget :: Text -> Blame -> Slot -> StepBudget -> Diagnostic
stoodInOverBudget step by slot budget = overBudgetIn step (Just by) (slotText slot) budget triedWithStock

{- | The error diagnostic for a step that ran past its time budget before
it ran with the stock config, when no fault budget counts the failure:
outside config code, in stock code, or in config code that has no stock
code. The WM stopped the step and tried it once more with the stock
config in the place of all config code. Its subject is as
'stepOverBudget' gives it.
-}
stockAttemptOverBudget :: Text -> Maybe Blame -> StepBudget -> Diagnostic
stockAttemptOverBudget step by budget = overBudgetIn step by "" budget triedWithStock

-- | What followed a step past its budget that the WM tried once more with the stock config.
triedWithStock :: Text
triedWithStock = "so the WM stopped it and tried the step once more with the stock config in the place of all config code: the stock tall layout for each layout, and the default choice of its kind for each choice."

{- | Where config code runs, as a user reads it after the code's
subject: a layout's place in the config's list and its tag. A choice's
kind is in its subject already.
-}
slotText :: Slot -> Text
slotText = \case
    LayoutSlot tag place -> " (number " <> Text.pack (show (place + 1)) <> " in the config's layouts) on tag \"" <> tagNameText (tagName tag) <> "\" of output \"" <> outputIdText (tagOutput tag) <> "\""
    ChoiceSlot _ -> ""

{- | The warning diagnostic for config code that failed in one way, where
it runs, as often as the fault budget allows, with the place the config
made it. Its subject names the kind of failure, the code's subject and
where it runs. So the compositor's ring keeps apart the quarantines of
each layout on each tag and of each choice, and their two kinds. The WM
quarantines the code there, and runs stock code in its place: after
throws until the WM restarts, and after runs past the time budget until
the window that the first started ends, or the WM restarts.
-}
faultBudgetSpent :: Blame -> Slot -> Subject -> Failure -> FaultBudget -> Diagnostic
faultBudgetSpent by slot standIn failure budget =
    Diagnostic
        { diagnosticCode = CodeFaultBudgetSpent
        , diagnosticSeverity = SeverityWarning
        , diagnosticWhat = case failure of
            Threw -> "The config code of " <> placed <> " threw in " <> steps <> ", so the WM no longer runs it: it runs " <> subjectText standIn <> " in its place until the WM restarts."
            RanOver -> "The config code of " <> placed <> " ran past the time budget in " <> steps <> ", so the WM runs " <> subjectText standIn <> " in its place until " <> window <> " has passed since the first, or the WM restarts."
        , diagnosticNext = case failure of
            Threw -> "Fix the config code of " <> subject <> ", then press mod+q: the WM runs it again once it restarts."
            RanOver -> "If the computer was busy, wait: the WM runs the config code of " <> subject <> " again once " <> window <> " has passed since the first. Otherwise fix it so that it ends sooner, then press mod+q."
        , diagnosticLocation = blameWireLocation by
        , diagnosticSubject = Just $ case failure of
            Threw -> "the throws of " <> placed
            RanOver -> "the runs past the time budget of " <> placed
        , diagnosticOutput = Nothing
        }
  where
    subject = subjectText (blameSubject by)
    placed = subject <> slotText slot
    steps = Text.pack (show (faultBudgetFailures budget)) <> " of the WM's steps within " <> window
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

-- | How a value of the config failed when the WM's load forced it.
type ValueFailure :: Type
data ValueFailure
    = -- | It threw, with this error's text.
      ValueThrew !Text
    | -- | It ran past this step budget, so the load stopped it.
      ValueRanPast !StepBudget
    deriving stock (Eq, Show)

{- | The error diagnostic for a value of the config, as @what@ names it,
that failed when the WM's load forced it, at the place of the binding
that holds it, if a binding does. A throw and a run past the step budget
have codes of their own. An error's text is cut to 'whatCap' characters.
The config fails to load.
-}
configValueFailed :: Text -> Maybe Location -> ValueFailure -> Diagnostic
configValueFailed what place failure =
    Diagnostic
        { diagnosticCode = case failure of
            ValueThrew _ -> CodeConfigValueThrew
            ValueRanPast _ -> CodeConfigValueRanPast
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = case failure of
            ValueThrew err -> capitalized what <> " threw when the WM loaded the config, so the config fails to load: " <> cut err
            ValueRanPast budget -> capitalized what <> " ran past the step budget of " <> spanText (stepBudgetMillis budget) <> " when the WM loaded the config, so the config fails to load."
        , diagnosticNext = "Fix " <> what <> " so that it gives a value, then rebuild the config."
        , diagnosticLocation = wireLocation <$> place
        , diagnosticSubject = Just what
        , diagnosticOutput = Nothing
        }

{- | The error diagnostic for a binding whose key is a plain string that
is no key, with the binding's description and the place the config made
it. A keysym name that xkbcommon does not have has a code of its own. The
config fails to load.
-}
keyNotAKey :: Text -> Maybe Location -> KeyError -> Diagnostic
keyNotAKey description place err =
    Diagnostic
        { diagnosticCode = case keyErrorProblem err of
            UnknownName _ -> CodeKeyUnknownName
            _ -> CodeKeyNotAKey
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The key of " <> bindingAt place <> " is " <> keyErrorMessage err <> " So the config fails to load."
        , diagnosticNext = "Write the key as the message says, then rebuild the config."
        , diagnosticLocation = wireLocation <$> place
        , diagnosticSubject = Just (subjectOf (keyErrorText err) description)
        , diagnosticOutput = Nothing
        }

{- | The error diagnostic for a key that more than one binding binds, at
the first binding's place. A diagnostic has one place, so its text names
the place of each binding. It also names the key of each later binding
that the config wrote in another way. When the key is a reserved chord,
the next step says to give every binding another key. The config fails to
load.
-}
keyBoundTwice :: TwiceBound -> Diagnostic
keyBoundTwice TwiceBound{twiceFirst, twiceAgain, twiceKey} =
    Diagnostic
        { diagnosticCode = CodeKeyBoundTwice
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The key " <> written <> normalized <> " is bound more than once, so the config fails to load: by " <> bindingAt (placeOf twiceFirst) <> ", then by " <> listed (map later (toList twiceAgain)) <> "."
        , diagnosticNext = case reservedChordOf twiceKey of
            -- Any binding of a reserved chord fails the load, so none of them can stay.
            Just _ -> "Give every binding of the key another key, since the compositor keeps this chord for itself, then rebuild the config."
            Nothing -> "Keep one of the key's bindings, and give each other one another key, then rebuild the config."
        , diagnosticLocation = wireLocation <$> placeOf twiceFirst
        , diagnosticSubject = Just (bindingSubject twiceFirst)
        , diagnosticOutput = Nothing
        }
  where
    written = keyText (bindingKey twiceFirst)
    normalized
        | keyText twiceKey == written = ""
        | otherwise = ", which is " <> keyText twiceKey <> ","
    later binding
        | keyText (bindingKey binding) == written = bindingAt (placeOf binding)
        | otherwise = bindingAt (placeOf binding) <> " as " <> keyText (bindingKey binding)

-- | The texts as a list in a sentence: joined with commas, and "and" before the last.
listed :: [Text] -> Text
listed texts = case reverse texts of
    lastText : earlier@(_ : _) -> Text.intercalate ", " (reverse earlier) <> " and " <> lastText
    _ -> mconcat texts

{- | The error diagnostic for a chord the compositor keeps for itself, at
the place of its first binding. The config fails to load.
-}
keyReserved :: ReservedBinding -> Diagnostic
keyReserved ReservedBinding{reservedBinding, reservedChord} =
    Diagnostic
        { diagnosticCode = CodeKeyReserved
        , diagnosticSeverity = SeverityError
        , diagnosticWhat = "The key " <> keyText (bindingKey reservedBinding) <> " of " <> bindingAt (placeOf reservedBinding) <> " is a chord the compositor keeps for itself: " <> chordWork <> ". So the config fails to load."
        , diagnosticNext = "Bind another key, then rebuild the config."
        , diagnosticLocation = wireLocation <$> placeOf reservedBinding
        , diagnosticSubject = Just (bindingSubject reservedBinding)
        , diagnosticOutput = Nothing
        }
  where
    chordWork = case reservedChord of
        RestartChord -> "it rebuilds the config and restarts the WM"
        QuitChord -> "it ends the session"
        RevertChord -> "it goes back to the last good config"

-- | Where the config made the binding, if the call stack held it.
placeOf :: Binding -> Maybe Location
placeOf = codePlace . bindingAction

{- | A binding as a diagnostic's subject: its key as the config wrote it,
in double quotes, then its description in parentheses, if it has one.
-}
bindingSubject :: Binding -> Text
bindingSubject binding = subjectOf (keyText (bindingKey binding)) (bindingDescription binding)

-- | A key's text in double quotes, then a description in parentheses, if it is not empty.
subjectOf :: Text -> Text -> Text
subjectOf written description
    | Text.null description = quotedKey
    | otherwise = quotedKey <> " (" <> description <> ")"
  where
    quotedKey = "\"" <> written <> "\""

-- | A binding as a user reads it: at its place in the source, if it has one.
bindingAt :: Maybe Location -> Text
bindingAt = maybe "a binding" (\Location{locationFile, locationLine} -> "the binding at " <> locationFile <> ":" <> Text.pack (show locationLine))

-- | A place in the source, on the wire.
wireLocation :: Location -> LogLocation
wireLocation Location{locationFile, locationLine} = LogLocation locationFile locationLine

-- | The text with its first letter in upper case, to start a sentence.
capitalized :: Text -> Text
capitalized text = case Text.uncons text of
    Just (first, rest) -> Text.cons (toUpper first) rest
    Nothing -> text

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
