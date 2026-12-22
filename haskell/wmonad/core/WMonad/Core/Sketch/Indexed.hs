{-# LANGUAGE TypeFamilies #-}

{- | Sketch D for issue #43: sketch C's model, with the windows kept in an
"WMonad.Core.Sketch.IndexedMap". Each fact is still stored
once, and a tag's order and focus are read from an index in place of a scan
of every window. A throwaway spike.
-}
module WMonad.Core.Sketch.Indexed (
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
import Data.List (nub)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (fromMaybe, isJust)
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
import WMonad.Core.Sketch.IndexedMap (Indexed (Group, Sort, entries), IndexedMap)
import WMonad.Core.Sketch.IndexedMap qualified as IndexedMap

-- | A window's spot on one tag.
type Spot :: Type
data Spot = Spot
    { spotRank :: !Integer
    -- ^ Lower ranks come first. The window id breaks a tie.
    , spotFocus :: !Word64
    -- ^ When the window last got the tag's focus. The highest has it.
    }
    deriving stock (Eq, Show)

-- | A window's spots on the tags of one output: never empty.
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

-- | Where the window is now.
current :: Window -> Place
current win = fromMaybe (windowHome win) (windowAway win)

-- | The two indexes over where each window is now.
type Ix :: Type
data Ix
    = -- | A tag's windows by rank.
      ByRank !TagId
    | -- | A tag's windows by focus stamp.
      ByFocus !TagId
    deriving stock (Eq, Ord, Show)

instance Indexed Window where
    type Group Window = Ix
    type Sort Window = Integer
    entries win =
        let p = current win
         in concat
                [ [(ByRank (TagId (placeOutput p) n), spotRank s), (ByFocus (TagId (placeOutput p) n), toInteger (spotFocus s))]
                | (n, s) <- Map.toList (spotsMap (placeSpots p))
                ]

-- | The model.
type Model :: Type
data Model = Model
    { members :: !(IndexedMap WindowId Window)
    -- ^ Every window and where it is.
    , spec :: !(Set TagId)
    -- ^ The tags that exist with no window on them.
    , views :: !(Map OutputId [TagName])
    -- ^ The names of its own tags each output shows, the one viewed first at the head.
    , clock :: !Word64
    -- ^ The last focus stamp given out. A new master's rank is its negation.
    , outputs :: !Outputs
    -- ^ The outputs.
    }
    deriving stock (Eq, Show)

-- | A model with these tags, each output showing these tags, and no windows.
initial :: [TagId] -> Map OutputId [TagId] -> Outputs -> Model
initial tags shown os =
    Model
        { members = IndexedMap.empty
        , spec = Set.fromList tags
        , views = Map.mapWithKey (\o ts -> nub [tagName t | t <- ts, tagOutput t == o]) shown
        , clock = 0
        , outputs = os
        }

-- | Add a window to a tag, as the master. Nothing happens if the window exists.
open :: WindowId -> TagId -> Model -> Model
open w t m
    | isJust (IndexedMap.lookup w (members m)) = m
    | otherwise =
        let (s, m') = masterSpot m
         in put w (Window (Place (tagOutput t) (oneSpot (tagName t) s)) Nothing) m'

-- | Remove a window. On each of its tags the focus goes to the next window.
close :: WindowId -> Model -> Model
close w m =
    let passed = foldr (passFocus w) m (Map.findWithDefault [] w (tagsOf m))
     in passed{members = IndexedMap.delete w (members passed)}

{- | Toggle a tag on a window. A tag of the window's own output is added
or removed, but the last tag stays. A tag of another output pulls the
window. Toggling a pulled window's only tag, or a tag on its home output,
sends it back.
-}
toggleTag :: TagId -> WindowId -> Model -> Model
toggleTag t w m = case IndexedMap.lookup w (members m) of
    Nothing -> m
    Just win
        | tagOutput t == placeOutput here -> case Map.lookup (tagName t) (spotsMap (placeSpots here)) of
            Just _ -> case (deleteSpot (tagName t) (placeSpots here), windowAway win) of
                (Just rest, _) -> put w (setCurrent here{placeSpots = rest} win) (passFocus w t m)
                (Nothing, Just _) -> home
                (Nothing, Nothing) -> m
            Nothing ->
                let (s, m') = masterSpot m
                 in put w (setCurrent here{placeSpots = insertSpot (tagName t) s (placeSpots here)} win) m'
        | isJust (windowAway win) && tagOutput t == placeOutput (windowHome win) ->
            if Map.member (tagName t) (spotsMap (placeSpots (windowHome win))) then home else toggleTag t w home
        | otherwise ->
            let (s, m') = masterSpot (leaveAll m)
             in put w win{windowAway = Just (Place (tagOutput t) (oneSpot (tagName t) s))} m'
      where
        here = current win
        home = put w win{windowAway = Nothing} (leaveAll m)
        leaveAll model = foldr (passFocus w) model (Map.findWithDefault [] w (tagsOf model))

-- | Move a tag's focused window to its master place.
swapMaster :: TagId -> Model -> Model
swapMaster t = adjustOrder t focusToMaster

{- | Before a window leaves a tag: if it has the tag's focus, the window
after it gets the focus, as 'orderRemove' picks it.
-}
passFocus :: WindowId -> TagId -> Model -> Model
passFocus w t m
    | focusOn t m /= Just w = m
    | otherwise = maybe m (\next -> stamp next t m) (orderFocus (orderRemove w (orderOf t m)))

stamp :: WindowId -> TagId -> Model -> Model
stamp w t m = onSpot t w (\s -> s{spotFocus = clock m + 1}) m{clock = clock m + 1}

onSpot :: TagId -> WindowId -> (Spot -> Spot) -> Model -> Model
onSpot t w g m = case IndexedMap.lookup w (members m) of
    Just win
        | placeOutput (current win) == tagOutput t ->
            put w (setCurrent (current win){placeSpots = adjustSpot g (tagName t) (placeSpots (current win))} win) m
    _ -> m

{- | Change a tag's order and focus with a function on orders. The tag's
windows trade their ranks among themselves, so a window that is pulled
away keeps its place among them. Windows the function adds are ignored.
-}
adjustOrder :: TagId -> (Order -> Order) -> Model -> Model
adjustOrder t f m =
    let before = orderOf t m
        after = f before
        ranked = IndexedMap.group (ByRank t) (members m)
        old = Map.fromList [(w, r) | (r, w) <- ranked]
        moved = [(r, w) | (r, w) <- zip (map fst ranked) (filter (`Map.member` old) (orderList after)), Map.lookup w old /= Just r]
        reranked = foldr (\(r, w) -> onSpot t w (\s -> s{spotRank = r})) m moved
     in case orderFocus after of
            Just w | orderFocus before /= Just w -> stamp w t reranked
            _ -> reranked

-- | Replace the outputs, after an unplug or a replug.
setOutputs :: Outputs -> Model -> Model
setOutputs os m = m{outputs = os}

{- | The windows each connected output shows, in order. A window on two
viewed tags appears once, in the tag viewed first.
-}
render :: Model -> Map OutputId [WindowId]
render m =
    Map.fromList
        [ (o, nub (concatMap (\n -> map snd (IndexedMap.group (ByRank (TagId o n)) (members m))) (Map.findWithDefault [] o (views m))))
        | o <- Set.toList (connected (outputs m))
        ]

-- | The broken invariants, or none.
validModel :: Model -> [String]
validModel m =
    validOutputs (outputs m)
        <> [ "a pulled window is on its home output"
           | or [placeOutput away == placeOutput (windowHome win) | win <- Map.elems (IndexedMap.toMap (members m)), Just away <- [windowAway win]]
           ]
        <> ["an index disagrees with the windows" | IndexedMap.fromMap (IndexedMap.toMap (members m)) /= members m]

-- | A tag's windows, master first, and its focus.
orderOf :: TagId -> Model -> Order
orderOf t m = orderFrom (map snd (IndexedMap.group (ByRank t) (members m))) (focusOn t m)

focusOn :: TagId -> Model -> Maybe WindowId
focusOn t m = snd <$> IndexedMap.groupMax (ByFocus t) (members m)

-- | Every tag: the ones the spec names and the ones a window is on.
tagIds :: Model -> Set TagId
tagIds m = spec m <> Set.fromList [t | ByRank t <- Set.toList (IndexedMap.groups (members m))]

-- | Each window's tags.
tagsOf :: Model -> Map WindowId [TagId]
tagsOf m = fmap (\win -> let p = current win in map (TagId (placeOutput p)) (Map.keys (spotsMap (placeSpots p)))) (IndexedMap.toMap (members m))

-- | The windows that are pulled away from their home output.
pulled :: Model -> [WindowId]
pulled m = [w | (w, win) <- Map.toList (IndexedMap.toMap (members m)), isJust (windowAway win)]

setCurrent :: Place -> Window -> Window
setCurrent p win = case windowAway win of
    Nothing -> win{windowHome = p}
    Just _ -> win{windowAway = Just p}

put :: WindowId -> Window -> Model -> Model
put w win m = m{members = IndexedMap.insert w win (members m)}

-- | A spot before every window on every tag, with the focus.
masterSpot :: Model -> (Spot, Model)
masterSpot m = (Spot (negate (toInteger (clock m + 1))) (clock m + 1), m{clock = clock m + 1})
