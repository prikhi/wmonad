{- | The window manager's model: windows, tags and outputs.

A window has one or more tags, and each tag has its own window order
(ADR 0010). A floating window keeps its place in each of its tags'
orders, and its layout leaves it out. A tag belongs to an output (ADR 0025). Only a window stores
which tags it is on, and a tag's order and focus are read from its windows
(ADR 0027), and an output's focus and views are stored once too
(ADR 0028). The functions this module exports are the only way to build
or change a 'Model'. They live in the modules under @WMonad.Core.Model@,
and this module re-exports all that a caller uses.

An operation that the model refuses says why in an error type of its own.
An operation that brings a window to a tag takes an 'Arrival', which says
where the window lands in the tag's order and whether it takes the focus.
An operation that takes a window off a tag takes a 'Departure', which
says which window gets the tag's focus if the leaving window had it.
-}
module WMonad.Core.Model (
    -- * The model
    Model,
    emptyModel,
    stampTime,
    stampPointer,
    pointerAt,
    reseed,

    -- * How windows come, land and leave, and how outputs connect
    module WMonad.Core.Model.Choice,

    -- * Windows on their tags
    module WMonad.Core.Model.Windows,

    -- * Floating windows
    module WMonad.Core.Model.Floats,
    windowsOn,
    focusOn,

    -- * Outputs and what they show
    module WMonad.Core.Model.Outputs,
    viewedOn,
    pointedOn,

    -- * A tag's layout and tiling
    module WMonad.Core.Model.Layouts,

    -- * Steps and moves
    module WMonad.Core.Model.Step,
    module WMonad.Core.Model.Moves,
) where

import WMonad.Core.Model.Base (Model, emptyModel, focusOn, pointedOn, pointerAt, reseed, stampPointer, stampTime, viewedOn, windowsOn)
import WMonad.Core.Model.Choice (
    Arrival (Arrival, arrivalFocus, arrivalPlace),
    Arriving (Arriving, arrivingAfter, arrivingBefore, arrivingFocus, arrivingProps, arrivingWindow),
    Connection (Connection, connectionFocus, connectionStart),
    Departure,
    Landing,
    Leaving (Leaving, leavingAfter, leavingBefore, leavingProps, leavingRecent),
    NewOutput (NewOutput, newOutputId, newOutputTags),
    NewWindow (NewWindow, newWindowPointed, newWindowProps, newWindowViewed),
    OutputStart,
    Place,
    Refocus,
    Refocusing (Refocusing, refocusingFrom, refocusingOnTop, refocusingShown),
    aboveFocus,
    atEnd,
    atMaster,
    belowFocus,
    defaultArrival,
    defaultConnection,
    departure,
    departureName,
    departurePick,
    focusNeighbor,
    focusRecent,
    landAllViewed,
    landFirstViewed,
    landPointed,
    landing,
    landingName,
    landingPick,
    outputStart,
    outputStartName,
    outputStartPick,
    place,
    placeName,
    placePick,
    refocus,
    refocusName,
    refocusNearest,
    refocusPick,
    refocusUnder,
    startOnFirst,
 )
import WMonad.Core.Model.Floats (
    FloatError (FloatFloats, FloatUnknownWindow, FloatWaiting),
    Layer (FloatLayer, TiledLayer),
    SinkError (SinkNotFloating, SinkUnknownWindow),
    floatPlaceOf,
    floatWindow,
    floatsIn,
    layerOf,
    raiseFocused,
    raiseWindow,
    sinkWindow,
    tiledIn,
    uncoverFocused,
    windowBesideIn,
 )
import WMonad.Core.Model.Layouts (
    TagLayoutError (LayoutNoTag),
    addTagMasters,
    firstTagLayout,
    layoutOn,
    layoutPlaceOn,
    placedLayoutOn,
    resizeTagMaster,
    stepTagLayout,
    tilingOn,
 )
import WMonad.Core.Model.Moves (
    Move,
    MoveFocusedError (MoveNoFocus, MoveNoTag),
    MoveTo (LandBefore, Stay, TradeWith),
    move,
    moveDown,
    moveName,
    movePick,
    moveUp,
    pushDown,
    pushUp,
    pushing,
    stopping,
    swapDown,
    swapUp,
    swapping,
 )
import WMonad.Core.Model.Outputs (
    FocusOutputError (FocusNotConnected),
    FocusShownError (FocusShownHidden),
    Hiding (Hiding, hidingOrder, hidingPlacing, hidingRefocus),
    OutputOrder,
    OutputPlace (OutputPlace, placeOutput, placeRect),
    Placing (Placing, placingOn, placingOnTop),
    ViewError (ViewNotConnected),
    ViewOrder,
    ViewToggleError (ViewToggleLastView, ViewToggleNotConnected),
    ViewedTag (ViewedTag, viewedRecency, viewedShownAt, viewedTagId),
    byLastViewed,
    byLeftEdge,
    byListed,
    byPosition,
    byShownOrder,
    connectOutput,
    focusOutput,
    focusShown,
    focusedOutput,
    outputBeside,
    outputFocus,
    outputIds,
    outputOrder,
    outputOrderCompare,
    outputOrderName,
    outputOrderPrimary,
    outputsInOrder,
    rectOf,
    viewOrder,
    viewOrderCompare,
    viewOrderName,
    viewTag,
    viewToggle,
    viewedIn,
    visibleIn,
    visibleOn,
    windowBesideAmong,
    windowBesideOn,
 )
import WMonad.Core.Model.Step (
    Direction (Backward, Forward),
    Stepping,
    Steps (Steps, stepsAhead, stepsAround, stepsHasWindows),
    stepNonEmpty,
    stepStopping,
    stepWrapping,
    stepping,
    steppingName,
    steppingPick,
 )
import WMonad.Core.Model.Windows (
    ChangePropsError (ChangePropsUnknownWindow),
    CloseHere (ClosesWindow, StaysOpen),
    CloseHereError (CloseHereNotOnTag, CloseHereUnknownWindow),
    FocusWindowError (FocusNoTag, FocusNotOnTag),
    InsertError (WindowExists),
    MoveError (MoveNotConnected, MoveUnknownWindow),
    OpenError (OpenWindowExists),
    ToggleTagError (ToggleTagLastTag, ToggleTagOtherOutput, ToggleTagUnknownWindow, ToggleTagWaiting),
    changeProps,
    closeHere,
    focusHistoryOn,
    focusWindow,
    insertWindow,
    moveToTag,
    numberedTags,
    openWindow,
    placeWaiting,
    previousTag,
    propsOf,
    removeWindow,
    tagBeside,
    tagIds,
    tagsOf,
    toggleTag,
    waitingWindows,
    windowBeside,
    windowIds,
 )
