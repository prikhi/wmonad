{- | What both tag-model sketches share: ids, a tag's window order, and
the outputs with their guests. A throwaway spike for issue #43.

A tag's identity is its home output plus its name. An output that is not
connected keeps its tags: they are guests on a host output until their
home returns. So an unplug changes only the 'Outputs' value.
-}
module WMonad.Core.Sketch.Common (
    -- * Ids
    WindowId (..),
    OutputId (..),
    TagName (..),
    TagId (..),

    -- * A tag's window order
    Order,
    emptyOrder,
    orderList,
    orderFocus,
    orderFrom,
    orderElem,
    orderIndex,
    insertMaster,
    insertAt,
    orderRemove,
    focusToMaster,
    focusNext,
    orderUnique,

    -- * Outputs
    Outputs (..),
    hostOf,
    unplug,
    replug,
    validOutputs,
) where

import Data.Kind (Type)
import Data.List (elemIndex, nub)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Set (Set)
import Data.Set qualified as Set
import Data.Word (Word64)

-- | A window.
type WindowId :: Type
newtype WindowId = WindowId Word64
    deriving stock (Eq, Ord, Show)

-- | An output's stable identity. It exists whether the output is connected or not.
type OutputId :: Type
newtype OutputId = OutputId String
    deriving stock (Eq, Ord, Show)

-- | A tag's name, such as @www@.
type TagName :: Type
newtype TagName = TagName String
    deriving stock (Eq, Ord, Show)

-- | A tag: its home output and its name.
type TagId :: Type
data TagId = TagId
    { tagOutput :: !OutputId
    -- ^ The output the tag belongs to.
    , tagName :: !TagName
    -- ^ The name, unique on that output.
    }
    deriving stock (Eq, Ord, Show)

-- | The windows of one tag, master first, with one of them focused.
type Order :: Type
data Order
    = EmptyOrder
    | -- | The windows before the focus, nearest first, the focus, and the rest.
      Order ![WindowId] !WindowId ![WindowId]
    deriving stock (Eq, Show)

-- | A tag with no windows.
emptyOrder :: Order
emptyOrder = EmptyOrder

-- | The windows, master first.
orderList :: Order -> [WindowId]
orderList EmptyOrder = []
orderList (Order up f down) = reverse up <> (f : down)

-- | The focused window.
orderFocus :: Order -> Maybe WindowId
orderFocus EmptyOrder = Nothing
orderFocus (Order _ f _) = Just f

-- | Whether the window is in the order.
orderElem :: WindowId -> Order -> Bool
orderElem w = elem w . orderList

-- | The window's place, counted from the master.
orderIndex :: WindowId -> Order -> Maybe Int
orderIndex w = elemIndex w . orderList

-- | Put a window in the master place and focus it.
insertMaster :: WindowId -> Order -> Order
insertMaster w o = Order [] w (orderList o)

-- | Put a window at a place counted from the master. The focus stays.
insertAt :: Int -> WindowId -> Order -> Order
insertAt i w o = case orderFocus o of
    Nothing -> Order [] w []
    Just f -> refocus f (before <> (w : after))
  where
    (before, after) = splitAt i (orderList o)

-- | Take a window out. If it had the focus, the next window gets it.
orderRemove :: WindowId -> Order -> Order
orderRemove w o = case o of
    EmptyOrder -> EmptyOrder
    Order up f down
        | f /= w -> refocus f (filter (/= w) (orderList o))
        | otherwise -> case (down, up) of
            (next : rest, _) -> Order up next rest
            ([], prev : rest) -> Order rest prev []
            ([], []) -> EmptyOrder

-- | Move the focused window to the master place.
focusToMaster :: Order -> Order
focusToMaster EmptyOrder = EmptyOrder
focusToMaster (Order up f down) = Order [] f (reverse up <> down)

-- | Focus the next window, wrapping to the master.
focusNext :: Order -> Order
focusNext o = case o of
    EmptyOrder -> EmptyOrder
    Order up f (next : rest) -> Order (f : up) next rest
    Order up f [] -> case reverse (f : up) of
        first : rest -> Order [] first rest
        [] -> o

-- | Whether no window is listed twice.
orderUnique :: Order -> Bool
orderUnique o = let ws = orderList o in nub ws == ws

-- | An order of these windows, master first, with this focus if it is one of them.
orderFrom :: [WindowId] -> Maybe WindowId -> Order
orderFrom ws focus = case (focus, ws) of
    (Just f, _) -> refocus f ws
    (Nothing, first : rest) -> Order [] first rest
    (Nothing, []) -> EmptyOrder

refocus :: WindowId -> [WindowId] -> Order
refocus f ws = case break (== f) ws of
    (before, _ : after) -> Order (reverse before) f after
    (_, []) -> case ws of
        [] -> EmptyOrder
        first : rest -> Order [] first rest

-- | The outputs the model knows.
type Outputs :: Type
data Outputs = Outputs
    { connected :: !(Set OutputId)
    -- ^ The outputs that are plugged in.
    , focused :: !OutputId
    -- ^ The output with the focus.
    , hosts :: !(Map OutputId OutputId)
    -- ^ For each missing output, the output that shows its tags as guests.
    }
    deriving stock (Eq, Show)

-- | The connected output that shows a tag of this home output.
hostOf :: Outputs -> OutputId -> Maybe OutputId
hostOf os home
    | home `Set.member` connected os = Just home
    | otherwise = Map.lookup home (hosts os)

{- | Lose an output. Its tags become guests on the focused output. Nothing
happens to the last output.
-}
unplug :: OutputId -> Outputs -> Outputs
unplug o os
    | not (o `Set.member` connected os) = os
    | otherwise = case Set.lookupMin left of
        Nothing -> os
        Just other ->
            let focus = if focused os == o then other else focused os
                rehost h = if h == o then focus else h
             in Outputs
                    { connected = left
                    , focused = focus
                    , hosts = Map.insert o focus (Map.map rehost (hosts os))
                    }
  where
    left = Set.delete o (connected os)

-- | Get an output back. Its tags go home.
replug :: OutputId -> Outputs -> Outputs
replug o os = os{connected = Set.insert o (connected os), hosts = Map.delete o (hosts os)}

{- | The invariants of the outputs: the focused output is connected, only a
missing output has a host, and every host is connected.
-}
validOutputs :: Outputs -> [String]
validOutputs os =
    ["the focused output is not connected" | not (focused os `Set.member` connected os)]
        <> ["a connected output has a host" | any (`Set.member` connected os) (Map.keys (hosts os))]
        <> ["a host is not connected" | not (all (`Set.member` connected os) (Map.elems (hosts os)))]
