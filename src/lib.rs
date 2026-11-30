//! Core, data adapters and the GPUI presentation layer.
//!
//! Dependency direction: infrastructure -> application -> domain, and
//! ui -> application/domain. The binary only composes these layers.

pub mod application;
pub mod domain;
pub mod infrastructure;
pub mod ui;
