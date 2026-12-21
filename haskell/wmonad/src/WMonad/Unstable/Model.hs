{- | How the model is stored. This shape may change in any release, with
no deprecation first.

A value built here by hand can break the model's invariants.
'WMonad.Model.validModel' lists what is broken.
-}
module WMonad.Unstable.Model
    {-# WARNING in "x-wmonad-unstable" "WMonad.Unstable.Model may change in any release." #-} (
    -- * The stored shape
    module WMonad.Core.Model.Unstable,

    -- * What the check finds
    Violation (..),

    -- * A tag's order
    Order,
    emptyOrder,
    orderList,
    orderFocus,
    orderMember,
    insertMaster,
    focusElement,
    orderRemove,
) where

import WMonad.Core.Model (
    Violation (FocusNotConnected, NoFocus, OrderWindowUnlisted, ViewMissing, ViewTwice, WindowNotInOrder, WindowTagMissing, WindowTagTwice),
 )
import WMonad.Core.Model.Order (Order, emptyOrder, focusElement, insertMaster, orderFocus, orderList, orderMember, orderRemove)

import WMonad.Core.Model.Unstable (
    Model (Model, modelFocus, modelGen, modelNow, modelOutputs, modelTags, modelWindows),
    Output (Output, outputRect, outputViews),
    Slot (Single),
    Tag (Tag, tagOrder),
    Window (Window, windowOutput, windowProps, windowTagNames),
 )
