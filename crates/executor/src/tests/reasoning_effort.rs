use super::{
    claude_thinking, closest_level, levels_for_model, model_has_levels, thinking_wire,
    ClaudeThinking, ThinkingWire, ALL_LEVELS, DEFAULT_LEVEL,
};

/// The published per-model tables (OpenAI model pages, read 2026-09-02). These
/// are the assertions that would have caught the shipped bug: the composer
/// offered `minimal`, which none of the current high-end GPT families accept,
/// and hid `none` and `max`, which they do.
#[test]
fn gpt_families_get_their_published_levels() {
    assert_eq!(
        levels_for_model("gpt-5.6-sol"),
        ["none", "low", "medium", "high", "xhigh", "max"],
        "gpt-5.6 is the first family with `max`"
    );
    for model in ["gpt-6-astra", "gpt-6.2-astra", "gateway/GPT-6.3-Astra"] {
        assert_eq!(levels_for_model(model), ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(closest_level(model, "none"), Some("low"));
    }
    assert_eq!(closest_level("gpt-6.2-sol", "none"), Some("none"));
    assert_eq!(
        levels_for_model("gpt-5.5"),
        ["none", "low", "medium", "high", "xhigh"]
    );
    assert_eq!(
        levels_for_model("gpt-5.4"),
        ["none", "low", "medium", "high", "xhigh"]
    );
    assert_eq!(
        levels_for_model("gpt-5.1"),
        ["none", "low", "medium", "high"],
        "xhigh had not shipped for the 5.1 family"
    );
    assert_eq!(
        levels_for_model("gpt-5-mini"),
        ["minimal", "low", "medium", "high"],
        "the original GPT-5 is the only family with `minimal`"
    );

    for model in [
        "gpt-6-astra",
        "gpt-5.6-sol",
        "gpt-5.5",
        "gpt-5.4",
        "gpt-5.1",
    ] {
        assert!(
            !levels_for_model(model).contains(&"minimal"),
            "{model} rejects `minimal`; offering it would 400 the turn"
        );
    }
}

#[test]
fn o_series_and_unknown_reasoners_keep_the_three_universal_levels() {
    // Provider-prefixed names must still be recognised (v0.4.12 P1.B).
    for model in ["o3-mini", "openai/o3", "proxy:o4", "o1"] {
        assert_eq!(
            levels_for_model(model),
            ["low", "medium", "high"],
            "{model}"
        );
    }
    // No published table for these, so nothing beyond the safe three.
    assert_eq!(
        levels_for_model("glm-4.6-thinking"),
        ["low", "medium", "high"]
    );
    assert_eq!(levels_for_model("deepseek-reasoner"), ["low", "medium", "high"]);
}

/// Measured on the account gateway (2026-12-16): GLM 5 reads
/// `reasoning_effort` (a made-up value is a 400, `low` thinks a fifth of
/// `max`), while DeepSeek V4 ignores it entirely and MiMo's depth did not
/// follow it. All three really stop thinking on `thinking: {"type": "disabled"}`.
#[test]
fn gateway_thinking_families_get_their_measured_levels() {
    for model in ["glm-5.3", "GLM-5", "zai/glm-5.1", "glm-6"] {
        assert_eq!(
            levels_for_model(model),
            ["none", "low", "medium", "high", "max"],
            "{model}"
        );
        assert_eq!(thinking_wire(model), ThinkingWire::SwitchAndEffort, "{model}");
        assert_eq!(closest_level(model, "xhigh"), Some("max"), "{model}");
    }
    for model in [
        "deepseek-v4.1-flash",
        "deepseek-v4-flash-free",
        "opencode/deepseek-v4-pro",
        "mimo-v2.6-flash",
        "MiMo-V2.5-Pro",
    ] {
        assert_eq!(levels_for_model(model), ["none", "high"], "{model}");
        assert_eq!(thinking_wire(model), ThinkingWire::SwitchOnly, "{model}");
        // Asking for a little thinking must not switch it off.
        assert_eq!(closest_level(model, "low"), Some("high"), "{model}");
        assert_eq!(closest_level(model, "none"), Some("none"), "{model}");
    }
    // Families never measured keep their previous behaviour.
    assert_eq!(thinking_wire("glm-4.6-thinking"), ThinkingWire::Effort);
    assert_eq!(thinking_wire("gpt-6.2-sol"), ThinkingWire::Effort);
    assert!(levels_for_model("glm-4.6").is_empty());
}

#[test]
fn models_without_levels_take_no_field_at_all() {
    for model in ["MiniMax-M3", "gpt-4o", "kimi-k3"] {
        assert!(levels_for_model(model).is_empty(), "{model}");
        assert!(!model_has_levels(model), "{model}");
        assert_eq!(closest_level(model, "high"), None, "{model}");
    }
}

/// Claude never sees the word — `anthropic_thinking_config` turns it into a
/// budget — so every rung is meaningful, except `minimal` which would just be a
/// second name for `none`.
#[test]
fn claude_gets_the_budget_ladder() {
    assert_eq!(
        levels_for_model("claude-opus-4-7"),
        ["none", "low", "medium", "high", "xhigh", "max"]
    );
    assert!(!levels_for_model("claude-opus-4-7").contains(&"minimal"));
}

#[test]
fn a_level_the_model_lacks_narrows_to_the_nearest_one_it_has() {
    // The two that used to hard-fail a turn.
    assert_eq!(closest_level("gpt-5.5", "max"), Some("xhigh"));
    assert_eq!(closest_level("gpt-5.5", "minimal"), Some("low"));
    // Ties break upward: `minimal` sits one step from both `none` and `low`,
    // and quietly turning thinking off is the worse surprise.
    assert_eq!(closest_level("gpt-5.1", "xhigh"), Some("high"));
    assert_eq!(closest_level("o3-mini", "none"), Some("low"));
    assert_eq!(closest_level("o3-mini", "max"), Some("high"));
    // Supported levels pass through untouched.
    assert_eq!(closest_level("gpt-5.6-sol", "max"), Some("max"));
    assert_eq!(closest_level("gpt-6-astra", "max"), Some("max"));
    assert_eq!(closest_level("gpt-5.5", "none"), Some("none"));
}

#[test]
fn an_unknown_level_falls_back_to_the_app_default() {
    // Hand-edited config, or a rung some future model adds.
    assert_eq!(closest_level("gpt-5.5", "turbo"), Some(DEFAULT_LEVEL));
    assert_eq!(closest_level("o3-mini", ""), Some(DEFAULT_LEVEL));
    // Whitespace and casing are the caller's mistake, not a new level.
    assert_eq!(closest_level("gpt-5.6-sol", "  MAX  "), Some("max"));
}

/// Every per-model subset has to be a subset of the full ladder, in the same
/// weakest → strongest order — `closest_level` measures distance along it.
#[test]
fn every_subset_stays_ordered_along_the_full_ladder() {
    let rank = |level: &str| ALL_LEVELS.iter().position(|known| *known == level);
    for model in [
        "gpt-5.6-sol",
        "gpt-6-astra",
        "gpt-5.5",
        "gpt-5.4",
        "gpt-5.1",
        "gpt-5-mini",
        "o3-mini",
        "claude-opus-4-7",
        "claude-sonnet-4-6",
        "claude-fable-5-1",
        "claude-mythos-preview",
        "claude-haiku-4-5-20251001",
        "glm-5.3",
        "deepseek-v4.1-flash",
    ] {
        let ranks: Vec<_> = levels_for_model(model)
            .iter()
            .map(|level| rank(level).unwrap_or_else(|| panic!("{model}: unknown level {level}")))
            .collect();
        let mut sorted = ranks.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ranks, sorted, "{model}: levels must ascend without repeats");
    }
    assert!(rank(DEFAULT_LEVEL).is_some());
}

/// Claude 4.7 and later answer `{"type": "enabled"}` with a 400 and 5.x think by
/// default, so the shape is read from the model ID (thinking docs, read
/// 2026-10-17).
#[test]
fn claude_thinking_shape_follows_the_model_generation() {
    use ClaudeThinking::{Adaptive, Manual, Unsupported};
    for (model, expected) in [
        ("claude-opus-4-8", Adaptive { on_by_default: false, xhigh: true }),
        ("claude-opus-4-7", Adaptive { on_by_default: false, xhigh: true }),
        ("claude-opus-4.7", Adaptive { on_by_default: false, xhigh: true }),
        ("claude-opus-4-6", Adaptive { on_by_default: false, xhigh: false }),
        ("claude-sonnet-4-6", Adaptive { on_by_default: false, xhigh: false }),
        ("claude-opus-5-5", Adaptive { on_by_default: true, xhigh: true }),
        ("claude-sonnet-5", Adaptive { on_by_default: true, xhigh: true }),
        ("claude-haiku-5-5", Adaptive { on_by_default: true, xhigh: true }),
        ("claude-fable-5-1", Adaptive { on_by_default: true, xhigh: true }),
        ("claude-mythos-preview", Adaptive { on_by_default: true, xhigh: false }),
        ("claude-opus-4-5-20251101", Manual),
        ("claude-haiku-4-5-20251001", Manual),
        ("claude-sonnet-4-20250514", Manual),
        ("claude-3-7-sonnet-20250219", Manual),
        ("anthropic.claude-sonnet-4-5-20250929-v1:0", Manual),
        ("claude-3-5-sonnet-latest", Unsupported),
    ] {
        assert_eq!(claude_thinking(model), Some(expected), "{model}");
    }
    assert_eq!(claude_thinking("gpt-5.6-sol"), None);
    assert_eq!(claude_thinking("deepseek-v4-pro"), None);
}

#[test]
fn claude_ladders_offer_only_levels_the_model_accepts() {
    assert_eq!(
        levels_for_model("claude-sonnet-4-6"),
        ["none", "low", "medium", "high", "max"]
    );
    assert_eq!(
        levels_for_model("claude-fable-5-1"),
        ["low", "medium", "high", "xhigh", "max"]
    );
    assert_eq!(
        levels_for_model("claude-mythos-preview"),
        ["low", "medium", "high", "max"]
    );
    assert!(!model_has_levels("claude-3-5-sonnet-latest"));
    // A model that thinks by default cannot be asked for `none`.
    assert_eq!(closest_level("claude-opus-5-5", "none"), Some("low"));
    // No `xhigh` on Sonnet 4.6: the tie breaks upward.
    assert_eq!(closest_level("claude-sonnet-4-6", "xhigh"), Some("max"));
}
