{-# LANGUAGE PatternSynonyms #-}
{-# LANGUAGE ViewPatterns #-}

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
the WM drops the step it threw in, and its diagnostic names the choice
and that place. The record spelling of a choice,
@Borders{bordersName = name, bordersPick = pick}@, still builds one
through 'borders', but it is deprecated.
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
    Borders (Borders, bordersName, bordersPick),
    borders,
    Framing (..),
    smartBorders,
    alwaysBorders,
    noBorderWhenAlone,
    ChoiceName,
    mkChoiceName,
    choiceNameText,
) where

import GHC.Stack (HasCallStack, withFrozenCallStack)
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
    bordersParts,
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

{- | The record spelling of a borders choice: its name, and its pick,
which says whether a window has a border. It builds the choice through
'borders', so the place the WM records is where the config wrote it.
A match gives the choice's name and its pick, the library's choices too.
-}
pattern Borders :: (HasCallStack) => ChoiceName -> (Framing -> Bool) -> Borders
pattern Borders{bordersName, bordersPick} <- (bordersParts -> (bordersName, bordersPick))
    where
        Borders name pick = withFrozenCallStack (borders name pick)

{-# COMPLETE Borders #-}

{-# DEPRECATED data Borders "Use borders name pick in place of Borders{bordersName = name, bordersPick = pick}" #-}
