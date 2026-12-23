//! The schema's names as the names of generated types and values, shared by
//! the Rust and the Haskell emitters.

/// The generated module that holds the protocol version, beside the
/// families' modules: `version` in Rust, `Version` in Haskell. No family
/// may take its name (`check.rs`).
pub(crate) const VERSION_MODULE: &str = "version";

/// The Rust module of the strategies for property tests, beside the
/// families' modules. No family may take its name (`check.rs`).
pub(crate) const ARBITRARY_MODULE: &str = "arbitrary";

/// `Window.Rect` as a type name: `WindowRect`.
pub(crate) fn type_name(name: &str) -> String {
    name.split('.').collect()
}

/// `snake_case` or `SCREAMING_CASE` as `PascalCase`.
pub(crate) fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let lower = part.to_lowercase();
            let mut chars = lower.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect()
}

/// `EverythingInner` as the prefix of its Haskell fields: `everythingInner`.
pub(crate) fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(chars).collect()
    })
}

/// An enum value's own name: `KIND_DIALOG` of the enum `Kind`, or of a
/// nested `Window.Kind`, as `Dialog`. A value without the enum's prefix
/// keeps its whole name.
pub(crate) fn value_case(enumeration: &str, value: &str) -> String {
    let last = enumeration.rsplit('.').next().unwrap_or(enumeration);
    let prefix = format!("{}_", to_screaming(last));
    pascal(value.strip_prefix(&prefix).unwrap_or(value))
}

/// `WindowRect` as `window_rect`, a Rust function name.
pub(crate) fn snake(name: &str) -> String {
    to_screaming(name).to_lowercase()
}

/// `WindowKind` as `WINDOW_KIND`, the prefix of its values' names.
fn to_screaming(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_uppercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_type_and_value_names() {
        assert_eq!(type_name("Window.Rect"), "WindowRect");
        assert_eq!(pascal("KIND_DIALOG"), "KindDialog");
        assert_eq!(pascal("new_window"), "NewWindow");
        assert_eq!(to_screaming("WindowKind"), "WINDOW_KIND");
        assert_eq!(snake("WindowRect"), "window_rect");
        assert_eq!(value_case("Kind", "KIND_DIALOG"), "Dialog");
        assert_eq!(value_case("Window.Kind", "KIND_NORMAL"), "Normal");
        assert_eq!(value_case("Kind", "OTHER"), "Other");
    }
}
