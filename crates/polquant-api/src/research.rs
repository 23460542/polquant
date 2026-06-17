//! Optional AI/research commentary types for `polquant`.
//!
//! This module is deliberately commentary-only. Providers can summarize and
//! explain user-supplied research context, but they do not expose order routing,
//! risk overrides, or strategy signal generation.

use crate::BacktestSummary;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Label attached to all generated commentary.
pub const GENERATED_COMMENTARY_LABEL: &str = "Generated commentary - not a trading signal";

/// Prefix included in the generated text body.
pub const GENERATED_COMMENTARY_PREFIX: &str = "[Generated commentary - not a trading signal]";

/// AI/research result alias.
pub type AIResult<T> = Result<T, AIError>;

/// AI provider errors.
#[derive(Debug, thiserror::Error)]
pub enum AIError {
    /// Provider transport or configuration is unavailable.
    #[error("AI provider `{provider}` is unavailable: {reason}")]
    ProviderUnavailable {
        /// Provider name.
        provider: String,
        /// Human-readable reason.
        reason: String,
    },
}

/// Purpose for generated commentary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeneratedTextPurpose {
    /// Explain strategy or portfolio-target results.
    StrategyExplanation,
    /// Summarize a backtest report.
    BacktestReportSummary,
    /// Create a watchlist research note.
    WatchlistNote,
    /// Explain Polish market events from supplied text.
    PolishMarketEvent,
    /// Placeholder for future filing summaries.
    FilingSummary,
}

/// Guardrails attached to generated commentary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AIGuardrails {
    /// Generated text is commentary only.
    pub commentary_only: bool,
    /// Providers may not place orders.
    pub may_place_orders: bool,
    /// Providers may not bypass risk controls.
    pub may_bypass_risk_controls: bool,
    /// Human review is required before signal use.
    pub requires_human_review_for_signal_use: bool,
}

impl Default for AIGuardrails {
    fn default() -> Self {
        Self {
            commentary_only: true,
            may_place_orders: false,
            may_bypass_risk_controls: false,
            requires_human_review_for_signal_use: true,
        }
    }
}

/// Signal-use status for research content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResearchSignalUse {
    /// Commentary cannot be consumed as a trading signal.
    CommentaryOnly,
    /// A human-reviewed research note can be explicitly consumed by research
    /// workflows that opt into it.
    HumanReviewedResearch,
}

/// Human-review state for a research note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ResearchReviewStatus {
    /// Generated output has not been reviewed by a human.
    UnreviewedGenerated,
    /// A human explicitly reviewed and accepted the note for research use.
    HumanReviewed {
        /// Reviewer identifier.
        reviewed_by: String,
        /// Review timestamp.
        reviewed_at: DateTime<Utc>,
    },
}

/// Generated commentary wrapper with explicit guardrails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedCommentary {
    /// Reader-facing label.
    pub label: String,
    /// Marked commentary text.
    pub text: String,
    /// Provider that generated the text.
    pub provider: String,
    /// Commentary purpose.
    pub purpose: GeneratedTextPurpose,
    /// Generation timestamp.
    pub generated_at: DateTime<Utc>,
    /// Permission guardrails.
    pub guardrails: AIGuardrails,
    /// Current signal-use status.
    pub signal_use: ResearchSignalUse,
}

impl GeneratedCommentary {
    /// Creates marked commentary using the current clock.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        purpose: GeneratedTextPurpose,
        text: impl AsRef<str>,
    ) -> Self {
        Self::new_at(provider, purpose, text, Utc::now())
    }

    /// Creates marked commentary using an explicit timestamp.
    #[must_use]
    pub fn new_at(
        provider: impl Into<String>,
        purpose: GeneratedTextPurpose,
        text: impl AsRef<str>,
        generated_at: DateTime<Utc>,
    ) -> Self {
        Self {
            label: GENERATED_COMMENTARY_LABEL.to_string(),
            text: mark_commentary(text),
            provider: provider.into(),
            purpose,
            generated_at,
            guardrails: AIGuardrails::default(),
            signal_use: ResearchSignalUse::CommentaryOnly,
        }
    }

    /// Returns true when the commentary has any forbidden trading authority.
    #[must_use]
    pub fn has_trading_authority(&self) -> bool {
        self.guardrails.may_place_orders || self.guardrails.may_bypass_risk_controls
    }
}

/// AI-generated or human-reviewed research note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchNote {
    /// Optional stable note id assigned by the caller.
    pub note_id: Option<String>,
    /// Note title.
    pub title: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Commentary body.
    pub commentary: GeneratedCommentary,
    /// Human-review status.
    pub review_status: ResearchReviewStatus,
    /// Whether this note can be consumed by signal workflows.
    pub signal_use: ResearchSignalUse,
}

impl ResearchNote {
    /// Creates an unreviewed generated research note.
    #[must_use]
    pub fn generated(
        title: impl Into<String>,
        symbols: Vec<String>,
        commentary: GeneratedCommentary,
    ) -> Self {
        Self {
            note_id: None,
            title: title.into(),
            symbols,
            commentary,
            review_status: ResearchReviewStatus::UnreviewedGenerated,
            signal_use: ResearchSignalUse::CommentaryOnly,
        }
    }

    /// Explicitly converts generated output into a human-reviewed research note.
    #[must_use]
    pub fn convert_to_human_reviewed_research(
        mut self,
        reviewed_by: impl Into<String>,
        reviewed_at: DateTime<Utc>,
    ) -> Self {
        self.review_status = ResearchReviewStatus::HumanReviewed {
            reviewed_by: reviewed_by.into(),
            reviewed_at,
        };
        self.signal_use = ResearchSignalUse::HumanReviewedResearch;
        self
    }

    /// Returns true only after explicit human-reviewed conversion.
    #[must_use]
    pub fn can_be_used_as_trading_signal_input(&self) -> bool {
        matches!(
            self.review_status,
            ResearchReviewStatus::HumanReviewed { .. }
        ) && self.signal_use == ResearchSignalUse::HumanReviewedResearch
    }
}

/// Commentary brief for market or backtest context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketBrief {
    /// Brief title.
    pub title: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Optional source label supplied by the caller.
    pub source_label: Option<String>,
    /// Whether the explanation was based on caller-supplied text.
    pub supplied_text_used: bool,
    /// Commentary body.
    pub commentary: GeneratedCommentary,
}

/// Placeholder for future filing summarization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilingSummary {
    /// Issuer name or venue-local symbol.
    pub issuer: String,
    /// Filing type when known.
    pub filing_type: Option<String>,
    /// Filing timestamp when known.
    pub filed_at: Option<DateTime<Utc>>,
    /// Placeholder commentary.
    pub commentary: GeneratedCommentary,
    /// True until a real filing-ingestion adapter exists.
    pub placeholder: bool,
}

impl FilingSummary {
    /// Creates a placeholder filing summary with commentary-only guardrails.
    #[must_use]
    pub fn placeholder(issuer: impl Into<String>, filing_type: Option<String>) -> Self {
        let issuer = issuer.into();
        let body = format!(
            "Filing summary support is a placeholder for `{issuer}`. No filing text was parsed."
        );
        Self {
            issuer,
            filing_type,
            filed_at: None,
            commentary: GeneratedCommentary::new(
                "null-ai",
                GeneratedTextPurpose::FilingSummary,
                body,
            ),
            placeholder: true,
        }
    }
}

/// Commentary explanation of strategy results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrategyExplanation {
    /// Strategy name.
    pub strategy_name: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Optional compact backtest summary.
    pub summary: Option<BacktestSummary>,
    /// Commentary body.
    pub commentary: GeneratedCommentary,
}

/// Request for explaining strategy results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrategyExplanationRequest {
    /// Strategy name.
    pub strategy_name: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Optional compact backtest summary.
    pub summary: Option<BacktestSummary>,
    /// Deterministic result notes supplied by the caller.
    pub result_notes: Vec<String>,
}

/// Request for summarizing a backtest report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BacktestReportSummaryRequest {
    /// Backtest id.
    pub backtest_id: String,
    /// Strategy name.
    pub strategy_name: String,
    /// Compact backtest summary.
    pub summary: BacktestSummary,
    /// Full report JSON supplied by the caller.
    pub report: Value,
}

/// Request for generating a watchlist note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchlistNoteRequest {
    /// Note title.
    pub title: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Deterministic reasons supplied by strategy, data, or human workflow.
    pub reasons: Vec<String>,
}

/// Request for explaining Polish market events from supplied text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolishMarketEventRequest {
    /// Brief title.
    pub title: String,
    /// Text supplied by the caller.
    pub supplied_text: String,
    /// Related venue-local symbols.
    pub symbols: Vec<String>,
    /// Source label supplied by the caller.
    pub source_label: Option<String>,
}

/// Commentary-only AI provider boundary.
#[async_trait]
pub trait AIProvider: Send + Sync {
    /// Human-readable provider name.
    fn provider_name(&self) -> &str;

    /// Explains deterministic strategy results.
    async fn explain_strategy_results(
        &self,
        request: StrategyExplanationRequest,
    ) -> AIResult<StrategyExplanation>;

    /// Summarizes a backtest report.
    async fn summarize_backtest_report(
        &self,
        request: BacktestReportSummaryRequest,
    ) -> AIResult<MarketBrief>;

    /// Generates a watchlist research note.
    async fn generate_watchlist_note(
        &self,
        request: WatchlistNoteRequest,
    ) -> AIResult<ResearchNote>;

    /// Explains Polish market events using only supplied text.
    async fn explain_polish_market_event(
        &self,
        request: PolishMarketEventRequest,
    ) -> AIResult<MarketBrief>;
}

/// Default provider that performs no external model calls.
#[derive(Debug, Clone, Default)]
pub struct NullAIProvider;

#[async_trait]
impl AIProvider for NullAIProvider {
    fn provider_name(&self) -> &str {
        "null-ai"
    }

    async fn explain_strategy_results(
        &self,
        request: StrategyExplanationRequest,
    ) -> AIResult<StrategyExplanation> {
        let mut details = vec![format!(
            "`{}` results were explained by the deterministic null provider.",
            request.strategy_name
        )];
        if let Some(summary) = &request.summary {
            details.push(format!(
                "Return {:.4}, max drawdown {:.4}, orders filled {}/{}, signals {}.",
                summary.total_return,
                summary.max_drawdown,
                summary.orders_filled,
                summary.orders_submitted,
                summary.signals
            ));
        }
        details.extend(request.result_notes.iter().cloned());

        Ok(StrategyExplanation {
            strategy_name: request.strategy_name,
            symbols: request.symbols,
            summary: request.summary,
            commentary: GeneratedCommentary::new(
                self.provider_name(),
                GeneratedTextPurpose::StrategyExplanation,
                details.join(" "),
            ),
        })
    }

    async fn summarize_backtest_report(
        &self,
        request: BacktestReportSummaryRequest,
    ) -> AIResult<MarketBrief> {
        let object_keys = request.report.as_object().map_or(0, serde_json::Map::len);
        let body = format!(
            "Backtest `{}` for `{}` completed with return {:.4}, max drawdown {:.4}, orders filled {}/{}, and {} report fields. No external model was called.",
            request.backtest_id,
            request.strategy_name,
            request.summary.total_return,
            request.summary.max_drawdown,
            request.summary.orders_filled,
            request.summary.orders_submitted,
            object_keys
        );

        Ok(MarketBrief {
            title: format!("Backtest brief: {}", request.backtest_id),
            symbols: Vec::new(),
            source_label: Some("polquant-backtest".to_string()),
            supplied_text_used: false,
            commentary: GeneratedCommentary::new(
                self.provider_name(),
                GeneratedTextPurpose::BacktestReportSummary,
                body,
            ),
        })
    }

    async fn generate_watchlist_note(
        &self,
        request: WatchlistNoteRequest,
    ) -> AIResult<ResearchNote> {
        let body = if request.reasons.is_empty() {
            "Watchlist note created from supplied symbols without extra model analysis.".to_string()
        } else {
            format!(
                "Watchlist note created from supplied reasons: {}.",
                request.reasons.join("; ")
            )
        };
        let commentary = GeneratedCommentary::new(
            self.provider_name(),
            GeneratedTextPurpose::WatchlistNote,
            body,
        );

        Ok(ResearchNote::generated(
            request.title,
            request.symbols,
            commentary,
        ))
    }

    async fn explain_polish_market_event(
        &self,
        request: PolishMarketEventRequest,
    ) -> AIResult<MarketBrief> {
        let text = request.supplied_text.trim();
        let source_detail = request
            .source_label
            .as_deref()
            .map_or("caller-supplied text", |source| source);
        let body = if text.is_empty() {
            "No event text was supplied. The null provider cannot infer Polish market context from absent input."
                .to_string()
        } else {
            format!(
                "Explanation is limited to {source_detail}. Supplied text length: {} characters. No external sources or models were consulted.",
                text.chars().count()
            )
        };

        Ok(MarketBrief {
            title: request.title,
            symbols: request.symbols,
            source_label: request.source_label,
            supplied_text_used: !text.is_empty(),
            commentary: GeneratedCommentary::new(
                self.provider_name(),
                GeneratedTextPurpose::PolishMarketEvent,
                body,
            ),
        })
    }
}

/// Local Ollama provider shell, available only with the `ollama` feature.
#[cfg(feature = "ollama")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OllamaAIProvider {
    /// Ollama HTTP endpoint.
    pub endpoint: String,
    /// Model name.
    pub model: String,
}

#[cfg(feature = "ollama")]
impl Default for OllamaAIProvider {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:11434".to_string(),
            model: "llama3.1".to_string(),
        }
    }
}

#[cfg(feature = "ollama")]
impl OllamaAIProvider {
    /// Creates an Ollama provider configuration.
    #[must_use]
    pub fn new(endpoint: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            model: model.into(),
        }
    }

    fn unavailable(&self) -> AIError {
        AIError::ProviderUnavailable {
            provider: self.provider_name().to_string(),
            reason:
                "Ollama transport is feature-gated but not wired to an HTTP client in this scaffold"
                    .to_string(),
        }
    }
}

#[cfg(feature = "ollama")]
#[async_trait]
impl AIProvider for OllamaAIProvider {
    fn provider_name(&self) -> &str {
        "ollama"
    }

    async fn explain_strategy_results(
        &self,
        _request: StrategyExplanationRequest,
    ) -> AIResult<StrategyExplanation> {
        Err(self.unavailable())
    }

    async fn summarize_backtest_report(
        &self,
        _request: BacktestReportSummaryRequest,
    ) -> AIResult<MarketBrief> {
        Err(self.unavailable())
    }

    async fn generate_watchlist_note(
        &self,
        _request: WatchlistNoteRequest,
    ) -> AIResult<ResearchNote> {
        Err(self.unavailable())
    }

    async fn explain_polish_market_event(
        &self,
        _request: PolishMarketEventRequest,
    ) -> AIResult<MarketBrief> {
        Err(self.unavailable())
    }
}

/// OpenAI provider stub, available only with the `openai` feature.
#[cfg(feature = "openai")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenAIProvider {
    /// Model name retained for future transport wiring.
    pub model: String,
}

#[cfg(feature = "openai")]
impl Default for OpenAIProvider {
    fn default() -> Self {
        Self {
            model: "openai-stub".to_string(),
        }
    }
}

#[cfg(feature = "openai")]
impl OpenAIProvider {
    /// Creates an OpenAI provider stub without reading an API key.
    #[must_use]
    pub fn new_stub(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
        }
    }

    fn unavailable(&self) -> AIError {
        AIError::ProviderUnavailable {
            provider: self.provider_name().to_string(),
            reason: "OpenAI provider is a no-key stub; no API key is required or read".to_string(),
        }
    }
}

#[cfg(feature = "openai")]
#[async_trait]
impl AIProvider for OpenAIProvider {
    fn provider_name(&self) -> &str {
        "openai-stub"
    }

    async fn explain_strategy_results(
        &self,
        _request: StrategyExplanationRequest,
    ) -> AIResult<StrategyExplanation> {
        Err(self.unavailable())
    }

    async fn summarize_backtest_report(
        &self,
        _request: BacktestReportSummaryRequest,
    ) -> AIResult<MarketBrief> {
        Err(self.unavailable())
    }

    async fn generate_watchlist_note(
        &self,
        _request: WatchlistNoteRequest,
    ) -> AIResult<ResearchNote> {
        Err(self.unavailable())
    }

    async fn explain_polish_market_event(
        &self,
        _request: PolishMarketEventRequest,
    ) -> AIResult<MarketBrief> {
        Err(self.unavailable())
    }
}

fn mark_commentary(text: impl AsRef<str>) -> String {
    let trimmed = text.as_ref().trim();
    let body = if trimmed.is_empty() {
        "No generated analysis was provided."
    } else {
        trimmed
    };

    if body.starts_with(GENERATED_COMMENTARY_PREFIX) {
        body.to_string()
    } else {
        format!("{GENERATED_COMMENTARY_PREFIX} {body}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_summary() -> BacktestSummary {
        BacktestSummary {
            strategy_name: "WIG20 momentum".to_string(),
            total_return: 0.12,
            max_drawdown: -0.03,
            orders_submitted: 4,
            orders_filled: 3,
            signals: 7,
        }
    }

    #[tokio::test]
    async fn null_provider_marks_strategy_explanations_as_commentary(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let provider = NullAIProvider;
        let explanation = provider
            .explain_strategy_results(StrategyExplanationRequest {
                strategy_name: "WIG20 momentum".to_string(),
                symbols: vec!["PKO".to_string()],
                summary: Some(test_summary()),
                result_notes: vec!["Sample note.".to_string()],
            })
            .await?;

        assert!(explanation
            .commentary
            .text
            .starts_with(GENERATED_COMMENTARY_PREFIX));
        assert_eq!(
            explanation.commentary.signal_use,
            ResearchSignalUse::CommentaryOnly
        );
        assert!(!explanation.commentary.has_trading_authority());
        assert!(
            explanation
                .commentary
                .guardrails
                .requires_human_review_for_signal_use
        );

        Ok(())
    }

    #[tokio::test]
    async fn generated_watchlist_note_requires_explicit_human_review(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let provider = NullAIProvider;
        let note = provider
            .generate_watchlist_note(WatchlistNoteRequest {
                title: "Volume watchlist".to_string(),
                symbols: vec!["PKO".to_string()],
                reasons: vec!["Volume spike".to_string()],
            })
            .await?;

        assert!(!note.can_be_used_as_trading_signal_input());
        assert_eq!(note.signal_use, ResearchSignalUse::CommentaryOnly);

        let reviewed = note.convert_to_human_reviewed_research("analyst", Utc::now());
        assert!(reviewed.can_be_used_as_trading_signal_input());
        assert_eq!(
            reviewed.signal_use,
            ResearchSignalUse::HumanReviewedResearch
        );

        Ok(())
    }

    #[tokio::test]
    async fn null_provider_summarizes_backtests_without_external_models(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let provider = NullAIProvider;
        let brief = provider
            .summarize_backtest_report(BacktestReportSummaryRequest {
                backtest_id: "bt-000001".to_string(),
                strategy_name: "WIG20 momentum".to_string(),
                summary: test_summary(),
                report: serde_json::json!({"strategy_name": "WIG20 momentum"}),
            })
            .await?;

        assert!(brief
            .commentary
            .text
            .contains("No external model was called"));
        assert!(brief
            .commentary
            .text
            .starts_with(GENERATED_COMMENTARY_PREFIX));
        assert!(!brief.commentary.has_trading_authority());

        Ok(())
    }

    #[test]
    fn filing_summary_placeholder_is_commentary_only() {
        let summary = FilingSummary::placeholder("PKO", Some("current-report".to_string()));

        assert!(summary.placeholder);
        assert_eq!(
            summary.commentary.signal_use,
            ResearchSignalUse::CommentaryOnly
        );
        assert!(summary
            .commentary
            .text
            .starts_with(GENERATED_COMMENTARY_PREFIX));
    }

    #[cfg(feature = "openai")]
    #[tokio::test]
    async fn openai_provider_stub_does_not_need_a_key() -> Result<(), Box<dyn std::error::Error>> {
        let provider = OpenAIProvider::default();
        let error = match provider
            .generate_watchlist_note(WatchlistNoteRequest {
                title: "Stub".to_string(),
                symbols: Vec::new(),
                reasons: Vec::new(),
            })
            .await
        {
            Ok(_) => return Err("OpenAI stub unexpectedly returned commentary".into()),
            Err(error) => error,
        };

        assert!(error.to_string().contains("no API key is required"));
        Ok(())
    }
}
