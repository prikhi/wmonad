//! The window registry: the compositor's windows by id, the one map
//! between Smithay's windows and wmonad's window ids (ADR 0043). The
//! compositor owns the facts about its windows (`docs/architecture.md`,
//! section 4.4), with or without a WM; the rest of it names a window by
//! its id alone.
//!
//! A window gets its id at its first commit, when the client has set its
//! title and app id, and keeps it for the session; no other window ever
//! gets that id.

use std::collections::BTreeMap;

use smithay::desktop::Window;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;

/// Every open window that has an id, by its id.
pub(crate) struct Windows {
    by_id: BTreeMap<u64, Window>,
    /// The id the next window gets.
    next: u64,
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            by_id: BTreeMap::new(),
            next: 1,
        }
    }
}

impl Windows {
    /// Give `window` the next id and return it, or none when it has one.
    pub(crate) fn add(&mut self, window: &Window) -> Option<u64> {
        if self.by_id.values().any(|known| known == window) {
            return None;
        }
        let id = self.next;
        self.next += 1;
        self.by_id.insert(id, window.clone());
        Some(id)
    }

    /// The open window with the id `id`.
    pub(crate) fn get(&self, id: u64) -> Option<&Window> {
        self.by_id.get(&id)
    }

    /// The id of the open window `window`, if it has one.
    pub(crate) fn id_of(&self, window: &Window) -> Option<u64> {
        self.by_id
            .iter()
            .find(|(_, known)| *known == window)
            .map(|(id, _)| *id)
    }

    /// The id and window of the open window whose toplevel is `surface`.
    pub(crate) fn by_surface(&self, surface: &WlSurface) -> Option<(u64, &Window)> {
        self.by_id
            .iter()
            .find(|(_, window)| is_toplevel_of(window, surface))
            .map(|(id, window)| (*id, window))
    }

    /// Forget the open window whose toplevel is `surface`, which closed,
    /// and return its id.
    pub(crate) fn remove_surface(&mut self, surface: &WlSurface) -> Option<u64> {
        let (id, _) = self.by_surface(surface)?;
        self.by_id.remove(&id);
        Some(id)
    }

    /// Whether the id `id` was given out: ids go out in order from 1 and
    /// never come back, so one from 1 up to the next is a window that
    /// opened, whether or not it is open now.
    pub(crate) const fn gave_out(&self, id: u64) -> bool {
        id >= 1 && id < self.next
    }

    /// Every open window with its id, in the order of the ids.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, &Window)> {
        self.by_id.iter().map(|(id, window)| (*id, window))
    }
}

/// Whether `window`'s toplevel is `surface`.
pub(crate) fn is_toplevel_of(window: &Window, surface: &WlSurface) -> bool {
    window.toplevel().is_some_and(|t| t.wl_surface() == surface)
}
