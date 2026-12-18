//! The built-in [region effects](crate::core::region_effect::RegionEffect)
//! — the **recipe book**.
//!
//! These recipes are documented, tested, deterministic exemplars that define
//! the [RegionEffect](crate::core::region_effect::RegionEffect) contract by
//! example: they follow the crate's fixed-seed convention (no unseeded RNG)
//! and the shared blend character of the other terrain features.

pub mod mountain;
pub mod plateau;
