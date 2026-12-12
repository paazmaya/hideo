//! Markdown profile and Typst emission.
//!
//! [`emit`] turns parsed Markdown into Typst source, [`escape`] makes arbitrary text safe
//! for Typst markup, [`tables`] lays out and emits tables, and [`lead`] detects lead-in
//! labels. Everything Markdown-related lives under this module.

pub mod emit;
pub mod escape;
pub mod lead;
pub mod tables;

use pulldown_cmark::Options;

/// [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) parser options for the
/// supported Markdown profile.
///
/// Tables and heading attributes (`{#id}`) are real features. The other extensions
/// (strikethrough, footnotes, task lists, definition lists, super/subscript) are enabled
/// **only to detect them** so the emitter can raise an error naming page and line instead of
/// silently mis-rendering. Smart punctuation, math and metadata blocks stay off.
pub fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_DEFINITION_LIST
        | Options::ENABLE_SUPERSCRIPT
        | Options::ENABLE_SUBSCRIPT
}
