//! Guide id (provider card id, or "choosing") to bundled advisor guide file, in TS declaration order.

/// Guide id to bundled guide file pairs, in TS declaration order.
pub const GUIDE_FILES: &[(&str, &str)] = &[
    ("choosing", "choosing_a_provider.html"),
    ("google", "gemini_plans.html"),
    ("google-vertex", "gemini_plans.html"),
    ("antigravity-cli", "gemini_plans.html"),
    ("openai", "openai_plans.html"),
    ("anthropic", "anthropic_plans.html"),
    ("xai", "xai_plans.html"),
    ("github-copilot", "github_copilot_plans.html"),
    ("azure", "azure_openai_plans.html"),
    ("perplexity", "perplexity_plans.html"),
    ("openrouter", "openweight_plans.html"),
    ("deepseek", "openweight_plans.html"),
    ("moonshot", "openweight_plans.html"),
    ("qwen-portal", "openweight_plans.html"),
    ("zai", "openweight_plans.html"),
    ("minimax", "openweight_plans.html"),
    ("groq", "openweight_plans.html"),
    ("elevenlabs", "choosing_a_provider.html"),
    ("typesafe", "typesafe_plans.html"),
];

/// The bundled guide file for `id`, or `None` when the id has no guide.
pub fn guide_file(id: &str) -> Option<&'static str> {
    GUIDE_FILES.iter().find(|(k, _)| *k == id).map(|(_, v)| *v)
}
