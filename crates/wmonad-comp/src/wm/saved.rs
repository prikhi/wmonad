//! The WM's saved state, which the compositor keeps across WM restarts
//! (`docs/architecture.md`, section 4.4).
//!
//! A WM sends its state in a `ManageFinish` when it changes, as opaque
//! bytes the compositor never reads. The compositor keeps the newest one
//! within the schema's state cap and hands it to the next WM in its first
//! `ManageStart`, so the new WM keeps every window's tags and order. A
//! state over the cap is refused with a warning, and the one before it
//! stays. A state past half the cap is kept with a warning, so the next
//! look at the cap has the sizes that came close.

use std::cell::RefCell;
use std::rc::Rc;

use tracing::warn;
use wmonad_proto::generated::session::STATE_CAP;

/// The newest state a WM saved, shared by the compositor's WM link and
/// each WM session. Its clones share it.
#[derive(Debug, Clone, Default)]
pub struct SavedState(Rc<RefCell<Option<Vec<u8>>>>);

impl SavedState {
    /// A copy of the newest state kept, for a WM that joins.
    #[must_use]
    pub fn current(&self) -> Option<Vec<u8>> {
        self.0.borrow().clone()
    }

    /// Keep the state a WM saved, unless it is over the state cap. A state
    /// past half the cap is kept with a warning.
    pub fn keep(&self, state: Vec<u8>) {
        let bytes = u64::try_from(state.len()).unwrap_or(u64::MAX);
        let cap = u64::from(STATE_CAP);
        if bytes > cap {
            warn!(
                bytes,
                cap,
                "the WM saved a state over the state cap; the compositor keeps the one before it"
            );
            return;
        }
        if bytes > cap / 2 {
            warn!(bytes, cap, "the WM saved a state past half the state cap");
        }
        *self.0.borrow_mut() = Some(state);
    }
}

#[cfg(test)]
mod tests {
    use test_assert::assert_none;

    use super::*;

    #[test]
    fn the_newest_state_within_the_cap_is_kept_and_shared() {
        let saved = SavedState::default();
        assert_none!("the state before any WM saved one", saved.current());
        let link = saved.clone();
        saved.keep(vec![1, 2, 3]);
        assert_eq!(link.current(), Some(vec![1, 2, 3]));
        saved.keep(vec![4]);
        assert_eq!(link.current(), Some(vec![4]));
    }

    #[test]
    fn a_state_over_the_cap_is_refused_and_the_one_before_stays() {
        let cap = usize::try_from(STATE_CAP).unwrap();
        let saved = SavedState::default();
        saved.keep(vec![7]);
        saved.keep(vec![0; cap + 1]);
        assert_eq!(saved.current(), Some(vec![7]));
        // Positive control: a state of exactly the cap is kept.
        saved.keep(vec![0; cap]);
        assert_eq!(saved.current().map(|state| state.len()), Some(cap));
    }
}
