-- The keysyms are thousands of generated names, so this module imports
-- them whole, with no list, to export them whole.
{-# OPTIONS_GHC -Wno-missing-import-lists #-}

{- | Keys for a config's bindings: a set of modifiers and a keysym.

Write a key as a plain call, which GHC checks while it builds the config,
or build one with the combinators:

> key "M-S-<Return>"
> modKey .|. shift # xK_p

The string of 'key' reads as in xmonad's EZConfig: modifiers, then one
character or an xkbcommon keysym name in angle brackets. @M-@ is the
session's mod, @M1-@ to @M5-@ are Mod1 to Mod5, @C-@ is Control and @S-@
is Shift. A string that is no key is a compile error at the call, with a
message that says what is wrong. Text that arrives at run time goes
through 'parseKey', and 'keyErrorMessage' says why text is no key.

The combinators name the same modifiers: 'modKey' is the session's mod,
'mod1' to 'mod5' are Mod1 to Mod5, and 'ctrl', 'shift' and 'alt' (Mod1)
are the rest. Join modifiers with '.|.' or '<>'. A key with no modifier
takes 'noModifiers', which is also 'mempty'.

The names in angle brackets are xkbcommon's, so a few differ from
EZConfig's: @\<space\>@, @\<BackSpace\>@, @\<Escape\>@ and
@\<Scroll_Lock\>@. A name of one character, such as @\<L\>@, is refused:
write the character itself, or an arrow key as @\<Left\>@, @\<Up\>@,
@\<Right\>@ or @\<Down\>@.

Each keysym has an @xK_@ name, such as 'xK_Return', from libxkbcommon's
list, so a misspelt name does not compile.

A plain string is a key too, with @OverloadedStrings@: @"M-S-\<Return\>"@
reads as 'parseKey' reads it. GHC does not check it. A string that is no
key fails when the WM loads the config, with an error that names the
string and the place of its binding, and the rebuild keeps the WM that
runs.
-}
module WMonad.Keys (
    -- * Keys
    Key,
    key,
    KeyLiteral,
    (#),

    -- * Modifiers
    Modifiers,
    modKey,
    mod1,
    mod2,
    mod3,
    mod4,
    mod5,
    shift,
    ctrl,
    alt,
    noModifiers,
    (.|.),

    -- * Keysyms
    Keysym,
    module WMonad.Core.Keysyms,

    -- * Text at run time
    parseKey,
    KeyError,
    keyErrorMessage,
) where

import Data.Bits ((.|.))
import WMonad.Core.Key (
    Key,
    KeyError,
    KeyLiteral,
    Keysym,
    Modifiers,
    alt,
    ctrl,
    key,
    keyErrorMessage,
    mod1,
    mod2,
    mod3,
    mod4,
    mod5,
    modKey,
    noModifiers,
    parseKey,
    shift,
    (#),
 )
import WMonad.Core.Keysyms hiding (KeysymNamed, keysymNames)
