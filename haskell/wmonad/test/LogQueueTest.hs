{- | The WM's log queue: it keeps the newest records and counts the rest,
and 'place' keeps each batch and each cycle under its cap.
-}
module LogQueueTest (tests) where

import Test.Assert (assertLength, assertNothing, throwsWhenForced)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Runtime.LogQueue

tests :: TestTree
tests =
    testGroup
        "LogQueue"
        [ testCase "the queue keeps the newest records and counts the ones it drops" newest
        , testCase "a dropped record is never evaluated" lazyDrops
        , testCase "records leave oldest first, and go back in front" order
        , testCase "a queue that records put back filled past its limit is cut back at the next enqueue" overfull
        , testCase "a batch fills, then a new one starts, four to a cycle" batches
        , testCase "a record bigger than a batch is too big, one that fits the budget is not" tooBig
        ]

newest :: Assertion
newest = do
    let queue = enqueue [1 .. queueLimit + 10] (emptyQueue :: LogQueue Int)
    queued queue @?= [11 .. queueLimit + 10]
    fst (takeDropped queue) @?= 10
    -- Positive control: under the limit nothing drops.
    let small = enqueue [1, 2, 3] (emptyQueue :: LogQueue Int)
    (queued small, fst (takeDropped small)) @?= ([1, 2, 3], 0)
    -- Taking the count resets it, and counted drops add up.
    let (_, reset) = takeDropped queue
    fst (takeDropped reset) @?= 0
    fst (takeDropped (countDropped 2 (countDropped 3 small))) @?= 5

lazyDrops :: Assertion
lazyDrops = do
    let bad = throwsWhenForced "a record pushed out of the queue" :: Int
        queue = enqueue (bad : [1 .. queueLimit]) (emptyQueue :: LogQueue Int)
    sum (queued queue) @?= sum [1 .. queueLimit]

order :: Assertion
order = do
    let queue = enqueue [1, 2, 3] (emptyQueue :: LogQueue Int)
    fmap fst (pop queue) @?= Just 1
    case pop queue of
        Just (_, rest) -> queued (pushFront [7, 8] rest) @?= [7, 8, 2, 3]
        Nothing -> pure ()
    assertNothing "the first record of an empty queue" (fmap fst (pop (emptyQueue :: LogQueue Int)))

-- | The placements of records of these sizes, one after another.
placements :: [Int] -> [Placement]
placements = go startPacking
  where
    go _ [] = []
    go packing (size : more) = case place size packing of
        here@(InBatch next) -> here : go next more
        here@(InNextBatch next) -> here : go next more
        other -> other : go packing more

batches :: Assertion
batches = do
    let half = recordBudget `div` 2
        kinds = map kind (placements (replicate 9 half))
    -- Two halves to a batch, four batches to a cycle, then the next cycle.
    kinds @?= ["in", "in", "next", "in", "next", "in", "next", "in", "cycle"]
    (batchCap, cycleCap) @?= (16384, 65536)
  where
    kind = \case
        InBatch _ -> "in"
        InNextBatch _ -> "next"
        NextCycle -> "cycle"
        TooBig -> "big" :: String

tooBig :: Assertion
tooBig = do
    place (recordBudget + 1) startPacking @?= TooBig
    place recordBudget startPacking @?= InBatch (Packing recordBudget 0)

overfull :: Assertion
overfull = do
    let full = enqueue [1 .. queueLimit] (emptyQueue :: LogQueue Int)
        over = pushFront [-9 .. 0] full
    -- Positive control: putting records back may fill the queue past its limit.
    assertLength "the records of the queue put back past its limit" (queueLimit + 10) (queued over)
    -- The next enqueue keeps the newest records only, and counts the rest.
    let one = enqueue [queueLimit + 1] over
    queued one @?= [2 .. queueLimit + 1]
    fst (takeDropped one) @?= 11
    let none = enqueue [] over
    queued none @?= [1 .. queueLimit]
    fst (takeDropped none) @?= 10
