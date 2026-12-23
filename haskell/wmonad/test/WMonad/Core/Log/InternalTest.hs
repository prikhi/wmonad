{-# LANGUAGE OverloadedStrings #-}
{-# LANGUAGE RequiredTypeArguments #-}
{-# LANGUAGE UndecidableInstances #-}

{- | The compile-time target check and 'parseTarget' agree: for each text
of one table, the type families and the run-time parser give the same
problem, and it is the one the table expects.
-}
module WMonad.Core.Log.InternalTest (tests) where

import Data.Kind (Constraint)
import Data.Proxy (Proxy (Proxy))
import Data.Text (Text)
import Data.Text qualified as Text
import GHC.TypeLits (KnownSymbol, Symbol, symbolVal)
import Test.Tasty (TestTree, testGroup)
import Test.Tasty.HUnit (testCase, (@?=))
import WMonad.Core.Log (describeTargetError, parseTarget, targetText)
import WMonad.Core.Log.Internal (TargetProblem)

tests :: TestTree
tests =
    testGroup
        "Log.Internal"
        [ case_ "user" Nothing
        , case_ "wm" Nothing
        , case_ "wm.layout_2" Nothing
        , case_ "user.2x._y" Nothing
        , case_ "user.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" Nothing
        , case_ "" (Just "it is empty")
        , case_ "User" (Just "it starts with a character other than a-z")
        , case_ "2wm" (Just "it starts with a character other than a-z")
        , case_ ".wm" (Just "it starts with a character other than a-z")
        , case_ "wm." (Just "it has an empty segment")
        , case_ "wm..x" (Just "it has an empty segment")
        , case_ "wm..X" (Just "it has an empty segment")
        , case_ "wm.Layout" (Just "it holds a character other than a-z, 0-9, _ and .")
        , case_ "wm-x" (Just "it holds a character other than a-z, 0-9, _ and .")
        , case_ "user.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" (Just "it is over 64 bytes")
        , case_ "user.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" (Just "it is over 64 bytes")
        , case_ "user.aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaX" (Just "it is over 64 bytes")
        , case_ "comp.input" (Just "it starts with neither wm nor user")
        , case_ "wmx" (Just "it starts with neither wm nor user")
        , case_ "users.x" (Just "it starts with neither wm nor user")
        ]

{- | The text @s@: the type families' problem, the parser's, and the one
expected, all the same.
-}
case_ :: forall (s :: Symbol) -> (KnownSymbol s, KnownProblem (TargetProblem s)) => Maybe Text -> TestTree
case_ s expected =
    let text = Text.pack (symbolVal (Proxy @s))
        parsed = either (Just . describeTargetError) (const Nothing) (parseTarget text)
     in testCase (show text) $ do
            (problemVal (Proxy @(TargetProblem s)), parsed) @?= (expected, expected)
            either (const (pure ())) ((@?= text) . targetText) (parseTarget text)

-- | A type-level problem as a value.
type KnownProblem :: Maybe Symbol -> Constraint
class KnownProblem problem where
    problemVal :: Proxy problem -> Maybe Text

instance KnownProblem 'Nothing where
    problemVal _ = Nothing

instance (KnownSymbol reason) => KnownProblem ('Just reason) where
    problemVal _ = Just (Text.pack (symbolVal (Proxy @reason)))
