{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | The WM's side of the manage cycle (@docs\/architecture.md@, sections 4
and 5.1).

After the hello, the compositor sends @ManageStart@ frames, each with one
cycle's events. The WM runs each event through the core's 'update', in
order, and answers with one @ManageFinish@: the commands after the last
step that ran, which are absolute, so the last set says it all; a cycle in
which no step ran answers with the commands of the model as it stands.
The cycle's log records follow in @LogBatch@ frames, after the answer, so
logging never delays a command, and only the answer may wait for room on
the way to the compositor. A step that throws, or runs past the config's
step budget, is dropped with an error record and an error diagnostic
that names the step, and the cycle goes on from the model before it. A
throw in config code, or a step that the budget stopped in it, also
names its layout or choice, its subject. A subject whose throws and
steps past the budget drop steps as often as the config's fault budget
allows gets one warning diagnostic, and until the budget's window ends,
a step it throws in or runs past the budget in is dropped without a
diagnostic. A throw that blames no config code, or a step that the
budget stopped outside config code, is dropped alone and never counts. The diagnostics go out in the answer, as commands, when the
agreed minor has them.
@LogFilterSet@ replaces the filter the records are made under.
-}
module WMonad.Runtime.Manage (
    -- * Serving the session
    serve,
    ServeEnd (..),

    -- * The agreed minor's gate
    Gated (gatedKept, gatedLogged),
    gateValues,

    -- * Translating
    coreEvent,
    stepName,
    wireCommand,
    wireRecord,
    coreFilter,
) where

import Control.Applicative ((<|>))
import Control.Exception (AsyncException (StackOverflow), SomeAsyncException, SomeException, displayException, evaluate, fromException, throwIO)
import Control.Monad (when)
import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Either (fromRight)
import Data.Int (Int32)
import Data.Kind (Type)
import Data.List (nub, partition)
import Data.List.NonEmpty (nonEmpty)
import Data.Maybe (catMaybes, fromMaybe, isJust)
import Data.Proxy (Proxy (Proxy))
import Data.Semigroup (Max (Max, getMax), sconcat)
import Data.Text qualified as Text
import Data.Word (Word32, Word64)
import Effectful (Eff, IOE, liftIO, (:>))
import Effectful.Exception (try)
import Effectful.State.Static.Local (State, modify, runState)
import WMonad.Core (Config (configFaultBudget, configStepBudget), Effect (Focus, Raise, SetBorder, SetGeometry, WarpPointer), Event (Event), EventKind (OutputConnected, PointerClicked, PointerClickedOutput, PointerEntered, PointerEnteredOutput, Started, StateRestored, WindowChanged, WindowClosed, WindowOpened), answerWarp, commands, savedState, update)
import WMonad.Core.Budget (StepBudget, faultBudgetDrops, faultBudgetWindow, stepBudgetMillis)
import WMonad.Core.ConfigCode (Blame (blameSubject), Blamed (Blamed, blamedBy, blamedCause), blame, subjectText, timedOut)
import WMonad.Core.Layout (Point (Point, pointX, pointY), Rect (Rect, rectHeight, rectWidth, rectX, rectY))
import WMonad.Core.Log (
    Field (Field),
    Filter (Filter),
    Level (Debug, Error, Info, Trace, Warn),
    Location (Location, locationFile, locationLine),
    LogRecord (LogRecord, recordFields, recordLevel, recordLocation, recordMessage, recordTarget),
    LogW,
    Threshold (Off, Through),
    Value (FlagValue, IntValue, TextValue, UIntValue, WindowValue),
    logWith,
    runLogW,
    target,
    targetText,
 )
import WMonad.Core.Model (Model, emptyModel, stampPointer)
import WMonad.Core.Model.Tag (mkOutputId)
import WMonad.Core.Model.Window (WindowProps (WindowProps), X11Props (X11Props), windowIdFromWire, windowIdToWire)
import WMonad.Core.Pointer (FocusClick (ClickJustFocuses))
import WMonad.Core.Random (Seed (Seed))
import WMonad.Core.Time (Time (Time))
import WMonad.Protocol.Generated.Input qualified as I
import WMonad.Protocol.Generated.Log qualified as L
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W
import WMonad.Protocol.Wire (Framed (frameType), Since (since), toBytes)
import WMonad.Runtime.Diagnostic (Diagnostic (diagnosticCode), commandsOverBudget, commandsStep, commandsThrew, errorThrew, faultBudgetSpent, logRecordOverBudget, logRecordThrew, stepOverBudget, stepThrew)
import WMonad.Runtime.Faults (Counted (Counted, Spent), Faults, countDrop, noFaults, skips)
import WMonad.Runtime.Frame (Frame (frameNumber), FrameError, encodeFrame, frameMessage, takeFrame)
import WMonad.Runtime.Hello (Agreed (agreedMinor, agreedStart))
import WMonad.Runtime.Log (cutToFit, forced, guardRecordWithin)
import WMonad.Runtime.LogQueue (LogQueue, Packing, Placement (InBatch, InNextBatch, NextCycle, TooBig), closeBatch, countDropped, emptyQueue, enqueue, place, pop, pushFront, recordBudget, startPacking, takeDropped)
import WMonad.Runtime.Socket (WmSocket, offerBytes, receive, sendBytes)
import WMonad.Runtime.StepTimer (Budgeted (Ended, PastBudget), StepTimer, withinBudget)

-- | Why serving the session ended.
type ServeEnd :: Type
data ServeEnd
    = -- | The compositor closed its end.
      Closed
    | -- | A frame from the compositor is not one, or does not decode.
      BadFrame !FrameError
    | -- | A frame of this type, which the WM never receives, came.
      UnexpectedFrame !Word64
    deriving stock (Eq, Show)

-- | Where serving stands between frames.
type Serving :: Type
data Serving = Serving
    { servingModel :: !Model
    , servingFilter :: !Filter
    , servingAgreed :: !Word32
    -- ^ The minor version agreed in the hello.
    , servingGeneration :: !Word64
    , servingLog :: !(LogQueue Queued)
    , servingSaved :: !(Maybe ByteString)
    {- ^ The state last sent, or last found over the cap, so the WM sends a
    state only when it changes and warns once for each one too big.
    -}
    , servingGateLogged :: !Bool
    -- ^ Whether the withholding warning was tried in this session, even if the filter dropped it.
    , servingFirst :: !Bool
    {- ^ Whether no cycle came yet in this session. The first cycle replays
    what the compositor holds and hands on the saved state, so its answer
    never warps.
    -}
    , servingFaults :: !Faults
    -- ^ The steps that each subject's throws dropped, for the fault budget.
    , servingPending :: [Diagnostic]
    {- ^ The log guard's diagnostics from the records the last cycle sent,
    oldest first, for the next answer.
    -}
    }

{- | A record that waits to go out: the filter generation it was made
under, the manage cycle it was made in, which goes out as its event id,
and the record.
-}
type Queued :: Type
data Queued = Queued
    { queuedGeneration :: !Word64
    , queuedEvent :: !Word64
    , queuedRecord :: LogRecord
    }

{- | Serve the session the hello agreed on, from the bytes that came after
the answer, until the compositor closes its end or sends a frame that is
not one. The model starts from the session's seed and clock.
-}
serve :: (IOE :> es, StepTimer :> es, WmSocket :> es) => Config -> Agreed -> ByteString -> Eff es ServeEnd
serve config agreed = go (Serving started quiet (agreedMinor agreed) 0 emptyQueue Nothing False True noFaults [])
  where
    start = agreedStart agreed
    -- No record can pass the filter before the compositor sends one.
    quiet = Filter Off []
    started = fst (fst (runLogW quiet (update config (Event (Time (S.clockMonotonic (S.sessionStartClock start))) (Started (Seed (S.sessionStartRngSeed start)))) emptyModel)))
    go serving input = case takeFrame S.frameCap input of
        Left err -> pure (BadFrame err)
        Right Nothing -> receive >>= maybe (pure Closed) (go serving . (input <>))
        Right (Just (frame, rest)) -> do
            next <- handle serving frame
            either pure (`go` rest) next
    handle serving frame
        | frameNumber frame == frameType (Proxy @S.ManageStart) =
            case frameMessage frame of
                Left err -> pure (Left (BadFrame err))
                Right cycleStart -> Right <$> manage config serving cycleStart
        | frameNumber frame == frameType (Proxy @L.LogFilterSet) =
            pure $ case frameMessage frame of
                Left err -> Left (BadFrame err)
                Right set -> Right serving{servingFilter = coreFilter set, servingGeneration = L.logFilterSetFilterGeneration set}
        | otherwise = pure (Left (UnexpectedFrame (fromIntegral (frameNumber frame))))

-- | Run one cycle and send its answer, then its records.
manage :: (IOE :> es, StepTimer :> es, WmSocket :> es) => Config -> Serving -> S.ManageStart -> Eff es Serving
manage config serving cycleStart = do
    let now = Time (S.manageStartNow cycleStart)
        (events, translated) = runLogW (servingFilter serving) (catMaybes <$> traverse (coreEvent now) (S.manageStartEvents cycleStart))
        -- The state the last WM saved is restored after the snapshot's events.
        restored = [Event now (StateRestored saved) | Just saved <- [S.manageStartSavedState cycleStart]]
        -- Where the pointer is now holds for every step of the cycle.
        pointed = maybe id (\(I.Point x y) -> stampPointer Point{pointX = fromIntegral x, pointY = fromIntegral y}) (S.manageStartPointer cycleStart) (servingModel serving)
    Stepped{steppedModel = model, steppedEffects = effects, steppedRecords = stepped, steppedDiagnostics = diagnostics, steppedFaults = faults} <- steps config (servingFilter serving) (not (servingFirst serving)) now (servingFaults serving) (events <> restored) pointed
    -- A state handed on counts as sent, so a restore that changes nothing sends nothing back.
    let lastSent = S.manageStartSavedState cycleStart <|> servingSaved serving
        ((toSave, saved), saving) = runLogW (servingFilter serving) (stateToSend config model lastSent)
        (gated, gateRecords) = runLogW (servingFilter serving) (gateValues (servingAgreed serving) (servingGateLogged serving) (map Outgoing (map wireCommand effects <> map S.CommandDiagnostic (servingPending serving <> diagnostics))))
    sendBytes (encodeFrame (S.ManageFinish (S.manageStartSeq cycleStart) (map outgoingCommand (gatedKept gated)) toSave))
    let generation = servingGeneration serving
    -- Every record of the cycle names it, so the compositor's log can show
    -- both sides of one cycle together.
    let cycleSeq = S.manageStartSeq cycleStart
    (rest, pending) <- sendRecords (configStepBudget config) generation (enqueue (map (Queued generation cycleSeq) (translated <> stepped <> saving <> gateRecords)) (servingLog serving))
    pure serving{servingModel = model, servingLog = rest, servingSaved = saved, servingGateLogged = gatedLogged gated, servingFirst = False, servingFaults = faults, servingPending = pending}

{- | A command as the gate weighs it: the minor of its variant, or, for a
diagnostic, the newer of its variant's and its code's, since a reader
refuses a code its schema lacks.
-}
type Outgoing :: Type
newtype Outgoing = Outgoing {outgoingCommand :: S.Command}

instance Since Outgoing where
    since (Outgoing command) = case command of
        S.CommandDiagnostic diagnostic -> max (since command) (since (diagnosticCode diagnostic))
        _ -> since command

{- | The result of 'gateValues'. It holds the values kept at the
agreed minor and whether the withholding warning was tried, even if the filter dropped it.
-}
type Gated :: Type -> Type

type role Gated representational
data Gated a = Gated
    { gatedKept :: [a]
    -- ^ The values at or below the agreed minor, in order.
    , gatedLogged :: Bool
    -- ^ Whether the withholding warning was tried in this session, even if the filter dropped it.
    }
    deriving stock (Eq, Show)

{- | The values that stay at the agreed minor, in order, and whether the
withholding warning was tried, even if the filter dropped it. The first
withholding tries one warning. A withholding after that tries none.
-}
gateValues :: (Since a) => Word32 -> Bool -> [a] -> LogW (Gated a)
gateValues agreed alreadyLogged values = case nonEmpty withheld of
    Nothing -> pure Gated{gatedKept = kept, gatedLogged = alreadyLogged}
    Just ws
        | alreadyLogged -> pure Gated{gatedKept = kept, gatedLogged = alreadyLogged}
        | otherwise -> do
            logWith Warn (target "wm.runtime") [Field "since" (UIntValue (fromIntegral (getMax (sconcat (fmap (Max . since) ws))))), Field "agreed" (UIntValue (fromIntegral agreed))] "the compositor's protocol version lacks a value the WM made; it is not sent"
            pure Gated{gatedKept = kept, gatedLogged = True}
  where
    (kept, withheld) = partition ((<= agreed) . since) values

{- | The model's state to send with a cycle's answer, if it differs from
the state last sent, and the state to remember as sent. A state over the
schema's state cap is not sent: it is logged once, and the compositor
keeps the one before it. A state past half the cap is sent and logged.
-}
stateToSend :: Config -> Model -> Maybe ByteString -> LogW (Maybe ByteString, Maybe ByteString)
stateToSend config model lastSent
    | Just state == lastSent = pure (Nothing, lastSent)
    | size > cap = do
        logWith Warn (target "wm.runtime") sizes "the WM's state is over the state cap, so it is not saved; the compositor keeps the one before it"
        pure (Nothing, Just state)
    | otherwise = do
        when (size > cap `div` 2) $
            logWith Warn (target "wm.runtime") sizes "the WM's state is past half the state cap"
        pure (Just state, Just state)
  where
    state = savedState config model
    size = fromIntegral (ByteString.length state) :: Word64
    cap = fromIntegral S.stateCap :: Word64
    sizes = [Field "bytes" (UIntValue size), Field "cap" (UIntValue cap)]

{- | Send what the queue holds, oldest first, in batches under the caps of
"WMonad.Runtime.LogQueue", and give what is left for the next cycle. Each
record is forced and encoded only when its turn comes. A batch names the
filter generation its records were made under, so a record of another
generation starts a new batch. The first batch carries the count of
records dropped since the last one; a count with no record left to send
goes in a batch of its own, under the @current@ generation. Each batch is
offered, never sent: one that finds no room goes back to the front of the
queue with its count, none of it dropped, and the cycle sends no more.
Each record names the cycle it was made in as its event id, even when it
goes out in a later one. Each record that throws when forced gives a
warning diagnostic at its place in the source, one for each place, oldest
first, for the next answer: this answer has gone already. Each text of a
record is forced under the step budget: a record whose text runs past it
is dropped and counted, with a warning record and a warning diagnostic in
its place.
-}
sendRecords :: forall es. (StepTimer :> es, WmSocket :> es) => StepBudget -> Word64 -> LogQueue Queued -> Eff es (LogQueue Queued, [Diagnostic])
sendRecords budget current waiting = fmap (nub . reverse) <$> runState [] (go startPacking Nothing [] waiting)
  where
    -- A batch is newest first, each record with its wire form.
    go :: Packing -> Maybe Word64 -> [(Queued, L.LogRecord)] -> LogQueue Queued -> Eff (State [Diagnostic] ': es) (LogQueue Queued)
    go packing generation batch queue = case pop queue of
        Nothing -> finish generation batch queue
        Just (queued, rest) -> do
            guardedOrNot <- guardRecordWithin budget (queuedRecord queued)
            case guardedOrNot of
                Just (guarded, warning) -> do
                    when (isJust warning) $ modify (logRecordThrew (wireLocation guarded) :)
                    fit packing generation batch rest (\record -> queued{queuedRecord = record}) (guarded : maybe [] pure warning)
                Nothing -> do
                    let stopped = queuedRecord queued
                    modify (logRecordOverBudget (wireLocation stopped) :)
                    fit packing generation batch (countDropped 1 rest) (\record -> queued{queuedRecord = record}) [overBudgetRecord stopped]
    -- The warning that stands in for a record whose text ran past the budget.
    overBudgetRecord stopped =
        LogRecord
            Warn
            (target "wm.log")
            "a log record ran past the step budget when it was forced; it is dropped"
            [ Field "target" (TextValue (targetText (recordTarget stopped)))
            , Field "budget_ms" (UIntValue (fromIntegral (stepBudgetMillis budget)))
            ]
            (recordLocation stopped)
    -- The records of one queued record, each to be queued as `queued` says.
    fit :: Packing -> Maybe Word64 -> [(Queued, L.LogRecord)] -> LogQueue Queued -> (LogRecord -> Queued) -> [LogRecord] -> Eff (State [Diagnostic] ': es) (LogQueue Queued)
    fit packing generation batch queue queued = \case
        [] -> go packing generation batch queue
        records@(record : more)
            | generation /= Just made && not (null batch) -> case closeBatch packing of
                Just packed -> flush generation batch (map queued records) queue >>= either pure (\left -> fit packed (Just made) [] left queued records)
                Nothing -> finish generation batch (pushFront (map queued records) queue)
            | otherwise ->
                let wire = wireRecord (queuedEvent (queued record)) record
                 in case place (ByteString.length (toBytes wire)) packing of
                        InBatch packed -> fit packed (Just made) ((queued record, wire) : batch) queue queued more
                        InNextBatch packed -> flush generation batch (map queued records) queue >>= either pure (\left -> fit packed (Just made) [(queued record, wire)] left queued more)
                        NextCycle -> finish generation batch (pushFront (map queued records) queue)
                        TooBig -> case cutToFit (ByteString.length . toBytes . wireRecord (queuedEvent (queued record))) recordBudget record of
                            Just cut -> fit packing generation batch queue queued (cut : more)
                            Nothing -> fit packing generation batch (countDropped 1 queue) queued more
          where
            made = queuedGeneration (queued record)
    finish :: Maybe Word64 -> [(Queued, L.LogRecord)] -> LogQueue Queued -> Eff (State [Diagnostic] ': es) (LogQueue Queued)
    finish generation batch queue
        | null batch, fst (takeDropped queue) == 0 = pure queue
        | otherwise = either id id <$> flush generation batch [] queue
    -- The queue after the batch went, or, when it found no room, the queue
    -- with the batch back in front, followed by @after@, the records
    -- taken out of the queue behind it.
    flush :: Maybe Word64 -> [(Queued, L.LogRecord)] -> [Queued] -> LogQueue Queued -> Eff (State [Diagnostic] ': es) (Either (LogQueue Queued) (LogQueue Queued))
    flush generation batch after queue = do
        let (dropped, left) = takeDropped queue
            made = fromMaybe current generation
        went <- offerBytes (encodeFrame (L.LogBatch (reverse (map snd batch)) dropped made))
        pure $
            if went
                then Right left
                else Left (pushFront (map fst (reverse batch) <> after) queue)

-- | What 'steps' gives for a cycle.
type Stepped :: Type
data Stepped = Stepped
    { steppedModel :: !Model
    -- ^ The model after the last step that ran.
    , steppedEffects :: [Effect]
    -- ^ The answer's commands.
    , steppedRecords :: [LogRecord]
    -- ^ The records of the steps that ran and of each throw, oldest first.
    , steppedDiagnostics :: [Diagnostic]
    {- ^ An error diagnostic for each step that was dropped, and a warning
    diagnostic for each fault budget spent, oldest first.
    -}
    , steppedFaults :: !Faults
    -- ^ The drops of each subject after the cycle.
    }

{- | Run each event through 'update', in order, under the filter, each
step under the guard. A step that throws or runs past the config's step
budget is dropped, with its records, and gives an error record and an
error diagnostic that names it. The next step starts from the model
before it. A throw that blames config code, and a step that the budget
stopped in config code, count against the config's fault budget for the
code's subject: the drop that spends it also gives a warning record and
a warning diagnostic, and until the window ends, a step that the subject
throws in or runs past the budget in is dropped with a debug record and
no diagnostic. Any other drop counts against no budget. The commands are those of the last
step that ran, or, when none ran, those of the model as it stands. When
the answer may warp, it ends with the warp 'answerWarp' gives for the
steps that ran. A warp that is dropped in the same way leaves the answer
without one.
-}
steps :: (IOE :> es, StepTimer :> es) => Config -> Filter -> Bool -> Time -> Faults -> [Event] -> Model -> Eff es Stepped
steps config logFilter mayWarp now faults0 events start = go faults0 [] [] Nothing [] events start
  where
    go faults records diagnostics latest ran [] model = case latest of
        Just effects
            | mayWarp -> do
                (faults', warped) <- guarded faults (eventGuard warpStep "the answer's warp threw; the answer goes without it") (forceStep ((model, maybe [] pure (answerWarp config start (reverse ran))), []))
                pure $ case warped of
                    Right ((_, warp), _) -> done faults' model (effects <> warp) records diagnostics
                    Left (dropped, raised) -> done faults' model effects (dropped <> records) (reverse raised <> diagnostics)
            | otherwise -> pure (done faults model effects records diagnostics)
        Nothing -> do
            (faults', current) <- guarded faults commandsGuard (forceStep ((model, commands config model), []))
            pure $ case current of
                Right ((_, effects), _) -> done faults' model effects records diagnostics
                Left (dropped, raised) -> done faults' model [] (dropped <> records) (reverse raised <> diagnostics)
    go faults records diagnostics latest ran (event@(Event _ kind) : rest) model = do
        (faults', stepped) <- guarded faults (eventGuard (stepName kind) eventThrew) (forceStep (runLogW logFilter (update config event model)))
        case stepped of
            Right ((model', effects), made) -> go faults' (reverse made <> records) diagnostics (Just effects) ((kind, model') : ran) rest model'
            Left (dropped, raised) -> go faults' (dropped <> records) (reverse raised <> diagnostics) latest ran rest model
    done faults model effects records diagnostics = Stepped{steppedModel = model, steppedEffects = effects, steppedRecords = reverse records, steppedDiagnostics = reverse diagnostics, steppedFaults = faults}
    budget = configStepBudget config
    faultsBudget = configFaultBudget config
    eventThrew :: Text.Text
    eventThrew = "an event's step threw; it is dropped"
    warpStep :: Text.Text
    warpStep = "the pointer move that follows the focus"
    eventGuard step message = Guard{guardStep = step, guardThrew = stepThrew step, guardOver = \by -> stepOverBudget step by budget, guardMessage = message}
    commandsGuard = Guard{guardStep = commandsStep, guardThrew = commandsThrew, guardOver = (`commandsOverBudget` budget), guardMessage = eventThrew}
    {- The step's result, or, when it is dropped, its records, newest
    first, and its diagnostics, oldest first, with the faults after it. -}
    guarded faults Guard{guardStep, guardThrew, guardOver, guardMessage} run = do
        result <- try (withinBudget budget run)
        case result of
            Right (Ended ok) -> pure (faults, Right ok)
            -- A step that passed its budget outside config code blames none: it is dropped alone.
            Right (PastBudget Nothing) -> pure (faults, Left (overRecord [], [guardOver Nothing]))
            Right (PastBudget (Just by)) -> counted by (\subjectField -> pure (overRecord [subjectField], guardOver (Just by)))
            Left (err :: SomeException)
                | Just StackOverflow <- fromException err -> unblamed err
                {- The step's own budget exception never gets here:
                'withinBudget' takes it back, by the step's number. One here is
                an earlier step's. When the budget stopped an earlier step
                inside config code's 'WMonad.Core.ConfigCode.call', the
                value that step was forcing keeps the exception, blamed,
                and throws it as a plain exception each time it is forced
                again. So it is a throw that blames no config code. -}
                | Just _ <- timedOut err -> unblamed err
                | Just (_ :: SomeAsyncException) <- fromException err -> liftIO (throwIO err)
                | Just Blamed{blamedBy, blamedCause} <- blame err -> counted blamedBy (threwBlamed blamedBy blamedCause)
                | otherwise -> unblamed err
      where
        stepField = Field "step" (TextValue guardStep)
        -- A throw that blames no config code drops its step alone, and never counts.
        unblamed err = do
            shown <- shownText err
            pure (faults, Left (threwRecord [] shown, [guardThrew Nothing shown]))
        threwBlamed by cause subjectField = do
            shown <- shownText cause
            pure (threwRecord [subjectField] shown, guardThrew (Just by) shown)
        {- A drop that blames config code counts toward its subject's fault
        budget. `dropped` gives the drop's records, newest first, and its
        diagnostic, from the record field of the subject. -}
        counted by dropped
            | skips faultsBudget now subject faults =
                pure (faults, Left (logged (logWith Debug (target "wm.runtime") [stepField, subjectField] "a step threw or ran past its time budget in config code whose fault budget is spent; it is dropped without a diagnostic until the budget's window ends"), []))
            | otherwise = do
                (made, diagnostic) <- dropped subjectField
                pure $ case countDrop faultsBudget now subject faults of
                    (faults', Counted) -> (faults', Left (made, [diagnostic]))
                    (faults', Spent) ->
                        ( faults'
                        , Left
                            ( logged (logWith Warn (target "wm.runtime") [stepField, subjectField, Field "drops" (UIntValue (fromIntegral (faultBudgetDrops faultsBudget))), Field "window_ms" (UIntValue (fromIntegral (faultBudgetWindow faultsBudget)))] "config code threw or ran past its time budget as often as the fault budget allows; each step it does so in is dropped without a diagnostic until the budget's window ends") <> made
                            , [diagnostic, faultBudgetSpent by faultsBudget]
                            )
                        )
          where
            subject = blameSubject by
            subjectField = Field "subject" (TextValue (subjectText subject))
        overRecord fields = logged (logWith Error (target "wm.runtime") ([stepField, Field "budget_ms" (UIntValue (fromIntegral (stepBudgetMillis budget)))] <> fields) "a step ran past its time budget; it is dropped")
        threwRecord fields shown = logged (logWith Error (target "wm.runtime") ([Field "error" (TextValue shown), stepField] <> fields) guardMessage)
        -- The error's message may throw or loop too, so it is forced here,
        -- under a guard and a step budget of its own, and never later, in
        -- the answer's encoding.
        shownText err = budgetedText <$> withinBudget budget (shownError err)
        budgetedText = \case
            Ended shown -> shown
            PastBudget _ -> errorThrew
    -- A step's records, newest first.
    logged = reverse . snd . runLogW logFilter

{- | What the guard says of a step it drops: the step's name, its
diagnostic when it throws and when it runs past its budget, each blamed
on config code or not, and the error record's message when it throws.
-}
type Guard :: Type
data Guard = Guard
    { guardStep :: Text.Text
    , guardThrew :: Maybe Blame -> Text.Text -> Diagnostic
    , guardOver :: Maybe Blame -> Diagnostic
    , guardMessage :: Text.Text
    }

{- | An error's message, forced whole, or 'errorThrew' when forcing it
throws, a stack overflow included. Another asynchronous exception is
thrown on, as 'forced' does.
-}
shownError :: SomeException -> IO Text.Text
shownError err = fromRight errorThrew <$> forced (Text.pack (displayException err))

{- | The name of an event's step, as a diagnostic's subject names it for
the user.
-}
stepName :: EventKind -> Text.Text
stepName = \case
    Started _ -> "the session's start"
    OutputConnected _ _ -> "an output's connection"
    WindowOpened _ _ -> "a window's opening"
    WindowClosed _ -> "a window's closing"
    WindowChanged _ _ -> "a window's change"
    StateRestored _ -> "the saved state's restore"
    PointerEntered _ -> "the pointer's entry into a window"
    PointerClicked _ -> "a click on a window"
    PointerEnteredOutput _ -> "the pointer's entry onto an output"
    PointerClickedOutput _ -> "a click on an output"

{- | The step's model, every command and the spine of its record list
evaluated, so a throw happens here. Each record's contents are forced
later, by 'guardRecordWithin'.
-}
forceStep :: ((Model, [Effect]), [LogRecord]) -> IO ((Model, [Effect]), [LogRecord])
forceStep ((model, effects), made) = do
    _ <- evaluate model
    mapM_ evaluate effects
    _ <- evaluate (length made)
    pure ((model, effects), made)

{- | The core event of one wire event at the cycle's time, or 'Nothing' for
one the core does not take, with a record of why.
-}
coreEvent :: Time -> S.Event -> LogW (Maybe Event)
coreEvent now event = case event of
    S.EventOutputConnected (O.Connected name rect) -> onOutput name (\output -> OutputConnected output (coreRect rect))
    S.EventWindowOpened (W.Opened window props) -> pure (Just (Event now (WindowOpened (windowIdFromWire window) (coreProps props))))
    S.EventWindowClosed (W.Closed window) -> pure (Just (Event now (WindowClosed (windowIdFromWire window))))
    S.EventWindowChanged (W.Changed window props) -> pure (Just (Event now (WindowChanged (windowIdFromWire window) (coreProps props))))
    S.EventClockChanged _ -> do
        logWith Debug (target "wm.runtime") [] "the clock record changed; the core reads time from each cycle"
        pure Nothing
    S.EventPointerEntered (I.Entered window) -> pure (Just (Event now (PointerEntered (windowIdFromWire window))))
    S.EventPointerClicked (I.Clicked window) -> pure (Just (Event now (PointerClicked (windowIdFromWire window))))
    S.EventPointerEnteredOutput (I.OutputEntered name) -> onOutput name PointerEnteredOutput
    S.EventPointerClickedOutput (I.OutputClicked name) -> onOutput name PointerClickedOutput
    S.EventSpawnFailed _ -> do
        logWith Debug (target "wm.runtime") [] "the compositor says a program did not start; the WM asks for none yet"
        pure Nothing
  where
    onOutput name kind = case mkOutputId name of
        Left _ -> do
            logWith Warn (target "wm.runtime") [Field "output" (TextValue name)] "an output's name is no name; its event is dropped"
            pure Nothing
        Right output -> pure (Just (Event now (kind output)))
    coreRect (O.Rect x y w h) = Rect{rectX = fromIntegral x, rectY = fromIntegral y, rectWidth = fromIntegral w, rectHeight = fromIntegral h}
    coreProps (W.Props title appId x11) = WindowProps title appId (fmap (\(W.PropsX11 c i r) -> X11Props c i r) x11)

{- | The wire command of a core effect. A negative size goes out as zero, and
a warp's point past the wire's range goes out at the edge of it.
-}
wireCommand :: Effect -> S.Command
wireCommand effect = case effect of
    SetGeometry window rect -> S.CommandSetGeometry (W.SetGeometry (windowIdToWire window) (wireRect rect))
    SetBorder window shown -> S.CommandSetBorder (W.SetBorder (windowIdToWire window) shown)
    Raise window -> S.CommandRaise (W.Raise (windowIdToWire window))
    Focus window click -> S.CommandFocus (I.Focus (fmap windowIdToWire window) (click == ClickJustFocuses))
    WarpPointer Point{pointX, pointY} -> S.CommandWarpPointer (I.WarpPointer (I.Point (clamped pointX) (clamped pointY)))
  where
    clamped :: Int -> Int32
    clamped = fromIntegral . max (toInteger (minBound :: Int32)) . min (toInteger (maxBound :: Int32)) . toInteger
    wireRect Rect{rectX, rectY, rectWidth, rectHeight} =
        O.Rect (fromIntegral rectX) (fromIntegral rectY) (fromIntegral (max 0 rectWidth)) (fromIntegral (max 0 rectHeight))

-- | A guarded record on the wire, made in the manage cycle `event`.
wireRecord :: Word64 -> LogRecord -> L.LogRecord
wireRecord event record =
    L.LogRecord
        { L.logRecordLevel = wireLevel (recordLevel record)
        , L.logRecordTarget = targetText (recordTarget record)
        , L.logRecordMessage = recordMessage record
        , L.logRecordFields = [L.LogField name (wireValue value) | Field name value <- recordFields record]
        , L.logRecordEvent = Just event
        , L.logRecordWindows = nub [windowIdToWire window | Field _ (WindowValue window) <- recordFields record]
        , L.logRecordLocation = wireLocation record
        }
  where
    wireValue value = case value of
        TextValue text -> L.LogValueText text
        IntValue n -> L.LogValueInt n
        UIntValue n -> L.LogValueUint n
        FlagValue b -> L.LogValueFlag b
        WindowValue window -> L.LogValueUint (windowIdToWire window)

-- | A record's place in the source, on the wire.
wireLocation :: LogRecord -> Maybe L.LogLocation
wireLocation = fmap (\Location{locationFile, locationLine} -> L.LogLocation locationFile locationLine) . recordLocation

wireLevel :: Level -> L.Level
wireLevel level = case level of
    Error -> L.LevelError
    Warn -> L.LevelWarn
    Info -> L.LevelInfo
    Debug -> L.LevelDebug
    Trace -> L.LevelTrace

-- | The filter a @LogFilterSet@ sets.
coreFilter :: L.LogFilterSet -> Filter
coreFilter set =
    Filter
        (threshold (L.logFilterSetDefault set))
        [(L.logDirectiveTarget directive, threshold (L.logDirectiveThreshold directive)) | directive <- L.logFilterSetDirectives set]
  where
    threshold t = case t of
        L.ThresholdOff -> Off
        L.ThresholdError -> Through Error
        L.ThresholdWarn -> Through Warn
        L.ThresholdInfo -> Through Info
        L.ThresholdDebug -> Through Debug
        L.ThresholdTrace -> Through Trace
