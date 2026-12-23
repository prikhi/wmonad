-- | Fixed values of the session that the tests send and expect.
module WMonad.Test.Session (
    sessionStart,
) where

import WMonad.Protocol.Generated.Session (
    Clock (Clock, clockMonotonic, clockUnix),
    SessionStart (SessionStart, sessionStartClock, sessionStartFacts, sessionStartRngSeed, sessionStartSpawn),
    SessionStartFacts (SessionStartFacts, sessionStartFactsNested, sessionStartFactsXwayland),
 )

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
