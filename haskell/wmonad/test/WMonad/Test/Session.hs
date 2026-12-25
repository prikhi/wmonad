{-# LANGUAGE OverloadedStrings #-}

-- | Fixed values of the session that the tests send and expect.
module WMonad.Test.Session (
    sessionStart,
    screen,
    connected,
    opened,
    closed,
    changed,
) where

import Data.Text qualified as Text
import Data.Word (Word64)
import WMonad.Protocol.Generated.Outputs qualified as O
import WMonad.Protocol.Generated.Session (
    Clock (Clock, clockMonotonic, clockUnix),
    SessionStart (SessionStart, sessionStartClock, sessionStartFacts, sessionStartRngSeed, sessionStartSpawn),
    SessionStartFacts (SessionStartFacts, sessionStartFactsNested, sessionStartFactsXwayland),
 )
import WMonad.Protocol.Generated.Session qualified as S
import WMonad.Protocol.Generated.Windows qualified as W

{- | The session start the compositor sends after an Ack in the tests. The
compositor's Rust tests send the same one (@wmonad_test_support::wm::session_start@).
-}
sessionStart :: SessionStart
sessionStart =
    SessionStart
        { sessionStartRngSeed = 7
        , sessionStartSpawn = 1
        , sessionStartFacts = SessionStartFacts{sessionStartFactsNested = True, sessionStartFactsXwayland = False}
        , sessionStartClock = Clock{clockMonotonic = 2000, clockUnix = 1766000000000}
        }

-- | The rectangle of the output that 'connected' connects.
screen :: O.Rect
screen = O.Rect 0 0 1000 800

-- | The event that connects output @DP-1@ with 'screen'.
connected :: S.Event
connected = S.EventOutputConnected (O.Connected "DP-1" screen)

-- | The event that opens window @n@, titled @w@ and its number, of app @app@.
opened :: Word64 -> S.Event
opened n = S.EventWindowOpened (W.Opened n (W.Props ("w" <> Text.pack (show n)) "app" Nothing))

-- | The event that closes window @n@.
closed :: Word64 -> S.Event
closed n = S.EventWindowClosed (W.Closed n)

-- | The event that gives window @n@ the title @title@, of app @app@.
changed :: Word64 -> Text.Text -> S.Event
changed n title = S.EventWindowChanged (W.Changed n (W.Props title "app" Nothing))
