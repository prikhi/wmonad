{- | Sketch A for issue #43: a window has a non-empty list of tags, and each
tag keeps its own window order (ADR 0010). A throwaway spike.

All of a window's tags share one home output. Toggling a tag of another
output pulls the window there and records the tags and places it left.
-}
module WMonad.Core.Sketch.PerTagOrder (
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
import Data.List (nub)
import Data.List.NonEmpty (NonEmpty ((:|)))
import Data.List.NonEmpty qualified as NonEmpty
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

-- | The tags and places a pulled window left, primary tag first.
type Borrow :: Type
newtype Borrow = Borrow (NonEmpty (TagId, Int))
    deriving stock (Eq, Show)

-- | What the model keeps for one window.
type Window :: Type
data Window = Window
    { windowTags :: !(NonEmpty TagId)
    -- ^ The window's tags, primary first.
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
    -- ^ The tags each output shows, the one viewed first at the head.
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
    | otherwise =
        m
            { windows = Map.insert w (Window (t :| []) Nothing) (windows m)
            , orders = Map.adjust (insertMaster w) t (orders m)
            }

-- | Remove a window from every tag it is on.
close :: WindowId -> Model -> Model
close w m = case Map.lookup w (windows m) of
    Nothing -> m
    Just win -> (leave w (windowTags win) m){windows = Map.delete w (windows m)}

{- | Toggle a tag on a window. A tag of the window's own output is added
or removed, but the last tag stays. A tag of another output pulls the
window. Toggling a pulled window's only tag, or a tag on its home output,
sends it back.
-}
toggleTag :: TagId -> WindowId -> Model -> Model
toggleTag t w m = case Map.lookup w (windows m) of
    Nothing -> m
    Just _ | not (Map.member t (orders m)) -> m
    Just win@(Window tags borrow)
        | t `elem` tags -> case (NonEmpty.nonEmpty (NonEmpty.filter (/= t) tags), borrow) of
            (Just rest, _) -> setWindow w win{windowTags = rest} (leave w (t :| []) m)
            (Nothing, Just b) -> goHome w tags b m
            (Nothing, Nothing) -> m
        | tagOutput t == outputOf tags ->
            setWindow w win{windowTags = tags <> (t :| [])} (enter w t m)
        | otherwise -> case borrow of
            Just b@(Borrow home)
                | tagOutput t == outputOf (fmap fst home) ->
                    let back = goHome w tags b m
                     in if t `elem` fmap fst home then back else toggleTag t w back
            _ ->
                let b = fromMaybe (Borrow (fmap (place m w) tags)) borrow
                 in setWindow w (Window (t :| []) (Just b)) (enter w t (leave w tags m))

-- | Move a tag's focused window to its master place.
swapMaster :: TagId -> Model -> Model
swapMaster t m = m{orders = Map.adjust focusToMaster t (orders m)}

-- | Replace the outputs, after an unplug or a replug.
setOutputs :: Outputs -> Model -> Model
setOutputs os m = m{outputs = os}

{- | The windows each connected output shows, in order. A window on two
viewed tags appears once, in the tag viewed first.
-}
render :: Model -> Map OutputId [WindowId]
render m =
    Map.fromList
        [ (o, nub (concatMap (\t -> maybe [] orderList (Map.lookup t (orders m))) shown))
        | o <- Set.toList (connected (outputs m))
        , let shown = Map.findWithDefault [] o (views m)
        ]

-- | The broken invariants, or none.
validModel :: Model -> [String]
validModel m =
    validOutputs (outputs m)
        <> ["a tag lists a window twice" | not (all orderUnique (Map.elems (orders m)))]
        <> ["a window lists a tag twice" | any (\win -> let ts = NonEmpty.toList (windowTags win) in nub ts /= ts) wins]
        <> ["a window's tag does not exist" | not (all (all (`Map.member` orders m) . windowTags) wins)]
        <> [ "a window is not in the order of one of its tags"
           | not (and [maybe False (orderElem w) (Map.lookup t (orders m)) | (w, win) <- Map.toList (windows m), t <- NonEmpty.toList (windowTags win)])
           ]
        <> [ "a tag's order holds a window that does not list the tag"
           | not (and [maybe False (elem t . windowTags) (Map.lookup w (windows m)) | (t, o) <- Map.toList (orders m), w <- orderList o])
           ]
        <> ["a window's tags are on two outputs" | not (all (oneOutput . windowTags) wins)]
        <> ["a borrow's tag does not exist" | not (all (all (`Map.member` orders m) . homeTags) borrows)]
        <> ["a borrow's tags are on two outputs" | not (all (oneOutput . homeTags) borrows)]
        <> [ "a pulled window is on its home output"
           | or [outputOf (windowTags win) == outputOf (homeTags b) | win <- wins, Just b <- [windowBorrow win]]
           ]
        <> ["an output shows a tag another output hosts" | not (and [hostOf (outputs m) (tagOutput t) == Just o | (o, ts) <- Map.toList (views m), o `Set.member` connected (outputs m), t <- ts])]
        <> ["an output shows a tag that does not exist" | not (all (all (`Map.member` orders m)) (Map.elems (views m)))]
  where
    wins = Map.elems (windows m)
    borrows = mapMaybe windowBorrow wins
    homeTags (Borrow home) = fmap fst home
    oneOutput ts = length (NonEmpty.nub (fmap tagOutput ts)) == 1

outputOf :: NonEmpty TagId -> OutputId
outputOf (t :| _) = tagOutput t

setWindow :: WindowId -> Window -> Model -> Model
setWindow w win m = m{windows = Map.insert w win (windows m)}

enter :: WindowId -> TagId -> Model -> Model
enter w t m = m{orders = Map.adjust (insertMaster w) t (orders m)}

leave :: WindowId -> NonEmpty TagId -> Model -> Model
leave w ts m = m{orders = foldr (Map.adjust (orderRemove w)) (orders m) ts}

place :: Model -> WindowId -> TagId -> (TagId, Int)
place m w t = (t, fromMaybe 0 (Map.lookup t (orders m) >>= orderIndex w))

goHome :: WindowId -> NonEmpty TagId -> Borrow -> Model -> Model
goHome w current (Borrow home) m =
    let left = leave w current m
        back = foldr (\(t, i) -> Map.adjust (insertAt i w) t) (orders left) home
     in setWindow w (Window (fmap fst home) Nothing) left{orders = back}
