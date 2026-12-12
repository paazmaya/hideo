//! The per-tier pipeline: discover, parse, link, emit, images, diagrams, assemble, compile.
//! `check` runs the same steps without image decoding, diagram rendering and Typst.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use rayon::prelude::*;
use typst::foundations::Datetime;

use crate::compile::{self, PdfSettings, SourceMaps};
use crate::config::{Config, DiagramBackendConfig};
use crate::diagrams::{
    self, DiagramCollector, DiagramRenderer, Theme, external::ExternalRenderer,
    sekien::SekienRenderer,
};
use crate::discover::{self, SourcePage, TierSources};
use crate::error::{DiagnosticCollector, ErrorCode, HideoError, Warning, WarningCode};
use crate::images::{self, ImageSettings, ProcessedImage};
use crate::linkmap::{LinkMap, UnresolvedLink};
use crate::markdown::emit::{AssetSink, emit_page_without_bookmarks};
use crate::page::{Page, assign_keys};
use crate::report::Stats;
use crate::template::{self, FolderHeading, PageEntry};
use crate::world;

/// Options that only apply when [`Mode::Build`] is selected.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Directory the `<tier>.pdf` files are written to.
    pub output: Utf8PathBuf,
    /// When set, the generated Typst/SVG sources of each tier are written here for debugging.
    pub keep_typst: Option<Utf8PathBuf>,
    /// Diagram backend override (from `--diagrams`).
    pub diagrams: DiagramBackendConfig,
    /// The build date used for the PDF timestamp (`SOURCE_DATE_EPOCH`).
    pub today: Datetime,
}

/// What the pipeline should produce.
#[derive(Debug, Clone)]
pub enum Mode {
    /// Validate only: no PDF, no image decoding, no diagram rendering.
    Check,
    /// Produce the PDF.
    Build(BuildOptions),
}

/// Everything [`run`] needs besides the parsed [`Config`].
#[derive(Debug, Clone)]
pub struct Options {
    /// Source folder containing `hideo.toml` and the tier folders.
    pub source_dir: Utf8PathBuf,
    /// Selected tiers, in config order.
    pub tiers: Vec<String>,
    /// Check or build.
    pub mode: Mode,
    /// Verbose (`--verbose`) logging.
    pub verbose: bool,
}

/// One page of a built tier, for summaries and `hideo list`.
#[derive(Debug, Clone)]
pub struct PageSummary {
    /// Source-relative page path.
    pub path: String,
    /// Page title from the frontmatter.
    pub title: String,
}

/// What was produced for one tier.
#[derive(Debug, Clone)]
pub struct TierSummary {
    /// Tier (folder) name.
    pub tier: String,
    /// Pages of the tier in PDF order.
    pub pages: Vec<PageSummary>,
    /// Written PDF path, if the build reached the compile step.
    pub pdf: Option<Utf8PathBuf>,
    /// Page count of the written PDF.
    pub pdf_pages: Option<usize>,
}

/// The result of [`run`]/[`run_with_jobs`]: diagnostics plus per-tier summaries.
#[derive(Debug, Default)]
pub struct Outcome {
    /// All errors and warnings collected across tiers.
    pub diagnostics: DiagnosticCollector,
    /// Links that could not be resolved, across all tiers.
    pub unresolved: Vec<UnresolvedLink>,
    /// Counts for the final report.
    pub stats: Stats,
    /// Per-tier results, in build order.
    pub tiers: Vec<TierSummary>,
}

/// Run the pipeline for the selected tiers on the default thread pool.
pub fn run(config: &Config, options: &Options) -> Outcome {
    run_with_jobs(config, options, None)
}

/// Run the pipeline with a thread limit applied only to short-lived parallel image work.
/// Diagram renderers remain on the calling (main) thread.
pub fn run_with_jobs(config: &Config, options: &Options, jobs: Option<usize>) -> Outcome {
    let mut outcome = Outcome::default();

    // All configured tiers are discovered so links into other tiers can be recognised.
    log::debug!(
        "discovering tiers {:?} under {}",
        config.tiers,
        options.source_dir
    );
    let (sources, discovery) = discover::discover(config, &config.tiers, &options.source_dir);
    outcome.diagnostics.extend(discovery);
    suppress_warnings(config, &mut outcome.diagnostics);
    if outcome.diagnostics.has_errors() {
        // A page that cannot be read would leave a hole in the book: build nothing.
        if matches!(options.mode, Mode::Build(_)) {
            outcome.diagnostics.errors.truncate(1);
            outcome.diagnostics.warnings.clear();
        }
        outcome.diagnostics.sort();
        return outcome;
    }

    let selected: Vec<&TierSources> = sources
        .iter()
        .filter(|t| options.tiers.contains(&t.tier))
        .collect();
    outcome.stats.tiers = selected.len();

    let cache_dir = match &options.mode {
        Mode::Build(b) => Some(b.output.join(&config.build.cache_dir).into_std_path_buf()),
        Mode::Check => None,
    };

    for tier in selected {
        log::debug!(
            "preparing tier `{}` ({} pages)",
            tier.tier,
            tier.pages.len()
        );
        let others: Vec<String> = sources
            .iter()
            .filter(|t| t.tier != tier.tier)
            .flat_map(|t| t.pages.iter().map(|p| p.rel_path.clone()))
            .collect();
        let mut prepared = prepare_tier(config, tier, &others, options, cache_dir.as_deref(), jobs);
        suppress_warnings(config, &mut prepared.diag);
        let summary_pages: Vec<PageSummary> = prepared
            .pages
            .iter()
            .map(|p| PageSummary {
                path: p.rel_path.clone(),
                title: p.title().to_string(),
            })
            .collect();
        outcome.stats.pages += prepared.pages.len();
        outcome.stats.images += prepared.image_count;
        outcome.stats.diagrams += prepared.diagram_count;
        outcome.unresolved.append(&mut prepared.unresolved);

        let mut summary = TierSummary {
            tier: tier.tier.clone(),
            pages: summary_pages,
            pdf: None,
            pdf_pages: None,
        };

        let warnings_block =
            config.diagnostics.warnings_as_errors && !prepared.diag.warnings.is_empty();
        if warnings_block {
            for w in &prepared.diag.warnings {
                prepared.diag.errors.push(
                    HideoError::new(
                        ErrorCode::E005,
                        format!("{} (warnings are errors)", w.message),
                    )
                    .with_page(w.page.clone().unwrap_or_default()),
                );
            }
        }

        if let (Mode::Build(build), false) = (&options.mode, prepared.diag.has_errors()) {
            match compile_tier(config, build, &tier.tier, &prepared) {
                Ok((path, pages, warnings)) => {
                    summary.pdf = Some(path);
                    summary.pdf_pages = Some(pages);
                    outcome.stats.pdfs += 1;
                    prepared.diag.warnings.extend(warnings);
                }
                Err(errors) => {
                    prepared.diag.errors.extend(errors);
                }
            }
        }
        outcome.diagnostics.extend(prepared.diag);
        outcome.tiers.push(summary);
        if matches!(options.mode, Mode::Build(_)) && outcome.diagnostics.has_errors() {
            break;
        }
    }

    if matches!(options.mode, Mode::Build(_)) && outcome.diagnostics.has_errors() {
        outcome.diagnostics.errors.truncate(1);
        outcome.diagnostics.warnings.clear();
        outcome.unresolved.clear();
    }
    outcome.diagnostics.sort();
    outcome.unresolved.sort();
    outcome.unresolved.dedup();
    outcome
}

/// The generated Typst of one tier without compiling it: for tests that render pages and for
/// debugging tools.
#[derive(Debug)]
pub struct Generated {
    /// Virtual files of the tier (`main.typ`, `template.typ`, `pages/*.typ`, images, SVGs).
    pub files: BTreeMap<String, Vec<u8>>,
    /// Line maps from generated `.typ` files back to Markdown, for diagnostics.
    pub maps: SourceMaps,
    /// Errors and warnings collected while generating.
    pub diag: DiagnosticCollector,
}

/// Run the pipeline for one tier up to the virtual file tree. `options.mode` must be
/// [`Mode::Build`] for the files to be produced. Returns `None` if discovery failed or the tier
/// does not exist.
pub fn generate(config: &Config, options: &Options, tier_name: &str) -> Option<Generated> {
    let (sources, discovery) = discover::discover(config, &config.tiers, &options.source_dir);
    if discovery.has_errors() {
        return None;
    }
    let tier = sources.iter().find(|t| t.tier == tier_name)?;
    let others: Vec<String> = sources
        .iter()
        .filter(|t| t.tier != tier.tier)
        .flat_map(|t| t.pages.iter().map(|p| p.rel_path.clone()))
        .collect();
    let cache_dir = match &options.mode {
        Mode::Build(b) => Some(b.output.join(&config.build.cache_dir).into_std_path_buf()),
        Mode::Check => None,
    };
    let prepared = prepare_tier(config, tier, &others, options, cache_dir.as_deref(), None);
    let mut diag = prepared.diag;
    suppress_warnings(config, &mut diag);
    Some(Generated {
        files: prepared.files,
        maps: prepared.maps,
        diag,
    })
}

fn suppress_warnings(config: &Config, diagnostics: &mut DiagnosticCollector) {
    diagnostics
        .warnings
        .retain(|warning| !config.diagnostics.suppresses(warning.code));
}

struct Prepared {
    pages: Vec<Page>,
    diag: DiagnosticCollector,
    unresolved: Vec<UnresolvedLink>,
    /// Virtual files: template, main, pages, images, diagrams.
    files: BTreeMap<String, Vec<u8>>,
    maps: SourceMaps,
    image_count: usize,
    diagram_count: usize,
    outline_levels: Vec<usize>,
}

/// Image handling shared by heroes, covers and body images.
struct ImageStore {
    settings: ImageSettings,
    cache_dir: Option<PathBuf>,
    check_only: bool,
    source_dir: Utf8PathBuf,
    files: BTreeMap<String, Arc<Vec<u8>>>,
}

impl ImageStore {
    fn register(&mut self, image: &ProcessedImage) -> String {
        self.files
            .entry(image.vpath.clone())
            .or_insert_with(|| image.bytes.clone());
        image.vpath.clone()
    }

    /// Candidate locations: next to the page first, then relative to the source folder.
    fn resolve(&self, page_abs: &Utf8Path, rel: &str) -> Option<Utf8PathBuf> {
        let rel = rel.replace('\\', "/");
        let next_to_page = page_abs.parent().map(|d| d.join(&rel));
        let from_root = self.source_dir.join(&rel);
        next_to_page
            .into_iter()
            .chain([from_root])
            .find(|p| p.is_file())
    }
}

/// The emitter's view of the asset pipeline for one tier.
struct TierAssets<'a> {
    store: &'a mut ImageStore,
    diagrams: &'a mut DiagramCollector,
    diagrams_enabled: bool,
    abs_paths: &'a BTreeMap<String, Utf8PathBuf>,
    diag: DiagnosticCollector,
    body_images: usize,
}

impl AssetSink for TierAssets<'_> {
    fn body_image(&mut self, page: &Page, dest: &str, line: usize) -> Option<String> {
        let warn = |diag: &mut DiagnosticCollector, why: String| {
            diag.add_warning(
                Warning::new(WarningCode::W003, why).with_location(page.rel_path.clone(), line),
            );
        };
        if crate::linkmap::is_external(dest) {
            warn(
                &mut self.diag,
                format!("image `{dest}` is remote; only local images are supported"),
            );
            return None;
        }
        let abs = self.abs_paths.get(&page.rel_path)?;
        let Some(path) = self.store.resolve(abs, &percent_decode(dest)) else {
            warn(&mut self.diag, format!("image `{dest}` not found"));
            return None;
        };
        self.body_images += 1;
        if self.store.check_only {
            return Some(format!("images/{}", path.file_name().unwrap_or("image")));
        }
        match images::process_file(
            path.as_std_path(),
            &self.store.settings,
            self.store.cache_dir.as_deref(),
        ) {
            Ok(img) => Some(self.store.register(&img)),
            Err(e) => {
                warn(
                    &mut self.diag,
                    format!("image `{dest}` cannot be used: {e}"),
                );
                None
            }
        }
    }

    fn diagram(&mut self, page: &Page, source: &str, line: usize) -> Option<String> {
        if !self.diagrams_enabled {
            self.diag.add_warning(
                Warning::new(
                    WarningCode::W010,
                    "diagrams are off; the Mermaid source is shown as a code block",
                )
                .with_location(page.rel_path.clone(), line),
            );
            return None;
        }
        Some(self.diagrams.request(&page.rel_path, line, source))
    }
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

fn prepare_tier(
    config: &Config,
    tier: &TierSources,
    other_tier_pages: &[String],
    options: &Options,
    cache_dir: Option<&Path>,
    jobs: Option<usize>,
) -> Prepared {
    let build_mode = matches!(options.mode, Mode::Build(_));
    let mut diag = DiagnosticCollector::default();
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut maps = SourceMaps::new();

    // 1. Pages with unique keys and heading ids.
    let keys = assign_keys(&tier.pages);
    let mut pages: Vec<Page> = Vec::new();
    let mut abs_paths: BTreeMap<String, Utf8PathBuf> = BTreeMap::new();
    for (source, key) in tier.pages.iter().zip(keys) {
        match Page::build(SourcePage { ..source.clone() }, key) {
            Ok(p) => {
                abs_paths.insert(p.rel_path.clone(), source.abs_path.clone());
                pages.push(p);
            }
            Err(errors) => errors.into_iter().for_each(|e| diag.add_error(e)),
        }
    }

    let settings = ImageSettings {
        page_width_mm: config.page.width_mm,
        dpi: config.images.dpi,
        jpeg_quality: config.images.jpeg_quality,
    };
    let mut store = ImageStore {
        settings: settings.clone(),
        cache_dir: cache_dir.map(Path::to_path_buf),
        check_only: !build_mode,
        source_dir: options.source_dir.clone(),
        files: BTreeMap::new(),
    };

    for page in &pages {
        check_glyph_coverage(page, &mut diag);
    }

    // 2. Emit Markdown (links, tables, code, diagram requests).
    let mut links = LinkMap::new(
        &tier.tier,
        &pages,
        other_tier_pages.iter().cloned(),
        options.source_dir.as_std_path(),
    );
    let mut collector = DiagramCollector::default();
    let diagrams_enabled = match &options.mode {
        Mode::Build(b) => b.diagrams != DiagramBackendConfig::Off,
        Mode::Check => true,
    };
    let mut markups = Vec::with_capacity(pages.len());
    let mut body_images = 0;
    for page in &pages {
        log::debug!("emitting page {} (key `{}`)", page.rel_path, page.key);
        let mut assets = TierAssets {
            store: &mut store,
            diagrams: &mut collector,
            diagrams_enabled,
            abs_paths: &abs_paths,
            diag: DiagnosticCollector::default(),
            body_images: 0,
        };
        let emitted = emit_page_without_bookmarks(
            page,
            &mut links,
            &mut assets,
            (config.text_width_pt(), config.text_height_pt()),
            config.links.auto_mailto,
        );
        diag.extend(assets.diag);
        body_images += assets.body_images;
        diag.extend(emitted.diag);
        markups.push(emitted.markup);
    }
    for w in std::mem::take(&mut links.warnings) {
        diag.add_warning(w);
    }

    // 3. Diagrams. Sekien owns a WebView event loop and must run on the main thread before
    // the short-lived Rayon image pool is started.
    let mut diagram_count = 0;
    if let Mode::Build(b) = &options.mode {
        if diagrams_enabled && !collector.sources.is_empty() {
            match diagram_renderer(config, b.diagrams) {
                Ok(renderer) => {
                    let theme = match config.theme_path() {
                        Some(path) => Theme::from_file(path.as_std_path()),
                        None => Ok(Theme::embedded()),
                    };
                    match theme {
                        Ok(theme) => {
                            log::debug!(
                                "rendering {} diagram(s) for tier `{}` using {}",
                                collector.sources.len(),
                                tier.tier,
                                renderer.name()
                            );
                            let rendered = diagrams::render_all(
                                &collector,
                                renderer.as_ref(),
                                &theme,
                                cache_dir,
                            );
                            diagram_count = rendered.rendered;
                            for (vpath, svg) in rendered.svgs {
                                files.insert(vpath, svg.into_bytes());
                            }
                            rendered.errors.into_iter().for_each(|e| diag.add_error(e));
                            rendered
                                .warnings
                                .into_iter()
                                .for_each(|w| diag.add_warning(w));
                        }
                        Err(message) => diag.add_error(HideoError::new(ErrorCode::E007, message)),
                    }
                }
                Err(message) => diag.add_error(HideoError::new(ErrorCode::E007, message)),
            }
        }
    } else {
        diagram_count = collector.sources.len();
    }

    // 4. Hero, cover and contents images.
    let heroes = resolve_heroes(&pages, &abs_paths, &store, &mut diag);
    let (hero_vpaths, cover_vpath, contents_vpath, hero_count) =
        prepare_images(config, &tier.tier, &heroes, &mut store, &mut diag, jobs);

    // 5. Assemble the virtual file tree.
    let mut previous_folders: Vec<String> = Vec::new();
    let mut folder_keys: BTreeMap<String, String> = BTreeMap::new();
    let mut used_folder_keys: BTreeSet<String> = BTreeSet::new();
    let mut entries: Vec<PageEntry> = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        let relative = page
            .rel_path
            .strip_prefix(&format!("{}/", tier.tier))
            .unwrap_or(&page.rel_path);
        let components: Vec<&str> = relative.split('/').collect();
        let folders: Vec<String> = components[..components.len().saturating_sub(1)]
            .iter()
            .map(|component| (*component).to_string())
            .collect();
        let common = previous_folders
            .iter()
            .zip(&folders)
            .take_while(|(left, right)| left == right)
            .count();
        let folder_headings = folders
            .iter()
            .enumerate()
            .skip(common)
            .map(|(index, name)| {
                let path = folders[..=index].join("/");
                let full_path = format!("{}/{path}", tier.tier);
                let key = folder_keys.entry(full_path.clone()).or_insert_with(|| {
                    let base = crate::page::page_key(&full_path);
                    let mut key = base.clone();
                    let mut suffix = 1;
                    while used_folder_keys.contains(&key) {
                        suffix += 1;
                        key = format!("{base}-{suffix}");
                    }
                    used_folder_keys.insert(key.clone());
                    key
                });
                FolderHeading {
                    level: index + 1,
                    title: crate::config::section_title(name),
                    key: key.clone(),
                }
            })
            .collect();
        previous_folders = folders;
        entries.push(PageEntry {
            page,
            folders: folder_headings,
            hero: hero_vpaths[i].clone(),
            number: i + 1,
        });
    }
    let outline_levels = entries
        .iter()
        .flat_map(|entry| {
            entry
                .folders
                .iter()
                .map(|folder| folder.level)
                .chain(std::iter::once(entry.page.rel_path.split('/').count() - 1))
        })
        .collect();
    if build_mode {
        files.insert(
            "template.typ".into(),
            template::template_typ(config).into_bytes(),
        );
        files.insert("arrow.svg".into(), template::ARROW_SVG.to_vec());
        files.insert(
            "main.typ".into(),
            template::main_typ(
                config,
                &tier.tier,
                &entries,
                &cover_vpath,
                contents_vpath.as_deref(),
            )
            .into_bytes(),
        );
        for (entry, markup) in entries.iter().zip(&markups) {
            let (text, map) = template::page_typ(config, entry, markup);
            let vpath = template::page_vpath(entry.number);
            files.insert(vpath.clone(), text.into_bytes());
            maps.insert(vpath, map);
        }
        for (vpath, bytes) in &store.files {
            files.insert(vpath.clone(), bytes.as_ref().clone());
        }
    }

    Prepared {
        pages,
        diag,
        unresolved: links.unresolved,
        files,
        maps,
        image_count: hero_count + body_images,
        diagram_count,
        outline_levels,
    }
}

/// W011: characters the embedded fonts cannot display. Without this,
/// [PDF/UA-1](https://pdfa.org/resource/iso-14289-pdfua/) validation turns them into errors
/// at the very end of a build (and without PDF/UA they print as boxes).
fn check_glyph_coverage(page: &Page, diag: &mut DiagnosticCollector) {
    let describe = |chars: &[char]| {
        let shown: String = chars.iter().take(8).collect();
        let more = if chars.len() > 8 { ", ..." } else { "" };
        format!("characters not covered by the embedded fonts: {shown}{more}")
    };
    let fm = &page.frontmatter;
    let head: String = [&fm.title, &fm.subtitle, &fm.author]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let missing = world::uncovered_chars(&head);
    if !missing.is_empty() {
        diag.add_warning(
            Warning::new(WarningCode::W011, describe(&missing))
                .with_location(page.rel_path.clone(), 1),
        );
    }
    for (index, line) in page.body.lines().enumerate() {
        let missing = world::uncovered_chars(line);
        if !missing.is_empty() {
            diag.add_warning(
                Warning::new(WarningCode::W011, describe(&missing))
                    .with_location(page.rel_path.clone(), fm.body_line_offset + index + 1),
            );
        }
    }
}

fn diagram_renderer(
    config: &Config,
    backend: DiagramBackendConfig,
) -> Result<Box<dyn DiagramRenderer>, String> {
    match backend {
        DiagramBackendConfig::Sekien => Ok(Box::new(SekienRenderer::new())),
        DiagramBackendConfig::Merman => {
            Ok(Box::new(crate::diagrams::merman::MermanRenderer::new()))
        }
        DiagramBackendConfig::MermaidRs => Ok(Box::new(
            crate::diagrams::mermaid_rs::MermaidRsRenderer::new(),
        )),
        DiagramBackendConfig::External => Ok(Box::new(ExternalRenderer::new(
            &config.diagrams.command,
            &config.diagrams.args,
            config.diagrams.timeout_s,
        ))),
        DiagramBackendConfig::Off => Err("diagrams are off".to_string()),
    }
}

/// Where each page's hero image is, if anywhere.
fn resolve_heroes(
    pages: &[Page],
    abs_paths: &BTreeMap<String, Utf8PathBuf>,
    store: &ImageStore,
    diag: &mut DiagnosticCollector,
) -> Vec<Option<Utf8PathBuf>> {
    pages
        .iter()
        .map(|p| {
            let hero = p.frontmatter.hero.as_deref().unwrap_or("");
            let found = abs_paths
                .get(&p.rel_path)
                .and_then(|abs| store.resolve(abs, hero));
            if found.is_none() {
                diag.add_warning(
                    Warning::new(
                        WarningCode::W003,
                        format!("hero image `{hero}` not found; a placeholder is used"),
                    )
                    .with_page(p.rel_path.clone()),
                );
            }
            found
        })
        .collect()
}

/// Process heroes, the cover and the contents image. Returns per-page hero vpaths, the cover
/// vpath, the contents hero vpath and the number of distinct source images.
fn prepare_images(
    config: &Config,
    tier: &str,
    heroes: &[Option<Utf8PathBuf>],
    store: &mut ImageStore,
    diag: &mut DiagnosticCollector,
    jobs: Option<usize>,
) -> (Vec<Option<String>>, String, Option<String>, usize) {
    // Unique source files in a stable order, processed in parallel; results are looked up by
    // path so the order of work never leaks into the output.
    let mut unique: BTreeSet<Utf8PathBuf> = heroes.iter().flatten().cloned().collect();
    let cover_path = config.cover_path(tier);
    let cover_exists = cover_path.is_file();
    if cover_exists {
        unique.insert(cover_path.clone());
    }
    let contents_path = config.contents_hero_path();
    let contents_exists = contents_path.as_ref().is_some_and(|p| p.is_file());
    if let (Some(p), true) = (&contents_path, contents_exists) {
        unique.insert(p.clone());
    }

    let results: BTreeMap<Utf8PathBuf, Result<ProcessedImage, images::ImageError>> =
        if store.check_only {
            // Check mode: the file must exist and be readable; do not decode.
            unique
                .into_iter()
                .map(|p| {
                    let result = std::fs::File::open(&p)
                        .map(|_| ProcessedImage {
                            vpath: format!("images/{}", p.file_name().unwrap_or("image")),
                            bytes: Arc::new(Vec::new()),
                            width: 0,
                            height: 0,
                        })
                        .map_err(|source| images::ImageError::Read {
                            path: p.to_string(),
                            source,
                        });
                    (p, result)
                })
                .collect()
        } else {
            let list: Vec<Utf8PathBuf> = unique.into_iter().collect();
            let settings = store.settings.clone();
            let cache = store.cache_dir.clone();
            let mut builder = rayon::ThreadPoolBuilder::new();
            if let Some(jobs) = jobs {
                builder = builder.num_threads(jobs);
            }
            match builder.build() {
                Ok(pool) => pool.install(|| {
                    list.par_iter()
                        .map(|p| {
                            (
                                p.clone(),
                                images::process_file(p.as_std_path(), &settings, cache.as_deref()),
                            )
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        .collect()
                }),
                Err(error) => {
                    diag.add_error(HideoError::new(
                        ErrorCode::E007,
                        format!("cannot start image worker threads: {error}"),
                    ));
                    list.into_iter()
                        .map(|p| {
                            let result =
                                images::process_file(p.as_std_path(), &settings, cache.as_deref());
                            (p, result)
                        })
                        .collect()
                }
            }
        };
    let distinct = results.len();
    log::debug!(
        "tier `{tier}`: processed {distinct} distinct image(s), {} hero reference(s)",
        heroes.len()
    );

    let placeholder = images::placeholder(&store.settings);
    let mut use_placeholder = false;
    let mut hero_vpaths = Vec::with_capacity(heroes.len());
    for hero in heroes {
        let vpath = match hero.as_ref().map(|p| (p, &results[p])) {
            Some((_, Ok(img))) => store.register(img),
            Some((path, Err(e))) => {
                diag.add_warning(
                    Warning::new(
                        WarningCode::W003,
                        format!("hero image `{path}` cannot be used ({e}); a placeholder is used"),
                    )
                    .with_page(tier.to_string()),
                );
                use_placeholder = true;
                placeholder.vpath.clone()
            }
            None => {
                use_placeholder = true;
                placeholder.vpath.clone()
            }
        };
        hero_vpaths.push(Some(vpath));
    }

    // Name images as the author wrote them, not by absolute path.
    let cover_name = config.images.cover_pattern.replace("{tier}", tier);
    let contents_name = config.images.contents_hero.clone().unwrap_or_default();
    let cover_vpath = match results.get(&cover_path) {
        Some(Ok(img)) => store.register(img),
        other => {
            let why = match other {
                Some(Err(e)) => format!("cover image `{cover_name}` cannot be used ({e})"),
                _ => format!("cover image `{cover_name}` not found"),
            };
            diag.add_warning(
                Warning::new(WarningCode::W003, format!("{why}; a placeholder is used"))
                    .with_page(tier.to_string()),
            );
            use_placeholder = true;
            placeholder.vpath.clone()
        }
    };

    let contents_vpath = match (&contents_path, contents_exists) {
        (None, _) => None,
        (Some(p), true) => {
            match &results[p] {
                Ok(img) => Some(store.register(img)),
                Err(e) => {
                    diag.add_warning(
                    Warning::new(
                        WarningCode::W003,
                        format!("contents image `{contents_name}` cannot be used ({e}); it is left out"),
                    )
                    .with_page(tier.to_string()),
                );
                    None
                }
            }
        }
        (Some(_), false) => {
            diag.add_warning(
                Warning::new(
                    WarningCode::W003,
                    format!("contents image `{contents_name}` not found; it is left out"),
                )
                .with_page(tier.to_string()),
            );
            None
        }
    };

    if use_placeholder {
        store.register(&placeholder);
    }
    (hero_vpaths, cover_vpath, contents_vpath, distinct)
}

fn compile_tier(
    config: &Config,
    build: &BuildOptions,
    tier: &str,
    prepared: &Prepared,
) -> Result<(Utf8PathBuf, usize, Vec<Warning>), Vec<HideoError>> {
    if let Some(dir) = &build.keep_typst {
        keep_typst(&dir.join(tier), &prepared.files).map_err(|e| {
            vec![HideoError::new(
                ErrorCode::E005,
                format!("cannot write generated Typst to {dir}: {e}"),
            )]
        })?;
    }
    let world = crate::world::HideoWorld::new(&prepared.files, build.today)
        .map_err(|e| vec![HideoError::new(ErrorCode::E005, e)])?;
    let settings = PdfSettings {
        tagged: config.accessibility.tagged,
        pdf_ua: config.accessibility.pdf_ua,
        timestamp: build.today,
        warnings_as_errors: config.diagnostics.warnings_as_errors,
        suppressed_warnings: config.diagnostics.suppress_warnings.clone(),
        outline_levels: Some(prepared.outline_levels.clone()),
    };
    let path = build.output.join(format!("{tier}.pdf"));
    log::debug!(
        "compiling tier `{tier}` ({} virtual files) -> {path}",
        prepared.files.len()
    );
    let compiled = compile::compile_pdf(&world, &prepared.maps, &settings)?;
    compile::write_atomically(path.as_std_path(), &compiled.bytes).map_err(|e| {
        vec![HideoError::new(
            ErrorCode::E005,
            format!("cannot write {path}: {e}"),
        )]
    })?;
    log::debug!(
        "wrote {path} ({} pages, {} warnings)",
        compiled.pages,
        compiled.warnings.len()
    );
    Ok((path, compiled.pages, compiled.warnings))
}

/// `--keep-typst`: write the generated sources (text files only) for debugging.
fn keep_typst(dir: &Utf8Path, files: &BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    for (vpath, bytes) in files {
        if vpath.ends_with(".typ") || vpath.ends_with(".svg") {
            let target = dir.join(vpath);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, bytes)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;
    use std::fs;

    fn minimal_config() -> Config {
        Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new("tests/fixtures/minimal"),
        )
        .unwrap()
    }

    #[test]
    fn test_generate_variants() {
        let cfg = minimal_config();
        let opt = Options {
            source_dir: Utf8PathBuf::from("tests/fixtures/minimal"),
            tiers: vec!["required".into()],
            mode: Mode::Check,
            verbose: false,
        };
        // Mode::Check
        assert!(generate(&cfg, &opt, "required").is_some());
        // Nonexistent tier
        assert!(generate(&cfg, &opt, "nonexistent").is_none());

        // Discovery error
        let dir = tempfile::tempdir().unwrap();
        let bad_opt = Options {
            source_dir: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            tiers: vec!["required".into()],
            mode: Mode::Check,
            verbose: false,
        };
        let bad_cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(req_dir.join("p.md"), "---\nhero: h\n---\nx").unwrap(); // missing title
        assert!(generate(&bad_cfg, &bad_opt, "required").is_none());
    }

    #[test]
    fn full_tier_builds_nested_pages_and_images() {
        let root = Utf8PathBuf::from("tests/fixtures/full");
        let cfg = Config::load(&root.join("hideo.toml")).unwrap();
        let output = tempfile::tempdir().unwrap();
        let options = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(output.path().to_path_buf()).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2000, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &options);
        assert!(
            !outcome.diagnostics.has_errors(),
            "{:?}",
            outcome.diagnostics
        );
        assert_eq!(outcome.stats.tiers, 1);
        assert_eq!(outcome.stats.pages, 10);
        assert_eq!(outcome.stats.pdfs, 1);
        assert!(outcome.stats.images > 0);
        let pdf = lopdf::Document::load(output.path().join("required.pdf")).unwrap();
        assert!(pdf.catalog().unwrap().get(b"Outlines").is_ok());
    }

    #[test]
    fn warnings_as_errors_prevent_pdf_output() {
        let mut cfg = minimal_config();
        cfg.diagnostics.warnings_as_errors = true;
        let output = tempfile::tempdir().unwrap();
        let options = Options {
            source_dir: Utf8PathBuf::from("tests/fixtures/minimal"),
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(output.path().to_path_buf()).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2000, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &options);
        assert!(outcome.diagnostics.has_errors());
        assert!(
            outcome.diagnostics.errors[0]
                .message
                .contains("warnings are errors")
        );
        assert!(!output.path().join("required.pdf").exists());
    }

    #[test]
    fn output_directory_failure_is_reported() {
        let output = tempfile::tempdir().unwrap();
        let blocked = output.path().join("not-a-directory");
        fs::write(&blocked, b"preserve").unwrap();
        let options = Options {
            source_dir: Utf8PathBuf::from("tests/fixtures/minimal"),
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(blocked.clone()).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2000, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&minimal_config(), &options);
        assert!(outcome.diagnostics.has_errors());
        assert!(
            outcome.diagnostics.errors[0]
                .message
                .contains("cannot write")
        );
        assert_eq!(fs::read(blocked).unwrap(), b"preserve");
    }

    #[test]
    fn mermaid_rs_diagrams_are_rendered_into_the_pdf() {
        let root = Utf8PathBuf::from("tests/fixtures/diagrams");
        let cfg = Config::load(&root.join("hideo.toml")).unwrap();
        let output = tempfile::tempdir().unwrap();
        let options = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(output.path().to_path_buf()).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::MermaidRs,
                today: Datetime::from_ymd(2000, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &options);
        assert!(
            !outcome.diagnostics.has_errors(),
            "{:?}",
            outcome.diagnostics
        );
        assert_eq!(outcome.stats.diagrams, 2);
        assert!(output.path().join("required.pdf").is_file());
    }

    #[test]
    fn test_build_halts_when_required_frontmatter_key_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        fs::create_dir_all(&req_dir).unwrap();
        fs::write(
            req_dir.join("p.md"),
            "---\ntitle: Missing hero\n---\nBody\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();
        let output = dir.path().join("pdf-output");
        let opt = Options {
            source_dir: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(output.clone()).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };

        let outcome = run(&cfg, &opt);
        assert!(outcome.diagnostics.has_errors());
        assert!(outcome.diagnostics.errors.iter().any(|error| {
            error
                .message
                .contains("missing required frontmatter key `hero`")
        }));
        assert_eq!(outcome.stats.pdfs, 0);
        assert!(!output.join("required.pdf").exists());
    }

    #[test]
    fn test_check_glyph_coverage() {
        let mut diag = DiagnosticCollector::default();
        let src_title = SourcePage {
            tier: "t".into(),
            rel_path: "p.md".into(),
            abs_path: Utf8PathBuf::from("p.md"),
            frontmatter: crate::frontmatter::Frontmatter {
                title: Some("日本語".into()),
                hero: Some("h.png".into()),
                ..Default::default()
            },
            body: "ascii".into(),
        };
        let page_title = Page::build(src_title, "t-p".into()).unwrap();
        check_glyph_coverage(&page_title, &mut diag);
        assert_eq!(diag.warnings.len(), 1);
        assert_eq!(diag.warnings[0].code, WarningCode::W011);

        let mut diag2 = DiagnosticCollector::default();
        let src_body = SourcePage {
            tier: "t".into(),
            rel_path: "p.md".into(),
            abs_path: Utf8PathBuf::from("p.md"),
            frontmatter: crate::frontmatter::Frontmatter {
                title: Some("Title".into()),
                hero: Some("h.png".into()),
                ..Default::default()
            },
            body: "line with 日本語".into(),
        };
        let page_body = Page::build(src_body, "t-p2".into()).unwrap();
        check_glyph_coverage(&page_body, &mut diag2);
        assert_eq!(diag2.warnings.len(), 1);
        assert_eq!(diag2.warnings[0].code, WarningCode::W011);
    }

    #[test]
    fn test_diagram_renderer_off() {
        let cfg = minimal_config();
        assert!(diagram_renderer(&cfg, DiagramBackendConfig::Off).is_err());
    }

    #[test]
    fn test_prepare_tier_edge_cases() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_test.md"),
            "---\ntitle: Page\nhero: corrupt.png\n---\n\
             ![remote](https://example.com/pic.png)\n\
             ![missing](missing.png)\n\
             ![corrupt](corrupt.png)\n\
             ```mermaid\ngraph TD\nA-->B\n```\n",
        )
        .unwrap();
        std::fs::write(req_dir.join("corrupt.png"), b"not an image").unwrap();
        std::fs::write(dir.path().join("cover_front_required.png"), b"bad cover").unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n\
             [book]\nlang=\"en\"\n\
             [cover]\ntitle=\"T\"\n\
             [images]\n\
             contents_hero = \"contents.png\"\n\
             cover_pattern = \"cover_front_{tier}.png\"\n\
             [diagrams]\n\
             theme = \"bad_theme.json\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        std::fs::write(dir.path().join("bad_theme.json"), "invalid json").unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out_dir = dir.path().join("out");
        let opt = Options {
            source_dir: root.clone(),
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(out_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::External,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };

        let outcome = run(&cfg, &opt);
        assert!(outcome.diagnostics.has_errors());
        assert!(
            outcome
                .diagnostics
                .errors
                .iter()
                .any(|e| e.code == ErrorCode::E007)
        );
        assert_eq!(outcome.diagnostics.errors.len(), 1);
        assert!(outcome.diagnostics.warnings.is_empty());

        let check_opt = Options {
            mode: Mode::Check,
            ..opt
        };
        let checked = run(&cfg, &check_opt);
        assert!(
            checked
                .diagnostics
                .warnings
                .iter()
                .any(|w| w.message.contains("remote"))
        );
        assert!(
            checked
                .diagnostics
                .warnings
                .iter()
                .any(|w| w.message.contains("not found"))
        );
        assert!(checked.diagnostics.errors.is_empty());
    }

    #[test]
    fn test_duplicate_heading_in_prepare_tier() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_dup.md"),
            "---\ntitle: Dup\nhero: h.png\n---\n## H1 {#dup}\n## H2 {#dup}\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Check,
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            outcome
                .diagnostics
                .errors
                .iter()
                .any(|e| e.code == ErrorCode::E003)
        );
    }

    #[test]
    fn test_keep_typst_error() {
        let dir = tempfile::tempdir().unwrap();
        let blocking_file = dir.path().join("blocking_file");
        std::fs::write(&blocking_file, b"file").unwrap();
        let mut files = BTreeMap::new();
        files.insert("test.typ".to_string(), b"hello".to_vec());
        let res = keep_typst(
            &Utf8PathBuf::from_path_buf(blocking_file.join("sub")).unwrap(),
            &files,
        );
        assert!(res.is_err());
    }

    #[test]
    fn test_compile_tier_failure_in_build_book() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_test.md"),
            "---\ntitle: Page\nhero: h.png\n---\nBody\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let file_as_dir = dir.path().join("file_output");
        std::fs::write(&file_as_dir, b"block").unwrap();

        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(file_as_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };

        let outcome = run(&cfg, &opt);
        assert!(outcome.diagnostics.has_errors());
    }

    #[test]
    fn test_diagram_renderer_mermaid_rs() {
        let cfg = minimal_config();
        let renderer = diagram_renderer(&cfg, DiagramBackendConfig::MermaidRs).unwrap();
        assert_eq!(renderer.name(), "mermaid-rs (mermaid-rs-renderer)");
    }

    #[test]
    fn test_diagram_renderer_merman() {
        let cfg = minimal_config();
        let renderer = diagram_renderer(&cfg, DiagramBackendConfig::Merman).unwrap();
        assert_eq!(renderer.name(), "merman");
        assert!(renderer.cache_id().starts_with("merman|"));
    }

    #[test]
    fn test_sekien_is_default_renderer() {
        let cfg = minimal_config();
        let renderer = diagram_renderer(&cfg, DiagramBackendConfig::Sekien).unwrap();
        assert_eq!(renderer.name(), "sekien");
        assert!(renderer.cache_id().contains("mermaid"));
    }

    #[test]
    fn test_check_mode_missing_cover_image() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_test.md"),
            "---\ntitle: Page\nhero: h.png\n---\nBody\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Check,
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            outcome
                .diagnostics
                .warnings
                .iter()
                .any(|w| w.message.contains("cover image"))
        );
    }

    #[test]
    fn test_contents_hero_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_test.md"),
            "---\ntitle: Page\nhero: h.png\n---\nBody\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("contents.png"), b"not valid image").unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n[images]\ncontents_hero = \"contents.png\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out_dir = dir.path().join("out");
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(out_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Off,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(outcome.diagnostics.warnings.iter().any(|w| {
            w.message
                .contains("contents image `contents.png` cannot be used")
        }));
    }

    #[test]
    fn test_compile_tier_keep_typst_failure() {
        let dir = tempfile::tempdir().unwrap();
        let blocking = dir.path().join("blocking");
        std::fs::write(&blocking, b"file").unwrap();
        let cfg = minimal_config();
        let build = BuildOptions {
            output: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            keep_typst: Some(Utf8PathBuf::from_path_buf(blocking.join("sub")).unwrap()),
            diagrams: DiagramBackendConfig::Off,
            today: Datetime::from_ymd(2025, 1, 1).unwrap(),
        };
        let mut prepared = Prepared {
            pages: Vec::new(),
            files: BTreeMap::new(),
            maps: SourceMaps::new(),
            diag: DiagnosticCollector::default(),
            image_count: 0,
            diagram_count: 0,
            unresolved: vec![],
            outline_levels: vec![],
        };
        prepared
            .files
            .insert("main.typ".into(), b"#set document(title: \"T\")".to_vec());
        let res = compile_tier(&cfg, &build, "required", &prepared);
        assert!(res.is_err());
    }

    #[test]
    fn test_compile_tier_warnings_in_build() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = minimal_config();
        let build = BuildOptions {
            output: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            keep_typst: None,
            diagrams: DiagramBackendConfig::Off,
            today: Datetime::from_ymd(2025, 1, 1).unwrap(),
        };
        let mut prepared = Prepared {
            pages: Vec::new(),
            files: BTreeMap::new(),
            maps: SourceMaps::new(),
            diag: DiagnosticCollector::default(),
            image_count: 0,
            diagram_count: 0,
            unresolved: vec![],
            outline_levels: vec![],
        };
        prepared.files.insert(
            "main.typ".into(),
            b"#set page(paper: \"a4\")\n#set document(title: \"T\")\n#show page: it => it\nHello\n"
                .to_vec(),
        );
        let res = compile_tier(&cfg, &build, "required", &prepared).unwrap();
        assert!(!res.2.is_empty());
    }

    #[test]
    fn test_compile_tier_missing_main_typ() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = minimal_config();
        let build = BuildOptions {
            output: Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap(),
            keep_typst: None,
            diagrams: DiagramBackendConfig::Off,
            today: Datetime::from_ymd(2025, 1, 1).unwrap(),
        };
        let prepared = Prepared {
            pages: Vec::new(),
            files: BTreeMap::new(),
            maps: SourceMaps::new(),
            diag: DiagnosticCollector::default(),
            image_count: 0,
            diagram_count: 0,
            unresolved: vec![],
            outline_levels: vec![],
        };
        let res = compile_tier(&cfg, &build, "required", &prepared);
        assert!(res.is_err());
    }

    #[test]
    fn test_diagram_mermaid_rs_succeeds_in_build() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_diagram.md"),
            "---\ntitle: Dia\nhero: h.png\n---\n```mermaid\ngraph TD\nA-->B\n```\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out_dir = dir.path().join("out");
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(out_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::MermaidRs,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            !outcome
                .diagnostics
                .errors
                .iter()
                .any(|e| e.code == ErrorCode::E007)
        );
    }

    #[test]
    fn test_diagram_merman_succeeds_in_build() {
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_diagram.md"),
            "---\ntitle: Dia\nhero: h.png\n---\n```mermaid\nsequenceDiagram\nA->>B: Hello\n```\n",
        )
        .unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out_dir = dir.path().join("out");
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(out_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::Merman,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            !outcome
                .diagnostics
                .errors
                .iter()
                .any(|e| e.code == ErrorCode::E007)
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_check_mode_unreadable_image() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_test.md"),
            "---\ntitle: Page\nhero: h.png\n---\nBody\n",
        )
        .unwrap();
        let images_dir = dir.path().join("images");
        std::fs::create_dir_all(&images_dir).unwrap();
        let cover_path = images_dir.join("cover_front_required.png");
        std::fs::write(&cover_path, b"data").unwrap();
        std::fs::set_permissions(&cover_path, std::fs::Permissions::from_mode(0o000)).unwrap();

        let cfg = Config::from_toml(
            "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n",
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Check,
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            outcome
                .diagnostics
                .warnings
                .iter()
                .any(|w| w.message.contains("cannot be used"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_diagram_font_warning_in_build() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let req_dir = dir.path().join("required");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(
            req_dir.join("01_diag.md"),
            "---\ntitle: Dia\nhero: h.png\n---\n```mermaid\ngraph TD\nA-->B\n```\n",
        )
        .unwrap();

        let script = dir.path().join("mock_mmdc.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '<svg><text font-family=\"Arial\">x</text></svg>' > \"$1\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let cfg = Config::from_toml(
            &format!(
                "tiers=[\"required\"]\n[book]\nlang=\"en\"\n[cover]\ntitle=\"T\"\n[diagrams]\ncommand=\"{}\"\nargs=[\"{{output}}\"]\n",
                script.display()
            ),
            Utf8Path::new(dir.path().to_str().unwrap()),
        )
        .unwrap();

        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let out_dir = dir.path().join("out");
        let opt = Options {
            source_dir: root,
            tiers: vec!["required".into()],
            mode: Mode::Build(BuildOptions {
                output: Utf8PathBuf::from_path_buf(out_dir).unwrap(),
                keep_typst: None,
                diagrams: DiagramBackendConfig::External,
                today: Datetime::from_ymd(2025, 1, 1).unwrap(),
            }),
            verbose: false,
        };
        let outcome = run(&cfg, &opt);
        assert!(
            outcome
                .diagnostics
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::W010)
        );
    }
}
