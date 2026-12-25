{- | What a stand-in writes on its own stdout, as a config's own code
might, and the cycle measurement's result: the only printing in the tests.
-}
module WMonad.Test.Console (
    sayLine,
) where

-- | Write @line@ on stdout, as a config's @putStrLn@ would.
sayLine :: String -> IO ()
sayLine = putStrLn
