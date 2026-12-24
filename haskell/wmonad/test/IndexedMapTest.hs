{-# LANGUAGE TypeFamilies #-}

{- | Tests of "WMonad.Core.IndexedMap": every read of the index gives what
a pass over the values gives.
-}
module IndexedMapTest (tests) where

import Data.Kind (Type)
import Data.Map.Strict (Map)
import Data.Map.Strict qualified as Map
import Data.Maybe (listToMaybe)
import Data.Set qualified as Set
import Hedgehog (Gen, Property, forAll, property, (===))
import Hedgehog.Gen qualified as Gen
import Hedgehog.Range qualified as Range
import Test.Assert (assertNothing, assertPredicate, assertSameElements, satisfying)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import Test.Tasty.Hedgehog (testProperty)
import WMonad.Core.IndexedMap (Indexed (Group, Sort, entries), IndexedMap)
import WMonad.Core.IndexedMap qualified as IndexedMap

tests :: TestTree
tests =
    testGroup
        "IndexedMap"
        [ testProperty "every read gives what a pass over the values gives" readsMatchScan
        , testProperty "a map rebuilt from its values answers the same" rebuildReadsSame
        , testProperty "a replaced value leaves its old groups" replaceLeavesGroups
        , testCase "a group lists its keys by place, then by key" groupOrder
        , testCase "a value named twice in a group is in it twice" twiceInGroup
        , testCase "an empty group is not a group" emptyGroupGone
        , testCase "maps are equal by their values, and show how to build them" eqAndShow
        ]

-- | A value in some lettered groups, with a place in each.
type Member :: Type
newtype Member = Member [(Char, Int)]
    deriving stock (Eq, Show)

instance Indexed Member where
    type Group Member = Char
    type Sort Member = Int
    entries (Member places) = places

type Change :: Type
data Change = Insert Int Member | Delete Int
    deriving stock (Show)

genMember :: Gen Member
genMember = Member <$> Gen.list (Range.linear 0 3) ((,) <$> Gen.element letters <*> Gen.int (Range.linear 0 4))

genChanges :: Gen [Change]
genChanges =
    Gen.list (Range.linear 0 60) $
        Gen.frequency [(3, Insert <$> genKey <*> genMember), (1, Delete <$> genKey)]

genKey :: Gen Int
genKey = Gen.int (Range.linear 1 8)

letters :: [Char]
letters = "abcd"

-- | The changes applied to an indexed map, and to the plain map that is the reference.
applied :: [Change] -> (IndexedMap Int Member, Map Int Member)
applied = foldl change (IndexedMap.empty, Map.empty)
  where
    change (m, plain) (Insert k v) = (IndexedMap.insert k v m, Map.insert k v plain)
    change (m, plain) (Delete k) = (IndexedMap.delete k m, Map.delete k plain)

-- | A group's keys by a pass over every value.
scan :: Char -> Map Int Member -> [(Int, Int)]
scan g plain = Set.toAscList (Set.fromList [(s, k) | (k, Member places) <- Map.toList plain, (g', s) <- places, g' == g])

-- | Everything the index can be asked, for each letter.
type Answers :: Type
data Answers = Answers
    { answerGroups :: [(Char, [(Int, Int)])]
    , answerMins :: [Maybe (Int, Int)]
    , answerMaxes :: [Maybe (Int, Int)]
    , answerNames :: [Char]
    }
    deriving stock (Eq, Show)

answers :: IndexedMap Int Member -> Answers
answers m =
    Answers
        { answerGroups = [(g, IndexedMap.group g m) | g <- letters]
        , answerMins = [IndexedMap.groupMin g m | g <- letters]
        , answerMaxes = [IndexedMap.groupMax g m | g <- letters]
        , answerNames = Set.toAscList (IndexedMap.groups m)
        }

readsMatchScan :: Property
readsMatchScan = property $ do
    (m, plain) <- applied <$> forAll genChanges
    IndexedMap.toMap m === plain
    [IndexedMap.lookup k m | k <- [0 .. 9]] === [Map.lookup k plain | k <- [0 .. 9]]
    answers m
        === Answers
            { answerGroups = [(g, scan g plain) | g <- letters]
            , answerMins = [listToMaybe (scan g plain) | g <- letters]
            , answerMaxes = [listToMaybe (reverse (scan g plain)) | g <- letters]
            , answerNames = [g | g <- letters, not (null (scan g plain))]
            }

rebuildReadsSame :: Property
rebuildReadsSame = property $ do
    (m, _) <- applied <$> forAll genChanges
    let rebuilt = IndexedMap.fromMap (IndexedMap.toMap m)
    answers rebuilt === answers m
    rebuilt === m

replaceLeavesGroups :: Property
replaceLeavesGroups = property $ do
    (m, _) <- applied <$> forAll genChanges
    k <- forAll genKey
    let replaced = IndexedMap.insert k (Member [('z', 0)]) m
    [k' | g <- letters, (_, k') <- IndexedMap.group g replaced, k' == k] === []
    IndexedMap.group 'z' replaced === [(0, k)]

groupOrder :: IO ()
groupOrder = do
    let m = IndexedMap.fromMap (Map.fromList [(1 :: Int, Member [('a', 5)]), (2, Member [('a', 3), ('b', 0)]), (3, Member [('a', 3)])])
    IndexedMap.group 'a' m @?= [(3, 2), (3, 3), (5, 1)]
    IndexedMap.groupMin 'a' m @?= Just (3, 2)
    IndexedMap.groupMax 'a' m @?= Just (5, 1)
    IndexedMap.group 'b' m @?= [(0, 2)]
    IndexedMap.group 'c' m @?= []
    assertNothing "the least key of a group the map lacks" (IndexedMap.groupMin 'c' m)
    assertNothing "the greatest key of a group the map lacks" (IndexedMap.groupMax 'c' m)

twiceInGroup :: IO ()
twiceInGroup = do
    let m = IndexedMap.insert (1 :: Int) (Member [('a', 1), ('a', 4), ('a', 1)]) IndexedMap.empty
    IndexedMap.group 'a' m @?= [(1, 1), (4, 1)]
    IndexedMap.group 'a' (IndexedMap.delete 1 m) @?= []

emptyGroupGone :: IO ()
emptyGroupGone = do
    let m = IndexedMap.insert (1 :: Int) (Member [('a', 1)]) IndexedMap.empty
    IndexedMap.groups m @?= Set.fromList "a"
    IndexedMap.groups (IndexedMap.delete 1 m) @?= Set.empty
    IndexedMap.groups (IndexedMap.insert 1 (Member []) m) @?= Set.empty
    assertSameElements "the keys of a map whose one value is in no group" [1] (Map.keys (IndexedMap.toMap (IndexedMap.insert 1 (Member []) m)))

eqAndShow :: IO ()
eqAndShow = do
    let one = IndexedMap.insert (1 :: Int) (Member [('a', 1)]) IndexedMap.empty
        viaDelete = IndexedMap.delete 2 (IndexedMap.insert 2 (Member [('b', 2)]) one)
    viaDelete @?= one
    assertPredicate "a map with one value" (satisfying "a map that differs from the empty one" (/= IndexedMap.empty)) one
    show one @?= "fromMap (fromList [(1,Member [('a',1)])])"
    showsPrec 11 one "" @?= "(fromMap (fromList [(1,Member [('a',1)])]))"
