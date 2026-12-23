{- | Seeded randomness for the window manager.

The WM never reads a random source. Randomness comes from SplitMix64
generators that grow from the compositor's seed, so a replay of the same
events with the same seed makes the same choices.
-}
module WMonad.Core.Random (
    Seed (..),
    Stream (..),
    Gen,
    streamGen,
    nextWord64,
    take64,
) where

import Data.Kind (Type)
import Data.Word (Word64)
import System.Random.SplitMix qualified as SM

-- | The seed the compositor sends in @SessionStart@, after the hello.
type Seed :: Type
newtype Seed = Seed Word64
    deriving stock (Eq, Show)

{- | A named stream of random numbers. Each user of randomness takes its own
stream, so a new user does not change the numbers another one sees.
-}
type Stream :: Type
data Stream
    = -- | Randomness for layouts.
      LayoutStream
    | -- | Randomness for config code.
      UserStream
    deriving stock (Eq, Show, Enum, Bounded)

-- | A SplitMix64 generator.
type Gen :: Type
newtype Gen = Gen SM.SMGen
    deriving stock (Show)

{- | The generator for a stream. The streams are the successive splits of the
seed's generator, in the order of 'Stream'.
-}
streamGen :: Seed -> Stream -> Gen
streamGen (Seed seed) stream = Gen (go (fromEnum stream) (SM.mkSMGen seed))
  where
    go :: Int -> SM.SMGen -> SM.SMGen
    go n gen
        | n <= 0 = fst (SM.splitSMGen gen)
        | otherwise = go (n - 1) (snd (SM.splitSMGen gen))

-- | The next number from a generator, and the generator after it.
nextWord64 :: Gen -> (Word64, Gen)
nextWord64 (Gen gen) = Gen <$> SM.nextWord64 gen

-- | The first @n@ numbers from a generator.
take64 :: Int -> Gen -> [Word64]
take64 n gen
    | n <= 0 = []
    | otherwise =
        let (x, gen') = nextWord64 gen
         in x : take64 (n - 1) gen'
