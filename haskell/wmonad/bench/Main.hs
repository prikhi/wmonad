{- | Benchmarks of the WM's hot paths (@docs/agents/testing.md@,
"Measuring"): codec encode and decode of a manage cycle's two frames, the
compositor's @ManageStart@ and the WM's @ManageFinish@, each with one
window and with many, as the Rust benchmarks in
@crates/wmonad-proto/benches/codec.rs@ measure them; the tall layout over
10, 100 and 1000 windows; and the core's step of one manage cycle with its
encoded answer, on the 100 windows over nine tags of ADR 0040.

A decode ends with a comparison against the message the frame came from.
The generated types have no @NFData@, so the comparison is what forces
every field, and the time includes it. A test beside the benchmarks checks
each round trip first, so a codec that breaks fails the run.
-}
module Main (main) where

import Data.ByteString (ByteString)
import Data.ByteString qualified as ByteString
import Data.Either (fromRight)
import Data.Map.Strict qualified as Map
import Data.Text qualified as Text
import Data.Word (Word64)
import Test.Tasty.Bench (Benchmark, bench, bgroup, defaultMain, nf, whnf)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Core.Layout (arrange, defaultTiling, stayPut, tall)
import WMonad.Core.Layout qualified as Layout
import WMonad.Core.Model (Model, resizeTagMaster, tagIds)
import WMonad.Core.Model.Base (modelLayouts)
import WMonad.Core.Model.Tag (NameError)
import WMonad.Protocol.Generated.Outputs (Rect (Rect, rectHeight, rectWidth, rectX, rectY))
import WMonad.Protocol.Generated.Session (
    Command (CommandSetBorder, CommandSetGeometry),
    Event (EventWindowOpened),
    ManageFinish (ManageFinish, manageFinishCommands, manageFinishSavedState, manageFinishSeq),
    ManageStart (ManageStart, manageStartEvents, manageStartNow, manageStartPointer, manageStartSavedState, manageStartSeq),
    frameCap,
 )
import WMonad.Protocol.Generated.Windows (
    Opened (Opened, openedProps, openedWindow),
    Props (Props, propsAppId, propsTitle, propsX11),
    SetBorder (SetBorder, setBorderShown, setBorderWindow),
    SetGeometry (SetGeometry, setGeometryRect, setGeometryWindow),
 )
import WMonad.Protocol.Wire (Framed)
import WMonad.Runtime.Frame (encodeFrame, frameMessage, takeFrame)
import WMonad.Test.Cycle (cycleModel, cycleStep, heldWindows, placedWindows)

main :: IO ()
main =
    defaultMain
        [ testCase "each message survives its round trip" $
            (map roundTrip starts, map roundTrip finishes)
                @?= (map Just starts, map Just finishes)
        , bgroup "encode ManageStart" (map (encoding windowCount) starts)
        , bgroup "decode ManageStart" (map (decoding windowCount) starts)
        , bgroup "encode ManageFinish" (map (encoding finishWindows) finishes)
        , bgroup "decode ManageFinish" (map (decoding finishWindows) finishes)
        , testCase "the tall layout places every window, each with a width" $
            map (\n -> (length (layOut n), all ((> 0) . Layout.rectWidth . snd) (layOut n))) layoutSizes
                @?= map (,True) layoutSizes
        , bgroup "tall layout" [bench (show n <> " windows") (whnf placedWidth n) | n <- layoutSizes]
        , testCase "a cycle's model holds 100 windows, and its step places the shown tag's 12 once window 101 opens" $
            fmap (\model -> (heldWindows model, let (_, effects, _) = cycleStep 1 model in placedWindows effects)) cycleModel
                @?= Right (100, 12)
        , bench "a manage cycle's step on 100 windows" (whnf (either (const 0) stepOnce) cycleModel)
        , testCase "every tag of the changed cycle model keeps a tiling of its own" $
            fmap (Map.size . modelLayouts) changedModel @?= Right 9
        , bench "a manage cycle's step on 100 windows, every tag's tiling changed" (whnf (either (const 0) stepOnce) changedModel)
        ]
  where
    starts = map start windows
    finishes = map finish windows
    windowCount = length . manageStartEvents
    finishWindows message = length (manageFinishCommands message) `div` 2

{- | The length of one cycle's encoded answer, with the stepped model
evaluated as the runtime evaluates it.
-}
stepOnce :: Model -> Int
stepOnce model = let (stepped, _, frame) = cycleStep 1 model in stepped `seq` ByteString.length frame

{- | The cycle's model with a master ratio of its own on every tag, so each
write of a window or an output checks every tag's entry.
-}
changedModel :: Either NameError Model
changedModel = (\model -> foldl' (\made tag -> fromRight made (resizeTagMaster stayPut (-0.01) defaultTiling tag made)) model (tagIds model)) <$> cycleModel

-- | The window counts of the layout benchmarks.
layoutSizes :: [Int]
layoutSizes = [10, 100, 1000]

-- | Where the tall layout puts @n@ windows on a 2560 by 1440 screen.
layOut :: Int -> [(Int, Layout.Rect)]
layOut n = arrange tall defaultTiling (Layout.Rect 0 0 2560 1440) [1 .. n]

{- | The sum of the windows' widths, which evaluates every place: a rectangle's
fields are strict.
-}
placedWidth :: Int -> Int
placedWidth = sum . map (Layout.rectWidth . snd) . layOut

-- | Windows in a cycle: one, and as many as a busy session opens at once.
windows :: [Word64]
windows = [1, 64]

-- | A cycle in which @n@ windows open.
start :: Word64 -> ManageStart
start n =
    ManageStart
        { manageStartSeq = 9
        , manageStartNow = 120000
        , manageStartEvents = map opened [1 .. n]
        , manageStartSavedState = Nothing
        , manageStartPointer = Nothing
        }
  where
    opened window =
        EventWindowOpened
            Opened
                { openedWindow = window
                , openedProps =
                    Props
                        { propsTitle = Text.pack ("Terminal " <> show window <> " - ~/Projects/wmonad")
                        , propsAppId = Text.pack "org.wezfurlong.wezterm"
                        , propsX11 = Nothing
                        }
                }

-- | The answer that places and borders each of @n@ windows.
finish :: Word64 -> ManageFinish
finish n =
    ManageFinish
        { manageFinishSeq = 9
        , manageFinishCommands = concatMap commands [1 .. n]
        , manageFinishSavedState = Nothing
        }
  where
    commands window =
        [ CommandSetGeometry
            SetGeometry
                { setGeometryWindow = window
                , setGeometryRect = Rect{rectX = 0, rectY = fromIntegral (window * 20), rectWidth = 2560, rectHeight = 20}
                }
        , CommandSetBorder SetBorder{setBorderWindow = window, setBorderShown = True}
        ]

-- | The message a frame of @message@ decodes to, if it decodes.
roundTrip :: (Framed a) => a -> Maybe a
roundTrip = decode . encodeFrame

-- | The message in the first frame of @bytes@, if it holds a whole one.
decode :: (Framed a) => ByteString -> Maybe a
decode bytes = case takeFrame frameCap bytes of
    Right (Just (frame, _)) -> either (const Nothing) Just (frameMessage frame)
    _ -> Nothing

-- | Encoding @message@ into a frame, named by its window count.
encoding :: (Framed a) => (a -> Int) -> a -> Benchmark
encoding count message = bench (show (count message) <> " windows") (nf encodeFrame message)

{- | Decoding a frame of @message@ back into the message, named by its
window count.
-}
decoding :: (Eq a, Framed a) => (a -> Int) -> a -> Benchmark
decoding count message =
    bench (show (count message) <> " windows") (whnf ((== Just message) . decode) (encodeFrame message))
