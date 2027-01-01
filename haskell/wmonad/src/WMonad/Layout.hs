{- | Layouts for a config: how the windows of a tag share the screen.

A layout is a value. Start from 'tall' or 'full', and change or combine
layouts with plain functions: 'mirror', 'ifWider', 'named' and
'noBorders'.

> layouts = ifWider 1050 tall (mirror tall) :| [noBorders full]

The master ratio and the master count are not part of a layout. They are
a 'Tiling' value that a tag keeps when its layout changes. Which windows
get a border is a 'Borders' choice for the whole config, and 'noBorders'
turns borders off for one layout. A config picks 'smartBorders',
'alwaysBorders' or 'noBorderWhenAlone', or writes its own choice with
'borders':

> bordersOnTwoOutputs :: Either NameError Borders
> bordersOnTwoOutputs = do
>     name <- mkChoiceName "on two outputs"
>     pure (borders name (\framing -> framingOutputs framing > 1))

'borders' records where the config calls it. When its function throws,
the WM runs the step it threw in once more with 'smartBorders' in its
place, and its diagnostic names the choice and that place.
-}
module WMonad.Layout (
    -- * Layouts
    Layout,
    tall,
    full,

    -- * Changing and combining layouts
    mirror,
    ifWider,
    noBorders,
    named,
    LayoutName,
    mkLayoutName,
    layoutNameText,
    NameError (..),

    -- * Tiling parameters
    Tiling (..),
    defaultTiling,
    MasterRatio,
    masterRatio,
    defaultMasterRatio,
    ratioValue,
    MasterCount,
    masterCount,
    defaultMasterCount,
    countValue,

    -- * Borders
    Borders,
    borders,
    bordersName,
    bordersPick,
    Framing (..),
    smartBorders,
    alwaysBorders,
    noBorderWhenAlone,
    ChoiceName,
    mkChoiceName,
    choiceNameText,
) where

import WMonad.Core.ChoiceName (ChoiceName, choiceNameText, mkChoiceName)
import WMonad.Core.Layout (
    Borders,
    Framing (Framing, framingAlone, framingFullscreen, framingOutputs),
    Layout,
    LayoutName,
    MasterCount,
    MasterRatio,
    Tiling (Tiling, tilingMasters, tilingRatio),
    alwaysBorders,
    borders,
    bordersName,
    bordersPick,
    countValue,
    defaultMasterCount,
    defaultMasterRatio,
    defaultTiling,
    full,
    ifWider,
    layoutNameText,
    masterCount,
    masterRatio,
    mirror,
    mkLayoutName,
    named,
    noBorderWhenAlone,
    noBorders,
    ratioValue,
    smartBorders,
    tall,
 )
import WMonad.Core.Name (NameError (ControlCharacter, EmptyName))
