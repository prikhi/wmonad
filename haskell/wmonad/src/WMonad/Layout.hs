{- | Layouts for a config: how the windows of a tag share the screen.

A layout is a value. Start from 'tall' or 'full', and change or combine
layouts with plain functions: 'mirror', 'ifWider', 'named' and
'noBorders'.

> layouts = ifWider 1050 tall (mirror tall) :| [noBorders full]

The master ratio and the master count are not part of a layout. They are
a 'Tiling' value that a tag keeps when its layout changes. Which windows
get a border is a 'Borders' value for the whole config, and 'noBorders'
turns borders off for one layout.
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
    Borders (..),
) where

import WMonad.Core.Layout (
    Borders (AlwaysBorders, NoBorderWhenAlone, SmartBorders),
    Layout,
    LayoutName,
    MasterCount,
    MasterRatio,
    Tiling (Tiling, tilingMasters, tilingRatio),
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
    noBorders,
    ratioValue,
    tall,
 )
import WMonad.Core.Name (NameError (ControlCharacter, EmptyName))
