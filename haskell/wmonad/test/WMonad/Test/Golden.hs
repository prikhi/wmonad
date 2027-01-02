{- | Golden tests that compare typed values. The golden file holds text,
and the test parses it and compares the value, never the text.
-}
module WMonad.Test.Golden (
    typedGolden,
    typedGoldenIO,
    differs,
) where

import Test.Tasty (TestName, TestTree)
import Test.Tasty.Golden.Advanced (goldenTest)

{- | A test that a value equals the one its golden file holds. A file that
does not parse fails the test. Tasty's accept flag writes the file anew.
-}
typedGolden ::
    (Eq a) =>
    TestName ->
    -- | The golden file, from the package's directory.
    FilePath ->
    -- | Read the file's text. Nothing if it is not a value.
    (String -> Maybe a) ->
    -- | Write a value as the file's text.
    (a -> String) ->
    -- | The value the code gives now.
    a ->
    TestTree
typedGolden name file parse render actual = typedGoldenIO name file parse render (pure actual)

{- | 'typedGolden' for a value that the test gets by running @actual@, such
as the output of a program, with what it asserts on the way.
-}
typedGoldenIO ::
    (Eq a) =>
    TestName ->
    -- | The golden file, from the package's directory.
    FilePath ->
    -- | Read the file's text. Nothing if it is not a value.
    (String -> Maybe a) ->
    -- | Write a value as the file's text.
    (a -> String) ->
    -- | Get the value the code gives now.
    IO a ->
    TestTree
typedGoldenIO name file parse render actual =
    goldenTest name (parse <$> readFile file) (Just <$> actual) (\golden new -> pure (differs file golden new)) (writeFile file . maybe "" render)

-- | Why the test fails: the file did not parse, or its value is another. Nothing if the values are equal.
differs :: (Eq a) => FilePath -> Maybe a -> Maybe a -> Maybe String
differs file golden actual
    | golden == actual = Nothing
    | otherwise = Just (maybe "the golden file does not parse: " (const "the value differs from the golden file: ") golden <> file)
