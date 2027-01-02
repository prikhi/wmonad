{- | Fake programs for tests that run a tool: shell scripts in a folder
that record each call, then run a body the test gives. Put the folder on
the @PATH@ of the code under test.
-}
module WMonad.Test.FakeTool (
    Call (..),
    writeFakeTool,
    writeExecutable,
    fakeToolCalls,
    writesAfterFlag,
    writesFirstArgument,
    fakeScript,
    writesFakeAfterFlag,
    writesFakeToFirstArgument,
) where

import Data.Kind (Type)
import Data.List (dropWhileEnd)
import System.Directory (doesFileExist)
import System.FilePath ((<.>), (</>))
import System.Process.Typed (proc, runProcess_)

{- | Write the fake program @name@ into the folder, and give its path. Each
call records its arguments, then runs the shell @body@.

A child shell writes the file. Tests run in parallel, and a child that
another test starts inherits every handle this program has open. If that
child holds a handle that writes the fake, running the fake fails with
"Text file busy".
-}
writeFakeTool :: FilePath -> String -> String -> IO FilePath
writeFakeTool folder name body = do
    let path = folder </> name
    writeExecutable path (fakeScript body)
    pure path

{- | Write the text, as it is, to the file at the path, and make the file
executable: a program that need not record its calls, such as one that
cannot start. A child shell writes it, as 'writeFakeTool' says why.
-}
writeExecutable :: FilePath -> String -> IO ()
writeExecutable path text =
    runProcess_ (proc "/bin/sh" ["-c", "printf '%s' \"$1\" > \"$2\" && chmod u+x \"$2\"", "sh", text, path])

{- | The script of a fake program: it records each call in the file of its
own path with @.calls@ added, which 'fakeToolCalls' reads, then runs the
shell @body@.
-}
fakeScript :: String -> String
fakeScript body = unlines ["#!/bin/sh", record, body]
  where
    -- One line per call: the working folder, then each argument, each
    -- ended by the unit separator.
    record =
        "{ printf '%s\\037' \"$(pwd)\"; for a in \"$@\"; do printf '%s\\037' \"$a\"; done; printf '\\n'; } >> \"$0.calls\""

-- | One call of a fake program.
type Call :: Type
data Call = Call
    { callFolder :: FilePath
    -- ^ The folder it ran in.
    , callArgs :: [String]
    -- ^ Its arguments.
    }
    deriving stock (Eq, Show)

-- | Each call of the fake program at the path, in order.
fakeToolCalls :: FilePath -> IO [Call]
fakeToolCalls path = do
    let calls = path <.> "calls"
    called <- doesFileExist calls
    if called then map call . lines <$> readFile calls else pure []
  where
    call line = case splitOn '\US' (dropWhileEnd (== '\US') line) of
        folder : arguments -> Call folder arguments
        [] -> Call "" []
    splitOn separator text = case break (== separator) text of
        ("", "") -> []
        (word, []) -> [word]
        (word, _ : rest) -> word : splitOn separator rest

{- | A body that writes the text to the file named after the flag, if the
call has the flag.
-}
writesAfterFlag :: String -> String -> String
writesAfterFlag flag text =
    unlines
        [ "out=; prev="
        , "for a in \"$@\"; do if [ \"$prev\" = " <> show flag <> " ]; then out=$a; fi; prev=$a; done"
        , "if [ -n \"$out\" ]; then printf '%s' " <> show text <> " > \"$out\"; fi"
        ]

{- | A body that writes the fake program with the shell @body@, as
'fakeScript' makes it, to the file named after the flag, if the call has
the flag, and makes it executable: a fake build tool that makes a fake
WM.
-}
writesFakeAfterFlag :: String -> String -> String
writesFakeAfterFlag flag body =
    unlines
        [ "out=; prev="
        , "for a in \"$@\"; do if [ \"$prev\" = " <> show flag <> " ]; then out=$a; fi; prev=$a; done"
        , "if [ -n \"$out\" ]; then printf '%s' " <> shellQuoted (fakeScript body) <> " > \"$out\" && chmod u+x \"$out\"; fi"
        ]

{- | A body that writes the fake program with the shell @body@ to the file
its first argument names, and makes it executable.
-}
writesFakeToFirstArgument :: String -> String
writesFakeToFirstArgument body = "printf '%s' " <> shellQuoted (fakeScript body) <> " > \"$1\" && chmod u+x \"$1\""

-- | The text as one word of the shell, in single quotes.
shellQuoted :: String -> String
shellQuoted text = "'" <> concatMap (\c -> if c == '\'' then "'\\''" else [c]) text <> "'"

-- | A body that writes the text to the file its first argument names.
writesFirstArgument :: String -> String
writesFirstArgument text = "printf '%s' " <> show text <> " > \"$1\""
