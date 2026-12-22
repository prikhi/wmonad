{- | Sketch C for issue #43: every fact is stored once. A window holds its
output and, for each of its tags, its rank and its focus stamp there. A
tag's window order and its focus are read from the windows, so they cannot
disagree with them. A throwaway spike.

A pulled window keeps its home place untouched beside the place it is
pulled to, so its return needs no bookkeeping.
-}
module WMonad.Core.Sketch.StoreOnce (
    Model,
    initial,
    open,
    close,
    toggleTag,
    swapMaster,
    adjustOrder,
    setOutputs,
    outputs,
    render,
    validModel,
    orderOf,
    tagIds,
    tagsOf,
    pulled,
) where

import Data.Kind (Type)
import Data.List (nub, sort, sortOn)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust)
import Data.Ord (Down (Down))
import Data.Set (Set)
import Data.Set qualified as Set
import Data.Word (Word64)
import WMonad.Core.Sketch.Common (
    Order,
    OutputId,
    Outputs (connected),
    TagId (TagId, tagName, tagOutput),
    TagName,
    WindowId,
    focusToMaster,
    orderFocus,
    orderFrom,
    orderList,
    orderRemove,
    validOutputs,
 )

-- | A window's spot on one tag.
type Spot :: Type
data Spot = Spot
    { spotRank :: !Integer
    -- ^ Lower ranks come first. The window id breaks a tie.
    , spotFocus :: !Word64
    -- ^ When the window last got the tag's focus. The highest has it.
    }
    deriving stock (Eq, Show)

{- | A window's spots on the tags of one output: never empty. In real code
this is its own small module, as the order type is today.
-}
type Spots :: Type
newtype Spots = Spots (Map TagName Spot)
    deriving stock (Eq, Show)

oneSpot :: TagName -> Spot -> Spots
oneSpot n s = Spots (Map.singleton n s)

spotsMap :: Spots -> Map TagName Spot
spotsMap (Spots ss) = ss

insertSpot :: TagName -> Spot -> Spots -> Spots
insertSpot n s (Spots ss) = Spots (Map.insert n s ss)

-- | Nothing if it was the last spot.
deleteSpot :: TagName -> Spots -> Maybe Spots
deleteSpot n (Spots ss) = let rest = Map.delete n ss in if Map.null rest then Nothing else Just (Spots rest)

adjustSpot :: (Spot -> Spot) -> TagName -> Spots -> Spots
adjustSpot f n (Spots ss) = Spots (Map.adjust f n ss)

-- | An output and a window's spots on its tags.
type Place :: Type
data Place = Place
    { placeOutput :: !OutputId
    , placeSpots :: !Spots
    }
    deriving stock (Eq, Show)

-- | What the model keeps for one window.
type Window :: Type
data Window = Window
    { windowHome :: !Place
    -- ^ Where the window lives.
    , windowAway :: !(Maybe Place)
    -- ^ Where it is now, if it was pulled to another output.
    }
    deriving stock (Eq, Show)

-- | The model.
type Model :: Type
data Model = Model
    { windows :: !(Map WindowId Window)
    -- ^ Every window.
    , spec :: !(Set TagId)
    -- ^ The tags that exist with no window on them.
    , views :: !(Map OutputId [TagName])
    -- ^ The names of its own tags each output shows, the one viewed first at the head.
    , clock :: !Word64
    -- ^ The last focus stamp given out.
    , outputs :: !Outputs
    -- ^ The outputs.
    }
    deriving stock (Eq, Show)

-- | A model with these tags, each output showing these tags, and no windows.
initial :: [TagId] -> Map OutputId [TagId] -> Outputs -> Model
initial tags shown os =
    Model
        { windows = Map.empty
        , spec = Set.fromList tags
        , views = Map.mapWithKey (\o ts -> nub [tagName t | t <- ts, tagOutput t == o]) shown
        , clock = 0
        , outputs = os
        }

-- | Add a window to a tag, as the master. Nothing happens if the window exists.
open :: WindowId -> TagId -> Model -> Model
open w t m
    | Map.member w (windows m) = m
    | otherwise =
        let (s, m') = masterSpot t m
         in setWindow w (Window (Place (tagOutput t) (oneSpot (tagName t) s)) Nothing) m'

-- | Remove a window. On each of its tags the focus goes to the next window.
close :: WindowId -> Model -> Model
close w m =
    let passed = foldr (passFocus w) m (Map.findWithDefault [] w (tagsOf m))
     in passed{windows = Map.delete w (windows passed)}

{- | Toggle a tag on a window. A tag of the window's own output is added
or removed, but the last tag stays. A tag of another output pulls the
window. Toggling a pulled window's only tag, or a tag on its home output,
sends it back.
-}
toggleTag :: TagId -> WindowId -> Model -> Model
toggleTag t w m = case Map.lookup w (windows m) of
    Nothing -> m
    Just win
        | tagOutput t == placeOutput here -> case Map.lookup (tagName t) (spotsMap (placeSpots here)) of
            Just _ -> case (deleteSpot (tagName t) (placeSpots here), windowAway win) of
                (Just rest, _) -> setWindow w (setCurrent here{placeSpots = rest} win) (passFocus w t m)
                (Nothing, Just _) -> home
                (Nothing, Nothing) -> m
            Nothing ->
                let (s, m') = masterSpot t m
                 in setWindow w (setCurrent here{placeSpots = insertSpot (tagName t) s (placeSpots here)} win) m'
        | isJust (windowAway win) && tagOutput t == placeOutput (windowHome win) ->
            if Map.member (tagName t) (spotsMap (placeSpots (windowHome win))) then home else toggleTag t w home
        | otherwise ->
            let (s, m') = masterSpot t (leaveAll m)
             in setWindow w win{windowAway = Just (Place (tagOutput t) (oneSpot (tagName t) s))} m'
      where
        here = current win
        home = setWindow w win{windowAway = Nothing} (leaveAll m)
        leaveAll model = foldr (passFocus w) model (Map.findWithDefault [] w (tagsOf model))

-- | Move a tag's focused window to its master place.
swapMaster :: TagId -> Model -> Model
swapMaster t = adjustOrder t focusToMaster

{- | Before a window leaves a tag: if it has the tag's focus, the window
after it gets the focus, as 'orderRemove' picks it. Without this the focus
would go to the window that had it before.
-}
passFocus :: WindowId -> TagId -> Model -> Model
passFocus w t m = case orderFocus (orderRemove w (orderOf t m)) of
    Just next | orderFocus (orderOf t m) == Just w -> stamp next t m
    _ -> m

stamp :: WindowId -> TagId -> Model -> Model
stamp w t m = onSpot t w (\s -> s{spotFocus = clock m + 1}) m{clock = clock m + 1}

onSpot :: TagId -> WindowId -> (Spot -> Spot) -> Model -> Model
onSpot t w g m = m{windows = Map.adjust retag w (windows m)}
  where
    retag win
        | placeOutput (current win) == tagOutput t =
            setCurrent (current win){placeSpots = adjustSpot g (tagName t) (placeSpots (current win))} win
        | otherwise = win

{- | Change a tag's order and focus with a function on orders. The tag's
windows trade their ranks among themselves, so a window that is pulled
away keeps its place among them. Windows the function adds are ignored.
-}
adjustOrder :: TagId -> (Order -> Order) -> Model -> Model
adjustOrder t f m =
    let before = orderOf t m
        after = f before
        ranks = sort [spotRank s | (_, s) <- members t m]
        ranked = foldr (\(i, w) -> onSpot t w (\s -> s{spotRank = i})) m (zip ranks (filter (`elem` orderList before) (orderList after)))
     in case orderFocus after of
            Just w | orderFocus before /= Just w -> stamp w t ranked
            _ -> ranked

-- | Replace the outputs, after an unplug or a replug.
setOutputs :: Outputs -> Model -> Model
setOutputs os m = m{outputs = os}

{- | The windows each connected output shows, in order. A window on two
viewed tags appears once, in the tag viewed first.
-}
render :: Model -> Map OutputId [WindowId]
render m =
    Map.fromList
        [ (o, nub (concatMap (\n -> orderList (orderOf (TagId o n) m)) (Map.findWithDefault [] o (views m))))
        | o <- Set.toList (connected (outputs m))
        ]

-- | The broken invariants, or none.
validModel :: Model -> [String]
validModel m =
    validOutputs (outputs m)
        <> [ "a pulled window is on its home output"
           | or [placeOutput away == placeOutput (windowHome win) | win <- Map.elems (windows m), Just away <- [windowAway win]]
           ]

-- | A tag's windows, master first, and its focus.
orderOf :: TagId -> Model -> Order
orderOf t m = orderFrom (map fst (sortOn (\(w, s) -> (spotRank s, w)) ms)) focus
  where
    ms = members t m
    focus = case sortOn (\(w, s) -> (Down (spotFocus s), spotRank s, w)) ms of
        [] -> Nothing
        (w, _) : _ -> Just w

members :: TagId -> Model -> [(WindowId, Spot)]
members t m = [(w, s) | (w, win) <- Map.toList (windows m), Just s <- [spotOn t (current win)]]

-- | Every tag: the ones the spec names and the ones a window is on.
tagIds :: Model -> Set TagId
tagIds m = spec m <> Set.fromList (concat (Map.elems (tagsOf m)))

-- | Each window's tags.
tagsOf :: Model -> Map WindowId [TagId]
tagsOf m = fmap (\win -> let p = current win in map (TagId (placeOutput p)) (Map.keys (spotsMap (placeSpots p)))) (windows m)

-- | The windows that are pulled away from their home output.
pulled :: Model -> [WindowId]
pulled m = [w | (w, win) <- Map.toList (windows m), isJust (windowAway win)]

current :: Window -> Place
current win = fromMaybe (windowHome win) (windowAway win)

setCurrent :: Place -> Window -> Window
setCurrent p win = case windowAway win of
    Nothing -> win{windowHome = p}
    Just _ -> win{windowAway = Just p}

setWindow :: WindowId -> Window -> Model -> Model
setWindow w win m = m{windows = Map.insert w win (windows m)}

spotOn :: TagId -> Place -> Maybe Spot
spotOn t p
    | placeOutput p == tagOutput t = Map.lookup (tagName t) (spotsMap (placeSpots p))
    | otherwise = Nothing

-- | A spot before every window that has a home or a pulled place on the tag, with the focus.
masterSpot :: TagId -> Model -> (Spot, Model)
masterSpot t m = (Spot (minimum (0 : ranks) - 1) (clock m + 1), m{clock = clock m + 1})
  where
    ranks = [spotRank s | win <- Map.elems (windows m), p <- windowHome win : foldMap pure (windowAway win), Just s <- [spotOn t p]]
