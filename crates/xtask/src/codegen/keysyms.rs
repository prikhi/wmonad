//! The keysym generator: libxkbcommon's `xkbcommon-keysyms.h` in, the
//! keysym names of a config's keys out (ADR 0032).
//!
//! `just gen` reads the header that the dev shell names in
//! [`HEADER_VAR`]. Each `#define XKB_KEY_` line becomes an `xK_` name, an
//! entry of the table that `parseKey` reads and an equation of the type
//! family that `key` checks its string with, all in one module of
//! `wmonad:core`. The test suite gets every name in each form of a key, so
//! a test holds the two parsers to the same list.

use std::fmt::Write as _;
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use super::File;
use crate::regexes::pattern;

/// The variable that names the header's path. The dev shell and the
/// `wmonad-gen` check set it to the header of the flake's libxkbcommon.
pub(crate) const HEADER_VAR: &str = "WMONAD_XKB_KEYSYMS";

/// The generated core module, from the repository root.
pub(crate) const CORE_OUT: &str = "haskell/wmonad/core/WMonad/Core/Keysyms.hs";

/// The generated test module, from the repository root.
pub(crate) const TEST_OUT: &str = "haskell/wmonad/test/WMonad/Test/Keysyms.hs";

/// A line that defines a keysym: its name, its value in hex, then
/// nothing or a C comment.
static DEFINE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^#define XKB_KEY_([A-Za-z0-9_]+)\s+0x([0-9a-fA-F]{1,8})\s*(/\*.*\*/\s*)?$")
});

/// What the generator reads from the header: its keysyms, and the
/// copyright notices that cover them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    /// The keysyms, in the header's order.
    pub(crate) keysyms: Vec<Keysym>,
    /// Each C comment of several lines that holds a copyright notice, as
    /// its lines.
    pub(crate) notices: Vec<Vec<String>>,
}

/// One keysym of the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keysym {
    /// Its name without the `XKB_KEY_` prefix, such as `Return`.
    pub(crate) name: String,
    /// Its value.
    pub(crate) value: u32,
}

/// Why the header gave no list of keysyms.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum KeysymError {
    /// A line defines a keysym in a shape the generator does not read.
    #[error(
        "line {line} defines a keysym in a shape the generator does not read: {text:?}; teach crates/xtask/src/codegen/keysyms.rs the shape"
    )]
    Shape {
        /// The line's number, from 1.
        line: usize,
        /// The line.
        text: String,
    },
    /// Two lines define the same name.
    #[error("line {line} defines XKB_KEY_{name} a second time")]
    Twice {
        /// The second line's number, from 1.
        line: usize,
        /// The name.
        name: String,
    },
    /// No line defines a keysym, so the file is not the keysym header.
    #[error("the file defines no XKB_KEY_ keysym: name libxkbcommon's xkbcommon-keysyms.h")]
    Empty,
}

/// The keysyms that `header` defines, in its order, and its notices. A
/// line that starts with `#define XKB_KEY_` and has another shape is
/// refused, so a new shape in a later header is never skipped.
///
/// # Errors
///
/// Fails on a define line of another shape, a name defined twice, or a
/// header with no keysym.
pub(crate) fn parse(header: &str) -> Result<Header, KeysymError> {
    let mut keysyms: Vec<Keysym> = Vec::new();
    let mut notices = Vec::new();
    let mut comment: Option<Vec<String>> = None;
    for (index, line) in header.lines().enumerate() {
        if let Some(lines) = comment.as_mut() {
            lines.push(line.trim_end().to_owned());
            if line.contains("*/") {
                if lines.iter().any(|l| l.contains("Copyright")) {
                    notices.extend(comment.take());
                }
                comment = None;
            }
            continue;
        }
        if line.starts_with("/*") && !line.contains("*/") {
            comment = Some(vec![line.trim_end().to_owned()]);
            continue;
        }
        if !line.starts_with("#define XKB_KEY_") {
            continue;
        }
        let shape = || KeysymError::Shape {
            line: index + 1,
            text: line.to_owned(),
        };
        let found = DEFINE.captures(line).ok_or_else(shape)?;
        let name = found[1].to_owned();
        let value = u32::from_str_radix(&found[2], 16).ok().ok_or_else(shape)?;
        if keysyms.iter().any(|k| k.name == name) {
            return Err(KeysymError::Twice {
                line: index + 1,
                name,
            });
        }
        keysyms.push(Keysym { name, value });
    }
    if keysyms.is_empty() {
        return Err(KeysymError::Empty);
    }
    Ok(Header { keysyms, notices })
}

/// The header's notices as Haskell line comments, to head a generated
/// module.
fn notices(header: &Header) -> String {
    let mut text = String::from(
        "-- The keysym names in this module come from libxkbcommon's\n-- xkbcommon-keysyms.h, under these notices:\n",
    );
    for notice in &header.notices {
        text.push_str("--\n");
        for line in notice {
            if line.is_empty() {
                text.push_str("--\n");
            } else {
                writeln!(text, "-- {line}").unwrap_or_default();
            }
        }
    }
    text.push('\n');
    text
}

/// The core module: the `xK_` names, the table of names and the type
/// family of names.
pub(crate) fn emit_core(header: &Header) -> File {
    let keysyms = &header.keysyms;
    let mut text = notices(header);
    text.push_str(
        "{-# LANGUAGE OverloadedStrings #-}\n{-# LANGUAGE TypeFamilies #-}\n\n-- The names are xK_ and the keysym's name, as in xmonad, not camel case.\n{- HLINT ignore \"Use camelCase\" -}\n\n{- | The keysyms of xkbcommon, generated from libxkbcommon's\n@xkbcommon-keysyms.h@. The names are libxkbcommon's data, under the\nnotices at the top of this file (THIRD_PARTY.md).\n\nWritten by just gen. Do not edit: run it again.\n-}\nmodule WMonad.Core.Keysyms (\n    -- * Names\n    keysymNames,\n    KeysymNamed,\n\n    -- * Keysyms\n",
    );
    for k in keysyms {
        writeln!(text, "    xK_{},", k.name).unwrap_or_default();
    }
    text.push_str(
        ") where\n\nimport Data.Text (Text)\nimport GHC.TypeLits (Natural, Symbol)\nimport WMonad.Core.Keysym (Keysym (Keysym))\n\n-- | Each keysym name of xkbcommon with its keysym, in the header's order.\nkeysymNames :: [(Text, Keysym)]\nkeysymNames =\n",
    );
    for (i, k) in keysyms.iter().enumerate() {
        let lead = if i == 0 { "    [" } else { "    ," };
        writeln!(text, "{lead} (\"{}\", Keysym 0x{:x})", k.name, k.value).unwrap_or_default();
    }
    text.push_str(
        "    ]\n\n-- | The keysym of an xkbcommon keysym name, or nothing for a name that\n-- xkbcommon does not have.\ntype KeysymNamed :: Symbol -> Maybe Natural\ntype family KeysymNamed name where\n",
    );
    for k in keysyms {
        writeln!(text, "    KeysymNamed \"{}\" = 'Just {}", k.name, k.value).unwrap_or_default();
    }
    text.push_str("    KeysymNamed _ = 'Nothing\n");
    for k in keysyms {
        write!(
            text,
            "\n-- | The keysym @{}@.\nxK_{} :: Keysym\nxK_{} = Keysym 0x{:x}\n",
            k.name, k.name, k.name, k.value
        )
        .unwrap_or_default();
    }
    File {
        name: CORE_OUT.to_owned(),
        text,
    }
}

/// The test module: each keysym as the plain call reads it and as the
/// combinators build it.
pub(crate) fn emit_test(header: &Header) -> File {
    let keysyms = &header.keysyms;
    let mut text = notices(header);
    text.push_str(
        "{-# LANGUAGE OverloadedStrings #-}\n{-# LANGUAGE RequiredTypeArguments #-}\n\n{- | Every keysym of xkbcommon in two forms of a key, generated from\nlibxkbcommon's @xkbcommon-keysyms.h@.\n\nWritten by just gen. Do not edit: run it again.\n-}\nmodule WMonad.Test.Keysyms (\n    Forms (..),\n    everyKeysym,\n) where\n\nimport Data.Bits (zeroBits)\nimport Data.Kind (Type)\nimport Data.Text (Text)\nimport WMonad.Core.Key (Key, key, (#))\nimport WMonad.Core.Keysyms\n\n-- | One keysym in two forms of a key, with no modifiers.\ntype Forms :: Type\ndata Forms = Forms\n    { formsName :: Text\n    -- ^ The keysym's name.\n    , formsText :: Text\n    -- ^ The text of the key: the name in angle brackets, or the character of a one-character name.\n    , formsCall :: Key\n    -- ^ The key from the plain call.\n    , formsCombinators :: Key\n    -- ^ The key from the combinators, with the keysym's @xK_@ name.\n    }\n    deriving stock (Show)\n\n-- | Every keysym of the header, in its order.\neveryKeysym :: [Forms]\neveryKeysym =\n",
    );
    for (i, k) in keysyms.iter().enumerate() {
        let lead = if i == 0 { "    [" } else { "    ," };
        let written = written(&k.name);
        writeln!(
            text,
            "{lead} Forms \"{}\" \"{written}\" (key \"{written}\") (zeroBits # xK_{})",
            k.name, k.name
        )
        .unwrap_or_default();
    }
    text.push_str("    ]\n");
    File {
        name: TEST_OUT.to_owned(),
        text,
    }
}

/// The text of a key with the keysym of `name` and no modifiers. A name of
/// one character is that character, since the two parsers refuse it in
/// angle brackets. Each such name of the header is a letter or a digit,
/// which stands for its own key.
fn written(name: &str) -> String {
    if name.chars().count() == 1 {
        name.to_owned()
    } else {
        format!("<{name}>")
    }
}

#[cfg(test)]
mod tests {
    use test_assert::assert_matches;

    use super::*;

    fn keysym(name: &str, value: u32) -> Keysym {
        Keysym {
            name: name.to_owned(),
            value,
        }
    }

    #[test]
    fn parse_reads_each_shape_of_a_define_line() {
        let header = "#ifndef _XKBCOMMON_KEYSYMS_H\n#define _XKBCOMMON_KEYSYMS_H\n/*\n *     #define XKB_KEY_space                 0x0020  // U+0020 SPACE\n */\n#define XKB_KEY_NoSymbol                    0x000000  /* Special KeySym */\n#define XKB_KEY_Pointer_DblClick1             0xfeef\n#define XKB_KEY_Return                        0xff0d  \n#define XKB_KEY_nacute                        0x01f1  /* U+0144 LATIN SMALL LETTER N WITH ACUTE */\n#define XKB_KEY_opentribulletdown             0x0ae4  /*(U+25BD WHITE DOWN-POINTING TRIANGLE)*/\n#define XKB_KEY_KP_Space                      0xff80  /*<U+0020 SPACE>*/\n#define XKB_KEY_quoteleft                     0x0060  /* deprecated */\n#define XKB_KEY_XF86CameraLeft            0x10081219      /* v2.6.39 KEY_CAMERA_LEFT */\n#define XKB_KEY_3270_Duplicate                0xFD01\n#endif\n";
        assert_eq!(
            parse(header).unwrap().keysyms,
            [
                keysym("NoSymbol", 0),
                keysym("Pointer_DblClick1", 0xfeef),
                keysym("Return", 0xff0d),
                keysym("nacute", 0x01f1),
                keysym("opentribulletdown", 0x0ae4),
                keysym("KP_Space", 0xff80),
                keysym("quoteleft", 0x0060),
                keysym("XF86CameraLeft", 0x1008_1219),
                keysym("3270_Duplicate", 0xfd01),
            ]
        );
    }

    #[test]
    fn parse_refuses_a_define_line_of_another_shape() {
        for line in [
            "#define XKB_KEY_a 97",
            "#define XKB_KEY_a 0x61 // U+0061",
            "#define XKB_KEY_a 0x61 /* open",
            "#define XKB_KEY_a 0x123456789",
            "#define XKB_KEY_a-b 0x61",
            "#define XKB_KEY_ 0x61",
        ] {
            let header = format!("#define XKB_KEY_b 0x62\n{line}\n");
            assert_eq!(
                parse(&header).map(|h| h.keysyms),
                Err(KeysymError::Shape {
                    line: 2,
                    text: line.to_owned(),
                }),
                "{line}"
            );
        }
    }

    #[test]
    fn parse_refuses_a_name_defined_twice() {
        assert_matches!(
            "the header with a name twice",
            parse("#define XKB_KEY_a 0x61\n#define XKB_KEY_b 0x62\n#define XKB_KEY_a 0x41\n"),
            Err(KeysymError::Twice { line: 3, name }) if name == "a"
        );
    }

    #[test]
    fn parse_refuses_a_file_with_no_keysym() {
        assert_eq!(
            parse("#define XKB_MOD_NAME_SHIFT \"Shift\"\n").map(|h| h.keysyms),
            Err(KeysymError::Empty)
        );
    }

    #[test]
    fn parse_keeps_each_comment_of_several_lines_that_holds_a_copyright() {
        let header = "/* This file is autogenerated. */\n/**\n * @file\n */\n#define XKB_KEY_a 0x61\n/******\nCopyright 1987  The Open Group\n\nPermission to use.   \n******/\n/*\n * Keysyms of a vendor.\n */\n#define XKB_KEY_b 0x62\n/*\n * Copyright (c) 1991, a vendor\n */\n";
        assert_eq!(
            parse(header).unwrap().notices,
            [
                vec![
                    "/******",
                    "Copyright 1987  The Open Group",
                    "",
                    "Permission to use.",
                    "******/"
                ],
                vec!["/*", " * Copyright (c) 1991, a vendor", " */"],
            ]
        );
    }

    /// Two keysyms under two notices.
    fn sample() -> Header {
        Header {
            keysyms: vec![keysym("a", 0x61), keysym("XF86AudioMute", 0x1008_ff12)],
            notices: vec![
                vec![
                    "/****".to_owned(),
                    "Copyright 1987  The Open Group".to_owned(),
                    String::new(),
                    "****/".to_owned(),
                ],
                vec![
                    "/*".to_owned(),
                    " * Copyright (c) 1991, a vendor".to_owned(),
                    " */".to_owned(),
                ],
            ],
        }
    }

    #[test]
    fn the_core_module_holds_each_keysym_in_each_of_its_forms() {
        insta::assert_snapshot!("Keysyms.hs", emit_core(&sample()).text);
    }

    #[test]
    fn the_test_module_holds_each_keysym_in_two_forms_of_a_key() {
        insta::assert_snapshot!("TestKeysyms.hs", emit_test(&sample()).text);
    }
}
