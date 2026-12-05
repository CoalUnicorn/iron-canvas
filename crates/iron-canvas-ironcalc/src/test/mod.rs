//! Crate tests that use the shared fixtures in [`crate::test_utils`].

mod cf_fixture;
#[cfg(not(target_arch = "wasm32"))]
mod cf_round_trip;
mod compiler;
mod fixtures;
mod text_metrics;
mod text_spill;
