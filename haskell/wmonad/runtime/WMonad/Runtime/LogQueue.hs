{- | The WM's queue of log records and how they leave it
(@docs\/agents\/logging.md@, "Both languages"; @docs\/architecture.md@
4.7). The queue keeps the newest 'queueLimit' records and counts the
ones it drops. After each cycle's answer, its records go out in batches
of at most 'batchCap' bytes, and at most 'cycleCap' bytes in all; what
does not fit waits for the next cycle. A record that no batch could hold
is cut to fit ("WMonad.Runtime.Log"), and dropped and counted only when
it cannot fit even cut.

Nothing here does IO: "WMonad.Runtime.Manage" forces and encodes each
record and asks 'place' where it goes.
-}
module WMonad.Runtime.LogQueue (
    -- * The queue
    LogQueue,
    emptyQueue,
    queueLimit,
    enqueue,
    pop,
    pushFront,
    countDropped,
    takeDropped,
    queued,

    -- * Batches
    batchCap,
    cycleCap,
    recordBudget,
    Packing (..),
    startPacking,
    Placement (..),
    place,
    closeBatch,
) where

import Data.Foldable (toList)
import Data.Kind (Type)
import Data.Sequence (Seq, ViewL ((:<)), (<|), (|>))
import Data.Sequence qualified as Seq
import Data.Word (Word64)

-- | The most records the queue holds.
queueLimit :: Int
queueLimit = 4096

-- | The most bytes one @LogBatch@ message holds.
batchCap :: Int
batchCap = 16 * 1024

-- | The most bytes of batches one cycle sends.
cycleCap :: Int
cycleCap = 64 * 1024

{- | The most bytes of records one batch holds: its cap, less the room the
batch's own keys, its list's head, its drop count and its generation take.
-}
recordBudget :: Int
recordBudget = batchCap - 32

-- | Records waiting to be sent, oldest first, and how many were dropped.
type LogQueue :: Type -> Type

type role LogQueue representational
data LogQueue a = LogQueue !(Seq a) !Word64

-- | A queue with nothing in it.
emptyQueue :: LogQueue a
emptyQueue = LogQueue Seq.empty 0

{- | Add records, oldest first, keeping the newest 'queueLimit'. Each record
pushed out is counted as dropped, those that 'pushFront' put past the
limit too. The records are not evaluated.
-}
enqueue :: [a] -> LogQueue a -> LogQueue a
enqueue new (LogQueue items dropped) =
    let added = foldl (|>) items new
        excess = max 0 (Seq.length added - queueLimit)
     in LogQueue (Seq.drop excess added) (dropped + fromIntegral excess)

-- | The oldest record and the queue without it, if there is one.
pop :: LogQueue a -> Maybe (a, LogQueue a)
pop (LogQueue items dropped) = case Seq.viewl items of
    item :< rest -> Just (item, LogQueue rest dropped)
    Seq.EmptyL -> Nothing

{- | Put records back in front, oldest first, as those a cycle could not
send. The queue may then hold more than 'queueLimit' until the next
'enqueue', which counts the excess as dropped.
-}
pushFront :: [a] -> LogQueue a -> LogQueue a
pushFront items (LogQueue rest dropped) = LogQueue (foldr (<|) rest items) dropped

-- | Count records dropped elsewhere, such as one no batch could hold.
countDropped :: Word64 -> LogQueue a -> LogQueue a
countDropped n (LogQueue items dropped) = LogQueue items (dropped + n)

-- | Take the count of dropped records, and reset it.
takeDropped :: LogQueue a -> (Word64, LogQueue a)
takeDropped (LogQueue items dropped) = (dropped, LogQueue items 0)

-- | The records waiting, oldest first.
queued :: LogQueue a -> [a]
queued (LogQueue items _) = toList items

-- | How full a cycle's batches are.
type Packing :: Type
data Packing = Packing
    { packingBatch :: !Int
    -- ^ The bytes of records in the batch being filled.
    , packingCycle :: !Int
    -- ^ The bytes of the batches closed so far this cycle, with their room.
    }
    deriving stock (Eq, Show)

-- | A cycle that has sent no batch yet.
startPacking :: Packing
startPacking = Packing 0 0

-- | Where a record of a given size goes.
type Placement :: Type
data Placement
    = -- | Into the batch being filled.
      InBatch Packing
    | -- | Into a new batch, after the one being filled is sent.
      InNextBatch Packing
    | -- | Nowhere this cycle: it waits for the next.
      NextCycle
    | -- | Nowhere as it is: it is bigger than a batch may hold, so it is cut or dropped.
      TooBig
    deriving stock (Eq, Show)

-- | Where a record of @size@ bytes goes, and how full the cycle is then.
place :: Int -> Packing -> Placement
place size (Packing batch closed)
    | size > recordBudget = TooBig
    | batch + size <= recordBudget && closed + batchCap <= cycleCap = InBatch (Packing (batch + size) closed)
    | batch > 0 && closed + 2 * batchCap <= cycleCap = InNextBatch (Packing size (closed + batchCap))
    | otherwise = NextCycle

{- | Close the batch being filled, as when the next record was made under
another filter generation: the packing of an empty new batch, or
'Nothing' when the cycle has no room for one.
-}
closeBatch :: Packing -> Maybe Packing
closeBatch (Packing batch closed)
    | batch == 0 = Just (Packing 0 closed)
    | closed + 2 * batchCap <= cycleCap = Just (Packing 0 (closed + batchCap))
    | otherwise = Nothing
