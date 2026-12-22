{- | The window manager's model, for reading: windows, tags and outputs.

A window has one or more tags, and each tag has its own window order. A
tag belongs to an output, so its identity is its home output plus its
name. A tag exists while the config names it, an output shows it, or a
window is on it. This module only reads a 'Model', and wmonad changes it.
No stored record's constructor is exported here.
-}
module WMonad.Model (
    -- * The model
    Model,

    -- * Windows
    WindowId,
    WindowProps,
    propsTitle,
    propsAppId,
    propsX11,
    X11Props,
    x11Class,
    x11Instance,
    x11Role,
    windowIds,
    propsOf,
    tagsOf,

    -- * Tags
    TagId (..),
    TagName,
    mkTagName,
    tagNameText,
    NameError (..),
    tagIds,
    windowsOn,
    focusOn,
    focusHistoryOn,

    -- * Outputs
    OutputId,
    mkOutputId,
    outputIdText,
    outputIds,
    Rect,
    rectX,
    rectY,
    rectWidth,
    rectHeight,
    rectOf,
    viewedOn,
    visibleOn,
    visibleIn,
    viewedIn,
    ViewOrder,
    ViewedTag (..),
    byShownOrder,
    byLastViewed,
    focusedOutput,
) where

import WMonad.Core.Layout (Rect, rectHeight, rectWidth, rectX, rectY)
import WMonad.Core.Model (
    Model,
    ViewOrder,
    ViewedTag (ViewedTag, viewedRecency, viewedShownAt, viewedTagId),
    byLastViewed,
    byShownOrder,
    focusHistoryOn,
    focusOn,
    focusedOutput,
    outputIds,
    propsOf,
    rectOf,
    tagIds,
    tagsOf,
    viewedIn,
    viewedOn,
    visibleIn,
    visibleOn,
    windowIds,
    windowsOn,
 )
import WMonad.Core.Model.Tag (
    NameError (ControlCharacter, EmptyName),
    OutputId,
    TagId (TagId, tagName, tagOutput),
    TagName,
    mkOutputId,
    mkTagName,
    outputIdText,
    tagNameText,
 )
import WMonad.Core.Model.Window (
    WindowId,
    WindowProps,
    X11Props,
    propsAppId,
    propsTitle,
    propsX11,
    x11Class,
    x11Instance,
    x11Role,
 )
