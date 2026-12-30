//! Ordinary chat only. Routing changes schema visibility, never authorization.
use super::{
    context_window_for_model, per_tool_schema_overhead_tokens, resolve_named, ChatToolSpec,
    ToolRoutingMode, ToolRoutingPlan, COLLABORATION_COMPANION_TOOLS, MAX_ACTIVE_TOOLS,
    TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub struct Policy {
    pub schemas: Option<usize>,
    pub skills: Option<usize>,
    pub stabilize: bool,
    pub shadow: bool,
}

#[derive(Default)]
pub struct TableGuidance {
    pub system: Option<&'static str>,
    pub turn: Option<&'static str>,
}

impl Policy {
    #[must_use]
    pub fn stable_routing(self, plan: &ToolRoutingPlan) -> bool {
        self.stabilize && !self.shadow && plan.mode == ToolRoutingMode::Active
    }

    /// Establish a static instruction at the start of a window only. Once
    /// a request omits it, keep using the original per-task cues instead
    /// of inserting a new system section in front of existing history.
    #[must_use]
    pub fn table_guidance(
        self,
        plan: &ToolRoutingPlan,
        text: &str,
        allow_system: bool,
    ) -> TableGuidance {
        if self.shadow {
            return TableGuidance::default();
        }
        let Some(hint) = plan.table_query_hint(text) else {
            return TableGuidance::default();
        };
        if allow_system && self.stable_routing(plan) {
            TableGuidance {
                system: Some(concat!(
                    "Unless the user requests another method, use DataQuery directly for simple local CSV/JSON analysis, ",
                    "even if earlier files used read_files. Do not read the file into chat. ",
                    "DOI: op=deduplicate, normalize=doi, check rowCount and issueCounts. ",
                    "Groups: op=aggregate, numeric field, group_by columns."
                )),
                turn: hint.contains("DataScript").then_some(hint),
            }
        } else {
            TableGuidance {
                system: None,
                turn: Some(hint),
            }
        }
    }

    pub fn for_model(model: &str) -> Self {
        fn budget(name: &str, default: usize) -> Option<usize> {
            let cap = std::env::var(name)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(default);
            (cap > 0).then_some(cap)
        }
        let window = context_window_for_model(model);
        let mode = std::env::var("ARIS_TOKEN_POLICY").unwrap_or_default();
        let enabled = mode != "off";
        Self {
            schemas: enabled
                .then(|| budget("ARIS_SCHEMA_TOKENS", (window / 16).clamp(4096, 12288)))
                .flatten(),
            skills: enabled
                .then(|| budget("ARIS_SKILL_TOKENS", (window / 50).min(5000)))
                .flatten(),
            stabilize: enabled && std::env::var("ARIS_STABLE_CATALOG").as_deref() != Ok("0"),
            shadow: mode == "shadow",
        }
    }
}

/// Keep surviving schemas in their last published order. Only the names
/// survive a turn, never the definitions or the permission requirements.
/// Deferred tools go last so the first ToolSearch expansion also appends.
pub fn order_for_cache(specs: &mut [ChatToolSpec], previous: &[String], active: &BTreeSet<String>) {
    let positions: BTreeMap<_, _> = previous
        .iter()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i))
        .collect();
    specs.sort_by_key(|spec| {
        if active.contains(&spec.name) {
            positions
                .get(spec.name.as_str())
                .copied()
                .unwrap_or(previous.len())
        } else {
            previous.len() + 1
        }
    });
}

/// Only generated skill listings enter this function. Keep names and source
/// ordering even when descriptions (including argument hints) cannot fit.
pub fn budget_skills(prompt: &mut [String], cap: usize) -> usize {
    let mut left = cap;
    for section in prompt
        .iter_mut()
        .filter(|s| s.starts_with("# Available skills\n"))
    {
        let mut lines = Vec::new();
        for line in section.lines() {
            let Some((command, _)) = line.strip_prefix("- `/").and_then(|s| s.split_once("` - "))
            else {
                lines.push(line.to_owned());
                continue;
            };
            let name = command.split_whitespace().next().unwrap_or(command);
            let mut short = format!("- `/{name}`");
            if let Some((_, alias)) = line.split_once(" - Alias of /") {
                if let Some(target) = alias.split_whitespace().next() {
                    short.push_str(&format!(" → /{target}"));
                }
            }
            let extra = runtime::estimate_text_tokens(line)
                .saturating_sub(runtime::estimate_text_tokens(&short));
            if extra <= left {
                left -= extra;
                lines.push(line.to_owned());
            } else {
                lines.push(short);
            }
        }
        *section = lines.join("\n");
    }
    cap - left
}

fn total(names: &BTreeSet<String>, costs: &BTreeMap<String, usize>) -> usize {
    TOOL_SCHEMA_WRAPPER_OVERHEAD_TOKENS + names.iter().filter_map(|n| costs.get(n)).sum::<usize>()
}

pub fn apply(
    plan: &mut ToolRoutingPlan,
    specs: &[ChatToolSpec],
    user_text: &str,
    previous: Option<&BTreeSet<String>>,
    carried: &BTreeSet<String>,
    policy: Policy,
) {
    apply_with_order(plan, specs, user_text, previous, &[], carried, policy);
}

/// The wire order is a tie-breaker only; it can never introduce a tool.
pub fn apply_with_order(
    plan: &mut ToolRoutingPlan,
    specs: &[ChatToolSpec],
    user_text: &str,
    previous: Option<&BTreeSet<String>>,
    previous_order: &[String],
    carried: &BTreeSet<String>,
    policy: Policy,
) {
    if plan.mode == ToolRoutingMode::Off
        || !plan.catalog_names.contains("ToolSearch")
        || (policy.schemas.is_none() && !policy.stabilize)
    {
        return;
    }
    let costs = per_tool_schema_overhead_tokens(specs, true);
    let before = total(&plan.active_names, &costs);
    let mut chosen = plan.pinned_names.clone();
    if plan.profile == "small-catalog" {
        if policy.schemas.is_none_or(|cap| before <= cap) {
            return;
        }
        chosen = resolve_named(&plan.catalog_names, super::PINNED_CORE_TOOLS)
            .into_iter()
            .chain(resolve_named(
                &plan.catalog_names,
                super::platform_shell_tools(),
            ))
            .collect();
        chosen.insert("ToolSearch".into());
        let lowered = user_text.to_lowercase();
        let intent = super::routing_text(&lowered);
        if let Some(batch) = super::workspace_group(&intent, &plan.catalog_names, carried) {
            chosen.extend(batch.required);
        }
        if let Some(table) = super::table_routing::group(&intent, &plan.catalog_names) {
            chosen.extend(table.required);
        }
        chosen.extend(
            plan.catalog_names
                .iter()
                .filter(|n| super::mentions_tool(&lowered, n))
                .cloned(),
        );
        if !policy.shadow {
            plan.pinned_names = chosen.clone();
        }
    }
    let prior = previous.filter(|_| policy.stabilize && plan.mode == ToolRoutingMode::Active);
    if chosen.contains("spawn_agent") || chosen.contains("Agent") {
        chosen.extend(
            resolve_named(&plan.catalog_names, COLLABORATION_COMPANION_TOOLS)
                .into_iter()
                .filter(|n| plan.active_names.contains(n)),
        );
    }
    let mut used = total(&chosen, &costs);
    // A new profile need not mean a new capability. For example, the core
    // already covers read-then-edit. Do not refill optional slots on that
    // follow-up, but never suppress a new intent, carry or companion.
    let demand = plan.intent_names.intersection(&plan.active_names);
    // A warm prefix is not a reason to reintroduce a declined batch writer.
    let exclude_patch = prior.is_some_and(|old| old.contains("WorkspacePatch"))
        && !plan.active_names.contains("WorkspacePatch")
        && super::workspace_routing::read_only(&super::routing_text(&user_text.to_lowercase()));
    let stable = !exclude_patch
        && prior.is_some_and(|old| {
            chosen.is_subset(old)
                && old.is_subset(&plan.catalog_names)
                && demand.clone().all(|n| old.contains(n))
                && carried
                    .intersection(&plan.active_names)
                    .all(|n| old.contains(n))
                && old.len() <= MAX_ACTIVE_TOOLS
                && policy.schemas.is_none_or(|cap| total(old, &costs) <= cap)
        });
    let candidates = carried
        .intersection(&plan.active_names)
        .chain(demand.filter(|_| prior.is_some() && plan.profile != "small-catalog"))
        .chain(
            previous_order
                .iter()
                .filter(|n| prior.is_some_and(|old| old.contains(*n))),
        )
        .chain(prior.into_iter().flatten())
        .chain(plan.active_names.iter().filter(|_| !stable));
    for name in candidates {
        if chosen.len() >= MAX_ACTIVE_TOOLS {
            break;
        }
        if !plan.catalog_names.contains(name)
            || chosen.contains(name)
            || (exclude_patch && name == "WorkspacePatch")
        {
            continue;
        }
        let size = costs.get(name).copied().unwrap_or_default();
        if policy.schemas.is_none_or(|cap| used + size <= cap) {
            chosen.insert(name.clone());
            used += size;
        }
    }
    plan.reasons.push(format!(
        "schema estimate {before} -> {used}, budget {:?}, stable {stable}, shadow {}",
        policy.schemas, policy.shadow
    ));
    if !policy.shadow {
        plan.active_names = chosen;
        plan.deferred_names = plan
            .catalog_names
            .difference(&plan.active_names)
            .cloned()
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn efficiency_keeps_only_order_and_uses_current_schema_and_permission() {
        let mut specs =
            ["new2", "deferred", "ToolSearch", "updated", "new1"].map(|name| ChatToolSpec {
                name: name.into(),
                description: format!("fresh {name}"),
                input_schema: serde_json::json!({"required":["current"]}),
                required_permission: runtime::PermissionMode::WorkspaceWrite,
            });
        let active = BTreeSet::from(["new1", "new2", "ToolSearch", "updated"].map(str::to_owned));
        let previous = ["removed", "updated", "deferred", "ToolSearch"].map(str::to_owned);
        order_for_cache(&mut specs, &previous, &active);
        assert_eq!(
            specs.each_ref().map(|spec| spec.name.as_str()),
            ["updated", "ToolSearch", "new2", "new1", "deferred"]
        );
        assert_eq!(specs[0].description, "fresh updated");
        assert_eq!(specs[0].input_schema["required"][0], "current");
        assert_eq!(
            specs[0].required_permission,
            runtime::PermissionMode::WorkspaceWrite
        );
    }

    #[test]
    fn efficiency_guidance_respects_opt_out_and_policy() {
        let specs = super::super::chat_tool_specs(tools::mvp_tool_specs());
        let task = "Deduplicate DOIs in private.csv";
        let plan = super::super::route_chat_tools(task, &specs, ToolRoutingMode::Active);
        let stable = Policy {
            schemas: None,
            skills: None,
            stabilize: true,
            shadow: false,
        };
        let hint = stable.table_guidance(&plan, task, true);
        assert!(!hint.system.unwrap().contains("private"));
        for field in ["rowCount", "issueCounts", "deduplicate", "group_by"] {
            assert!(hint.system.unwrap().contains(field));
        }
        assert!(hint.turn.is_none());
        let switched = stable.table_guidance(&plan, task, false);
        assert!(switched.system.is_none());
        assert_eq!(switched.turn, plan.table_query_hint(task));
        for text in [
            "Read private.csv with read_files",
            "Don't use DataQuery to deduplicate DOIs",
            "hello",
        ] {
            let skipped = stable.table_guidance(&plan, text, true);
            assert!(skipped.system.is_none() && skipped.turn.is_none());
        }
        let legacy = Policy {
            stabilize: false,
            ..stable
        }
        .table_guidance(&plan, task, true);
        assert!(legacy.system.is_none() && legacy.turn == plan.table_query_hint(task));
        let shadow = Policy {
            shadow: true,
            ..stable
        }
        .table_guidance(&plan, task, true);
        assert!(shadow.system.is_none() && shadow.turn.is_none());
    }

    #[test]
    fn token_efficiency_offline_replay() {
        let mut specs = vec![];
        for i in 0..101 {
            specs.push(ChatToolSpec {
                name: if i==0 {"ToolSearch".into()} else {format!("mcp__sample__tool_{i:03}")},
                description: "Input and result field descriptions. ".repeat(70),
                input_schema: serde_json::json!({"type":"object","properties":{"id":{"type":"string"}}}),
                required_permission: runtime::PermissionMode::ReadOnly,
            });
        }
        let mut plan = super::super::route_chat_tools("", &specs, ToolRoutingMode::Active);
        let carried = specs
            .iter()
            .skip(1)
            .take(16)
            .map(|s| s.name.clone())
            .collect::<BTreeSet<_>>();
        plan.active_names.extend(carried.clone());
        let costs = per_tool_schema_overhead_tokens(&specs, true);
        let before = total(&plan.active_names, &costs);
        let policy = Policy {
            schemas: Some(8192),
            skills: Some(2560),
            stabilize: true,
            shadow: false,
        };
        apply(&mut plan, &specs, "", None, &carried, policy);
        let after = total(&plan.active_names, &costs);
        assert!(after < before && after <= 8192);
        let mut next = super::super::route_chat_tools("", &specs, ToolRoutingMode::Active);
        apply(
            &mut next,
            &specs,
            "",
            Some(&plan.active_names),
            &BTreeSet::new(),
            policy,
        );
        assert_eq!(next.active_names, plan.active_names);
        next.catalog_names.remove("mcp__sample__tool_001");
        next.active_names.remove("mcp__sample__tool_001");
        apply(
            &mut next,
            &specs,
            "",
            Some(&plan.active_names),
            &BTreeSet::new(),
            policy,
        );
        assert!(!next.active_names.contains("mcp__sample__tool_001"));
        let mut skills = ["# Available skills".to_owned()];
        for i in 0..100 {
            skills[0].push_str(&format!(
                "\n- `/skill_{i}` - {}",
                "Run a reproducible experiment. ".repeat(6)
            ));
        }
        let initial = runtime::estimate_text_tokens(&skills[0]);
        budget_skills(&mut skills, 2560);
        let final_size = runtime::estimate_text_tokens(&skills[0]);
        assert!(final_size < initial && skills[0].contains("/skill_99"));
        println!("Synthetic replay: schemas {before} -> {after}, skills {initial} -> {final_size}");
    }

    #[test]
    fn skill_budget_retains_alias_and_name() {
        let mut prompt = ["# Available skills\n## User\n- `/a ARG` - long description\n- `/b` - Alias of /a (profile: test). details".into()];
        assert_eq!(budget_skills(&mut prompt, 0), 0);
        assert!(prompt[0].contains("/b` → /a") && !prompt[0].contains("ARG"));
    }

    #[test]
    fn budget_preserves_search_and_shadow_projection() {
        let specs = ["ToolSearch", "huge", "small"].map(|name| ChatToolSpec {
            name: name.into(),
            description: "x ".repeat(if name == "huge" { 10000 } else { 1 }),
            input_schema: serde_json::json!({}),
            required_permission: runtime::PermissionMode::ReadOnly,
        });
        let mut plan = super::super::route_chat_tools("", &specs, ToolRoutingMode::Active);
        let original = plan.active_names.clone();
        let mut policy = Policy {
            schemas: Some(500),
            skills: None,
            stabilize: true,
            shadow: true,
        };
        apply(&mut plan, &specs, "", None, &BTreeSet::new(), policy);
        assert_eq!(plan.active_names, original);
        policy.shadow = false;
        let mut named = plan.clone();
        apply(&mut named, &specs, "huge", None, &BTreeSet::new(), policy);
        assert!(named.active_names.contains("huge"));
        apply(&mut plan, &specs, "", None, &BTreeSet::new(), policy);
        assert!(plan.pinned_names.contains("ToolSearch"));
        assert!(plan.active_names.contains("small") && plan.deferred_names.contains("huge"));
    }
}
