{-# OPTIONS_GHC -fno-omit-yields #-}

{- | Loops that never end, for the step guard's time budget. This module
is built as the front door builds a config, with @-fno-omit-yields@, so
a timeout can stop a loop of it even where the loop does not allocate.
-}
module WMonad.Test.Spin (
    spinAllocating,
    spinStrict,
) where

{- | A loop that never ends and allocates a new 'Integer' at each turn.
The 'Bool' only keeps the call inside the function that makes it.
-}
spinAllocating :: Bool -> Bool
spinAllocating = go . toInteger . fromEnum
  where
    go :: Integer -> Bool
    go n = n < 0 || go (n + 1)
{-# NOINLINE spinAllocating #-}

{- | A loop that never ends and never allocates: a strict count that
would take centuries to wrap. The 'Bool' only keeps the call inside the
function that makes it.
-}
spinStrict :: Bool -> Bool
spinStrict = go . fromEnum
  where
    go :: Int -> Bool
    go n = n < 0 || go (n + 1)
{-# NOINLINE spinStrict #-}
