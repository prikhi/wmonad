{-# LANGUAGE OverloadedStrings #-}

{- | The named choices (ADR 0015) of how a window comes to a tag, which
tags a new window opens on, how a window leaves a tag, and how an output
connects, with their built-in values.

Each pick sees only what its record shows, and its type lets it return
only one of the values it was given. None of them reads the model.
"WMonad.Core.Model" re-exports them.
-}
module WMonad.Core.Model.Choice (
    -- * How a window comes to a tag
    Arriving (..),
    Place (..),
    atMaster,
    aboveFocus,
    belowFocus,
    atEnd,
    Arrival (..),
    defaultArrival,

    -- * Which tags a new window opens on
    NewWindow (..),
    Landing (..),
    landFirstViewed,
    landAllViewed,

    -- * How a window leaves a tag
    Leaving (..),
    Departure (..),
    focusNeighbor,
    focusRecent,

    -- * How an output connects
    NewOutput (..),
    OutputStart (..),
    startOnFirst,
    Connection (..),
    defaultConnection,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.Model.Tag (OutputId)
import WMonad.Core.Model.Window (WindowProps)

{- | What a 'Place' sees when a window comes to a tag: the tag's windows in
its order, split at its focus, and what each window's program reports.
A pick returns one of the tag's windows or none, and its type lets it
return no other.
-}
type Arriving :: Type -> Type

type role Arriving representational
data Arriving w = Arriving
    { arrivingBefore :: [w]
    -- ^ The tag's windows before its focus, in order. All of them when the tag has no focus, which is when it has no window.
    , arrivingFocus :: Maybe w
    -- ^ The tag's focused window, if it has a window.
    , arrivingAfter :: [w]
    -- ^ The tag's windows after its focus, in order.
    , arrivingProps :: w -> WindowProps
    -- ^ What a window of the tag reports about itself.
    , arrivingWindow :: WindowProps
    -- ^ What the arriving window reports about itself.
    }

{- | Where a window lands in a tag's order when it comes to the tag: a
named choice (ADR 0015). Its pick names the window the arriving one
lands just before, or none, to land last.
-}
type Place :: Type
data Place = Place
    { placeName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , placePick :: forall w. Arriving w -> Maybe w
    -- ^ The window to land just before, or none for the end.
    }

-- | A place shows as its name.
instance Show Place where
    showsPrec d place = showParen (d > 10) (showString "Place " . showsPrec 11 (placeName place))

-- | First: the master place.
atMaster :: Place
atMaster = Place{placeName = builtIn "master", placePick = \arriving -> listToMaybe (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving)}

-- | Just before the tag's focused window, as xmonad places a window.
aboveFocus :: Place
aboveFocus = Place{placeName = builtIn "above focus", placePick = arrivingFocus}

-- | Just after the tag's focused window.
belowFocus :: Place
belowFocus = Place{placeName = builtIn "below focus", placePick = listToMaybe . arrivingAfter}

-- | Last, as awesome's @setslave@ places a window.
atEnd :: Place
atEnd = Place{placeName = builtIn "end", placePick = const Nothing}

-- | How a window comes to a tag.
type Arrival :: Type
data Arrival = Arrival
    { arrivalPlace :: !Place
    -- ^ Where the window lands in the tag's order.
    , arrivalFocus :: !Bool
    {- ^ Whether the window takes the tag's focus. The first window of a
    tag has the focus either way.
    -}
    }
    deriving stock (Show)

-- | The master place, with the tag's focus.
defaultArrival :: Arrival
defaultArrival = Arrival{arrivalPlace = atMaster, arrivalFocus = True}

{- | What a 'Landing' sees when a window opens: the tags that the focused
output shows, at least one. A pick returns some of them, and its type
lets it return no other tag.
-}
type NewWindow :: Type -> Type

type role NewWindow representational
data NewWindow t = NewWindow
    { newWindowViewed :: NonEmpty t
    -- ^ The tags the focused output shows, in the order it shows them.
    , newWindowProps :: WindowProps
    -- ^ What the new window's program reports about it.
    }

{- | Which of the focused output's viewed tags a new window opens on, when
no rule names its tags: a named choice (ADR 0015). A tag picked twice
counts once.
-}
type Landing :: Type
data Landing = Landing
    { landingName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , landingPick :: forall t. NewWindow t -> NonEmpty t
    -- ^ The tags the window opens on.
    }

-- | A landing shows as its name.
instance Show Landing where
    showsPrec d landing = showParen (d > 10) (showString "Landing " . showsPrec 11 (landingName landing))

{- | The first tag the focused output shows. With one tag shown, that is
the one, as xmonad puts a new window on the current workspace.
-}
landFirstViewed :: Landing
landFirstViewed = Landing{landingName = builtIn "first viewed", landingPick = pure . NonEmpty.head . newWindowViewed}

-- | Every tag the focused output shows, as awesome puts a new client on its screen's selected tags.
landAllViewed :: Landing
landAllViewed = Landing{landingName = builtIn "all viewed", landingPick = newWindowViewed}

{- | What a 'Departure' sees when the focused window leaves a tag: the
windows that stay on it, at least one. A pick returns one of them, and
its type lets it return nothing else: it cannot make a @w@ of its own.
-}
type Leaving :: Type -> Type

type role Leaving representational
data Leaving w = Leaving
    { leavingBefore :: [w]
    -- ^ The staying windows before the leaving one in the tag's order, in that order.
    , leavingAfter :: [w]
    -- ^ The staying windows after the leaving one in the tag's order, in that order.
    , leavingRecent :: NonEmpty w
    -- ^ The staying windows, the one that had the focus most recently first.
    , leavingProps :: w -> WindowProps
    -- ^ What a staying window's program reports about it.
    }

{- | Which window gets a tag's focus when the window that has it leaves the
tag: a named choice (ADR 0015).
-}
type Departure :: Type
data Departure = Departure
    { departureName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , departurePick :: forall w. Leaving w -> w
    -- ^ The staying window that gets the focus.
    }

-- | A departure shows as its name.
instance Show Departure where
    showsPrec d departure = showParen (d > 10) (showString "Departure " . showsPrec 11 (departureName departure))

{- | The window after the leaving one in the tag's order, or else the one
just before it, as xmonad's @delete@ does.
-}
focusNeighbor :: Departure
focusNeighbor = Departure{departureName = builtIn "neighbor", departurePick = pick}
  where
    pick :: Leaving w -> w
    pick leaving = NonEmpty.head (NonEmpty.prependList (leavingAfter leaving <> reverse (leavingBefore leaving)) (leavingRecent leaving))

-- | The window that had the focus most recently before the leaving one, as awesome's history does.
focusRecent :: Departure
focusRecent = Departure{departureName = builtIn "recent", departurePick = NonEmpty.head . leavingRecent}

{- | What an 'OutputStart' sees when an output connects for the first
time: the config's tag names and the output. A pick returns one of the
names, and its type lets it return no other.
-}
type NewOutput :: Type -> Type

type role NewOutput representational
data NewOutput t = NewOutput
    { newOutputTags :: NonEmpty t
    -- ^ The config's tag names, in the config's order.
    , newOutputId :: OutputId
    -- ^ The output that connects.
    }

{- | Which tag an output shows when it connects for the first time: a
named choice (ADR 0015).
-}
type OutputStart :: Type
data OutputStart = OutputStart
    { outputStartName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , outputStartPick :: forall t. NewOutput t -> t
    -- ^ The tag the output shows first.
    }

-- | An output start shows as its name.
instance Show OutputStart where
    showsPrec d start = showParen (d > 10) (showString "OutputStart " . showsPrec 11 (outputStartName start))

{- | The config's first tag, as xmonad gives a new screen the first
workspace it has free and the owner's awesome tags select @term@.
-}
startOnFirst :: OutputStart
startOnFirst = OutputStart{outputStartName = builtIn "first", outputStartPick = NonEmpty.head . newOutputTags}

-- | How an output connects for the first time.
type Connection :: Type
data Connection = Connection
    { connectionStart :: !OutputStart
    -- ^ The tag it shows first.
    , connectionFocus :: !Bool
    {- ^ Whether it takes the focus from the output that has it. The first
    output of all has the focus either way.
    -}
    }
    deriving stock (Show)

-- | The first tag, without the focus: what xmonad and awesome do.
defaultConnection :: Connection
defaultConnection = Connection{connectionStart = startOnFirst, connectionFocus = False}
