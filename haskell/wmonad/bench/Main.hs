{- | Benchmarks of codec encode and decode (@docs/agents/testing.md@,
"Measuring"): a manage cycle's two frames, the compositor's @ManageStart@
and the WM's @ManageFinish@, each with one window and with many, as the
Rust benchmarks in @crates/wmonad-proto/benches/codec.rs@ measure them.

A decode ends with a comparison against the message the frame came from.
The generated types have no @NFData@, so the comparison is what forces
every field, and the time includes it. A test beside the benchmarks checks
each round trip first, so a codec that breaks fails the run.
-}
module Main (main) where

import Data.ByteString (ByteString)
import Data.Text qualified as Text
import Data.Word (Word64)
import Test.Tasty.Bench (Benchmark, bench, bgroup, defaultMain, nf, whnf)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Protocol.Generated.Outputs (Rect (Rect, rectHeight, rectWidth, rectX, rectY))
import WMonad.Protocol.Generated.Session (
    Command (CommandSetBorder, CommandSetGeometry),
    Event (EventWindowOpened),
    ManageFinish (ManageFinish, manageFinishCommands, manageFinishSeq),
    ManageStart (ManageStart, manageStartEvents, manageStartNow, manageStartSeq),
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
        ]
  where
    starts = map start windows
    finishes = map finish windows
    windowCount = length . manageStartEvents
    finishWindows message = length (manageFinishCommands message) `div` 2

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
