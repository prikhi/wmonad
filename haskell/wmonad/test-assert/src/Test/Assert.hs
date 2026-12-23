{-# LANGUAGE ImplicitParams #-}
{-# LANGUAGE RequiredTypeArguments #-}

{- | Assertions that name what failed.

A test often looks at a value through a function before it goes on. It
takes the value apart on the assumption that it has one shape, or it
checks a property of it. Each assertion here does one of the two. A
failure shows your hint, the value the test got, what the assertion
expected, and the line of the test that called it.

@
frame <- assertRight "the bytes decode" (decode bytes)
frameNumber frame \@?= 1
@

@
the bytes decode: Got Left (BadMagic "wmnx"), Expected a Right
@

Two assertions are general. 'assertMatch' takes a value apart with any
function, and 'assertPredicate' checks any property. Each takes its
function paired with a text that says what it expects, from 'matching' or
'satisfying'. The others are one of the two with the function fixed, so
that the failure can say what was expected.

An assertion that gives a value back has a twin whose name ends in @_@.
The twin checks the same thing and gives unit.

The assertions work in tasty-hunit's @testCase@ and in a hedgehog
property alike. 'MonadAssert' says how each fails.
-}
module Test.Assert (
    -- * Any shape, any property
    assertMatch,
    assertMatch_,
    assertPredicate,

    -- * Either
    assertRight,
    assertRight_,
    assertLeft,
    assertLeft_,

    -- * Maybe
    assertJust,
    assertJust_,
    assertNothing,

    -- * How many elements
    assertOne,
    assertOne_,
    assertNonEmpty,
    assertNonEmpty_,
    assertLength,

    -- * Which elements
    assertElem,
    assertNotElem,
    assertSameElements,
    assertAll,
    assertDistinct,

    -- * Parts of a list or a text
    assertContains,
    assertNotContains,
    assertStartsWith,
    assertEndsWith,

    -- * Exceptions
    assertThrows,
    assertThrows_,
    assertDoesNotThrow,
    assertDoesNotThrow_,
    throwsWhenForced,
    ThrownWhenForced (ThrownWhenForced),

    -- * A function with what it expects
    Matching,
    matching,
    Satisfying,
    satisfying,

    -- * The test monads
    withDetail,
    MonadAssert (failAssertion),

    -- * The hint
    Hint,
) where

import Control.Exception (Exception (fromException), SomeAsyncException, SomeException (SomeException), catch, throw, throwIO, try)
import Control.Monad (void)
import Control.Monad.IO.Class (MonadIO (liftIO))
import Control.Monad.Trans.Except (withExceptT)
import Data.Foldable (toList)
import Data.Kind (Constraint, Type)
import Data.List (dropWhileEnd, group, isInfixOf, isPrefixOf, isSuffixOf, sort, (\\))
import Data.List.NonEmpty (NonEmpty, nonEmpty)
import Data.Maybe (isJust)
import Data.Proxy (Proxy (Proxy))
import Data.Typeable (typeOf, typeRep)
import GHC.Stack (CallStack, HasCallStack, callStack, freezeCallStack, fromCallSiteList, getCallStack)
import Hedgehog.Internal.Property (Failure (Failure), PropertyT (PropertyT), TestT (TestT), failWith)
import Test.Assert.Hint (Hint, hintText, isHintSpace)
import Test.Tasty.HUnit (HUnitFailure (HUnitFailure), assertFailure)

{- | A monad that a test runs in, which can fail the test with a message at
the line of the test.
-}
type MonadAssert :: (Type -> Type) -> Constraint
class (Monad m) => MonadAssert m where
    {- | Fail the test with this message. The failure names the outermost
    call that carries 'HasCallStack', which is the line of the test when
    every helper in between carries it.
    -}
    failAssertion :: (HasCallStack) => String -> m a

    {- | Run assertions with a detail that only the running test knows, such
    as the input of this turn of a loop. An assertion that fails inside
    shows the detail after its message, in parentheses, without the spaces
    at the detail's ends. That holds for a plain @\@?=@ in a test case and
    a plain @===@ in a property too. An exception that is no failed
    assertion passes through as it is, and in a property a tasty-hunit
    assertion is such an exception.

    @
    for_ inputs $ \\input -> withDetail input (assertRight_ "the parsed input" (parse input))
    @
    -}
    withDetail :: String -> m a -> m a

-- | Fails as tasty-hunit's @assertFailure@ does. A detail follows the message in parentheses.
instance MonadAssert IO where
    failAssertion = assertFailure
    withDetail said assertions =
        assertions `catch` \(HUnitFailure location message) -> throwIO (HUnitFailure location (detailed said message))

-- | Fails as hedgehog's own assertions do, so the property still shrinks. A detail follows the message in parentheses.
instance (Monad m) => MonadAssert (PropertyT m) where
    failAssertion message = let ?callStack = testCall in failWith Nothing message
    withDetail said (PropertyT assertions) = PropertyT (withDetail said assertions)

-- | Fails as hedgehog's own assertions do. A detail follows the message in parentheses.
instance (Monad m) => MonadAssert (TestT m) where
    failAssertion message = let ?callStack = testCall in failWith Nothing message
    withDetail said (TestT assertions) = TestT (withExceptT addDetail assertions)
      where
        addDetail (Failure location message difference) = Failure location (detailed said message) difference

{- | The call stack cut down to its outermost call. Hedgehog reports the
innermost call, which is a line of this module.
-}
testCall :: (HasCallStack) => CallStack
testCall = freezeCallStack (fromCallSiteList (take 1 (reverse (getCallStack callStack))))

{- | A function that takes a value apart, with a text that says which
values it takes something from. A failure shows the text after
@Expected@.
-}
type Matching :: Type -> Type -> Type

type role Matching representational representational
data Matching a b = Matching String (a -> Maybe b)

{- | Pair a function with what it expects. The text follows the rules of a
hint and is checked when the test compiles. Name the pair to use it in
several tests.

@
answered :: Matching Reply Int
answered = matching "an answer" (\\case Answered n -> Just n; _ -> Nothing)
@
-}
matching :: forall expected -> (Hint expected) => (a -> Maybe b) -> Matching a b
matching expected = Matching (hintText expected)

{- | A check of a value, with a text that says which values pass. A
failure shows the text after @Expected@.
-}
type Satisfying :: Type -> Type

type role Satisfying representational
data Satisfying a = Satisfying String (a -> Bool)

{- | Pair a check with what it expects. The text follows the rules of a
hint and is checked when the test compiles.

@
insideTheOutput = satisfying "a rectangle inside the output" (inside output)
@
-}
satisfying :: forall expected -> (Hint expected) => (a -> Bool) -> Satisfying a
satisfying expected = Satisfying (hintText expected)

{- | What the function takes from the value. A value that it gives
'Nothing' for fails the test.

@
count <- assertMatch "the reply" (matching "an answer" (\\case Answered n -> Just n; _ -> Nothing)) reply
@
-}
assertMatch :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Matching a b -> a -> m b
assertMatch hint (Matching expected match) value = maybe (failed hint (show value) expected) pure (match value)

-- | The function takes something from the value, as in 'assertMatch'.
assertMatch_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Matching a b -> a -> m ()
assertMatch_ hint expectation = void . assertMatch hint expectation

{- | The value passes the check.

@
assertPredicate "the first rectangle" (satisfying "a rectangle inside the output" (inside output)) rect
@
-}
assertPredicate :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Satisfying a -> a -> m ()
assertPredicate hint (Satisfying expected check) value
    | check value = pure ()
    | otherwise = failed hint (show value) expected

-- | The value inside a 'Right'.
assertRight :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show e) => Either e a -> m a
assertRight hint = either (\err -> failed hint (inside "Left" err) "a Right") pure

-- | The value is a 'Right'.
assertRight_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show e) => Either e a -> m ()
assertRight_ hint = void . assertRight hint

-- | The error inside a 'Left'.
assertLeft :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Either e a -> m e
assertLeft hint = either pure (\value -> failed hint (inside "Right" value) "a Left")

-- | The value is a 'Left'.
assertLeft_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Either e a -> m ()
assertLeft_ hint = void . assertLeft hint

-- | The value inside a 'Just'.
assertJust :: forall hint -> (HasCallStack, Hint hint, MonadAssert m) => Maybe a -> m a
assertJust hint = maybe (failed hint "Nothing" "a Just") pure

-- | The value is a 'Just'.
assertJust_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m) => Maybe a -> m ()
assertJust_ hint = void . assertJust hint

-- | The value is 'Nothing'.
assertNothing :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Show a) => Maybe a -> m ()
assertNothing hint = maybe (pure ()) (\value -> failed hint (inside "Just" value) "Nothing")

-- | The only element of a collection that holds exactly one.
assertOne :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t, Show a) => t a -> m a
assertOne hint elements = case toList elements of
    [only] -> pure only
    several -> failed hint (counted several) "exactly 1 element"

-- | The collection holds exactly one element.
assertOne_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t, Show a) => t a -> m ()
assertOne_ hint = void . assertOne hint

{- | The elements of a collection that holds at least one, so that the
first and the last can be taken without a partial function.
-}
assertNonEmpty :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t) => t a -> m (NonEmpty a)
assertNonEmpty hint elements = maybe (failed hint "no elements" "at least 1 element") pure (nonEmpty (toList elements))

-- | The collection holds at least one element.
assertNonEmpty_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t) => t a -> m ()
assertNonEmpty_ hint = void . assertNonEmpty hint

-- | The collection holds this many elements. A failure shows the elements.
assertLength ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Foldable t, Show a) =>
    -- | How many elements.
    Int ->
    t a ->
    m ()
assertLength hint count elements
    | length elements == count = pure ()
    | otherwise = failed hint (counted (toList elements)) (elementCount count)

-- | The collection holds the element.
assertElem ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Foldable t, Eq a, Show a) =>
    -- | The element.
    a ->
    t a ->
    m ()
assertElem hint element elements
    | element `elem` elements = pure ()
    | otherwise = failed hint (show (toList elements)) ("the element " <> show element <> " among them")

-- | The collection does not hold the element.
assertNotElem ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Foldable t, Eq a, Show a) =>
    -- | The element.
    a ->
    t a ->
    m ()
assertNotElem hint element elements
    | element `notElem` elements = pure ()
    | otherwise = failed hint (show (toList elements)) ("no element " <> show element <> " among them")

{- | The collection holds the expected elements, each as many times, in any
order. A failure also names the elements that are missing and the ones
that are extra.
-}
assertSameElements ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Foldable t, Ord a, Show a) =>
    -- | The expected elements.
    [a] ->
    t a ->
    m ()
assertSameElements hint expected elements
    | sort expected == sort got = pure ()
    | otherwise =
        failed
            hint
            (show got)
            ("the elements of " <> show expected <> " in any order (missing " <> show (expected \\ got) <> ", extra " <> show (got \\ expected) <> ")")
  where
    got = toList elements

-- | Every element passes the check. A failure shows the elements that do not.
assertAll :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t, Show a) => Satisfying a -> t a -> m ()
assertAll hint (Satisfying expected check) elements = case filter (not . check) (toList elements) of
    [] -> pure ()
    failing -> failed hint (show failing <> " among " <> elementCount (length elements)) expected

-- | No element is in the collection twice. A failure names the ones that are.
assertDistinct :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, Foldable t, Ord a, Show a) => t a -> m ()
assertDistinct hint elements = case [repeated | repeated : _ : _ <- group (sort got)] of
    [] -> pure ()
    several -> failed hint (show got) ("no element twice (repeated " <> show several <> ")")
  where
    got = toList elements

-- | The list holds the fragment in one piece. A 'String' is such a list.
assertContains ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Eq a, Show a) =>
    -- | The fragment.
    [a] ->
    [a] ->
    m ()
assertContains hint fragment whole
    | fragment `isInfixOf` whole = pure ()
    | otherwise = failed hint (show whole) ("it to contain " <> show fragment)

-- | The list does not hold the fragment in one piece.
assertNotContains ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Eq a, Show a) =>
    -- | The fragment.
    [a] ->
    [a] ->
    m ()
assertNotContains hint fragment whole
    | fragment `isInfixOf` whole = failed hint (show whole) ("it not to contain " <> show fragment)
    | otherwise = pure ()

-- | The list starts with the fragment.
assertStartsWith ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Eq a, Show a) =>
    -- | The fragment.
    [a] ->
    [a] ->
    m ()
assertStartsWith hint fragment whole
    | fragment `isPrefixOf` whole = pure ()
    | otherwise = failed hint (show whole) ("it to start with " <> show fragment)

-- | The list ends with the fragment.
assertEndsWith ::
    forall hint ->
    (HasCallStack, Hint hint, MonadAssert m, Eq a, Show a) =>
    -- | The fragment.
    [a] ->
    [a] ->
    m ()
assertEndsWith hint fragment whole
    | fragment `isSuffixOf` whole = pure ()
    | otherwise = failed hint (show whole) ("it to end with " <> show fragment)

{- | The exception that the action throws. The type of the result picks
which exception: one of another type, and an action that throws none,
fail the test. An assertion that fails inside the action fails the test
as itself, unless its failure is the exception you ask for.

@
refusal <- assertThrows \@ErrorCall "the lookup of a missing key" (evaluate (table ! key))
@
-}
assertThrows :: forall e a m. forall hint -> (HasCallStack, Hint hint, MonadAssert m, MonadIO m, Exception e) => IO a -> m e
assertThrows hint action =
    liftIO (try action) >>= \case
        Left thrown
            | Just wanted <- fromException thrown -> pure wanted
            | isNoResult thrown -> liftIO (throwIO thrown)
            | otherwise -> failed hint ("the exception " <> inside (exceptionType thrown) thrown) expected
        Right _ -> failed hint "no exception" expected
  where
    expected = "an exception of the type " <> show (typeRep (Proxy @e))

-- | The action throws an exception of this type, as in 'assertThrows'.
assertThrows_ :: forall e a m. forall hint -> (HasCallStack, Hint hint, MonadAssert m, MonadIO m, Exception e) => IO a -> m ()
assertThrows_ hint action = void (assertThrows @e hint action)

-- | What the action gives. An exception that it throws fails the test. An assertion that fails inside the action fails the test as itself.
assertDoesNotThrow :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, MonadIO m) => IO a -> m a
assertDoesNotThrow hint action =
    liftIO (try action) >>= \case
        Left thrown
            | isNoResult thrown -> liftIO (throwIO thrown)
            | otherwise -> failed hint ("the exception " <> inside (exceptionType thrown) thrown) "no exception"
        Right value -> pure value

-- | The action throws no exception.
assertDoesNotThrow_ :: forall hint -> (HasCallStack, Hint hint, MonadAssert m, MonadIO m) => IO a -> m ()
assertDoesNotThrow_ hint = void . assertDoesNotThrow hint

{- | A value of any type that throws 'ThrownWhenForced' when something
evaluates it. Give it to code that must not evaluate a value, or that
must go on when a value throws.

@
assertThrows_ \@ThrownWhenForced "the insert of a value that throws" (evaluate (insert key throwsWhenForced values))
@
-}
throwsWhenForced :: a
throwsWhenForced = throw ThrownWhenForced

-- | What 'throwsWhenForced' throws.
type ThrownWhenForced :: Type
data ThrownWhenForced = ThrownWhenForced
    deriving stock (Eq, Show)

instance Exception ThrownWhenForced

{- | An exception that is no result of the action: one that stops the
thread from outside, such as a test's timeout, or an assertion that
failed inside the action. Both pass through as they are.
-}
isNoResult :: SomeException -> Bool
isNoResult thrown = isJust (fromException @SomeAsyncException thrown) || isJust (fromException @HUnitFailure thrown)

-- | The name of the type of the exception inside.
exceptionType :: SomeException -> String
exceptionType (SomeException thrown) = show (typeOf thrown)

{- | A failure's message with a detail after it, in parentheses. The detail
loses the spaces at its ends, and one of only spaces adds nothing. A
failure with no message, such as hedgehog's @===@, which shows a
difference in its place, gets the detail as its message.
-}
detailed :: String -> String -> String
detailed said message = case (dropWhileEnd isHintSpace (dropWhile isHintSpace said), message) of
    ("", _) -> message
    (shown, "") -> shown
    (shown, _) -> message <> " (" <> shown <> ")"

-- | Fail the test: the hint, what the value was, and what was expected.
failed :: forall hint -> (HasCallStack, Hint hint, MonadAssert m) => String -> String -> m a
failed hint got expected = failAssertion (hintText hint <> ": Got " <> got <> ", Expected " <> expected)

-- | A constructor applied to a shown value, with parentheses where 'show' needs them.
inside :: (Show a) => String -> a -> String
inside constructor value = constructor <> " " <> showsPrec 11 value ""

-- | The elements and how many they are.
counted :: (Show a) => [a] -> String
counted elements = show elements <> " (" <> elementCount (length elements) <> ")"

-- | A count of elements in words: @1 element@, @2 elements@.
elementCount :: Int -> String
elementCount 1 = "1 element"
elementCount count = show count <> " elements"
