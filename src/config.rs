//! Configuration file (`hideo.toml`), see plan 7.4 and Appendix A.

use std::collections::{BTreeMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, WarningCode};

/// Default diagram theme, embedded so the binary works without the `assets/` folder.
pub const DEFAULT_DIAGRAM_THEME: &str = include_str!("../assets/mermaid-theme.json");

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub tiers: Vec<String>,
    #[serde(default)]
    pub tier: BTreeMap<String, TierConfig>,
    #[serde(default = "default_ignore_prefixes")]
    pub ignore_prefixes: Vec<String>,

    #[serde(default)]
    pub page: PageConfig,
    #[serde(default)]
    pub images: ImagesConfig,
    #[serde(default)]
    pub cover: CoverConfig,
    #[serde(default)]
    pub contents: ContentsConfig,
    #[serde(default)]
    pub diagrams: DiagramsConfig,
    #[serde(default)]
    pub build: BuildConfig,
    #[serde(default)]
    pub diagnostics: DiagnosticsConfig,
    #[serde(default)]
    pub links: LinksConfig,

    /// Required: the document language is never silently English (decision D11).
    pub book: BookConfig,
    #[serde(default)]
    pub accessibility: AccessibilityConfig,

    /// Directory of the config file; relative paths in the file resolve against it.
    #[serde(skip)]
    pub base_dir: Utf8PathBuf,
}

fn default_ignore_prefixes() -> Vec<String> {
    vec!["_".to_string(), ".".to_string()]
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct PageConfig {
    pub width_mm: f64,
    pub margin_x_mm: f64,
    pub margin_y_mm: f64,
    pub hero_height_mm: f64,
}

impl Default for PageConfig {
    fn default() -> Self {
        Self {
            width_mm: 210.0,
            margin_x_mm: 20.0,
            margin_y_mm: 18.0,
            hero_height_mm: 118.125,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ImagesConfig {
    pub dpi: u32,
    pub jpeg_quality: u8,
    pub contents_hero: Option<String>,
    pub cover_pattern: String,
}

impl Default for ImagesConfig {
    fn default() -> Self {
        Self {
            dpi: 200,
            jpeg_quality: 70,
            contents_hero: None,
            cover_pattern: "images/cover_front_{tier}.png".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct CoverConfig {
    pub title: String,
    pub author: String,
    #[serde(alias = "tier_line")]
    pub subtitle: String,
    pub panel_width_mm: f64,
    #[serde(alias = "panel_offset_mm")]
    pub panel_margin_mm: f64,
}

impl Default for CoverConfig {
    fn default() -> Self {
        Self {
            title: String::new(),
            author: String::new(),
            subtitle: "{Tier} course material".to_string(),
            panel_width_mm: 170.0,
            panel_margin_mm: 20.0,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct TierConfig {
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct ContentsConfig {
    pub columns: usize,
    /// Heading of the contents page (translate it for non-English books).
    pub title: String,
}

impl Default for ContentsConfig {
    fn default() -> Self {
        Self {
            columns: 2,
            title: "Contents".to_string(),
        }
    }
}

/// Diagram rendering backend selected by `[diagrams] backend` or `--diagrams`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DiagramBackendConfig {
    #[default]
    Sekien,
    Merman,
    #[serde(rename = "mermaid-rs")]
    MermaidRs,
    External,
    Off,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct DiagramsConfig {
    /// `sekien` (default), `merman`, `mermaid-rs`, `external` or `off`.
    pub backend: DiagramBackendConfig,
    pub command: String,
    pub args: Vec<String>,
    pub timeout_s: u64,
    /// Path to a Mermaid config JSON. When absent the embedded default theme is used.
    pub theme: Option<String>,
}

impl Default for DiagramsConfig {
    fn default() -> Self {
        Self {
            backend: DiagramBackendConfig::Sekien,
            command: "mmdc".to_string(),
            args: [
                "-i", "{input}", "-o", "{output}", "-c", "{theme}", "-e", "svg",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            timeout_s: 30,
            theme: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct BuildConfig {
    /// Relative to the output folder (plan 7.6).
    pub cache_dir: String,
}

impl Default for BuildConfig {
    fn default() -> Self {
        Self {
            cache_dir: ".hideo-cache".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct DiagnosticsConfig {
    pub warnings_as_errors: bool,
    pub suppress_warnings: Vec<WarningCode>,
}

impl DiagnosticsConfig {
    pub fn suppresses(&self, code: WarningCode) -> bool {
        self.suppress_warnings.contains(&code)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct LinksConfig {
    /// Convert bare email addresses in Markdown text into `mailto:` PDF links.
    pub auto_mailto: bool,
}

impl Default for LinksConfig {
    fn default() -> Self {
        Self { auto_mailto: true }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BookConfig {
    pub lang: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct AccessibilityConfig {
    pub tagged: bool,
    pub pdf_ua: bool,
}

impl Default for AccessibilityConfig {
    fn default() -> Self {
        Self {
            tagged: true,
            pdf_ua: true,
        }
    }
}

impl Config {
    /// Parse a config from TOML text. `base_dir` is the directory relative paths resolve against.
    pub fn from_toml(text: &str, base_dir: &Utf8Path) -> Result<Self, ConfigError> {
        Self::from_toml_with_diagram_command(text, base_dir, None)
    }

    pub(crate) fn from_toml_with_diagram_command(
        text: &str,
        base_dir: &Utf8Path,
        diagram_command: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let mut config: Config =
            toml::from_str(text).map_err(|e| ConfigError(format!("invalid configuration: {e}")))?;
        config.base_dir = base_dir.to_owned();
        if let Some(command) = diagram_command {
            config.diagrams.command = command.to_string();
        }
        config.validate().map_err(|errors| {
            ConfigError(format!("invalid configuration:\n  {}", errors.join("\n  ")))
        })?;
        Ok(config)
    }

    /// Load the config file at `path`.
    pub fn load(path: &Utf8Path) -> Result<Self, ConfigError> {
        Self::load_with_diagram_command(path, None)
    }

    pub(crate) fn load_with_diagram_command(
        path: &Utf8Path,
        diagram_command: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| ConfigError(format!("cannot read config file {path}: {e}")))?;
        let base = path
            .parent()
            .filter(|p| !p.as_str().is_empty())
            .unwrap_or(Utf8Path::new("."));
        Self::from_toml_with_diagram_command(&text, base, diagram_command)
            .map_err(|e| ConfigError(format!("{path}: {}", e.0)))
    }

    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if self.tiers.is_empty() {
            errors.push("tiers must not be empty".to_string());
        }
        let mut seen = HashSet::new();
        for tier in &self.tiers {
            if tier.is_empty() || tier == "." || tier == ".." {
                errors.push(format!("tier '{tier}' is not a valid folder name"));
            } else if tier.contains('/') || tier.contains('\\') {
                errors.push(format!("tier '{tier}' must not contain path separators"));
            }
            if !seen.insert(tier.as_str()) {
                errors.push(format!("duplicate tier '{tier}'"));
            }
        }
        for tier in self.tier.keys() {
            if !seen.contains(tier.as_str()) {
                errors.push(format!(
                    "tier configuration '{tier}' does not match any configured tier"
                ));
            }
        }

        if self.page.width_mm <= 2.0 * self.page.margin_x_mm {
            errors.push("page.width_mm must be greater than 2 * page.margin_x_mm".to_string());
        }
        if !(1..=100).contains(&self.images.jpeg_quality) {
            errors.push("images.jpeg_quality must be between 1 and 100".to_string());
        }
        if !(72..=600).contains(&self.images.dpi) {
            errors.push("images.dpi must be between 72 and 600".to_string());
        }
        if self.contents.columns == 0 || self.contents.columns > 4 {
            errors.push("contents.columns must be between 1 and 4".to_string());
        }
        if self.cover.title.trim().is_empty() {
            errors.push("cover.title must not be empty (it becomes the PDF title)".to_string());
        }
        if !self.cover.panel_width_mm.is_finite() || self.cover.panel_width_mm <= 0.0 {
            errors.push("cover.panel_width_mm must be finite and greater than 0".to_string());
        }
        if !self.cover.panel_margin_mm.is_finite() || self.cover.panel_margin_mm < 0.0 {
            errors.push("cover.panel_margin_mm must be finite and non-negative".to_string());
        }
        if self.cover.panel_width_mm + 2.0 * self.cover.panel_margin_mm > self.page.width_mm {
            errors.push(
                "cover.panel_width_mm plus two panel margins must fit within page.width_mm"
                    .to_string(),
            );
        }
        if 2.0 * self.cover.panel_margin_mm >= 297.0 {
            errors.push("cover.panel_margin_mm must be less than half the page height".to_string());
        }
        if self.diagrams.backend == DiagramBackendConfig::External
            && self.diagrams.command.trim().is_empty()
        {
            errors
                .push("diagrams.command must not be empty with backend = \"external\"".to_string());
        }
        if self.accessibility.pdf_ua && !self.accessibility.tagged {
            errors.push(
                "accessibility.pdf_ua = true requires accessibility.tagged = true".to_string(),
            );
        }
        if !is_valid_lang(&self.book.lang) {
            errors.push(format!(
                "book.lang '{}' is not a valid BCP 47 language tag (e.g. \"fi\", \"en-GB\")",
                self.book.lang
            ));
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Path of the cover image for a tier (relative to the config file).
    pub fn cover_path(&self, tier: &str) -> Utf8PathBuf {
        self.base_dir
            .join(self.images.cover_pattern.replace("{tier}", tier))
    }

    pub fn contents_hero_path(&self) -> Option<Utf8PathBuf> {
        self.images
            .contents_hero
            .as_ref()
            .map(|p| self.base_dir.join(p))
    }

    pub fn theme_path(&self) -> Option<Utf8PathBuf> {
        self.diagrams.theme.as_ref().map(|p| self.base_dir.join(p))
    }

    /// Text width in points (1 mm = 2.834645669 pt).
    pub fn text_width_pt(&self) -> f64 {
        (self.page.width_mm - 2.0 * self.page.margin_x_mm) * MM_TO_PT
    }

    /// Text height in points (the pages are A4, 297 mm).
    pub fn text_height_pt(&self) -> f64 {
        (297.0 - 2.0 * self.page.margin_y_mm) * MM_TO_PT
    }

    pub fn tier_subtitle(&self, tier: &str) -> String {
        let subtitle = self
            .tier
            .get(tier)
            .and_then(|config| config.subtitle.as_deref())
            .unwrap_or(&self.cover.subtitle);
        subtitle
            .replace("{Tier}", &capitalize(tier))
            .replace("{tier}", tier)
    }
}

pub const MM_TO_PT: f64 = 2.834_645_669;

pub fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Convert a directory name into a human-readable TOC section name.
pub fn section_title(name: &str) -> String {
    let without_number = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let title: String = without_number
        .trim_start_matches(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .chars()
        .map(|c| if c == '-' || c == '_' { ' ' } else { c })
        .collect();
    capitalize(
        title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str(),
    )
}

/// Two or three ASCII letters, optionally followed by subtags of 2-8 alphanumerics
/// (script or region). This is the subset Typst's `text(lang: ...)` accepts.
fn is_valid_lang(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let lang = parts.next().unwrap_or("");
    if !(2..=3).contains(&lang.len()) || !lang.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    if rest.len() > 2 {
        return false;
    }
    rest.iter()
        .all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
tiers = ["required"]
[book]
lang = "fi"
[cover]
title = "T"
"#;

    fn load(text: &str) -> Result<Config, ConfigError> {
        Config::from_toml(text, Utf8Path::new("cfg"))
    }

    #[test]
    fn test_config_defaults() {
        let c = load(MINIMAL).unwrap();
        assert_eq!(c.page.width_mm, 210.0);
        assert_eq!(c.cover.panel_width_mm, 170.0);
        assert_eq!(c.cover.panel_margin_mm, 20.0);
        assert_eq!(c.images.jpeg_quality, 70);
        assert_eq!(c.contents.columns, 2);
        assert!(c.accessibility.pdf_ua && c.accessibility.tagged);
        assert_eq!(c.ignore_prefixes, vec!["_", "."]);
        assert_eq!(c.build.cache_dir, ".hideo-cache");
        assert_eq!(c.diagrams.backend, DiagramBackendConfig::Sekien);
        assert_eq!(c.diagrams.command, "mmdc");
        assert!(c.links.auto_mailto);
        assert!(c.diagnostics.suppress_warnings.is_empty());
    }

    #[test]
    fn only_external_backend_requires_a_command() {
        load(&format!(
            "{MINIMAL}\n[diagrams]\nbackend = \"merman\"\ncommand = \"\"\n"
        ))
        .unwrap();

        load(&format!(
            "{MINIMAL}\n[diagrams]\nbackend = \"mermaid-rs\"\ncommand = \"\"\n"
        ))
        .unwrap();

        let err = load(&format!(
            "{MINIMAL}\n[diagrams]\nbackend = \"external\"\ncommand = \"\"\n"
        ))
        .unwrap_err();
        assert!(err.0.contains("backend = \"external\""), "{}", err.0);
    }

    #[test]
    fn diagram_backend_names_parse_and_native_is_rejected() {
        for (name, expected) in [
            ("sekien", DiagramBackendConfig::Sekien),
            ("merman", DiagramBackendConfig::Merman),
            ("mermaid-rs", DiagramBackendConfig::MermaidRs),
            ("external", DiagramBackendConfig::External),
            ("off", DiagramBackendConfig::Off),
        ] {
            let c = load(&format!(
                "{MINIMAL}\n[diagrams]\nbackend = \"{name}\"\ncommand = \"mmdc\"\n"
            ))
            .unwrap();
            assert_eq!(c.diagrams.backend, expected, "{name}");
        }

        let err = load(&format!("{MINIMAL}\n[diagrams]\nbackend = \"native\"\n")).unwrap_err();
        assert!(err.0.contains("native"), "{}", err.0);
    }

    #[test]
    fn cli_diagram_command_is_applied_before_validation() {
        let text = format!("{MINIMAL}\n[diagrams]\nbackend = \"external\"\ncommand = \"\"\n");
        let config =
            Config::from_toml_with_diagram_command(&text, Utf8Path::new("."), Some("mmdc"))
                .unwrap();
        assert_eq!(config.diagrams.command, "mmdc");
    }

    #[test]
    fn load_reports_invalid_config_after_cli_override() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("hideo.toml");
        std::fs::write(&path, "not valid TOML").unwrap();
        let path = Utf8Path::from_path(&path).unwrap();
        let error = Config::load_with_diagram_command(path, Some("mmdc")).unwrap_err();
        assert!(error.0.contains("hideo.toml"));
    }

    #[test]
    fn test_warning_suppression_config() {
        let c = load(&format!(
            "{MINIMAL}\n[diagnostics]\nsuppress_warnings = [\"W009\"]\n"
        ))
        .unwrap();
        assert!(c.diagnostics.suppresses(WarningCode::W009));
        assert!(!c.diagnostics.suppresses(WarningCode::W008));

        let err = load(&format!(
            "{MINIMAL}\n[diagnostics]\nsuppress_warnings = [\"W999\"]\n"
        ))
        .unwrap_err();
        assert!(err.0.contains("W999"), "{}", err.0);
    }

    #[test]
    fn test_auto_mailto_config_can_be_disabled() {
        let c = load(&format!("{MINIMAL}\n[links]\nauto_mailto = false\n")).unwrap();
        assert!(!c.links.auto_mailto);
    }

    #[test]
    fn test_config_unknown_key_errors() {
        let err = load(&format!("{MINIMAL}\n[page]\nwidht_mm = 1\n")).unwrap_err();
        assert!(err.0.contains("widht_mm"), "{}", err.0);
        let err = load(&format!("bogus = 1\n{MINIMAL}")).unwrap_err();
        assert!(err.0.contains("bogus"), "{}", err.0);
    }

    #[test]
    fn test_config_missing_book_lang_exits_2() {
        let err = load("tiers = [\"a\"]\n[cover]\ntitle = \"T\"\n").unwrap_err();
        assert!(err.0.contains("book"), "{}", err.0);
        let err = load("tiers = [\"a\"]\n[book]\n[cover]\ntitle = \"T\"\n").unwrap_err();
        assert!(err.0.contains("lang"), "{}", err.0);
    }

    #[test]
    fn test_config_invalid_book_lang_exits_2() {
        for bad in ["", "e", "english", "EN", "en_GB", "en-", "en-a"] {
            let text = MINIMAL.replace("\"fi\"", &format!("\"{bad}\""));
            let err = load(&text).unwrap_err();
            assert!(err.0.contains("book.lang"), "{bad}: {}", err.0);
        }
        for good in ["fi", "en-GB", "zh-Hans", "fil", "sr-Latn-RS"] {
            let text = MINIMAL.replace("\"fi\"", &format!("\"{good}\""));
            load(&text).unwrap_or_else(|e| panic!("{good}: {}", e.0));
        }
    }

    #[test]
    fn test_config_validation_rules() {
        assert!(load(&MINIMAL.replace("[\"required\"]", "[]")).is_err());
        assert!(load(&MINIMAL.replace("[\"required\"]", "[\"a\", \"a\"]")).is_err());
        assert!(load(&MINIMAL.replace("[\"required\"]", "[\"a/b\"]")).is_err());
        assert!(load(&MINIMAL.replace("[\"required\"]", "[\".\"]")).is_err());
        assert!(load(&MINIMAL.replace("[\"required\"]", "[\"\"]")).is_err());
        assert!(
            load(&format!(
                "{MINIMAL}\n[page]\nwidth_mm = 30\nmargin_x_mm = 20\n"
            ))
            .is_err()
        );
        assert!(load(&format!("{MINIMAL}\n[images]\njpeg_quality = 0\n")).is_err());
        assert!(load(&format!("{MINIMAL}\n[images]\ndpi = 10\n")).is_err());
        assert!(load(&format!("{MINIMAL}\n[contents]\ncolumns = 0\n")).is_err());
        assert!(load(&format!("{MINIMAL}\n[accessibility]\ntagged = false\n")).is_err());
        assert!(
            load(&format!(
                "{MINIMAL}\n[accessibility]\ntagged = false\npdf_ua = false\n"
            ))
            .is_ok()
        );
        assert!(load(&format!("{MINIMAL}\n[diagrams]\ncommand = \"\"\n")).is_ok());
        assert!(load(&MINIMAL.replace("title = \"T\"", "title = \"\"")).is_err());
        let too_wide = MINIMAL.replace("title = \"T\"", "title = \"T\"\npanel_width_mm = 180");
        let err = load(&too_wide).unwrap_err();
        assert!(err.0.contains("must fit within page.width_mm"), "{}", err.0);
        assert_eq!(capitalize(""), "");
        assert!(!is_valid_lang("en-latn-us-extra"));
    }

    #[test]
    fn test_config_relative_paths_from_config_file() {
        let text = format!(
            "{MINIMAL}\n[images]\ncontents_hero = \"img/c.png\"\n[diagrams]\ntheme = \"t.json\"\n"
        );
        let c = Config::from_toml(&text, Utf8Path::new("some/dir")).unwrap();
        assert_eq!(
            c.contents_hero_path().unwrap(),
            Utf8PathBuf::from("some/dir/img/c.png")
        );
        assert_eq!(
            c.theme_path().unwrap(),
            Utf8PathBuf::from("some/dir/t.json")
        );
        assert_eq!(
            c.cover_path("bonus"),
            Utf8PathBuf::from("some/dir/images/cover_front_bonus.png")
        );
    }

    #[test]
    fn test_tier_subtitle_falls_back_and_substitutes_tier() {
        let c = load(MINIMAL).unwrap();
        assert_eq!(c.tier_subtitle("required"), "Required course material");
        let c = load(&format!(
            "{MINIMAL}\n[tier.required]\nsubtitle = \"{{Tier}} material for {{tier}}\"\n"
        ))
        .unwrap();
        assert_eq!(
            c.tier_subtitle("required"),
            "Required material for required"
        );
    }

    #[test]
    fn section_titles_normalize_folder_names() {
        assert_eq!(section_title("01-introduction"), "Introduction");
        assert_eq!(section_title("002_deep_area"), "Deep area");
        assert_eq!(section_title("chapter-two_again"), "Chapter two again");
        assert_eq!(section_title("9  spaced--name"), "Spaced name");
    }

    #[test]
    fn test_empty_tier_subtitle_and_legacy_cover_tier_line() {
        let text = MINIMAL.replace(
            "title = \"T\"",
            "title = \"T\"\ntier_line = \"Old {Tier} line\"\npanel_offset_mm = 18",
        );
        let c = load(&format!("{text}\n[tier.required]\nsubtitle = \"\"\n")).unwrap();
        assert_eq!(c.cover.subtitle, "Old {Tier} line");
        assert_eq!(c.cover.panel_margin_mm, 18.0);
        assert_eq!(c.tier_subtitle("required"), "");
    }

    #[test]
    fn test_config_rejects_subtitle_for_unknown_tier() {
        let err = load(&format!(
            "{MINIMAL}\n[tier.unknown]\nsubtitle = \"Unknown\"\n"
        ))
        .unwrap_err();
        assert!(err.0.contains("tier configuration 'unknown'"), "{}", err.0);
    }

    #[test]
    fn example_config_in_repo_parses() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/hideo.toml")).unwrap();
        load(&text).unwrap();
    }
}
