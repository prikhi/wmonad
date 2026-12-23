{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}

-- | Log records from pure code (#33): targets, filters and 'LogW'.
module LogTest (tests) where

import Control.Exception (evaluate)
import Data.Functor (($>))
import Data.Text qualified as Text
import Test.Assert (assertEndsWith, assertJust, assertLength, assertMatch, matching, throwsWhenForced)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core.Log

tests :: TestTree
tests =
    testGroup
        "Log"
        [ testCase "a target literal is the target its text parses to" literal
        , testCase "a threshold lets through its level and the more severe ones" thresholds
        , testCase "the most specific directive wins, by whole segments" mostSpecific
        , testCase "of two directives for one target, the later wins" laterWins
        , testCase "a record the filter holds back is never built" heldBack
        , testCase "a record the filter lets through keeps its message unforced" letThrough
        , testCase "a record names its level, target, fields and the line that made it" recordShape
        ]

literal :: Assertion
literal = do
    Right (target "user.layout") @?= parseTarget "user.layout"
    targetText (target "wm.core.layout_2") @?= "wm.core.layout_2"
    targetText userTarget @?= "user"

thresholds :: Assertion
thresholds = do
    [level | level <- [minBound .. maxBound], allows (Through Info) level] @?= [Error, Warn, Info]
    [level | level <- [minBound .. maxBound], allows (Through Trace) level] @?= [minBound .. maxBound]
    [level | level <- [minBound .. maxBound :: Level], allows Off level] @?= []

-- | A filter with info by default, nothing under @wm@ and debug under @wm.layout@.
layered :: Filter
layered = Filter (Through Info) [("wm.layout", Through Debug), ("wm", Off), ("comp", Off)]

mostSpecific :: Assertion
mostSpecific = do
    thresholdFor layered (target "wm.layout") @?= Through Debug
    thresholdFor layered (target "wm.layout.tall") @?= Through Debug
    -- Whole segments: wm.layoutx is not below wm.layout.
    thresholdFor layered (target "wm.layoutx") @?= Off
    thresholdFor layered (target "wm.core") @?= Off
    thresholdFor layered (target "wm") @?= Off
    thresholdFor layered (target "user.layout") @?= Through Info

laterWins :: Assertion
laterWins = do
    thresholdFor (Filter Off [("user", Through Info), ("user", Through Trace)]) (target "user.x") @?= Through Trace
    thresholdFor (Filter Off [("user", Through Trace), ("user", Through Info)]) (target "user.x") @?= Through Info

infoOnly :: Filter
infoOnly = Filter (Through Info) []

heldBack :: Assertion
heldBack = do
    let (result, records) = runLogW infoOnly ((logDebug throwsWhenForced *> logWith Trace userTarget [throwsWhenForced] "x") $> (3 :: Int))
    _ <- evaluate (length records)
    (result, length records) @?= (3, 0)

letThrough :: Assertion
letThrough = do
    let (_, records) = runLogW (Filter (Through Debug) []) (logDebug throwsWhenForced)
    -- One record, whose message would throw only if forced.
    assertLength "the records of a debug call under a debug filter" 1 records

recordShape :: Assertion
recordShape = do
    let (_, records) =
            runLogW infoOnly $ do
                logInfo "first"
                logWith Warn (target "user.rules") [Field "count" (UIntValue 2), Field "name" (TextValue "x")] "second"
    (first, second) <- assertMatch "the records of two log calls" (matching "exactly two records" (\case [one, other] -> Just (one, other); _ -> Nothing)) records
    (recordLevel first, recordTarget first, recordMessage first, recordFields first) @?= (Info, userTarget, "first", [])
    (recordLevel second, recordTarget second, recordMessage second) @?= (Warn, target "user.rules", "second")
    recordFields second @?= [Field "count" (UIntValue 2), Field "name" (TextValue "x")]
    here <- assertJust "the place of the first log call" (recordLocation first)
    there <- assertJust "the place of the second log call" (recordLocation second)
    assertEndsWith "the file of the first log call" "LogTest.hs" (Text.unpack (locationFile here))
    locationLine there @?= locationLine here + 1
