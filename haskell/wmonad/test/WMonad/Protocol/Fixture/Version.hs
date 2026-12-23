{- | The protocol version the schema in crates\/wmonad-proto\/fixture defines.

Written by just gen. Do not edit: change the schema and run it again.
-}
module WMonad.Protocol.Fixture.Version (
    major,
    minor,
) where

import Data.Word (Word32)

-- | The major version: every family's package ends with v1.
major :: Word32
major = 1

-- | The minor version: the highest since of any element.
minor :: Word32
minor = 1
