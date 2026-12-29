# Version history for hideo (秀雄)

Notable changes to Hideo (秀雄), following
[Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

## `v0.3.0` (2026-12-12)

- Removed the `native-diagrams` Cargo feature flag; the in-process `merman` and
  `mermaid-rs-renderer` diagram backends are now always compiled in.
- Added `hideo init` to write the complete annotated `hideo.toml`; the reference file is
  embedded in the binary at build time and existing files require `--force` to replace.
- Expanded command help with defaults and allowed values, and added
  `hideo build --diagram-command COMMAND` to override the external renderer executable.
- The minimum supported Rust version is now 1.95.
- **Breaking:** diagrams now use the embedded `sekien` WebView backend by default. The former
  `native` backend is replaced by two always-compiled pure-Rust backends: `merman`
  (`backend = "merman"`) and `mermaid-rs-renderer` (`backend = "mermaid-rs"`); the
  `native_only` option is removed. mmdc-compatible external renderers remain available with
  `backend = "external"`. Hideo no longer implements the `gazu` Pandoc-filter protocol.

## `v0.2.0` (2026-12-07)

- **Breaking:** native flowchart and state diagram rendering is now enabled by default. Other
  diagram types use `gazu` by default; configure `[diagrams].command` to use another external
  renderer, or set `backend = "external"` to route every diagram through it.
- Contents entries and PDF bookmarks now follow the source directory nesting.
- Cover subtitles can be overridden per tier with `[tier.<name>] subtitle = "..."`, while the
  shared `[cover] subtitle` remains the fallback. The cover text is also inset and vertically
  positioned at the lower golden cut.
- Warning codes can be suppressed in `[diagnostics]` with `suppress_warnings`, for example
  `suppress_warnings = ["W009"]` to omit warnings about non-descriptive link text.
- Frontmatter uses YAML syntax. Missing or empty required `title` and `hero` values stop the
  affected tier without producing a PDF.

## `v0.1.0` (2026-11-22)

- Rebuilt in Rust as a standalone `hideo` binary with `build`, `check` and `list` commands;
  the Typst compiler and PDF exporter are embedded, and Windows has an installer.
- `--verbosity error|warning|info|debug` controls human-readable output; `-q` and `-v`
  remain aliases for `error` and `debug`.
- Strict Markdown profile with errors that name the page and line.
- Page-qualified heading labels, cross-page links, an unresolved-link report and
  `--deny-unresolved`.
- Cover, contents page with page numbers, hero images (scaled, cached, placeholders),
  tables with a repeating header row, lead-in paragraphs, external-link marker.
- Mermaid diagrams through an `mmdc`-compatible command, with a disk cache, a timeout and
  checks of the result, plus direct support for the `gazu` Pandoc-filter protocol;
  optional in-process renderer (`native-diagrams` feature) for flowchart and state diagrams.
- Tagged PDF with PDF/UA-1 validation on by default, table header cells (`TH`, column scope),
  decorative images as artifacts, alt text, document language and outline.
- Reproducible output from `SOURCE_DATE_EPOCH`.
- Gantt charts no longer give font notices: generic `font-family` attributes in diagrams are
  pointed at the embedded fonts.
