//! Delivers a batch of raw files as finished images. Decoding, the GPU, and encoding run as
//! separate stages so that none of them waits for another, while the files come out exactly as
//! if each photo had been exported on its own, one after the other.

mod batch;
mod error;
mod memory;
mod metadata;
mod orient;
mod original;
mod pipeline;
mod stages;

pub use batch::{Batch, Event, Extras, Job, Locate, NameGuard, Summary, Timings, run, run_serial};
pub use original::{Original, SidecarWriter};
pub use error::Error;
pub use memory::default_budget;
pub use metadata::image_metadata;
