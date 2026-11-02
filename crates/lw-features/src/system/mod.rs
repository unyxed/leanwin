//! Read-only reports about Windows system storage (milestone M5).
//!
//! Why it exists: the System screen and the `system.*` rules need to understand what Windows'
//! own tools print, and to fail closed when they cannot (SAFETY S7).

pub mod drivers;
pub mod shadows;
pub mod sleep;
pub mod store;

pub use drivers::{
    DriverListError, DriverPackage, older_versions, parse_driver_list, recheck_driver, target_for,
};
pub use shadows::{
    CopyCounts, ShadowError, ShadowStorage, count_shadow_copies, parse_shadow_storage,
};
pub use sleep::{SleepError, SleepStates, parse_sleep_states};
pub use store::{StoreReport, StoreReportError, parse_store_report};
