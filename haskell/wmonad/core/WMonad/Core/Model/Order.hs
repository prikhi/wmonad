{- | The order of the windows on one tag: a list with one focused element.

Each tag keeps its own order (ADR 0010). An order never holds an element
twice, because every function here keeps it that way.
-}
module WMonad.Core.Model.Order (
    Order,
    emptyOrder,
    orderList,
    orderFocus,
    orderMember,
    insertMaster,
    focusElement,
    orderRemove,
) where

import Data.Kind (Type)

-- | The elements of one tag, master first, with one of them focused.
type Order :: Type -> Type

type role Order representational
data Order a
    = -- | No element.
      EmptyOrder
    | -- | The elements before the focus, nearest first, the focus, and the rest.
      Order ![a] !a ![a]
    deriving stock (Eq, Show)

-- | The order with no element.
emptyOrder :: Order a
emptyOrder = EmptyOrder

-- | The elements, master first.
orderList :: Order a -> [a]
orderList EmptyOrder = []
orderList (Order before focus after) = reverse before <> (focus : after)

-- | The focused element.
orderFocus :: Order a -> Maybe a
orderFocus EmptyOrder = Nothing
orderFocus (Order _ focus _) = Just focus

-- | Whether the order holds the element.
orderMember :: (Eq a) => a -> Order a -> Bool
orderMember x = elem x . orderList

{- | Put an element in the master place and focus it. An element the order
holds already moves there.
-}
insertMaster :: (Eq a) => a -> Order a -> Order a
insertMaster x order = Order [] x (filter (/= x) (orderList order))

-- | Give the focus to an element the order holds. Any other element changes nothing.
focusElement :: (Eq a) => a -> Order a -> Order a
focusElement x order = case break (== x) (orderList order) of
    (before, focus : after) -> Order (reverse before) focus after
    (_, []) -> order

{- | Take an element out. If it had the focus, the element after it gets
the focus, or the one before it when it was the last.
-}
orderRemove :: (Eq a) => a -> Order a -> Order a
orderRemove _ EmptyOrder = EmptyOrder
orderRemove x (Order before focus after)
    | x /= focus = Order (filter (/= x) before) focus (filter (/= x) after)
    | otherwise = case (after, before) of
        (next : rest, _) -> Order before next rest
        ([], previous : rest) -> Order rest previous []
        ([], []) -> EmptyOrder
