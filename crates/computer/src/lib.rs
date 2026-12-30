//! Desktop observation for `SomniQ` computer use.
//!
//! The helper answers "what can a model see in a window, how long does
//! reading it take, and which explicitly approved UIA actions are supported"
//! on real Windows apps. The desktop host owns user consent and only exposes
//! the general action path after a short-lived control grant; the legacy probe
//! remains limited to the R0 fixture window.
//!
//! - [`snapshot`]: platform-independent tree model, element numbering, and
//!   the text rendering a text-only model would receive.
//! - [`policy`]: app tiers as adjusted by the rollout plan.
//! - `platform::windows` (Windows only): window enumeration and UI
//!   Automation, with every `unsafe` call confined to one audited module.

pub mod image;
pub mod platform;
pub mod policy;
pub mod protocol;
pub mod snapshot;
