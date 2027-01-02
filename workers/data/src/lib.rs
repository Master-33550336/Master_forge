#![forbid(unsafe_code)]
//! Data worker.

pub mod counts;
pub mod order;
pub mod records;
pub mod shards;
mod worker;
pub use worker::DataWorker;
pub mod prediction;
