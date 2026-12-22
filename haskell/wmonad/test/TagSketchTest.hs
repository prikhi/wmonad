{- | Properties of the two tag-model sketches for issue #43, run against
both through one record of operations. A throwaway spike.
-}
module TagSketchTest (tests) where

import Control.Exception (evaluate)
import Data.Foldable (for_)
import Data.List (nub, sort)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (isJust)
import Data.Set qualified as Set
import Data.Word (Word64)
import Hedgehog (Gen, Property, annotateShow, forAll, property, (===))
import Hedgehog qualified as H
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import System.CPUTime (getCPUTime)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.Sketch.Common
import WMonad.Core.Sketch.Indexed qualified as D
import WMonad.Core.Sketch.OneTag qualified as B
import WMonad.Core.Sketch.PerTagOrder qualified as A
import WMonad.Core.Sketch.StoreOnce qualified as C

-- | One model's operations.
data Api m = Api
    { apiInitial :: [TagId] -> Map OutputId [TagId] -> Outputs -> m
    , apiOpen :: WindowId -> TagId -> m -> m
    , apiClose :: WindowId -> m -> m
    , apiToggle :: TagId -> WindowId -> m -> m
    , apiSwap :: TagId -> m -> m
    , apiAdjust :: TagId -> (Order -> Order) -> m -> m
    , apiSetOutputs :: Outputs -> m -> m
    , apiOutputs :: m -> Outputs
    , apiRender :: m -> Map OutputId [WindowId]
    , apiValid :: m -> [String]
    , apiOrders :: m -> Map TagId [WindowId]
    , apiTags :: m -> Map WindowId [TagId]
    , apiPulled :: m -> [WindowId]
    }

apiA :: Api A.Model
apiA =
    Api
        { apiInitial = A.initial
        , apiOpen = A.open
        , apiClose = A.close
        , apiToggle = A.toggleTag
        , apiSwap = A.swapMaster
        , apiAdjust = \t f m -> m{A.orders = Map.adjust f t (A.orders m)}
        , apiSetOutputs = A.setOutputs
        , apiOutputs = A.outputs
        , apiRender = A.render
        , apiValid = A.validModel
        , apiOrders = fmap orderList . A.orders
        , apiTags = fmap (NonEmpty.toList . A.windowTags) . A.windows
        , apiPulled = \m -> [w | (w, win) <- Map.toList (A.windows m), isJust (A.windowBorrow win)]
        }

apiB :: Api B.Model
apiB =
    Api
        { apiInitial = B.initial
        , apiOpen = B.open
        , apiClose = B.close
        , apiToggle = B.toggleTag
        , apiSwap = B.swapMaster
        , apiAdjust = \t f m -> m{B.orders = Map.adjust f t (B.orders m)}
        , apiSetOutputs = B.setOutputs
        , apiOutputs = B.outputs
        , apiRender = B.render
        , apiValid = B.validModel
        , apiOrders = fmap orderList . B.orders
        , apiTags = fmap (pure . B.windowTag) . B.windows
        , apiPulled = \m -> [w | (w, win) <- Map.toList (B.windows m), isJust (B.windowBorrow win)]
        }

apiC :: Api C.Model
apiC =
    Api
        { apiInitial = C.initial
        , apiOpen = C.open
        , apiClose = C.close
        , apiToggle = C.toggleTag
        , apiSwap = C.swapMaster
        , apiAdjust = C.adjustOrder
        , apiSetOutputs = C.setOutputs
        , apiOutputs = C.outputs
        , apiRender = C.render
        , apiValid = C.validModel
        , apiOrders = \m -> Map.fromSet (\t -> orderList (C.orderOf t m)) (C.tagIds m)
        , apiTags = C.tagsOf
        , apiPulled = C.pulled
        }

apiD :: Api D.Model
apiD =
    Api
        { apiInitial = D.initial
        , apiOpen = D.open
        , apiClose = D.close
        , apiToggle = D.toggleTag
        , apiSwap = D.swapMaster
        , apiAdjust = D.adjustOrder
        , apiSetOutputs = D.setOutputs
        , apiOutputs = D.outputs
        , apiRender = D.render
        , apiValid = D.validModel
        , apiOrders = \m -> Map.fromSet (\t -> orderList (D.orderOf t m)) (D.tagIds m)
        , apiTags = D.tagsOf
        , apiPulled = D.pulled
        }

tests :: TestTree
tests =
    testGroup
        "TagSketch"
        [ testGroup "A: per-tag order" (shared apiA <> [testCase "a second tag on one output shows the window on both" (secondTag apiA)])
        , testGroup "B: one tag per window" (shared apiB <> [testCase "a second tag on one output moves the window" secondTagB])
        , testGroup "C: store once" (shared apiC <> [testCase "a second tag on one output shows the window on both" (secondTag apiC), testProperty "C gives the orders and tags that A gives" (sameAs apiC apiA noPulls)])
        , testGroup "D: store once, indexed" (shared apiD <> [testCase "a second tag on one output shows the window on both" (secondTag apiD), testProperty "D gives the orders and tags that C gives, pulls included" (sameAs apiD apiC id)])
        , testCase "timing" timing
        ]

shared :: (Show m) => Api m -> [TestTree]
shared api =
    [ testProperty "the model is valid after every step" (validAfterEveryStep api)
    , testProperty "render places each window at most once" (renderOnce api)
    , testProperty "toggling a tag twice restores the window's tags" (toggleTwice api)
    , testProperty "a pull and its return restore every order" (pullReturn api)
    , testProperty "an operation on one tag's order leaves the others alone" (independent api)
    , testProperty "close removes the window everywhere" (closeEverywhere api)
    , testProperty "an unplug and a replug move no window" (unplugReplug api)
    , testCase "the pulled editor returns to its old place" (editor api)
    ]

-- Fixture ----------------------------------------------------------------

left, right :: OutputId
left = OutputId "left"
right = OutputId "right"

tag :: OutputId -> String -> TagId
tag o = TagId o . TagName

allTags :: [TagId]
allTags = [tag o n | o <- [left, right], n <- ["gfx", "proj", "www"]]

start :: Api m -> m
start api =
    apiInitial
        api
        allTags
        (Map.fromList [(left, [tag left "gfx", tag left "www"]), (right, [tag right "proj"])])
        Outputs{connected = Set.fromList [left, right], focused = right, hosts = Map.empty}

data Op
    = Open WindowId TagId
    | Close WindowId
    | Toggle TagId WindowId
    | Swap TagId
    | Next TagId
    | Unplug OutputId
    | Replug OutputId
    deriving stock (Show)

genWindow :: Gen WindowId
genWindow = WindowId <$> Gen.word64 (Range.linear 1 8)

genTag :: Gen TagId
genTag = Gen.element allTags

genOp :: Gen Op
genOp =
    Gen.frequency
        [ (5, Open <$> genWindow <*> genTag)
        , (2, Close <$> genWindow)
        , (6, Toggle <$> genTag <*> genWindow)
        , (2, Swap <$> genTag)
        , (2, Next <$> genTag)
        , (1, Unplug <$> Gen.element [left, right])
        , (1, Replug <$> Gen.element [left, right])
        ]

genOps :: Gen [Op]
genOps = Gen.list (Range.linear 0 80) genOp

step :: Api m -> m -> Op -> m
step api m op = case op of
    Open w t -> apiOpen api w t m
    Close w -> apiClose api w m
    Toggle t w -> apiToggle api t w m
    Swap t -> apiSwap api t m
    Next t -> apiAdjust api t focusNext m
    Unplug o -> apiSetOutputs api (unplug o (apiOutputs api m)) m
    Replug o -> apiSetOutputs api (replug o (apiOutputs api m)) m

runOps :: Api m -> [Op] -> m
runOps api = foldl (step api) (start api)

-- Properties -------------------------------------------------------------

validAfterEveryStep :: (Show m) => Api m -> Property
validAfterEveryStep api = property $ do
    ops <- forAll genOps
    for_ (scanl (step api) (start api) ops) $ \m -> do
        annotateShow m
        apiValid api m === []

renderOnce :: Api m -> Property
renderOnce api = property $ do
    ops <- forAll genOps
    let placed = concat (Map.elems (apiRender api (runOps api ops)))
    nub placed === placed

{- | Holds for a window that is not pulled. A pulled window's toggles send
it home, so two of them do not cancel.
-}
toggleTwice :: Api m -> Property
toggleTwice api = property $ do
    m <- runOps api <$> forAll genOps
    t <- forAll genTag
    w <- forAll (Gen.filter (`notElem` apiPulled api m) genWindow)
    let after = apiToggle api t w (apiToggle api t w m)
    fmap sort (apiTags api after) === fmap sort (apiTags api m)

{- | For a window that is not pulled, a toggle that pulls it and the toggle
that returns it leave every tag's order as it was.
-}
pullReturn :: Api m -> Property
pullReturn api = property $ do
    m <- runOps api <$> forAll ((Open (WindowId 9) (tag left "gfx") :) <$> genOps)
    let pulls =
            [ (w, t)
            | w <- Map.keys (apiTags api m)
            , w `notElem` apiPulled api m
            , t <- allTags
            , w `elem` apiPulled api (apiToggle api t w m)
            ]
    (w, t) <- forAll (Gen.element pulls)
    let back = apiToggle api t w (apiToggle api t w m)
    apiOrders api back === apiOrders api m
    apiTags api back === apiTags api m

{- | Sketch C is sketch A with the facts stored once: after the same
operations both give the same order for every tag, the same tags for every
window, and the same picture. Pulls are left out, because a window that
returns takes its old index in A and its old rank in C.
-}
sameAs :: Api m -> Api n -> ([Op] -> [Op]) -> Property
sameAs apiX apiY keep = property $ do
    ops <- forAll (keep <$> genOps)
    let x = runOps apiX ops
        y = runOps apiY ops
    apiOrders apiX x === apiOrders apiY y
    fmap sort (apiTags apiX x) === fmap sort (apiTags apiY y)
    apiRender apiX x === apiRender apiY y
    apiPulled apiX x === apiPulled apiY y

-- | The operations without the toggles that pull a window to another output.
noPulls :: [Op] -> [Op]
noPulls = go (start apiA)
  where
    go _ [] = []
    go m (op : rest) =
        let m' = step apiA m op
         in if null (apiPulled apiA m') then op : go m' rest else go m rest

independent :: Api m -> Property
independent api = property $ do
    m <- runOps api <$> forAll genOps
    t <- forAll genTag
    op <- forAll (Gen.element [Swap t, Next t])
    Map.delete t (apiOrders api (step api m op)) === Map.delete t (apiOrders api m)

closeEverywhere :: Api m -> Property
closeEverywhere api = property $ do
    m <- runOps api <$> forAll genOps
    w <- forAll genWindow
    let after = apiClose api w m
    H.assert (w `notElem` concat (Map.elems (apiOrders api after)))
    H.assert (not (Map.member w (apiTags api after)))
    Map.delete w (apiTags api after) === Map.delete w (apiTags api m)

unplugReplug :: Api m -> Property
unplugReplug api = property $ do
    m <- runOps api <$> forAll genOps
    o <- forAll (Gen.element [left, right])
    let after = step api (step api m (Unplug o)) (Replug o)
    apiOrders api after === apiOrders api m
    apiTags api after === apiTags api m
    H.assert (o `Set.member` connected (apiOutputs api after))

-- The owner's case -------------------------------------------------------

gimp, term, editorWin, browser :: WindowId
gimp = WindowId 1
term = WindowId 2
editorWin = WindowId 3
browser = WindowId 4

{- | The image editor on (left, gfx) is pulled into (right, proj), swapped
into the master place there, and toggled back to its old place.
-}
editor :: Api m -> IO ()
editor api = do
    let gfx = tag left "gfx"
        proj = tag right "proj"
        m0 = foldl (step api) (start api) [Open term gfx, Open gimp gfx, Open browser gfx, Open editorWin proj]
        pulled = foldl (step api) m0 [Toggle proj gimp, Next proj, Swap proj]
        back = apiToggle api proj gimp pulled
    Map.lookup gfx (apiOrders api m0) @?= Just [browser, gimp, term]
    Map.lookup gfx (apiOrders api pulled) @?= Just [browser, term]
    Map.lookup proj (apiOrders api pulled) @?= Just [editorWin, gimp]
    Map.lookup gfx (apiOrders api back) @?= Just [browser, gimp, term]
    Map.lookup proj (apiOrders api back) @?= Just [editorWin]
    apiPulled api back @?= []

secondTag :: Api m -> IO ()
secondTag api = do
    let gfx = tag left "gfx"
        www = tag left "www"
        m = foldl (step api) (start api) [Open term gfx, Open gimp gfx, Open browser www, Toggle www gimp, Next gfx, Swap gfx]
    Map.lookup gimp (apiTags api m) @?= Just [gfx, www]
    Map.lookup gfx (apiOrders api m) @?= Just [term, gimp]
    Map.lookup www (apiOrders api m) @?= Just [gimp, browser]
    apiRender api m @?= Map.fromList [(left, [term, gimp, browser]), (right, [])]

secondTagB :: IO ()
secondTagB = do
    let gfx = tag left "gfx"
        www = tag left "www"
        m = foldl (step apiB) (start apiB) [Open term gfx, Open gimp gfx, Open browser www, Toggle www gimp]
    Map.lookup gimp (apiTags apiB m) @?= Just [www]
    Map.lookup gfx (apiOrders apiB m) @?= Just [term]
    apiPulled apiB m @?= [gimp]

-- Timing -----------------------------------------------------------------

{- | CPU time for one operation followed by the read a layout pass needs
(the windows each output shows), on a model with n windows spread evenly
over the six tags. Each figure is the best of five means over 1000 runs,
in nanoseconds. Run it alone: @TASTY_PATTERN=timing@.
-}
timing :: IO ()
timing = for_ [100, 500, 2000] $ \n -> do
    let ops = [Open (WindowId w) (allTags !! fromIntegral (w `mod` 6)) | w <- [1 .. n]]
        gfx = tag left "gfx"
        onGfx i = WindowId (6 * (1 + i `mod` (n `div` 6 - 1)))
        best :: (Word64 -> IO Int) -> IO Integer
        best run = do
            _ <- run 0
            let once = do
                    t0 <- getCPUTime
                    for_ [1 .. 1000] run
                    t1 <- getCPUTime
                    pure ((t1 - t0) `div` 1000000)
            minimum <$> traverse (const once) [1 .. 5 :: Int]
        row :: String -> Api m -> IO ()
        row name api = do
            let m = runOps api ops
                thenRender f i = do
                    m' <- evaluate (f i)
                    evaluate (sum (map length (Map.elems (apiRender api m'))))
                alone f i = do
                    m' <- evaluate (f i)
                    evaluate (length (take 1 (Map.toList (apiTags api m'))))
                actions =
                    [ \i -> apiSwap api (tag right (if even i then "gfx" else "www")) m
                    , \i -> apiSwap api gfx (step api (if even i then m else apiSwap api gfx m) (Next gfx))
                    , \i -> apiClose api (onGfx i) (apiOpen api (WindowId 999999) gfx m)
                    , \i -> apiToggle api (tag left "www") (onGfx i) m
                    , \i -> apiToggle api (tag right "proj") (onGfx i) m
                    ]
                names = ["hidden-swap", "next+swap", "open+close", "add-tag", "pull"]
                line label results = putStrLn (unwords (show n : name : label : zipWith (\l r -> l <> "=" <> show r) names results))
            line "op-only" =<< traverse (best . alone) actions
            line "op+render" =<< traverse (best . thenRender) actions
            valid <- best (\i -> evaluate (length (apiValid api (apiSwap api (tag right (if even i then "gfx" else "www")) m))))
            putStrLn (unwords [show n, name, "validModel=" <> show valid])
    row "A" apiA
    row "C" apiC
    row "D" apiD
