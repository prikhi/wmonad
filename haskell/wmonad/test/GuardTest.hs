{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

-- | The runtime forces a record before it sends it, and a record that throws never stops anything (#33).
module GuardTest (tests) where

import Control.Exception (AsyncException (StackOverflow, ThreadKilled), throw, try)
import Test.Assert (assertJust_, assertMatch_, matching, throwsWhenForced)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core.Log
import WMonad.Runtime.Log (guardRecord, messageThrew)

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
                , Field "t" (TextValue "fine")
                ]
            )
    recordFields guarded
        @?= [ Field "field" (UIntValue 1)
            , Field "i" (TextValue messageThrew)
            , Field "u" (TextValue messageThrew)
            , Field "f" (TextValue messageThrew)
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
