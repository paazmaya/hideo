//! In-process [`merman`](https://crates.io/crates/merman) Mermaid renderer backend.
//!
//! Uses `merman` (pure Rust, no Node, Chromium, or OS WebView) with deterministic SVG output
//! and the [`resvg`](https://github.com/linebender/resvg) post-processing pipeline so SVGs
//! embed cleanly into Typst. Input parsing and layouts use Mermaid 12.4.1 compatibility.

use merman::svg::SvgPipeline;
use merman::{
    MermaidEngine, OperationControl, ParseOptions, RenderError, RenderOutput, RenderRequest,
    Renderer, SourcePresentationConfig, SvgEnvironment, SvgRequest,
};

use super::{DiagramError, DiagramRenderer, Theme};

/// In-process renderer backed by `merman`; see the module docs.
#[derive(Default)]
pub struct MermanRenderer;

impl MermanRenderer {
    /// Create a renderer; it holds no state and can be shared.
    pub fn new() -> Self {
        Self
    }
}

fn build_renderer(theme: &Theme) -> Result<Renderer, DiagramError> {
    let value: serde_json::Value = serde_json::from_str(&theme.json)
        .map_err(|e| DiagramError::RenderFailed(format!("cannot parse diagram theme JSON: {e}")))?;
    let site_config = SourcePresentationConfig::from_value(value);
    Ok(Renderer::new()
        .with_presentation_engine(MermaidEngine::new().with_site_config(site_config))
        .with_compatibility_policy(merman::CompatibilityPolicy::Mermaid12)
        .with_parse_options(ParseOptions::strict()))
}

fn base_request() -> SvgRequest {
    SvgRequest {
        environment: SvgEnvironment::deterministic(),
        pipeline: Some(SvgPipeline::resvg_safe()),
        ..Default::default()
    }
}

fn render_one(
    renderer: &Renderer,
    source: &str,
    request: SvgRequest,
) -> Result<String, DiagramError> {
    match renderer.render(RenderRequest::svg(source, OperationControl::new(), request)) {
        Ok(RenderOutput::Svg(Some(svg))) => Ok(svg.svg().to_string()),
        Ok(RenderOutput::Svg(None)) | Err(RenderError::NoDiagram) => Err(
            DiagramError::RenderFailed("the diagram is empty".to_string()),
        ),
        Ok(_) => Err(DiagramError::RenderFailed(
            "merman returned a non-SVG output".to_string(),
        )),
        Err(error) => Err(DiagramError::RenderFailed(error.to_string())),
    }
}

impl DiagramRenderer for MermanRenderer {
    fn render(&self, source: &str, theme: &Theme) -> Result<String, DiagramError> {
        let renderer = build_renderer(theme)?;
        render_one(&renderer, source, base_request())
    }

    fn name(&self) -> String {
        "merman".to_string()
    }

    fn cache_id(&self) -> String {
        format!("merman|{}", env!("CARGO_PKG_VERSION"))
    }

    fn render_many(
        &self,
        sources: &[String],
        theme: &Theme,
    ) -> Result<Vec<Result<String, DiagramError>>, DiagramError> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let renderer = build_renderer(theme)?;
        let template = base_request();
        let mut results = Vec::with_capacity(sources.len());
        for source in sources {
            let outcome = render_one(&renderer, source, template.clone());
            let stop = outcome.is_err();
            results.push(outcome);
            if stop {
                break;
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
mod tests {
    use super::*;
    use crate::diagrams::check_svg;
    use crate::diagrams::mermaid_rs::tests::SAMPLES;

    #[test]
    fn empty_batch_succeeds_with_no_results() {
        let out = MermanRenderer::new()
            .render_many(&[], &Theme::embedded())
            .unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn invalid_theme_json_returns_render_error() {
        let bad = Theme {
            json: "not valid json".to_string(),
        };
        let err = MermanRenderer::new()
            .render("graph TD\n  A-->B", &bad)
            .unwrap_err();
        assert!(err.to_string().contains("cannot parse diagram theme JSON"));
    }

    #[test]
    fn merman_renders_samples_without_foreign_object() {
        let renderer = MermanRenderer::new();
        let theme = Theme::embedded();
        let mut rendered = 0usize;
        for (name, source) in SAMPLES {
            let svg = renderer
                .render(source, &theme)
                .unwrap_or_else(|e| panic!("merman failed on {name}: {e}"));
            let fonts = check_svg(&svg).unwrap_or_else(|e| panic!("{name} check_svg failed: {e}"));
            assert!(svg.contains("<svg"), "{name} missing <svg");
            rendered += 1;
            eprintln!(
                "merman {name:14} OK   {} bytes, font problems: {}",
                svg.len(),
                fonts.len()
            );
        }
        assert_eq!(rendered, SAMPLES.len());
    }

    #[test]
    fn render_returns_render_failed_for_an_invalid_diagram() {
        let err = MermanRenderer::new()
            .render("not a valid mermaid diagram at all", &Theme::embedded())
            .unwrap_err();
        assert!(matches!(err, DiagramError::RenderFailed(_)), "{err}");
    }

    #[test]
    fn render_many_stops_after_a_middle_failure() {
        let results = MermanRenderer::new()
            .render_many(
                &[
                    "graph TD\n  A-->B".to_string(),
                    "not a valid mermaid diagram at all".to_string(),
                    "graph TD\n  C-->D".to_string(),
                ],
                &Theme::embedded(),
            )
            .unwrap();
        assert_eq!(results.len(), 2);
        assert!(results[0].is_ok());
        assert!(results[1].is_err());
    }

    #[test]
    fn invalid_diagram_returns_render_failed_and_stops_batch() {
        let renderer = MermanRenderer::new();
        let theme = Theme::embedded();
        let results = renderer
            .render_many(
                &[
                    "not a valid mermaid diagram at all".to_string(),
                    "graph TD\n  A-->B".to_string(),
                ],
                &theme,
            )
            .unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].is_err());
    }
}
