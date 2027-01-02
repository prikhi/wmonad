{-# LANGUAGE OverloadedStrings #-}

{- | The named choices (ADR 0015) of how a window comes to a tag, which
tags a new window opens on, how a window leaves a tag, which window takes
an output's focus when its focused window leaves the screen, and how an
output connects, with their built-in values.

Each pick sees only what its record shows, and its type lets it return
only one of the values it was given. None of them reads the model.
"WMonad.Core.Model" re-exports them.
-}
module WMonad.Core.Model.Choice (
    -- * How a window comes to a tag
    Arriving (..),
    Place,
    place,
    placeName,
    placePick,
    atMaster,
    aboveFocus,
    belowFocus,
    atEnd,
    Arrival (..),
    defaultArrival,

    -- * Which tags a new window opens on
    NewWindow (..),
    Landing,
    landing,
    landingName,
    landingPick,
    landPointed,
    landFirstViewed,
    landAllViewed,

    -- * How a window leaves a tag
    Leaving (..),
    Departure,
    departure,
    departureName,
    departurePick,
    focusNeighbor,
    focusRecent,

    -- * Which window takes the focus when the focused one leaves the screen
    Refocusing (..),
    Refocus,
    refocus,
    refocusName,
    refocusPick,
    refocusUnder,
    refocusNearest,

    -- * How an output connects
    NewOutput (..),
    OutputStart,
    outputStart,
    outputStartName,
    outputStartPick,
    startOnFirst,
    Connection (..),
    defaultConnection,
) where

import Data.Foldable (minimumBy, toList)
import Data.Kind (Type)
import Data.List.NonEmpty (NonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Maybe (listToMaybe)
import Data.Ord (comparing)
import GHC.Generics (Generic)
import GHC.Stack (HasCallStack, callStack)
import WMonad.Core.ChoiceName (ChoiceName, builtIn)
import WMonad.Core.ConfigCode (ChoiceKind (DepartureChoice, LandingChoice, OutputStartChoice, PlaceChoice, RefocusChoice), ConfigCode, Subject (ChoiceSubject), call, configCode, forcedEach)
import WMonad.Core.Layout (Point (Point, pointX, pointY), Rect, rectHolds, rectMiddle)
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
    , placeCode :: !(ConfigCode PlacePick)
    }
    deriving stock (Generic)

-- | A place's pick, as its config code holds it.
type PlacePick :: Type
newtype PlacePick = PlacePick (forall w. Arriving w -> Maybe w)

-- | A place shows as its name.
instance Show Place where
    showsPrec d choice = showParen (d > 10) (showString "Place " . showsPrec 11 (placeName choice))

-- | The place of this name, whose pick gives the window to land just before, or none for the end.
place :: (HasCallStack) => ChoiceName -> (forall w. Arriving w -> Maybe w) -> Place
place name pick = Place{placeName = name, placeCode = configCode callStack (PlacePick pick)}

-- | The window to land just before, or none for the end, as the place picks.
placePick :: Place -> Arriving w -> Maybe w
placePick choice arriving = call (ChoiceSubject PlaceChoice (placeName choice)) (placeCode choice) (\(PlacePick pick) -> forcedEach (pick arriving))

-- | First: the master place.
atMaster :: Place
atMaster = place (builtIn "master") (\arriving -> listToMaybe (arrivingBefore arriving <> toList (arrivingFocus arriving) <> arrivingAfter arriving))

-- | Just before the tag's focused window, as xmonad places a window.
aboveFocus :: Place
aboveFocus = place (builtIn "above focus") arrivingFocus

-- | Just after the tag's focused window.
belowFocus :: Place
belowFocus = place (builtIn "below focus") (listToMaybe . arrivingAfter)

-- | Last, as awesome's @setslave@ places a window.
atEnd :: Place
atEnd = place (builtIn "end") (const Nothing)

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
    deriving stock (Show, Generic)

-- | The master place, with the tag's focus.
defaultArrival :: Arrival
defaultArrival = Arrival{arrivalPlace = atMaster, arrivalFocus = True}

{- | What a 'Landing' sees when a window opens: the tags that the focused
output shows, at least one, and the one of them it points at. A pick
returns some of them, and its type lets it return no other tag.
-}
type NewWindow :: Type -> Type

type role NewWindow representational
data NewWindow t = NewWindow
    { newWindowViewed :: NonEmpty t
    -- ^ The tags the focused output shows, in the order it shows them.
    , newWindowPointed :: t
    -- ^ The tag the focused output points at: the one of them that holds its focus.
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
    , landingCode :: !(ConfigCode LandingPick)
    }
    deriving stock (Generic)

-- | A landing's pick, as its config code holds it.
type LandingPick :: Type
newtype LandingPick = LandingPick (forall t. NewWindow t -> NonEmpty t)

-- | A landing shows as its name.
instance Show Landing where
    showsPrec d choice = showParen (d > 10) (showString "Landing " . showsPrec 11 (landingName choice))

-- | The landing of this name, whose pick gives the tags a new window opens on.
landing :: (HasCallStack) => ChoiceName -> (forall t. NewWindow t -> NonEmpty t) -> Landing
landing name pick = Landing{landingName = name, landingCode = configCode callStack (LandingPick pick)}

-- | The tags the window opens on, as the landing picks.
landingPick :: Landing -> NewWindow t -> NonEmpty t
landingPick choice new = call (ChoiceSubject LandingChoice (landingName choice)) (landingCode choice) (\(LandingPick pick) -> forcedEach (pick new))

{- | The tag the focused output points at, which holds its focus. With one
tag shown, that is the one, as xmonad puts a new window on the current
workspace.
-}
landPointed :: Landing
landPointed = landing (builtIn "pointed") (pure . newWindowPointed)

-- | The first tag the focused output shows.
landFirstViewed :: Landing
landFirstViewed = landing (builtIn "first viewed") (pure . NonEmpty.head . newWindowViewed)

-- | Every tag the focused output shows, as awesome puts a new client on its screen's selected tags.
landAllViewed :: Landing
landAllViewed = landing (builtIn "all viewed") newWindowViewed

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
    , departureCode :: !(ConfigCode DeparturePick)
    }
    deriving stock (Generic)

-- | A departure's pick, as its config code holds it.
type DeparturePick :: Type
newtype DeparturePick = DeparturePick (forall w. Leaving w -> w)

-- | A departure shows as its name.
instance Show Departure where
    showsPrec d choice = showParen (d > 10) (showString "Departure " . showsPrec 11 (departureName choice))

-- | The departure of this name, whose pick gives the staying window that gets the focus.
departure :: (HasCallStack) => ChoiceName -> (forall w. Leaving w -> w) -> Departure
departure name pick = Departure{departureName = name, departureCode = configCode callStack (DeparturePick pick)}

-- | The staying window that gets the focus, as the departure picks.
departurePick :: Departure -> Leaving w -> w
departurePick choice leaving = call (ChoiceSubject DepartureChoice (departureName choice)) (departureCode choice) (\(DeparturePick pick) -> pick leaving)

{- | The window after the leaving one in the tag's order, or else the one
just before it, as xmonad's @delete@ does.
-}
focusNeighbor :: Departure
focusNeighbor = departure (builtIn "neighbor") pick
  where
    pick :: Leaving w -> w
    pick leaving = NonEmpty.head (NonEmpty.prependList (leavingAfter leaving <> reverse (leavingBefore leaving)) (leavingRecent leaving))

-- | The window that had the focus most recently before the leaving one, as awesome's history does.
focusRecent :: Departure
focusRecent = departure (builtIn "recent") (NonEmpty.head . leavingRecent)

{- | What a 'Refocus' sees when the tag an output points at leaves its view
and takes the output's focused window off the screen: where that window
was, and the windows the output still shows, at least one, where they
are now. A pick returns one of them, and its type lets it return no
other.
-}
type Refocusing :: Type -> Type

type role Refocusing representational
data Refocusing w = Refocusing
    { refocusingFrom :: Rect
    -- ^ Where the focused window was before its tag left the view.
    , refocusingShown :: NonEmpty (w, Rect)
    -- ^ The windows the output still shows, in the order it shows them, each with its rectangle now.
    , refocusingOnTop :: [(w, Rect)]
    -- ^ Those of them that lie over others, the topmost first: the floats by their raises, then a stacked layout's top window.
    }

{- | Which window takes an output's focus when the tag it points at leaves
the view and takes the focused window off the screen: a named choice
(ADR 0015).
-}
type Refocus :: Type
data Refocus = Refocus
    { refocusName :: !ChoiceName
    -- ^ What a config check and the docs call the choice.
    , refocusCode :: !(ConfigCode RefocusPick)
    }
    deriving stock (Generic)

-- | A refocus's pick, as its config code holds it.
type RefocusPick :: Type
newtype RefocusPick = RefocusPick (forall w. Refocusing w -> w)

-- | A refocus shows as its name.
instance Show Refocus where
    showsPrec d choice = showParen (d > 10) (showString "Refocus " . showsPrec 11 (refocusName choice))

-- | The refocus of this name, whose pick gives the shown window that takes the focus.
refocus :: (HasCallStack) => ChoiceName -> (forall w. Refocusing w -> w) -> Refocus
refocus name pick = Refocus{refocusName = name, refocusCode = configCode callStack (RefocusPick pick)}

-- | The shown window that takes the focus, as the refocus picks.
refocusPick :: Refocus -> Refocusing w -> w
refocusPick choice refocusing = call (ChoiceSubject RefocusChoice (refocusName choice)) (refocusCode choice) (\(RefocusPick pick) -> pick refocusing)

{- | The window whose rectangle now holds the middle of where the focused
window was, edges included, so the focus stays where the user looks: of
two there, the one that lies on top, else the first in the order the
output shows them. Else the window whose middle is nearest to that
point, the first of two as near.
-}
refocusUnder :: Refocus
refocusUnder = refocus (builtIn "under") pick
  where
    pick :: Refocusing w -> w
    pick refocusing =
        let at = rectMiddle (refocusingFrom refocusing)
         in case filter (rectHolds at . snd) (refocusingOnTop refocusing) <> NonEmpty.filter (rectHolds at . snd) (refocusingShown refocusing) of
                (w, _) : _ -> w
                [] -> nearestMiddle at (refocusingShown refocusing)

{- | The window whose middle is nearest to the middle of where the focused
window was, in a straight line. Of two as near, the first in the order
the output shows them.
-}
refocusNearest :: Refocus
refocusNearest = refocus (builtIn "nearest") (\refocusing -> nearestMiddle (rectMiddle (refocusingFrom refocusing)) (refocusingShown refocusing))

-- | The window whose middle is nearest to a point, the first of those as near.
nearestMiddle :: Point -> NonEmpty (w, Rect) -> w
nearestMiddle Point{pointX = x, pointY = y} = fst . minimumBy (comparing (distance . snd))
  where
    distance rect = let Point{pointX = mx, pointY = my} = rectMiddle rect in (toInteger mx - toInteger x) ^ (2 :: Int) + (toInteger my - toInteger y) ^ (2 :: Int)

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
    , outputStartCode :: !(ConfigCode OutputStartPick)
    }
    deriving stock (Generic)

-- | An output start's pick, as its config code holds it.
type OutputStartPick :: Type
newtype OutputStartPick = OutputStartPick (forall t. NewOutput t -> t)

-- | An output start shows as its name.
instance Show OutputStart where
    showsPrec d start = showParen (d > 10) (showString "OutputStart " . showsPrec 11 (outputStartName start))

-- | The output start of this name, whose pick gives the tag an output shows first.
outputStart :: (HasCallStack) => ChoiceName -> (forall t. NewOutput t -> t) -> OutputStart
outputStart name pick = OutputStart{outputStartName = name, outputStartCode = configCode callStack (OutputStartPick pick)}

-- | The tag the output shows first, as the output start picks.
outputStartPick :: OutputStart -> NewOutput t -> t
outputStartPick start new = call (ChoiceSubject OutputStartChoice (outputStartName start)) (outputStartCode start) (\(OutputStartPick pick) -> pick new)

{- | The config's first tag, as xmonad gives a new screen the first
workspace it has free and the owner's awesome tags select @term@.
-}
startOnFirst :: OutputStart
startOnFirst = outputStart (builtIn "first") (NonEmpty.head . newOutputTags)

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
    deriving stock (Show, Generic)

-- | The first tag, without the focus: what xmonad and awesome do.
defaultConnection :: Connection
defaultConnection = Connection{connectionStart = startOnFirst, connectionFocus = False}
