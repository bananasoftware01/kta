//! Framework-independent core and data adapters.
//!
//! Dependency direction: infrastructure -> application -> domain.
//! The binary composes these layers with the GPUI presentation layer.

pub mod application;
pub mod domain;
pub mod infrastructure;
