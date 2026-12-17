//! hideo: a standalone Rust CLI for building PDF books from Markdown, via the
//! [Typst](https://typst.app) typesetting system.
//!
//! The pipeline is: discover Markdown pages and images ([`discover`], [`page`],
//! [`frontmatter`], [`images`]), build a link map and diagnostic collector
//! ([`linkmap`], [`error`]), render [Mermaid](https://mermaid.js.org) diagrams
//! ([`diagrams`]), translate Markdown to Typst source ([`markdown`]), then compile
//! and write one PDF per tier ([`compile`], [`template`], [`build`]). [`config`]
//! parses `hideo.toml`, [`app`] wires the CLI subcommands together, and
//! [`report`]/[`logger`] handle output.

#![cfg_attr(coverage_nightly, feature(coverage_attribute))]
#![warn(missing_docs)]

// CLI/process and filesystem adapters are covered end-to-end by integration
// tests, while deterministic coverage is focused on portable transformations.
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod app;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod build;
pub mod cli;
// Typst/renderer/image crates are native integration boundaries. Host coverage
// measures the portable pipeline feeding those adapters; integration tests
// still execute them, but coverage(off) avoids unstable native error counters.
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod compile;
pub mod config;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod diagrams;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod discover;
pub mod error;
pub mod frontmatter;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod images;
pub mod init;
pub mod linkmap;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod logger;
pub mod markdown;
#[cfg_attr(coverage_nightly, coverage(off))]
pub mod page;
pub mod report;
pub mod template;
pub mod world;
