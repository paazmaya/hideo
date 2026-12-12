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

pub mod app;
pub mod build;
pub mod cli;
pub mod compile;
pub mod config;
pub mod diagrams;
pub mod discover;
pub mod error;
pub mod frontmatter;
pub mod images;
pub mod init;
pub mod linkmap;
pub mod logger;
pub mod markdown;
pub mod page;
pub mod report;
pub mod template;
pub mod world;
