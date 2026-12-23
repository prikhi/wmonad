{- | The tests of the assertions: each one's pass, the exact message of its
failure, and the line a failure names, in tasty-hunit and in hedgehog.
-}
module Main (main) where

import BadHints (badHints)
import Control.Exception (ArithException (DivideByZero), AsyncException (UserInterrupt), ErrorCall (ErrorCall), evaluate, throwIO, try)
import Control.Monad (void)
import Data.Foldable (for_)
import Data.List.NonEmpty (NonEmpty ((:|)))
import GHC.Stack (HasCallStack, SrcLoc (srcLocFile, srcLocStartLine))
import Hedgehog (PropertyT, forAll, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Internal.Property (defaultConfig, test)
import Hedgehog.Internal.Report (FailureReport (failureAnnotations, failureDiff, failureLocation, failureMessage, failureShrinks), Report (reportStatus), Result (Failed, GaveUp, OK))
import Hedgehog.Internal.Runner (checkReport)
import Hedgehog.Internal.Seed qualified as Seed
import Hedgehog.Internal.Source (LineNo (LineNo), Span (spanFile, spanStartLine))
import Hedgehog.Range qualified as Range
import Test.Assert
import Test.Tasty (TestTree, defaultMain, testGroup)
import Test.Tasty.HUnit (Assertion, HUnitFailure (HUnitFailure), assertFailure, testCase, (@?=))

main :: IO ()
main = defaultMain tests

tests :: TestTree
tests =
    testGroup
        "test-assert"
        [ testCase "assertMatch gives what the match takes" match
        , testCase "assertPredicate passes a value that passes the check" predicate
        , testCase "assertRight and assertLeft give the inside" eithers
        , testCase "assertJust gives the inside, assertNothing passes on Nothing" maybes
        , testCase "a failure shows a negative number in parentheses" negative
        , testCase "assertOne gives the only element" one
        , testCase "assertNonEmpty gives the elements" nonEmpty
        , testCase "assertLength counts the elements" lengths
        , testCase "assertElem and assertNotElem look for an element" elements
        , testCase "assertSameElements ignores the order and counts each element" sameElements
        , testCase "assertAll shows the elements that fail" allPass
        , testCase "assertDistinct names the elements that are there twice" distinct
        , testCase "assertContains and assertNotContains look for a fragment" contains
        , testCase "assertStartsWith and assertEndsWith look at the ends" ends
        , testCase "assertThrows gives the exception, assertDoesNotThrow the value" throwing
        , testCase "a failure in a test case names the line of the test" callerLine
        , testCase "a failure through a helper with a call stack names the line of the test" throughHelper
        , testCase "a failure in a property names the line of the test, with the message" propertyLine
        , testCase "a failing property still shrinks" propertyShrinks
        , testCase "a detail follows the message of the assertion that fails inside it" details
        , testCase "a hint that says nothing does not compile" badHints
        ]

{- | The assertion fails with exactly this message. The exact text is
compared here, and only here, because the message is what this package
makes.
-}
failsWith :: (HasCallStack) => String -> IO a -> Assertion
failsWith message assertion =
    try assertion >>= \case
        Left (HUnitFailure _ got) -> got @?= message
        Right _ -> assertFailure ("the assertion passed, and should fail with: " <> message)

-- | A number under ten, doubled.
small :: Int -> Maybe Int
small n = if n < 10 then Just (n * 2) else Nothing

match :: Assertion
match = do
    assertMatch "the count" (matching "a number under 10" small) 3 >>= (@?= 6)
    assertMatch_ "the count" (matching "a number under 10" small) 3
    failsWith "the count: Got 12, Expected a number under 10" (assertMatch "the count" (matching "a number under 10" small) 12)
    failsWith "the count: Got 12, Expected a number under 10" (assertMatch_ "the count" (matching "a number under 10" small) 12)

predicate :: Assertion
predicate = do
    assertPredicate "the count" (satisfying "an even number" even) (4 :: Int)
    failsWith "the count: Got 5, Expected an even number" (assertPredicate "the count" (satisfying "an even number" even) (5 :: Int))

eithers :: Assertion
eithers = do
    assertRight "the parse" (Right 'a' :: Either Int Char) >>= (@?= 'a')
    assertRight_ "the parse" (Right 'a' :: Either Int Char)
    failsWith "the parse: Got Left 7, Expected a Right" (assertRight "the parse" (Left 7 :: Either Int Char))
    failsWith "the parse: Got Left 7, Expected a Right" (assertRight_ "the parse" (Left 7 :: Either Int Char))
    assertLeft "the parse" (Left 7 :: Either Int Char) >>= (@?= 7)
    assertLeft_ "the parse" (Left 7 :: Either Int Char)
    failsWith "the parse: Got Right 'a', Expected a Left" (assertLeft "the parse" (Right 'a' :: Either Int Char))
    failsWith "the parse: Got Right 'a', Expected a Left" (assertLeft_ "the parse" (Right 'a' :: Either Int Char))

maybes :: Assertion
maybes = do
    assertJust "the first" (Just 'a') >>= (@?= 'a')
    assertJust_ "the first" (Just 'a')
    failsWith "the first: Got Nothing, Expected a Just" (assertJust "the first" (Nothing :: Maybe Char))
    failsWith "the first: Got Nothing, Expected a Just" (assertJust_ "the first" (Nothing :: Maybe Char))
    assertNothing "the rest" (Nothing :: Maybe Char)
    failsWith "the rest: Got Just 'a', Expected Nothing" (assertNothing "the rest" (Just 'a'))

negative :: Assertion
negative = do
    failsWith "the count: Got Left (-1), Expected a Right" (assertRight "the count" (Left (-1) :: Either Int Char))
    failsWith "the count: Got Right (-1), Expected a Left" (assertLeft "the count" (Right (-1) :: Either Char Int))
    failsWith "the count: Got Just (-1), Expected Nothing" (assertNothing "the count" (Just (-1 :: Int)))

one :: Assertion
one = do
    assertOne "the replies" "a" >>= (@?= 'a')
    assertOne "the replies" (Just 'a') >>= (@?= 'a')
    assertOne_ "the replies" "a"
    failsWith "the replies: Got \"\" (0 elements), Expected exactly 1 element" (assertOne "the replies" "")
    failsWith "the replies: Got \"ab\" (2 elements), Expected exactly 1 element" (assertOne "the replies" "ab")
    failsWith "the replies: Got [1,2] (2 elements), Expected exactly 1 element" (assertOne_ "the replies" [1, 2 :: Int])

nonEmpty :: Assertion
nonEmpty = do
    assertNonEmpty "the effects" "ab" >>= (@?= 'a' :| "b")
    assertNonEmpty_ "the effects" "ab"
    failsWith "the effects: Got no elements, Expected at least 1 element" (assertNonEmpty "the effects" "")
    failsWith "the effects: Got no elements, Expected at least 1 element" (assertNonEmpty_ "the effects" "")

lengths :: Assertion
lengths = do
    assertLength "the tags" 2 "ab"
    assertLength "the tags" 0 ""
    failsWith "the tags: Got \"ab\" (2 elements), Expected 3 elements" (assertLength "the tags" 3 "ab")
    failsWith "the tags: Got \"ab\" (2 elements), Expected 1 element" (assertLength "the tags" 1 "ab")
    failsWith "the tags: Got \"a\" (1 element), Expected 0 elements" (assertLength "the tags" 0 "a")

elements :: Assertion
elements = do
    assertElem "the outputs" 2 [1, 2, 3 :: Int]
    failsWith "the outputs: Got [1,2,3], Expected the element 4 among them" (assertElem "the outputs" 4 [1, 2, 3 :: Int])
    assertNotElem "the outputs" 4 [1, 2, 3 :: Int]
    failsWith "the outputs: Got [1,2,3], Expected no element 2 among them" (assertNotElem "the outputs" 2 [1, 2, 3 :: Int])

sameElements :: Assertion
sameElements = do
    assertSameElements "the windows" [1, 2, 2 :: Int] [2, 1, 2]
    assertSameElements "the windows" [] ([] :: [Int])
    failsWith
        "the windows: Got [3,1], Expected the elements of [1,2] in any order (missing [2], extra [3])"
        (assertSameElements "the windows" [1, 2 :: Int] [3, 1])
    -- An element that is there once is not there twice.
    failsWith
        "the windows: Got [1,2], Expected the elements of [1,2,2] in any order (missing [2], extra [])"
        (assertSameElements "the windows" [1, 2, 2 :: Int] [1, 2])
    failsWith
        "the windows: Got [1,1], Expected the elements of [1] in any order (missing [], extra [1])"
        (assertSameElements "the windows" [1 :: Int] [1, 1])

allPass :: Assertion
allPass = do
    assertAll "the counts" (satisfying "every count even" even) [2, 4 :: Int]
    assertAll "the counts" (satisfying "every count even" even) ([] :: [Int])
    failsWith "the counts: Got [3,5] among 3 elements, Expected every count even" (assertAll "the counts" (satisfying "every count even" even) [2, 3, 5 :: Int])

distinct :: Assertion
distinct = do
    assertDistinct "the windows" [2, 1, 3 :: Int]
    assertDistinct "the windows" ([] :: [Int])
    failsWith "the windows: Got [2,1,2,3,1,2], Expected no element twice (repeated [1,2])" (assertDistinct "the windows" [2, 1, 2, 3, 1, 2 :: Int])

contains :: Assertion
contains = do
    assertContains "the message" "b" "abc"
    assertContains "the message" "" "abc"
    failsWith "the message: Got \"abc\", Expected it to contain \"ac\"" (assertContains "the message" "ac" "abc")
    assertNotContains "the message" "ac" "abc"
    failsWith "the message: Got \"abc\", Expected it not to contain \"bc\"" (assertNotContains "the message" "bc" "abc")

ends :: Assertion
ends = do
    assertStartsWith "the line" "ab" "abc"
    failsWith "the line: Got \"abc\", Expected it to start with \"bc\"" (assertStartsWith "the line" "bc" "abc")
    assertEndsWith "the line" "bc" "abc"
    failsWith "the line: Got \"abc\", Expected it to end with \"ab\"" (assertEndsWith "the line" "ab" "abc")

{- | Every assertion fails at the line that calls it. One that loses its
call stack reports a line of "Test.Assert" in place of this file's.
-}
callerLine :: Assertion
callerLine = do
    reported <-
        traverse
            failureLine
            [ void (assertMatch "x" (matching "y" small) 12)
            , assertMatch_ "x" (matching "y" small) 12
            , assertPredicate "x" (satisfying "y" even) (5 :: Int)
            , void (assertRight "x" (Left 'a' :: Either Char ()))
            , assertRight_ "x" (Left 'a' :: Either Char Char)
            , void (assertLeft "x" (Right 'a' :: Either () Char))
            , assertLeft_ "x" (Right 'a' :: Either Char Char)
            , void (assertJust "x" (Nothing :: Maybe ()))
            , assertJust_ "x" (Nothing :: Maybe Char)
            , assertNothing "x" (Just 'a')
            , void (assertOne "x" "ab")
            , assertOne_ "x" "ab"
            , void (assertNonEmpty "x" "")
            , assertNonEmpty_ "x" ""
            , assertLength "x" 1 "ab"
            , assertElem "x" 'd' "abc"
            , assertNotElem "x" 'a' "abc"
            , assertSameElements "x" "ab" "abc"
            , assertAll "x" (satisfying "y" even) [1 :: Int]
            , assertDistinct "x" "aa"
            , assertContains "x" "d" "abc"
            , assertThrows_ @ErrorCall "x" (pure ())
            , void (assertThrows @ErrorCall "x" (pure ()))
            , assertDoesNotThrow_ "x" (throwIO (ErrorCall "boom"))
            , assertDoesNotThrow "x" (throwIO (ErrorCall "boom"))
            , assertNotContains "x" "b" "abc"
            , assertStartsWith "x" "b" "abc"
            , assertEndsWith "x" "b" "abc"
            ]
    -- The calls above sit one to a line, in order.
    case reported of
        first : rest -> rest @?= take (length rest) [first + 1 ..]
        [] -> assertFailure "no assertion ran"

-- | The line a failing assertion reports, which must be in this file.
failureLine :: (HasCallStack) => IO () -> IO Int
failureLine assertion =
    try assertion >>= \case
        Left (HUnitFailure (Just location) _) -> do
            assertEndsWith "the file of the failure" "test-assert/test/Main.hs" (srcLocFile location)
            pure (srcLocStartLine location)
        Left (HUnitFailure Nothing message) -> assertFailure ("a failure with no line: " <> message)
        Right () -> assertFailure "the assertion passed"

-- | A helper of a test, as a test would write one: it carries the call stack.
evenCount :: (HasCallStack, MonadAssert m) => Int -> m ()
evenCount = assertPredicate "the count" (satisfying "an even number" even)

throughHelper :: Assertion
throughHelper = do
    here <- failureLine (assertPredicate "x" (satisfying "y" even) (5 :: Int))
    viaHelper <- failureLine (evenCount 5)
    viaHelper @?= here + 1
    viaProperty <- failedProperty (evenCount 5)
    fmap spanStartLine (failureLocation viaProperty) @?= Just (LineNo (here + 3))

-- | The report of a property that must fail.
failedProperty :: (HasCallStack) => PropertyT IO () -> IO FailureReport
failedProperty body = do
    report <- checkReport defaultConfig 30 (Seed.from 7) body (const (pure ()))
    case reportStatus report of
        Failed failure -> pure failure
        GaveUp -> assertFailure "the property gave up"
        OK -> assertFailure "the property passed"

propertyLine :: Assertion
propertyLine = do
    here <- failureLine (assertPredicate "x" (satisfying "y" even) (5 :: Int))
    failures <-
        traverse
            failedProperty
            [ void (assertRight "the parse" (Left 'a' :: Either Char ()))
            , test (assertNothing "the parse" (Just 'a'))
            , assertContains "the parse" "d" "abc"
            ]
    for_ (zip [here + 4 ..] failures) $ \(line, failure) -> do
        location <- assertJust "the place of the failure" (failureLocation failure)
        assertEndsWith "the file of the failure" "test-assert/test/Main.hs" (spanFile location)
        spanStartLine location @?= LineNo line
    map failureMessage failures
        @?= [ "the parse: Got Left 'a', Expected a Right"
            , "the parse: Got Just 'a', Expected Nothing"
            , "the parse: Got \"abc\", Expected it to contain \"d\""
            ]

{- | The failure is hedgehog's own, so the property shrinks to the smallest
number that fails. An exception from the test would not shrink.
-}
propertyShrinks :: Assertion
propertyShrinks = do
    failure <- failedProperty $ do
        n <- forAll (Gen.int (Range.linear 0 1000))
        assertPredicate "the number" (satisfying "a number under 50" (< 50)) n
    failureMessage failure @?= "the number: Got 50, Expected a number under 50"
    assertPredicate "the shrinks of the failing property" (satisfying "at least one shrink" (> 0)) (failureShrinks failure)

details :: Assertion
details = do
    withDetail "the input 7" (assertRight_ "the parse" (Right 'a' :: Either Int Char))
    failsWith "the parse: Got Left 7, Expected a Right (the input 7)" (withDetail "the input 7" (assertRight_ "the parse" (Left 7 :: Either Int Char)))
    -- The spaces at the ends go, and a detail of only spaces adds nothing.
    failsWith "the parse: Got Left 7, Expected a Right (the input 7)" (withDetail " the input 7\n" (assertRight_ "the parse" (Left 7 :: Either Int Char)))
    failsWith "the parse: Got Left 7, Expected a Right" (withDetail "  " (assertRight_ "the parse" (Left 7 :: Either Int Char)))
    failsWith "the parse: Got Left 7, Expected a Right (the input 7)" (withDetail "\xA0the input 7\f" (assertRight_ "the parse" (Left 7 :: Either Int Char)))
    -- A plain equality inside gets the detail too.
    failsWith "expected: 2\n but got: 1 (the input 7)" (withDetail "the input 7" ((1 :: Int) @?= 2))
    -- The detail keeps the line of the assertion.
    here <- failureLine (assertRight_ "x" (Left 'a' :: Either Char Char))
    inside <- failureLine (withDetail "the input" (assertRight_ "x" (Left 'a' :: Either Char Char)))
    inside @?= here + 1
    -- A property and a hedgehog test show the detail the same way.
    failure <- failedProperty (withDetail "the input 7" (assertRight_ "the parse" (Left 7 :: Either Int Char)))
    failureMessage failure @?= "the parse: Got Left 7, Expected a Right (the input 7)"
    viaTest <- failedProperty (test (withDetail "the input 7" (assertRight_ "the parse" (Left 7 :: Either Int Char))))
    failureMessage viaTest @?= "the parse: Got Left 7, Expected a Right (the input 7)"
    -- Only the detail around the failure shows: not one of a turn that passed, nor one that ended.
    looped <- failedProperty $ do
        for_ [1, 2, 3 :: Int] $ \turn -> withDetail ("turn " <> show turn) (assertPredicate "the turn" (satisfying "a turn before the third" (< 3)) turn)
    failureMessage looped @?= "the turn: Got 3, Expected a turn before the third (turn 3)"
    failureAnnotations looped @?= []
    after <- failedProperty (withDetail "over" (pure ()) >> assertJust_ "the first" (Nothing :: Maybe Char))
    failureMessage after @?= "the first: Got Nothing, Expected a Just"
    failureAnnotations after @?= []
    -- The detail nearest the assertion comes first.
    failsWith "the first: Got Nothing, Expected a Just (inner) (outer)" (withDetail "outer" (withDetail "inner" (assertJust_ "the first" (Nothing :: Maybe Char))))
    -- hedgehog's own equality fails with a difference and no message: the detail is the message, and the difference stays.
    unequal <- failedProperty (withDetail "the input 7" ((1 :: Int) === 2))
    failureMessage unequal @?= "the input 7"
    plain <- failedProperty ((1 :: Int) === 2)
    failureMessage plain @?= ""
    assertJust_ "the difference of a failed equality" (failureDiff plain)
    failureDiff unequal @?= failureDiff plain
    nested <- failedProperty (withDetail "outer" (withDetail "inner" (assertJust_ "the first" (Nothing :: Maybe Char))))
    failureMessage nested @?= "the first: Got Nothing, Expected a Just (inner) (outer)"
    blank <- failedProperty (withDetail "  " ((1 :: Int) === 2))
    failureMessage blank @?= ""
    -- An exception that is no failed assertion passes through without the detail.
    try (withDetail "the input 7" (throwIO DivideByZero :: IO ())) >>= (@?= Left DivideByZero)

throwing :: Assertion
throwing = do
    -- A value that throws when forced, and not before.
    assertThrows "a forced value that throws" (evaluate (throwsWhenForced :: Int)) >>= (@?= ThrownWhenForced)
    assertDoesNotThrow "the length of a list whose elements throw when forced" (evaluate (length [throwsWhenForced :: Int, throwsWhenForced])) >>= (@?= 2)
    assertThrows "the division" (throwIO DivideByZero) >>= (@?= DivideByZero)
    assertThrows_ @ArithException "the division" (throwIO DivideByZero)
    failsWith "the division: Got no exception, Expected an exception of the type ArithException" (assertThrows @ArithException "the division" (pure 'a'))
    failsWith
        "the division: Got the exception ErrorCall boom, Expected an exception of the type ArithException"
        (assertThrows_ @ArithException "the division" (throwIO (ErrorCall "boom")))
    assertDoesNotThrow "the division" (pure 'a') >>= (@?= 'a')
    assertDoesNotThrow_ "the division" (pure 'a')
    failsWith "the division: Got the exception ArithException divide by zero, Expected no exception" (assertDoesNotThrow "the division" (throwIO DivideByZero))
    failsWith "the division: Got the exception ArithException divide by zero, Expected no exception" (assertDoesNotThrow_ "the division" (throwIO DivideByZero))
    -- An exception from outside the action, such as a timeout, is no result: it passes through.
    try (assertDoesNotThrow_ "the division" (throwIO UserInterrupt)) >>= (@?= Left UserInterrupt)
    try (assertThrows_ @ErrorCall "the division" (throwIO UserInterrupt)) >>= (@?= Left UserInterrupt)
    -- An assertion that fails inside the action fails the test as itself, at its own line.
    failsWith "the first: Got Nothing, Expected a Just" (assertDoesNotThrow_ "the division" (assertJust_ "the first" (Nothing :: Maybe Char)))
    failsWith "the first: Got Nothing, Expected a Just" (assertThrows_ @ErrorCall "the division" (assertJust_ "the first" (Nothing :: Maybe Char)))
    here <- failureLine (assertJust_ "x" (Nothing :: Maybe Char))
    inner <-
        failureLine . assertDoesNotThrow_ "the division" $
            assertJust_ "x" (Nothing :: Maybe Char)
    inner @?= here + 3
    -- In a property too.
    failure <- failedProperty (assertDoesNotThrow_ "the division" (throwIO DivideByZero))
    failureMessage failure @?= "the division: Got the exception ArithException divide by zero, Expected no exception"
