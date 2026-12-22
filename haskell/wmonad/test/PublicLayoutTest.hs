{-# LANGUAGE OverloadedStrings #-}

-- | Tests that a config can build its layouts from the public module alone.
module PublicLayoutTest (tests) where

import Data.Foldable (toList)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.Maybe (fromMaybe)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Core.Layout qualified as Core
import WMonad.Layout

tests :: TestTree
tests =
    testGroup
        "WMonad.Layout"
        [ testCase "a config builds its layout list from the public names" layoutList
        , testCase "a config builds its tiling parameters and picks its borders" parameters
        , testCase "a config names a layout, and a bad name is refused with its reason" names
        ]

{- | The layouts come from the public names alone. The core's own
'Core.arrange' then shows that they are the layouts they say they are.
-}
layoutList :: IO ()
layoutList = do
    let layouts = ifWider 1050 tall (mirror tall) :| [mirror tall, noBorders full]
        placed screen = [map snd (Core.arrange layout defaultTiling{tilingRatio = half} screen "ab") | layout <- toList layouts]
        wide = Core.Rect 0 0 1200 600
        narrow = Core.Rect 0 0 1000 600
    placed wide @?= [[Core.Rect 0 0 600 600, Core.Rect 600 0 600 600], [Core.Rect 0 0 1200 300, Core.Rect 0 300 1200 300], [wide, wide]]
    placed narrow @?= [[Core.Rect 0 0 1000 300, Core.Rect 0 300 1000 300], [Core.Rect 0 0 1000 300, Core.Rect 0 300 1000 300], [narrow, narrow]]
    map (layoutNameText . Core.activeName wide) (toList layouts) @?= ["tall", "mirror tall", "full"]
  where
    half = fromMaybe defaultMasterRatio (masterRatio 0.5)

parameters :: IO ()
parameters = do
    fmap ratioValue (masterRatio 0.55) @?= Just 0.55
    fmap countValue (masterCount 2) @?= Just 2
    (ratioValue (tilingRatio defaultTiling), countValue (tilingMasters defaultTiling)) @?= (ratioValue defaultMasterRatio, countValue defaultMasterCount)
    fmap (\ratio -> defaultTiling{tilingRatio = ratio}) (masterRatio 0.55) @?= (Tiling <$> masterRatio 0.55 <*> Just defaultMasterCount)
    -- The library's border choices, and one written from the public names.
    map (choiceNameText . bordersName) [smartBorders, alwaysBorders, noBorderWhenAlone] @?= ["smart", "always", "none when alone"]
    let onTwo = fmap (\name -> Borders{bordersName = name, bordersPick = \framing -> framingOutputs framing > 1}) (mkChoiceName "on two outputs")
        alone = Framing{framingAlone = True, framingOutputs = 2, framingFullscreen = False}
    fmap (\borders -> map (bordersPick borders) [alone, alone{framingOutputs = 1}]) onTwo @?= Right [True, False]

names :: IO ()
names = do
    fmap layoutNameText (mkLayoutName "wide") @?= Right "wide"
    fmap (\wide -> Core.activeName (Core.Rect 0 0 100 100) (named wide tall) == wide) (mkLayoutName "wide") @?= Right True
    mkLayoutName "" @?= Left EmptyName
    mkLayoutName "a\tb" @?= Left (ControlCharacter '\t')
