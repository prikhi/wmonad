{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

-- | The runtime forces a record before it sends it, and a record that throws never stops anything (#33).
module GuardTest (tests) where

import Control.Exception (AsyncException (StackOverflow, ThreadKilled), throw, try)
import Data.ByteString qualified as ByteString
import Data.Foldable (for_)
import Data.Maybe (isJust)
import Data.Text (Text)
import Data.Text qualified as Text
import Data.Text.Encoding (encodeUtf8)
import Data.Word (Word64)
import Effectful (runEff)
import Effectful.Concurrent (runConcurrent)
import Test.Assert (assertJust_, assertMatch_, assertNothing, matching, throwsWhenForced, withDetail)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core.Budget (defaultStepBudget)
import WMonad.Core.ConfigCode (StepTimeout (StepTimeout))
import WMonad.Core.Log
import WMonad.Runtime.Log (cutToFit, guardRecord, guardRecordWithin, messageThrew)
import WMonad.Runtime.StepTimer (runStepsAs)

tests :: TestTree
tests =
    testGroup
        "Guard"
        [ testCase "a record that forces cleanly goes out as it is, with no warning" clean
        , testCase "a message that throws becomes <log message threw>, with a warning" messageThrows
        , testCase "a field that throws gets the same text, and the others stay" fieldThrows
        , testCase "a field list that throws partway keeps the fields before it" spineThrows
        , testCase "a field whose name throws is called field, and each value kind is forced" eachKind
        , testCase "the warning names what threw and keeps the record's place" warningShape
        , testCase "a stack overflow is the record's fault" overflow
        , testCase "an asynchronous exception is thrown on" asyncOn
        , testCase "under the step budget, a record whose message or field runs past it is dropped whole" pastBudgetDropped
        , testCase "under the step budget, a record that forces cleanly or throws is guarded as without it" withinBudgetGuarded
        , testCase "a record that fits is not cut" cutFits
        , testCase "the longest text is cut, and only it, with the length it had" cutLongest
        , testCase "a cut keeps whole characters, as many as fit" cutWholeCharacters
        , testCase "a cut keeps whole three- and four-byte characters" cutWideCharacters
        , testCase "a long message is cut and marked as message_bytes" cutMessage
        , testCase "texts are cut to one cap, so a short one stays whole" cutSeveral
        , testCase "two fields of one name are each cut and marked" cutSameName
        , testCase "a record of many texts is cut to one cap" cutMany
        , testCase "a record that cannot fit with every text cut is not cut" cutCannotFit
        ]

record :: [Field] -> LogRecord
record fields = LogRecord Info (target "user.rules") "matched" fields Nothing

clean :: Assertion
clean = do
    let fields = [Field "count" (UIntValue 2), Field "name" (TextValue "x"), Field "on" (FlagValue True), Field "n" (IntValue (-1))]
    guardRecord (record fields) >>= (@?= (record fields, Nothing))

messageThrows :: Assertion
messageThrows = do
    (guarded, warning) <- guardRecord (record []){recordMessage = throwsWhenForced}
    guarded @?= (record []){recordMessage = messageThrew}
    fmap (\w -> (recordLevel w, recordTarget w, recordFields w)) warning
        @?= Just (Warn, target "wm.log", [Field "target" (TextValue "user.rules"), Field "threw" (TextValue "message")])

fieldThrows :: Assertion
fieldThrows = do
    (guarded, warning) <- guardRecord (record [Field "a" (UIntValue 1), Field "b" (TextValue throwsWhenForced), Field "c" (IntValue 3)])
    recordFields guarded @?= [Field "a" (UIntValue 1), Field "b" (TextValue messageThrew), Field "c" (IntValue 3)]
    recordMessage guarded @?= "matched"
    assertJust_ "the warning for a field that throws" warning

spineThrows :: Assertion
spineThrows = do
    (guarded, warning) <- guardRecord (record (Field "a" (UIntValue 1) : throwsWhenForced))
    recordFields guarded @?= [Field "a" (UIntValue 1), Field "fields" (TextValue messageThrew)]
    assertJust_ "the warning for a list of fields that throws" warning

eachKind :: Assertion
eachKind = do
    (guarded, _) <-
        guardRecord
            ( record
                [ Field throwsWhenForced (UIntValue 1)
                , Field "i" (IntValue throwsWhenForced)
                , Field "u" (UIntValue throwsWhenForced)
                , Field "f" (FlagValue throwsWhenForced)
                , Field "w" (WindowValue throwsWhenForced)
                , Field "t" (TextValue "fine")
                ]
            )
    recordFields guarded
        @?= [ Field "field" (UIntValue 1)
            , Field "i" (TextValue messageThrew)
            , Field "u" (TextValue messageThrew)
            , Field "f" (TextValue messageThrew)
            , Field "w" (TextValue messageThrew)
            , Field "t" (TextValue "fine")
            ]

warningShape :: Assertion
warningShape = do
    let here = Just (Location "Rules.hs" 12)
    (_, warning) <- guardRecord (record [Field "b" (TextValue throwsWhenForced)]){recordMessage = throwsWhenForced, recordLocation = here}
    fmap (\w -> (recordFields w, recordLocation w)) warning
        @?= Just ([Field "target" (TextValue "user.rules"), Field "threw" (TextValue "message, b")], here)

overflow :: Assertion
overflow = do
    (guarded, warning) <- guardRecord (record []){recordMessage = throw StackOverflow}
    recordMessage guarded @?= messageThrew
    assertJust_ "the warning for a message that overflows the stack" warning

asyncOn :: Assertion
asyncOn = do
    result <- try (guardRecord (record []){recordMessage = throw ThreadKilled})
    assertMatch_ "the guard of a message that throws ThreadKilled" (matching "ThreadKilled, thrown on" (\case Left ThreadKilled -> Just (); _ -> Nothing)) result

{- | A size that counts each text's UTF-8 bytes and eight bytes for each
other value, as a stand-in for the wire's, so the tests can work out by
hand what fits.
-}
sizeOf :: LogRecord -> Int
sizeOf r = bytes (recordMessage r) + sum [bytes name + valueBytes value | Field name value <- recordFields r]
  where
    valueBytes = \case
        TextValue text -> bytes text
        _ -> 8

bytes :: Text -> Int
bytes = ByteString.length . encodeUtf8

cutFits :: Assertion
cutFits = do
    let small = record [Field "rule" (TextValue "firefox")]
    -- 7 + 4 + 7 bytes, exactly the budget: as it is.
    cutToFit sizeOf 18 small @?= Just small

cutLongest :: Assertion
cutLongest = do
    let long = record [Field "note" (TextValue (Text.replicate 500 "y")), Field "rule" (TextValue "firefox")]
    -- "matched" 7, "note" 4 and its text, "rule" 4 and "firefox" 7, then
    -- note_bytes 10 and its 8: 40 bytes besides the note's text, so 60 of it fit.
    cutToFit sizeOf 100 long
        @?= Just (record [Field "note" (TextValue (Text.replicate 60 "y")), Field "rule" (TextValue "firefox"), Field "note_bytes" (UIntValue 500)])

cutWholeCharacters :: Assertion
cutWholeCharacters = do
    -- Two bytes for each: 9000 of them take 18000.
    let wide = record [Field "f" (TextValue (Text.replicate 9000 "é"))]
    -- 7 + 1 + f_bytes 7 + its 8 = 23 bytes besides the text: 977 bytes are
    -- left, 488 whole characters, and the half of one more is not cut in.
    cutToFit sizeOf 1000 wide @?= Just (record [Field "f" (TextValue (Text.replicate 488 "é")), Field "f_bytes" (UIntValue 18000)])

cutWideCharacters :: Assertion
cutWideCharacters = do
    -- Three bytes for each ideograph, four for each emoji.
    let mixed = record [Field "f" (TextValue (Text.replicate 300 "日😀"))]
    -- 23 bytes besides the text, as above: 77 are left, eleven pairs of 7
    -- bytes, and the ideograph of a twelfth would pass the cap.
    cutToFit sizeOf 100 mixed @?= Just (record [Field "f" (TextValue (Text.replicate 11 "日😀")), Field "f_bytes" (UIntValue 2100)])
    -- One byte less for the cap: the last emoji no longer fits, its ideograph does.
    cutToFit sizeOf 99 mixed @?= Just (record [Field "f" (TextValue (Text.replicate 10 "日😀" <> "日")), Field "f_bytes" (UIntValue 2100)])

cutMessage :: Assertion
cutMessage = do
    let loud = LogRecord Info (target "user.rules") (Text.replicate 5000 "m") [Field "rule" (TextValue "firefox")] Nothing
    -- "rule" and "firefox" 11, message_bytes 13 and its 8: 32 bytes, so
    -- 68 of the message fit.
    cutToFit sizeOf 100 loud
        @?= Just (LogRecord Info (target "user.rules") (Text.replicate 68 "m") [Field "rule" (TextValue "firefox"), Field "message_bytes" (UIntValue 5000)] Nothing)

cutSeveral :: Assertion
cutSeveral = do
    let two = record [Field "a" (TextValue (Text.replicate 300 "a")), Field "b" (TextValue (Text.replicate 200 "b")), Field "c" (TextValue "ccc")]
    -- 7 + "a" 1 + "b" 1 + "c" 1 + "ccc" 3, a_bytes 7 + 8, b_bytes 7 + 8 =
    -- 43 bytes besides a and b: they share 57, so both are cut to 28, and
    -- c, shorter than that, stays whole.
    cutToFit sizeOf 100 two
        @?= Just (record [Field "a" (TextValue (Text.replicate 28 "a")), Field "b" (TextValue (Text.replicate 28 "b")), Field "c" (TextValue "ccc"), Field "a_bytes" (UIntValue 300), Field "b_bytes" (UIntValue 200)])

cutCannotFit :: Assertion
cutCannotFit = do
    -- A thousand counts take 8000 bytes and hold no text to cut.
    let counts = record [Field "n" (UIntValue (fromIntegral n)) | n <- [1 .. 1000 :: Int]]
    assertNothing "the record of a thousand counts, cut to fit 1000 bytes" (cutToFit sizeOf 1000 counts)
    -- Positive control: under a budget it fits, it goes as it is.
    cutToFit sizeOf 10000 counts @?= Just counts

cutSameName :: Assertion
cutSameName = do
    let twins = record [Field "k" (TextValue (Text.replicate 300 "x")), Field "k" (TextValue (Text.replicate 100 "y"))]
    -- 7 + "k" 1 twice, k_bytes 7 + 8 twice = 39 bytes besides the texts:
    -- the two share 61, so each is cut to 30, with a mark of its own.
    cutToFit sizeOf 100 twins
        @?= Just (record [Field "k" (TextValue (Text.replicate 30 "x")), Field "k" (TextValue (Text.replicate 30 "y")), Field "k_bytes" (UIntValue 300), Field "k_bytes" (UIntValue 100)])

cutMany :: Assertion
cutMany = do
    let many = record [Field "f" (TextValue (Text.replicate 100 "z")) | _ <- [1 .. 400 :: Int]]
    -- Each field takes "f" 1, its text and f_bytes 7 + 8 once cut: with the
    -- message's 7, a budget of 16352 leaves 40 bytes a field, 24 of them text.
    cutToFit sizeOf 16352 many
        @?= Just (record ([Field "f" (TextValue (Text.replicate 24 "z")) | _ <- [1 .. 400 :: Int]] <> [Field "f_bytes" (UIntValue 100) | _ <- [1 .. 400 :: Int]]))

-- | The step that 'guardedWithin' runs every forcing as.
guardStep :: Word64
guardStep = 3

{- | The record guarded under a step budget, with every forcing run as
step 'guardStep' under the test timer, which stops a forcing only when it
throws that step's budget exception.
-}
guardedWithin :: LogRecord -> IO (Maybe (LogRecord, Maybe LogRecord))
guardedWithin rec_ = runEff (runConcurrent (runStepsAs guardStep (guardRecordWithin defaultStepBudget rec_)))

pastBudgetDropped :: Assertion
pastBudgetDropped = do
    let loops = throw (StepTimeout guardStep) :: Text
    guardedWithin (record []){recordMessage = loops} >>= assertNothing "the record whose message runs past the budget"
    guardedWithin (record [Field "a" (UIntValue 1), Field "b" (TextValue loops)]) >>= assertNothing "the record whose field runs past the budget"
    guardedWithin (record [Field loops (UIntValue 1)]) >>= assertNothing "the record whose field name runs past the budget"

withinBudgetGuarded :: Assertion
withinBudgetGuarded = do
    let fields = [Field "count" (UIntValue 2), Field "name" (TextValue "x")]
    guardedWithin (record fields) >>= (@?= Just (record fields, Nothing))
    -- A throw, and an earlier step's budget exception, are the record's throws.
    for_ [("a throw", throwsWhenForced), ("an earlier step's budget exception", throw (StepTimeout (guardStep - 1)))] $ \(how, bad) -> withDetail how $ do
        guarded <- guardedWithin (record []){recordMessage = bad}
        (fmap (recordMessage . fst) guarded, fmap (isJust . snd) guarded) @?= (Just messageThrew, Just True)
