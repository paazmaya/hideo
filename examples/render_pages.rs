//! Render every page of a fixture tier to PNG snapshots for the visual regression
//! tests (`tests/integration/visual.rs`).
//!
//! This exists for diagram backends that cannot run inside a test thread: sekien's
//! WebView event loop must be created on the process main thread, which `cargo test`
//! worker threads are not. Examples run on the main thread, so this can refresh the
//! `charts-required-sekien` snapshots on any platform:
//!
//! ```text
//! cargo run --example render_pages -- charts required sekien charts-required-sekien tests/visual
//! ```

use std::path::PathBuf;

use camino::Utf8PathBuf;
use hideo::build::{BuildOptions, Mode, Options, generate};
use hideo::compile::{compile_document, source_date};
use hideo::config::{Config, DiagramBackendConfig};
use hideo::world::HideoWorld;

const SCALE: f32 = 0.6;

fn main() {
    let mut args = std::env::args().skip(1);
    let fixture = args.next().expect("fixture name");
    let tier = args.next().expect("tier name");
    let backend = args.next().expect("diagram backend");
    let name = args.next().expect("snapshot name prefix");
    let out_dir = PathBuf::from(args.next().expect("output directory"));

    let backend = match backend.as_str() {
        "sekien" => DiagramBackendConfig::Sekien,
        "merman" => DiagramBackendConfig::Merman,
        "mermaid-rs" => DiagramBackendConfig::MermaidRs,
        "external" => DiagramBackendConfig::External,
        "off" => DiagramBackendConfig::Off,
        other => panic!("unknown diagram backend `{other}`"),
    };

    let root = Utf8PathBuf::from_path_buf(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(&fixture),
    )
    .unwrap();
    let config = Config::load(&root.join("hideo.toml")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let today = source_date(Some("1700000000")).unwrap();
    let options = Options {
        source_dir: root,
        tiers: vec![tier.clone()],
        verbose: false,
        mode: Mode::Build(BuildOptions {
            output: Utf8PathBuf::from_path_buf(out.path().to_path_buf()).unwrap(),
            keep_typst: None,
            diagrams: backend,
            today,
        }),
    };
    let generated = generate(&config, &options, &tier).expect("tier generates");
    assert!(!generated.diag.has_errors(), "{:?}", generated.diag.errors);
    let world = HideoWorld::new(&generated.files, today).unwrap();
    let document = compile_document(&world)
        .output
        .unwrap_or_else(|e| panic!("{e:?}"));

    std::fs::create_dir_all(&out_dir).unwrap();
    for (i, page) in document.pages().iter().enumerate() {
        let options = typst_render::RenderOptions {
            pixel_per_pt: typst::utils::Scalar::new(SCALE as f64),
            render_bleed: false,
        };
        let pixmap = typst_render::render(page, &options);
        let path = out_dir.join(format!("{name}-p{}.png", i + 1));
        std::fs::write(&path, pixmap.encode_png().expect("PNG encoding")).unwrap();
        println!("wrote {}", path.display());
    }
}
