//! App-specific components shared by screens. Each is a `RenderOnce` builder that implements
//! `Styled`, so callers adjust layout and spacing (`.w_full()`, `.p_2()`) without new variants.

mod empty_state;
mod status_dot;

pub use empty_state::EmptyState;
pub use status_dot::{DotStatus, StatusDot};
