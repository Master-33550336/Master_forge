#![forbid(unsafe_code)]
//! Data worker.

pub mod counts;
pub mod records;
mod worker;
pub use worker::DataWorker;
