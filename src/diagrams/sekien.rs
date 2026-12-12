//! Mermaid rendering through [sekien](https://crates.io/crates/sekien)'s native WebView and
//! bundled [Mermaid.js](https://mermaid.js.org).

use super::{DiagramError, DiagramRenderer, Theme};
use sekien::RenderOutcome;

/// Renderer backed by sekien's bundled Mermaid.js and the OS WebView.
#[derive(Default)]
pub struct SekienRenderer;

impl SekienRenderer {
    /// Create a renderer; it holds no state and can be shared.
    pub fn new() -> Self {
        Self
    }
}

fn diagram_result(outcome: RenderOutcome) -> Result<String, DiagramError> {
    match outcome {
        RenderOutcome::Svg(svg) => Ok(svg),
        RenderOutcome::Error(message) => Err(DiagramError::RenderFailed(message)),
    }
}

impl DiagramRenderer for SekienRenderer {
    fn render(&self, source: &str, theme: &Theme) -> Result<String, DiagramError> {
        self.render_many(&[source.to_string()], theme)?
            .into_iter()
            .next()
            .expect("one input produces one result")
    }

    fn name(&self) -> String {
        "sekien".to_string()
    }

    fn cache_id(&self) -> String {
        format!("sekien 0.5.2 (mermaid {})", sekien::MERMAID_VERSION)
    }

    fn render_many(
        &self,
        sources: &[String],
        theme: &Theme,
    ) -> Result<Vec<Result<String, DiagramError>>, DiagramError> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let mut outcomes = Vec::with_capacity(sources.len());
        sekien::render_stream(sources.to_vec(), Some(&theme.json), |outcome| {
            outcomes.push(diagram_result(outcome));
        })
        .map_err(|error| DiagramError::RenderFailed(error.to_string()))?;
        if outcomes.len() != sources.len() {
            return Err(DiagramError::RenderFailed(format!(
                "sekien returned {} results for {} diagrams",
                outcomes.len(),
                sources.len()
            )));
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sekien_outcomes_are_mapped() {
        assert_eq!(
            diagram_result(RenderOutcome::Svg("<svg/>".into())).unwrap(),
            "<svg/>"
        );
        let error = diagram_result(RenderOutcome::Error("bad diagram".into())).unwrap_err();
        assert!(error.to_string().contains("bad diagram"));
    }

    #[test]
    fn empty_batch_does_not_start_a_webview() {
        let results = SekienRenderer::new()
            .render_many(&[], &Theme::embedded())
            .unwrap();
        assert!(results.is_empty());
    }

    #[test]
    fn cache_id_includes_mermaid_version() {
        let id = SekienRenderer::new().cache_id();
        assert!(id.contains("sekien 0.5.2"));
        assert!(id.contains(sekien::MERMAID_VERSION));
    }
}
