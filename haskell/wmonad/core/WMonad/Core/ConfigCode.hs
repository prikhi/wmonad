{-# LANGUAGE OverloadedStrings #-}

{- | Config code: the functions a config gives the WM, such as where a
layout places its windows or what a named choice picks, held so that a
throw in one of them names it (@docs\/architecture.md@, section 5.1).

Only the constructors of layouts and named choices make a 'ConfigCode'.
Each takes a name and a plain function, and records where the config
called it. The name stays in the layout or choice alone, so a layout that
'WMonad.Core.Layout.named' renames is blamed by its new name. Pure code
runs the function with 'call', which names the code's subject: a
synchronous exception while its result is forced comes out 'Blamed' on
that code, on the innermost one when calls nest, and so does the step
budget's 'StepTimeout', which stops a step that runs past its budget. The step
guard reads the blame with 'blame' and 'timedOut'. It counts its fault
budget by where the code runs ('Slot'), never by its name, so two layouts
that share a name never share a budget. For a choice, that is its kind.
For a layout, it is its place in a tag's list of layouts, which the core
adds where it runs the layout, with 'inLayoutSlot'.
-}
module WMonad.Core.ConfigCode (
    -- * Subjects
    Subject (..),
    ChoiceKind (..),
    subjectText,

    -- * Where config code runs
    Slot (..),
    inLayoutSlot,

    -- * Config code
    ConfigCode,
    Blame (..),
    configCode,
    codePlace,
    call,
    forcedEach,

    -- * The blame of a throw
    Blamed (..),
    blame,

    -- * The step budget's exception
    StepTimeout (..),
    timedOut,
) where

import Control.Exception (Exception (displayException, fromException, toException), SomeAsyncException, SomeException, asyncExceptionFromException, asyncExceptionToException, mapException)
import Data.Kind (Type)
import Data.Text (Text)
import Data.Word (Word64)
import GHC.Generics (Generic)
import GHC.Stack (CallStack)
import Numeric.Natural (Natural)
import WMonad.Core.ChoiceName (ChoiceName, choiceNameText)
import WMonad.Core.LayoutName (LayoutName, layoutNameText)
import WMonad.Core.Log (Location, locationOf)
import WMonad.Core.Model.Tag (TagId)

{- | Whose config code a throw blames: a layout or a named choice, by its
name, as a user reads it. The fault budget counts by 'Slot' instead.
-}
type Subject :: Type
data Subject
    = -- | A layout, by its name.
      LayoutSubject !LayoutName
    | {- | A named choice, by what it chooses and its name. Two choices of
      different kinds may share a name, such as the two edges' @stay put@.
      -}
      ChoiceSubject !ChoiceKind !ChoiceName
    deriving stock (Eq, Ord, Show)

-- | What a named choice chooses.
type ChoiceKind :: Type
data ChoiceKind
    = -- | Where a new window lands in a tag's order ('WMonad.Core.Model.Place').
      PlaceChoice
    | -- | Which viewed tags a new window opens on ('WMonad.Core.Model.Landing').
      LandingChoice
    | -- | Which window gets a tag's focus when the focused one leaves ('WMonad.Core.Model.Departure').
      DepartureChoice
    | -- | Which window takes an output's focus when its tag leaves the view ('WMonad.Core.Model.Refocus').
      RefocusChoice
    | -- | Which tag a new output shows first ('WMonad.Core.Model.OutputStart').
      OutputStartChoice
    | -- | Which windows get a border ('WMonad.Core.Layout.Borders').
      BordersChoice
    | -- | Which pointer events focus their window ('WMonad.Core.Pointer.FocusStyle').
      FocusStyleChoice
    | -- | Where the pointer goes when the focus moves without it ('WMonad.Core.Pointer.Warp').
      WarpChoice
    | -- | What a step of the master ratio does at the edge ('WMonad.Core.Layout.RatioEdge').
      RatioEdgeChoice
    | -- | What a step of the master count does below 0 ('WMonad.Core.Layout.CountEdge').
      CountEdgeChoice
    | -- | The order of the outputs ('WMonad.Core.Model.OutputOrder').
      OutputOrderChoice
    | -- | Whose order comes first on an output that shows several tags ('WMonad.Core.Model.ViewOrder').
      ViewOrderChoice
    | -- | How a tag's focused window moves through its order ('WMonad.Core.Model.Move').
      MoveChoice
    | -- | Where a step between tags, outputs or windows lands ('WMonad.Core.Model.Stepping').
      SteppingChoice
    | -- | Which window is nearest in a direction ('WMonad.Core.Focus.Nearness').
      NearnessChoice
    deriving stock (Eq, Ord, Show, Enum, Bounded, Generic)

{- | Where config code runs, which the step guard counts its fault budget
for and quarantines: a layout at its place in a tag's list of layouts, or
the choice of a kind, since a config holds one choice of each kind.
-}
type Slot :: Type
data Slot
    = -- | The layout at this place, from 0, in the config's list of layouts, on this tag.
      LayoutSlot !TagId !Natural
    | -- | The config's choice of this kind.
      ChoiceSlot !ChoiceKind
    deriving stock (Eq, Ord, Show, Generic)

{- | A subject as a user reads it, such as @the layout "tall"@ or
@the borders choice "smart"@.
-}
subjectText :: Subject -> Text
subjectText = \case
    LayoutSubject name -> "the layout \"" <> layoutNameText name <> "\""
    ChoiceSubject kind name -> "the " <> kindText kind <> " choice \"" <> choiceNameText name <> "\""

-- | What a kind of choice chooses, in a user's words.
kindText :: ChoiceKind -> Text
kindText = \case
    PlaceChoice -> "place"
    LandingChoice -> "landing"
    DepartureChoice -> "departure"
    RefocusChoice -> "refocus"
    OutputStartChoice -> "output start"
    BordersChoice -> "borders"
    FocusStyleChoice -> "focus style"
    WarpChoice -> "pointer warp"
    RatioEdgeChoice -> "ratio edge"
    CountEdgeChoice -> "count edge"
    OutputOrderChoice -> "output order"
    ViewOrderChoice -> "view order"
    MoveChoice -> "move"
    SteppingChoice -> "stepping"
    NearnessChoice -> "nearness"

-- | Whom a throw in config code blames: its subject, and where the config made it.
type Blame :: Type
data Blame = Blame
    { blameSubject :: !Subject
    -- ^ The layout or choice the code belongs to.
    , blameLocation :: !(Maybe Location)
    -- ^ Where the config called the constructor that made the code, if the call stack holds it.
    , blameSlot :: !(Maybe Slot)
    {- ^ Where the code ran: a choice's kind, or the layout's place on its
    tag when the core ran the layout there, with 'inLayoutSlot'.
    -}
    }
    deriving stock (Eq, Show)

{- | A function a config gives the WM, with the place the config made it.
The constructors of layouts and named choices make one, and only 'call'
runs it. Its subject is not here: the layout or choice that holds it
holds its name, and names it to 'call'.
-}
type ConfigCode :: Type -> Type

type role ConfigCode representational
data ConfigCode a = ConfigCode !(Maybe Location) a

{- | Config code made at the top of the stack: a constructor passes its
own 'GHC.Stack.callStack', so the place is the config's call of it.
-}
configCode :: CallStack -> a -> ConfigCode a
configCode stack = ConfigCode (locationOf stack)

-- | Where the config made the code, if the call stack held it.
codePlace :: ConfigCode a -> Maybe Location
codePlace (ConfigCode place _) = place

{- | Run config code of the subject through a use of it, in pure code.
The use's result is forced to its head here, so give a use whose head
holds all the code computes, as 'forcedEach' does for a list. A
synchronous exception while it is forced comes out 'Blamed' on this code,
its subject and its place, unless code that this code called is blamed
already: the innermost code keeps the blame. The step budget's
'StepTimeout' is blamed in the same way. Any other asynchronous
exception, such as a stack overflow, comes out as it came.
-}
call :: Subject -> ConfigCode a -> (a -> b) -> b
call subject (ConfigCode place code) use = mapException (blamedOn Blame{blameSubject = subject, blameLocation = place, blameSlot = slot}) (use code)
  where
    slot = case subject of
        ChoiceSubject kind _ -> Just (ChoiceSlot kind)
        LayoutSubject _ -> Nothing

{- | The value, forced to its head, with a throw of a layout's code in it
given where the code ran: the layout at this place of the config's list,
on this tag. Give it a value whose head holds the layout's result, as the
list of a layout's rectangles does. A throw that names where it ran
already, as a choice's does, keeps it, and any other exception comes out
as it came.
-}
inLayoutSlot :: TagId -> Natural -> a -> a
inLayoutSlot tag place = mapException slotted
  where
    slotted :: SomeException -> SomeException
    slotted err = case blame err of
        Just blamed@Blamed{blamedBy = by@Blame{blameSubject = LayoutSubject _, blameSlot = Nothing}} ->
            toException blamed{blamedBy = by{blameSlot = Just (LayoutSlot tag place)}}
        _ -> err

{- | The exception, blamed on the code unless it is blamed already, or
asynchronous and not the step budget's.
-}
blamedOn :: Blame -> SomeException -> SomeException
blamedOn by err
    | Just (_ :: Blamed) <- fromException err = err
    | Just (_ :: StepTimeout) <- fromException err = blamed
    | Just (_ :: SomeAsyncException) <- fromException err = err
    | otherwise = blamed
  where
    blamed = toException Blamed{blamedBy = by, blamedCause = err}

-- | The structure, with each element forced to its head once the structure is.
forcedEach :: (Foldable t) => t a -> t a
forcedEach elements = foldr seq () elements `seq` elements

{- | A synchronous exception that config code threw, with the code it
blames. It shows as the exception it holds.
-}
type Blamed :: Type
data Blamed = Blamed
    { blamedBy :: !Blame
    -- ^ The innermost config code that was running.
    , blamedCause :: !SomeException
    -- ^ What it threw.
    }
    deriving stock (Show)

-- | Shown as what the code threw.
instance Exception Blamed where
    displayException = displayException . blamedCause

-- | The blame of a caught exception, if config code threw it.
blame :: SomeException -> Maybe Blamed
blame = fromException

{- | The step budget's exception: the step guard's timer throws it to a
step that runs past its budget (@WMonad.Runtime.StepTimer@). It is
asynchronous, as a timeout is, yet 'call' blames it on the config code it
stops, as a throw. Each step's is its own, told apart by the step's
number: a value whose forcing one stopped inside 'call' keeps it, blamed,
and throws it again each time it is forced, in a later step too.
-}
type StepTimeout :: Type
newtype StepTimeout = StepTimeout Word64
    deriving stock (Eq)

{- | What a later step that forces a value it stopped shows as that
step's error.
-}
instance Show StepTimeout where
    show _ = "an earlier step ran past its time budget while it computed this value"

-- | Asynchronous, as a timeout is.
instance Exception StepTimeout where
    toException = asyncExceptionToException
    fromException = asyncExceptionFromException

{- | The step budget's exception in a caught exception, as it came or
blamed on config code, with its blame.
-}
timedOut :: SomeException -> Maybe (StepTimeout, Maybe Blame)
timedOut err
    | Just stopped <- fromException err = Just (stopped, Nothing)
    | Just Blamed{blamedBy, blamedCause} <- blame err
    , Just stopped <- fromException blamedCause =
        Just (stopped, Just blamedBy)
    | otherwise = Nothing
