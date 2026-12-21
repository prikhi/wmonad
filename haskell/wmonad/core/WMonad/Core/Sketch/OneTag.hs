{- | Sketch B for issue #43: a window has exactly one tag, plus a record of
where it was pulled from. A throwaway spike.

Toggling any other tag moves the window there and records the tag and
place it left. Toggling again sends it back. A window is never on two
tags at once.
-}
module WMonad.Core.Sketch.OneTag (
    Model (..),
    Window (..),
    Borrow (..),
    initial,
    open,
    close,
    toggleTag,
    swapMaster,
    setOutputs,
    render,
    validModel,
) where

import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, mapMaybe)
import Data.Set qualified as Set
import WMonad.Core.Sketch.Common (
    Order,
    OutputId,
    Outputs (connected),
    TagId (tagOutput),
    WindowId,
    emptyOrder,
    focusToMaster,
    hostOf,
    insertAt,
    insertMaster,
    orderElem,
    orderIndex,
    orderList,
    orderRemove,
    orderUnique,
    validOutputs,
 )

-- | The tag and place a pulled window left.
type Borrow :: Type
data Borrow = Borrow !TagId !Int
    deriving stock (Eq, Show)

-- | What the model keeps for one window.
type Window :: Type
data Window = Window
    { windowTag :: !TagId
    -- ^ The window's tag.
    , windowBorrow :: !(Maybe Borrow)
    -- ^ Where the window goes back to, if it was pulled.
    }
    deriving stock (Eq, Show)

-- | The model.
type Model :: Type
data Model = Model
    { windows :: !(Map WindowId Window)
    -- ^ Every window.
    , orders :: !(Map TagId Order)
    -- ^ Every tag, with its window order.
    , views :: !(Map OutputId [TagId])
    -- ^ The tags each output shows.
    , outputs :: !Outputs
    -- ^ The outputs.
    }
    deriving stock (Eq, Show)

-- | A model with these tags, each output showing these tags, and no windows.
initial :: [TagId] -> Map OutputId [TagId] -> Outputs -> Model
initial tags shown os =
    Model{windows = Map.empty, orders = Map.fromList [(t, emptyOrder) | t <- tags], views = shown, outputs = os}

-- | Add a window to a tag, as the master. Nothing happens if either is unknown or the window exists.
open :: WindowId -> TagId -> Model -> Model
open w t m
    | Map.member w (windows m) || not (Map.member t (orders m)) = m
    | otherwise = move w (Window t Nothing) m

-- | Remove a window.
close :: WindowId -> Model -> Model
close w m = case Map.lookup w (windows m) of
    Nothing -> m
    Just win -> (leave w (windowTag win) m){windows = Map.delete w (windows m)}

{- | Toggle a tag on a window. Any tag but the window's own pulls the
window there. Toggling a pulled window's tag, or its home tag, sends it
back.
-}
toggleTag :: TagId -> WindowId -> Model -> Model
toggleTag t w m = case Map.lookup w (windows m) of
    Nothing -> m
    Just _ | not (Map.member t (orders m)) -> m
    Just (Window tag borrow) -> case borrow of
        Just (Borrow home i)
            | t == tag || t == home ->
                let left = leave w tag m
                 in left{windows = Map.insert w (Window home Nothing) (windows left), orders = Map.adjust (insertAt i w) home (orders left)}
        Nothing | t == tag -> m
        _ ->
            let b = fromMaybe (Borrow tag (fromMaybe 0 (Map.lookup tag (orders m) >>= orderIndex w))) borrow
             in move w (Window t (Just b)) (leave w tag m)

-- | Move a tag's focused window to its master place.
swapMaster :: TagId -> Model -> Model
swapMaster t m = m{orders = Map.adjust focusToMaster t (orders m)}

-- | Replace the outputs, after an unplug or a replug.
setOutputs :: Outputs -> Model -> Model
setOutputs os m = m{outputs = os}

-- | The windows each connected output shows, in order.
render :: Model -> Map OutputId [WindowId]
render m =
    Map.fromList
        [ (o, concatMap (\t -> maybe [] orderList (Map.lookup t (orders m))) (Map.findWithDefault [] o (views m)))
        | o <- Set.toList (connected (outputs m))
        ]

-- | The broken invariants, or none.
validModel :: Model -> [String]
validModel m =
    validOutputs (outputs m)
        <> ["a tag lists a window twice" | not (all orderUnique (Map.elems (orders m)))]
        <> [ "a window is not in its tag's order"
           | not (and [maybe False (orderElem w) (Map.lookup (windowTag win) (orders m)) | (w, win) <- Map.toList (windows m)])
           ]
        <> [ "a tag's order holds a window of another tag"
           | not (and [fmap windowTag (Map.lookup w (windows m)) == Just t | (t, o) <- Map.toList (orders m), w <- orderList o])
           ]
        <> ["a borrow's tag does not exist" | not (all (\(Borrow home _) -> Map.member home (orders m)) borrows)]
        <> ["a pulled window is on its home tag" | or [windowTag win == home | win <- wins, Just (Borrow home _) <- [windowBorrow win]]]
        <> ["an output shows a tag another output hosts" | not (and [hostOf (outputs m) (tagOutput t) == Just o | (o, ts) <- Map.toList (views m), o `Set.member` connected (outputs m), t <- ts])]
        <> ["an output shows a tag that does not exist" | not (all (all (`Map.member` orders m)) (Map.elems (views m)))]
  where
    wins = Map.elems (windows m)
    borrows = mapMaybe windowBorrow wins

move :: WindowId -> Window -> Model -> Model
move w win m =
    m{windows = Map.insert w win (windows m), orders = Map.adjust (insertMaster w) (windowTag win) (orders m)}

leave :: WindowId -> TagId -> Model -> Model
leave w t m = m{orders = Map.adjust (orderRemove w) t (orders m)}
