# test-assert

Assertions for Haskell tests that name what failed.

A test often looks at a value through a function before it goes on. It
takes the value apart on the assumption that it has one shape, or it
checks a property of it. Written by hand, that is a `case` with an
`assertFailure`, or a boolean handed to `assertBool`, and the failure
shows neither the value nor what the test wanted.

Each assertion here does one of the two, and a failure shows four things:

- your hint, which says what the value is
- the value the test got
- what the assertion expected
- the line of the test that called the assertion

The assertions work in tasty-hunit's `testCase` and in a hedgehog
property alike. In a property a failure is hedgehog's own, so the
property still shrinks.

## Example

```haskell
import Test.Assert (assertMatch, assertRight, matching)
import Test.Tasty.HUnit (Assertion, (@?=))

data Reply = Answered Int | Refused String
    deriving stock (Show)

answers :: Assertion
answers = do
    reply <- assertRight "the parsed reply" (parseReply "answer 3")
    count <- assertMatch "the parsed reply" (matching "an answer" answered) reply
    count @?= 3
  where
    answered = \case
        Answered count -> Just count
        Refused _ -> Nothing
```

When `parseReply` returns `Left "no verb"`, the test fails at the line of
`assertRight` with this message:

```text
the parsed reply: Got Left "no verb", Expected a Right
```

## The assertions

Two assertions are general. Each takes the hint, then a function paired
with a text that says what it expects.

| Assertion | Gives | Fails on |
| --- | --- | --- |
| `assertMatch` | what your function takes from the value | a value your function gives `Nothing` for |
| `assertPredicate` | nothing | a value your check refuses |

`matching` makes the pair for `assertMatch`, and `satisfying` makes it
for `assertPredicate` and `assertAll`. Name a pair to use it in several
tests, so that its text is written once:

```haskell
anAnswer :: Matching Reply Int
anAnswer = matching "an answer" $ \case
    Answered count -> Just count
    Refused _ -> Nothing
```

The others are one of the two with the function fixed, so that the
failure can say what was expected. Each takes the hint first.

| Assertion | Gives | Fails on |
| --- | --- | --- |
| `assertRight` | the value in a `Right` | a `Left` |
| `assertLeft` | the error in a `Left` | a `Right` |
| `assertJust` | the value in a `Just` | `Nothing` |
| `assertNothing` | nothing | a `Just` |
| `assertOne` | the only element | a collection with none or with several |
| `assertNonEmpty` | the elements as a `NonEmpty` | an empty collection |
| `assertLength` | nothing | another count of elements |
| `assertElem`, `assertNotElem` | nothing | a collection without, or with, the element |
| `assertSameElements` | nothing | other elements, whatever the order |
| `assertDistinct` | nothing | an element that is there twice |
| `assertAll` | nothing | an element your check refuses |
| `assertContains`, `assertNotContains` | nothing | a list or text without, or with, the fragment |
| `assertStartsWith`, `assertEndsWith` | nothing | a list or text with another start, or end |
| `assertThrows` | the exception, of the type you ask for | an action that throws none, or one of another type |
| `assertDoesNotThrow` | what the action gives | an action that throws |

`throwsWhenForced` is a value of any type that throws `ThrownWhenForced`
when something evaluates it. Give it to code that must not evaluate a
value, or that must go on when a value throws.

An assertion that gives a value has a twin whose name ends in `_`, such
as `assertRight_`. The twin checks the same thing and gives unit, so a
test that only checks the shape needs no `void`.

The value comes last, so an assertion chains onto an action:

```haskell
reply <- assertRight "the parsed reply" <=< readReply $ socket
```

## Hints

A hint is a string literal, and the compiler checks it. A hint that is
empty, only spaces, longer than 80 characters, or has a space at either
end stops the build at the call:

```text
Main.hs:93:5: error:
    • This hint starts with a space. Take the space away.
```

The text you give `matching` and `satisfying` is checked the same way. A
caller needs no language extension.

A hint cannot hold a value that only the running test knows, such as the
input of one turn of a loop. Wrap the assertions in `withDetail` for that:

```haskell
for_ inputs $ \input ->
    withDetail input (assertRight_ "the parsed input" (parse input))
```

```text
the parsed input: Got Left "no verb", Expected a Right (3)
```

The detail follows the message of an assertion that fails inside it, in
a test case and in a property alike. That holds for a plain `@?=` in a
test case and a plain `===` in a property too. An exception that is no
failed assertion passes through as it is.

## Your own helpers

A failure names the line of the test only when every function between the
test and the assertion carries `HasCallStack`. Give the constraint to each
helper of your own that calls an assertion:

```haskell
answerCount :: (HasCallStack) => Either String Reply -> IO Int
answerCount =
    assertRight "the parsed reply"
        >=> assertMatch "the parsed reply" (matching "an answer" answered)
```

Without it, the failure names the line inside `answerCount`.

## Another test monad

`MonadAssert` says how a test monad fails and how it adds a detail. It
has instances for `IO` and for hedgehog's `PropertyT` and `TestT`. To use
the assertions in another monad, give it an instance.

## Status

This library lives inside the wmonad repository, as a private sublibrary
of the `wmonad` package. It depends on nothing of wmonad's. It is not on
Hackage yet. Its hedgehog side uses `Hedgehog.Internal.Property`, which
hedgehog may change in any release, so the dependency is held to one
minor version.

## License

GPL-3.0-or-later, as the rest of wmonad.
