{- | The keymap: the keys a config binds, checked when the WM loads the
config (@docs\/architecture.md@, section 5.5).

A config makes each binding with 'bind', which records where the config
called it. 'keymap' checks the bindings in one pass and gives every error
it finds, one of each kind for each key: a key with more than one
binding, and a key that is a chord the compositor keeps for itself. A
keymap that fails the check is a config that fails to load.

Two keys are one key when 'normalKey' makes them equal: a keysym with a
lower case form becomes that form with Shift, as xkbcommon's normalizing
does, so @M-A@, @M-S-A@ and @M-S-a@ are one key. A key is checked as the
config wrote it otherwise: @M-:@ and @M-S-;@ stay two keys, since which
one a keyboard types depends on its layout, which the WM does not know
when it loads.
-}
module WMonad.Core.Keymap (
    -- * Bindings
    Binding (..),
    bind,

    -- * The checked keymap
    Keymap,
    keymap,
    keymapBindings,
    KeymapError (..),
    TwiceBound (..),
    ReservedBinding (..),

    -- * Keys
    normalKey,
    ReservedChord (..),
    reservedChords,
    reservedKey,
    reservedChordOf,
) where

import Data.Bits ((.|.))
import Data.Kind (Type)
import Data.List (find, sortOn)
import Data.List.NonEmpty (NonEmpty ((:|)), nonEmpty)
import Data.List.NonEmpty qualified as NonEmpty
import Data.Map.Strict qualified as Map
import Data.Text (Text)
import GHC.Stack (HasCallStack, callStack)
import WMonad.Core.ConfigCode (configCode)
import WMonad.Core.Internal (Act, Binding (Binding, bindingAction, bindingDescription, bindingGroup, bindingKey))
import WMonad.Core.Key (Key, ctrl, keyKeysym, keyModifiers, modKey, shift, (#))
import WMonad.Core.KeysymCase (lowerKeysym)
import WMonad.Core.Keysyms (xK_Escape, xK_q)

{- | A binding of the key, with what it does in the user's words, the
group a list of the bindings shows it in, and its action. It records where
the config called it, which names the binding in the load's errors.
-}
bind :: (HasCallStack) => Key -> Text -> Text -> Act () -> Binding
bind bound description group action =
    Binding
        { bindingKey = bound
        , bindingDescription = description
        , bindingGroup = group
        , bindingAction = configCode callStack action
        }

{- | Bindings that passed the check: no two of them bind one key, and none
binds a reserved chord. Only 'keymap' makes one.
-}
type Keymap :: Type
newtype Keymap = Keymap [Binding]
    deriving stock (Show)

-- | The bindings of the keymap, in the config's order.
keymapBindings :: Keymap -> [Binding]
keymapBindings (Keymap bindings) = bindings

-- | Why a keymap fails its check.
type KeymapError :: Type
data KeymapError
    = -- | More than one binding binds a key.
      BoundTwice !TwiceBound
    | -- | A key that bindings bind is a chord the compositor keeps for itself.
      Reserved !ReservedBinding
    deriving stock (Show)

-- | The bindings of a key that more than one binding binds.
type TwiceBound :: Type
data TwiceBound = TwiceBound
    { twiceFirst :: Binding
    -- ^ The first binding of the key.
    , twiceAgain :: NonEmpty Binding
    -- ^ Each later binding of it, in the config's order.
    , twiceKey :: Key
    -- ^ The key they bind, as 'normalKey' gives it.
    }
    deriving stock (Show)

-- | The first binding of a reserved chord.
type ReservedBinding :: Type
data ReservedBinding = ReservedBinding
    { reservedBinding :: Binding
    -- ^ The first binding of the chord.
    , reservedChord :: ReservedChord
    -- ^ The chord it binds.
    }
    deriving stock (Show)

{- | A chord the compositor keeps for itself, which no binding may bind
(@docs\/architecture.md@, section 2.4).
-}
type ReservedChord :: Type
data ReservedChord
    = -- | @M-q@: rebuild the config and restart the WM.
      RestartChord
    | -- | @M-S-q@: end the session.
      QuitChord
    | -- | @M-C-\<Escape\>@: go back to the last good config.
      RevertChord
    deriving stock (Eq, Show, Enum, Bounded)

-- | Each reserved chord.
reservedChords :: [ReservedChord]
reservedChords = [minBound .. maxBound]

{- | The key of a reserved chord, with the session's mod: the chords are
the compositor's defaults until a config can choose them (#51).
-}
reservedKey :: ReservedChord -> Key
reservedKey = \case
    RestartChord -> modKey # xK_q
    QuitChord -> modKey .|. shift # xK_q
    RevertChord -> ctrl .|. modKey # xK_Escape

-- | The reserved chord whose key is the key, as 'normalKey' gives it, if there is one.
reservedChordOf :: Key -> Maybe ReservedChord
reservedChordOf normal = find ((== normal) . reservedKey) reservedChords

{- | The key as the check compares it: a keysym with a lower case form
becomes that form, with Shift added, as xkbcommon's @xkb_keysym_to_lower@
gives it. Any other key stays as it is.
-}
normalKey :: Key -> Key
normalKey bound = case lowerKeysym (keyKeysym bound) of
    Just lower -> keyModifiers bound .|. shift # lower
    Nothing -> bound

{- | The bindings as a keymap, or every error the check finds. Each key,
as 'normalKey' gives it, has at most one error of each kind: 'Reserved'
at its first binding when it is a reserved chord, then 'BoundTwice' with
all of its bindings when more than one binds it. The errors come in the
order of each key's first binding.
-}
keymap :: [Binding] -> Either (NonEmpty KeymapError) Keymap
keymap bindings = maybe (Right (Keymap bindings)) Left (nonEmpty (concatMap keyErrors byKey))
  where
    -- Each key with its bindings, in the order of its first binding.
    byKey =
        sortOn (fst . NonEmpty.head . snd) . Map.toList $
            Map.fromListWith (flip (<>)) [(normalKey (bindingKey binding), pure (index, binding)) | (index, binding) <- zip [0 :: Int ..] bindings]
    keyErrors :: (Key, NonEmpty (Int, Binding)) -> [KeymapError]
    keyErrors (normal, indexed) =
        [Reserved ReservedBinding{reservedBinding = first, reservedChord = chord} | Just chord <- [reservedChordOf normal]]
            <> [BoundTwice TwiceBound{twiceFirst = first, twiceAgain = again, twiceKey = normal} | Just again <- [nonEmpty later]]
      where
        first :| later = fmap snd indexed
