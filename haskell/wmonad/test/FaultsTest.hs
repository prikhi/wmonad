{-# LANGUAGE OverloadedStrings #-}

{- | The step guard's fault budget and quarantine (@docs\/adr\/0044@, #50):
failures count for each slot and each kind apart, a spent budget
quarantines the slot, a throw's quarantine outlives its window and a run
past the budget's ends with it, a pick of a layout ends its slot's, and
a failure blames a slot only when the slot has a stand-in that is not
already in place.
-}
module FaultsTest (tests) where

import Test.Assert (assertMatch_, matching)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (Assertion, testCase, (@?=))
import WMonad.Core (StandIn (standInSubject), StandIns (EveryStandIn, StandInsFor))
import WMonad.Core.Budget (defaultFaultBudget)
import WMonad.Core.ChoiceName (mkChoiceName)
import WMonad.Core.ConfigCode (Blame (Blame, blameLocation, blameSlot, blameSubject), ChoiceKind (BordersChoice, RatioEdgeChoice), Slot (ChoiceSlot, LayoutSlot), Subject (ChoiceSubject, LayoutSubject))
import WMonad.Core.Layout (mkLayoutName)
import WMonad.Core.Time (Time (Time))
import WMonad.Runtime.Faults (Counted (Counted, Spent), Failure (RanOver, Threw), Faults, Verdict (Slotted, Unblamed, Uncounted), countFailure, layoutPicked, noFaults, quarantined, verdict)
import WMonad.Test (firstTagOf, valid)

tests :: TestTree
tests =
    testGroup
        "Faults"
        [ testCase "throws and runs past the budget count apart, and the tenth of one kind quarantines the slot" countsApart
        , testCase "two slots that share a layout's name count apart" slotsApart
        , testCase "a quarantine for throws outlives its window" throwsOutliveWindow
        , testCase "a quarantine for runs past the budget ends with its window" overrunsEndWithWindow
        , testCase "a pick of a layout on a tag ends that slot's quarantine alone, and its count starts again" pickEndsQuarantine
        , testCase "a failure blames a slot only when the slot has a stand-in not yet in place" verdicts
        ]

-- | The slot of the first layout on tag @1@ of output @DP-1@.
first :: Slot
first = LayoutSlot (firstTagOf "DP-1") 0

-- | This many failures of one kind of the slot, all at the time, and what the last one did.
failures :: Int -> Time -> Slot -> Failure -> Faults -> (Faults, [Counted])
failures count now slot failure faults0 = foldl' step (faults0, []) (replicate count ())
  where
    step (faults, counted) () = let (faults', one) = countFailure defaultFaultBudget now slot failure faults in (faults', counted <> [one])

countsApart :: Assertion
countsApart = do
    let (nine, _) = failures 9 (Time 0) first Threw noFaults
        (both, overruns) = failures 9 (Time 0) first RanOver nine
    -- Nine of each kind spend no budget: they do not add up.
    overruns @?= replicate 9 Counted
    quarantined defaultFaultBudget (Time 0) both @?= []
    let (tenth, spent) = countFailure defaultFaultBudget (Time 0) first Threw both
    spent @?= Spent
    quarantined defaultFaultBudget (Time 0) tenth @?= [first]
    -- The tenth run past the budget spends its own kind's too, and the slot is quarantined once.
    let (overrun, spentAgain) = countFailure defaultFaultBudget (Time 0) first RanOver tenth
    spentAgain @?= Spent
    quarantined defaultFaultBudget (Time 0) overrun @?= [first]

slotsApart :: Assertion
slotsApart = do
    let second = LayoutSlot (firstTagOf "DP-1") 1
        other = LayoutSlot (firstTagOf "DP-2") 0
        (faults, _) = failures 9 (Time 0) other Threw (fst (failures 9 (Time 0) second Threw (fst (failures 9 (Time 0) first Threw noFaults))))
    -- Each slot holds nine: none is quarantined, though their layouts may share a name.
    quarantined defaultFaultBudget (Time 0) faults @?= []
    -- Positive control: a tenth of one quarantines it alone.
    quarantined defaultFaultBudget (Time 0) (fst (countFailure defaultFaultBudget (Time 0) second Threw faults)) @?= [second]

throwsOutliveWindow :: Assertion
throwsOutliveWindow = do
    let (faults, counted) = failures 10 (Time 1000) first Threw noFaults
    last counted @?= Spent
    map (\at -> quarantined defaultFaultBudget (Time at) faults) [1000, 60999, 61000, 10_000_000] @?= replicate 4 [first]

overrunsEndWithWindow :: Assertion
overrunsEndWithWindow = do
    let (faults, counted) = failures 10 (Time 1000) first RanOver noFaults
    last counted @?= Spent
    -- The window is the 60 s from the first failure.
    map (\at -> quarantined defaultFaultBudget (Time at) faults) [1000, 60999, 61000] @?= [[first], [first], []]
    -- A run past the budget after the window starts a new one, with one failure.
    snd (countFailure defaultFaultBudget (Time 61000) first RanOver faults) @?= Counted

pickEndsQuarantine :: Assertion
pickEndsQuarantine = do
    let second = LayoutSlot (firstTagOf "DP-1") 1
        other = LayoutSlot (firstTagOf "DP-2") 0
        spend slot = fst . failures 10 (Time 0) slot Threw
        faults = spend other (spend second (spend first noFaults))
    quarantined defaultFaultBudget (Time 0) faults @?= [first, second, other]
    let picked = layoutPicked (firstTagOf "DP-1") 1 faults
    quarantined defaultFaultBudget (Time 0) picked @?= [first, other]
    -- The picked slot starts again: nine more throws leave it running.
    quarantined defaultFaultBudget (Time 0) (fst (failures 9 (Time 0) second Threw picked)) @?= [first, other]
    -- A quarantine for runs past the budget ends on the pick too.
    let overrun = fst (failures 10 (Time 0) second RanOver noFaults)
    quarantined defaultFaultBudget (Time 0) (layoutPicked (firstTagOf "DP-1") 1 overrun) @?= []

verdicts :: Assertion
verdicts = do
    let layoutBlame slot = Blame{blameSubject = LayoutSubject (valid (mkLayoutName "grid")), blameLocation = Nothing, blameSlot = slot}
        choiceBlame kind = Blame{blameSubject = ChoiceSubject kind (valid (mkChoiceName "picky")), blameLocation = Nothing, blameSlot = Just (ChoiceSlot kind)}
    assertMatch_ "the verdict on a failure that blames no code" (matching "unblamed" (\case Unblamed -> Just (); _ -> Nothing)) (verdict (StandInsFor []) Nothing)
    assertMatch_ "the verdict on a layout's throw in its slot" (matching "the slot, with the layout tall in its place" (\case Slotted _ slot standIn | slot == first, standInSubject standIn == LayoutSubject (valid (mkLayoutName "tall")) -> Just (); _ -> Nothing)) (verdict (StandInsFor []) (Just (layoutBlame (Just first))))
    assertMatch_ "the verdict on a borders choice's throw" (matching "its kind's slot" (\case Slotted _ (ChoiceSlot BordersChoice) _ -> Just (); _ -> Nothing)) (verdict (StandInsFor [first]) (Just (choiceBlame BordersChoice)))
    -- A failure in a slot whose stand-in is in place is the stand-in's own: it blames none.
    assertMatch_ "the verdict on a failure in a slot stood in for" (matching "unblamed" (\case Unblamed -> Just (); _ -> Nothing)) (verdict (StandInsFor [first]) (Just (layoutBlame (Just first))))
    assertMatch_ "the verdict on a choice's failure with its stand-in in place" (matching "unblamed" (\case Unblamed -> Just (); _ -> Nothing)) (verdict (StandInsFor [ChoiceSlot BordersChoice]) (Just (choiceBlame BordersChoice)))
    -- In the attempt with the stock config, a failure of any layout or
    -- choice that has stock code is the stock code's own: it blames none.
    assertMatch_ "the verdict on a layout's failure with the stock config in place" (matching "unblamed" (\case Unblamed -> Just (); _ -> Nothing)) (verdict EveryStandIn (Just (layoutBlame (Just first))))
    assertMatch_ "the verdict on a choice's failure with the stock config in place" (matching "unblamed" (\case Unblamed -> Just (); _ -> Nothing)) (verdict EveryStandIn (Just (choiceBlame BordersChoice)))
    -- A choice with no stand-in, and a layout run outside any slot, are named and never counted.
    assertMatch_ "the verdict on a ratio edge's throw" (matching "uncounted" (\case Uncounted _ -> Just (); _ -> Nothing)) (verdict (StandInsFor []) (Just (choiceBlame RatioEdgeChoice)))
    assertMatch_ "the verdict on a layout's throw outside a slot" (matching "uncounted" (\case Uncounted _ -> Just (); _ -> Nothing)) (verdict (StandInsFor []) (Just (layoutBlame Nothing)))
    -- A choice that a command takes runs as it is with the stock config too.
    assertMatch_ "the verdict on a ratio edge's throw with the stock config in place" (matching "uncounted" (\case Uncounted _ -> Just (); _ -> Nothing)) (verdict EveryStandIn (Just (choiceBlame RatioEdgeChoice)))
