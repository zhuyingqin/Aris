use aris_chat::efficiency::Policy;
use runtime::token_diagnostics::Prefix;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, ThreadId};

#[derive(Default)]
struct Window {
    key: String,
    // Only the random routing hint can leave the process. The identity above
    // includes local project details and must never be sent to a provider.
    cache_scope: Option<u128>,
    generation: usize,
    pending_compactions: usize,
    // Track demand separately from tools kept visible only for cache reuse.
    catalog_generation: usize,
    selected: BTreeSet<String>,
    schemas: Option<BTreeSet<String>>,
    table_system: bool,
    order: Vec<String>,
    skills: Option<String>,
    prefixes: HashMap<(String, bool), Prefix>,
}

type Shared = Arc<Mutex<Window>>;
static WINDOWS: OnceLock<Mutex<HashMap<String, Shared>>> = OnceLock::new();

pub(super) fn forget(id: &str) {
    if let Ok(mut map) = WINDOWS.get_or_init(Default::default).lock() {
        map.remove(id);
    }
}

#[derive(Default)]
pub(super) struct Turn {
    window: Shared,
    sent_order: Vec<String>,
    attempts: Vec<Value>,
    pending: HashMap<ThreadId, usize>,
    projection: Value,
    tokens: u64,
    cost: f64,
    unknown_price: bool,
    measured: usize,
}

impl Turn {
    pub fn begin(
        &mut self,
        id: &str,
        key: String,
        generation: usize,
        stable: bool,
    ) -> Option<BTreeSet<String>> {
        let mut map = WINDOWS.get_or_init(Default::default).lock().ok()?;
        if map.len() >= super::MAX_CACHED_CHAT_SESSIONS * 8 && !map.contains_key(id) {
            map.clear();
        }
        let shared = map.entry(id.to_owned()).or_default();
        let mut window = shared.lock().ok()?;
        if window.key != key
            || window.cache_scope.is_some() != stable
            || generation < window.generation
            || (!stable && generation != window.generation)
        {
            drop(window);
            *shared = Arc::new(Mutex::new(Window {
                key,
                cache_scope: stable.then(rand::random),
                generation,
                ..Window::default()
            }));
            window = shared.lock().ok()?;
        }
        self.window = shared.clone();
        // Manual and preflight compactions happen outside the turn client.
        // A compaction observed inside a turn already advanced this counter.
        window.pending_compactions += generation - window.generation;
        window.generation = generation;
        if generation != window.catalog_generation {
            // Wait for a natural history rewrite to drop stale schemas. A
            // second compression without a routed turn is not an idle period.
            let selected = std::mem::take(&mut window.selected);
            if !selected.is_empty() {
                if let Some(names) = &mut window.schemas {
                    names.retain(|name| selected.contains(name));
                }
            }
            window.catalog_generation = generation;
        }
        window.schemas.clone()
    }

    pub fn cache_scope(&self) -> Option<u128> {
        self.window.lock().ok()?.cache_scope
    }

    pub fn compacted(&self) {
        if let Ok(mut window) = self.window.lock() {
            window.generation += 1;
            window.pending_compactions += 1;
        }
    }

    pub fn order_catalog(&self, specs: &mut [aris_chat::ChatToolSpec], active: &BTreeSet<String>) {
        if let Ok(window) = self.window.lock() {
            aris_chat::efficiency::order_for_cache(specs, &window.order, active);
        }
    }

    pub fn allow_table_system(&self) -> bool {
        self.window
            .lock()
            .is_ok_and(|window| window.schemas.is_none() || window.table_system)
    }

    pub fn save(&self, names: &BTreeSet<String>, selected: &BTreeSet<String>, table_system: bool) {
        if let Ok(mut window) = self.window.lock() {
            let previous = window.schemas.replace(names.clone()).unwrap_or_default();
            window.selected.retain(|name| names.contains(name));
            window
                .selected
                .extend(names.intersection(selected).cloned());
            // Include tools discovered by ToolSearch during the turn.
            window.selected.extend(names.difference(&previous).cloned());
            window.table_system = table_system;
            window.order = self
                .sent_order
                .iter()
                .filter(|name| names.contains(*name))
                .cloned()
                .collect();
        }
    }

    pub fn project(
        &mut self,
        prompt: &mut [String],
        policy: Policy,
        plan: &aris_chat::ToolRoutingPlan,
    ) -> Option<String> {
        self.projection = json!({"shadow":policy.shadow,"schemaBudget":policy.schemas,"skillBudget":policy.skills,
            "decision": plan.reasons.iter().find(|s|s.starts_with("schema estimate "))});
        let Some(section) = prompt
            .iter_mut()
            .find(|s| s.starts_with("# Available skills\n"))
        else {
            if let Ok(mut window) = self.window.lock() {
                window.skills = None;
            }
            return None;
        };
        let mut candidate = section.clone();
        if let Some(cap) = policy.skills {
            let spent =
                aris_chat::efficiency::budget_skills(std::slice::from_mut(&mut candidate), cap);
            self.projection["descriptionTokens"] = json!(spent);
        }
        self.projection["skillBefore"] = json!(runtime::estimate_text_tokens(section));
        self.projection["skillAfter"] = json!(runtime::estimate_text_tokens(&candidate));
        if policy.shadow {
            return None;
        }
        if policy.stable_routing(plan) {
            let mut window = self.window.lock().ok()?;
            if let Some(old) = &window.skills {
                // A skill can move between project and user sources while
                // keeping its description. Only strip true additions, then
                // check the header, source headings and remaining lines too.
                let prior: BTreeSet<_> = old.lines().filter(|l| l.starts_with("- ")).collect();
                let mut added = Vec::new();
                let retained = candidate.lines().filter(|line| {
                    if line.starts_with("- ") && !prior.contains(line) {
                        added.push(*line);
                        false
                    } else {
                        true
                    }
                });
                if old.lines().eq(retained) {
                    *section = old.clone();
                    return (!added.is_empty())
                        .then(|| format!("Additional available skills:\n{}", added.join("\n")));
                }
            }
            window.skills = Some(candidate.clone());
        }
        *section = candidate;
        None
    }

    pub fn send(&mut self, protocol: &str, body: &Value) {
        // Chat Completions nests the name, Responses and Messages do not.
        // Ignore auxiliary requests (e.g. compaction) without the routed catalog.
        if let Some(tools) = body["tools"].as_array() {
            let names = tools.iter().filter_map(|tool| {
                tool["name"]
                    .as_str()
                    .or_else(|| tool["function"]["name"].as_str())
            });
            if names.clone().any(|name| name == "ToolSearch") {
                self.sent_order = names.map(str::to_owned).collect();
            }
        }
        let thread = thread::current().id();
        let Ok(mut window) = self.window.lock() else {
            return;
        };
        let model = body["model"].as_str().unwrap_or_default();
        // The summarizer may use the very same model. Its tool-free request
        // must not replace the prefix of the main, tool-enabled conversation.
        let has_tools = body["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty());
        let compactions = if has_tools {
            std::mem::take(&mut window.pending_compactions)
        } else {
            0
        };
        let estimate = window
            .prefixes
            .entry((model.to_owned(), has_tools))
            .or_default()
            .observe(protocol, body);
        let index = self.attempts.len();
        let mut logical = index + 1;
        if let Some(previous) = self.pending.insert(thread, index) {
            logical = self.attempts[previous]["request"]
                .as_u64()
                .unwrap_or_default() as usize;
            self.attempts[previous]["outcome"] = json!("resent");
        }
        self.attempts
            .push(json!({"request":logical,"send":index+1,"protocol":protocol,
            "estimate":estimate,"outcome":"pending","model":model,
            "hasTools":has_tools,"compactionsSinceSend":compactions}));
    }

    pub fn finish(&mut self, ok: bool, usage: Option<runtime::TokenUsage>) {
        let thread = thread::current().id();
        let Some(index) = self.pending.remove(&thread) else {
            return;
        };
        let last = &mut self.attempts[index];
        last["outcome"] = json!(if ok { "ok" } else { "error" });
        if let Some(u) = usage {
            self.measured += 1;
            self.tokens += u64::from(u.prompt_tokens()) + u64::from(u.output_tokens);
            if let Some(price) = last["model"].as_str().and_then(runtime::pricing_for_model) {
                self.cost += u.estimate_cost_usd_with_pricing(price).total_cost_usd();
            } else {
                self.unknown_price = true;
            }
            last["usage"] = json!({"prompt":u.prompt_tokens(),"output":u.output_tokens,
                "read":u.cache_read_input_tokens,"write":u.cache_creation_input_tokens,"fresh":u.input_tokens});
        }
    }

    pub fn report(&self) -> Value {
        json!({"attempts":self.attempts,"projection":self.projection,"tokens":self.tokens,"measured":self.measured,
            "estimatedUsd":(!self.unknown_price && self.measured > 0).then_some(self.cost)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_window_compaction_preserves_only_the_actual_prefix() {
        let id = "token-window-compacted";
        let mut turn = Turn::default();
        turn.begin(id, "model-a".into(), 0, true);
        let scope = turn.cache_scope().unwrap();
        let mut body = json!({"model":"same", "tools":[{"name":"ToolSearch"}],
            "instructions":"stable", "input":[{"role":"user","content":"private first task"}]});
        turn.send("responses", &body);
        turn.finish(true, None);
        turn.send(
            "responses",
            &json!({"model":"same", "instructions":"summarize", "input":[]}),
        );
        turn.finish(
            true,
            Some(runtime::TokenUsage {
                input_tokens: 77,
                ..Default::default()
            }),
        );
        turn.compacted();
        body["input"][0]["content"] = json!("new continuation");
        turn.send("responses", &body);
        turn.finish(true, None);
        let report = turn.report();
        assert_eq!(report["tokens"], 77);
        let attempt = &report["attempts"][2];
        assert_eq!(attempt["compactionsSinceSend"], 1);
        assert_eq!(attempt["estimate"]["change"], "messages");
        assert!(attempt["estimate"]["commonPrefix"].as_u64().unwrap() > 0);
        assert!(!report.to_string().contains("private"));
        assert!(!report.to_string().contains(&format!("{scope:032x}")));
        let names = BTreeSet::from(["ToolSearch".into()]);
        turn.save(&names, &names, true);

        let mut next = Turn::default();
        assert_eq!(
            next.begin(id, "model-a".into(), 1, true),
            Some(names.clone())
        );
        assert_eq!(next.cache_scope(), Some(scope));
        next.send("responses", &body);
        assert_eq!(next.report()["attempts"][0]["compactionsSinceSend"], 0);
        // Two manual/preflight commits before the next routed request.
        let mut later = Turn::default();
        assert_eq!(later.begin(id, "model-a".into(), 3, true), Some(names));
        later.send("responses", &json!({"model":"same", "input":[]}));
        later.finish(true, None);
        body["tools"][0]["description"] = json!("current definition");
        later.send("responses", &body);
        let report = later.report();
        assert_eq!(report["attempts"][0]["compactionsSinceSend"], 0);
        assert_eq!(report["attempts"][1]["compactionsSinceSend"], 2);
        assert_eq!(report["attempts"][1]["estimate"]["change"], "tools");
        assert_eq!(report["attempts"][1]["estimate"]["commonPrefix"], 0);
        forget(id);
    }

    #[test]
    fn token_window_compaction_rechecks_live_table_catalog_and_budget() {
        use aris_chat::{efficiency, route_chat_tools, ToolRoutingMode};
        let id = "token-window-table-route";
        let mut specs = aris_chat::chat_tool_specs(tools::mvp_tool_specs());
        let policy = Policy {
            schemas: Some(12288),
            skills: None,
            stabilize: true,
            shadow: false,
        };
        let text = "按 source 分组统计 sample.json 的均值";
        let mut first = Turn::default();
        first.begin(id, "project".into(), 0, true);
        let mut plan = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        plan.active_names.insert("session_search".into());
        efficiency::apply(&mut plan, &specs, text, None, &BTreeSet::new(), policy);
        assert!(plan.active_names.contains("session_search"));
        first.save(&plan.active_names, &plan.active_names, true);

        let mut next = Turn::default();
        let prior = next.begin(id, "project".into(), 1, true);
        let dir = tempfile::tempdir().unwrap();
        let mut current = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        current.adapt_table_route(text, &specs, dir.path(), prior.as_ref(), &BTreeSet::new());
        assert!(!current.active_names.contains("session_search"));
        let mut tight = current.clone();
        efficiency::apply(
            &mut current,
            &specs,
            text,
            prior.as_ref(),
            &BTreeSet::new(),
            policy,
        );
        assert!(current.active_names.contains("session_search"));
        efficiency::apply(
            &mut tight,
            &specs,
            text,
            prior.as_ref(),
            &BTreeSet::new(),
            Policy {
                schemas: Some(1),
                ..policy
            },
        );
        assert!(!tight.active_names.contains("session_search"));
        assert!(tight.active_names.contains("DataQuery"));

        specs.retain(|tool| tool.name != "DataQuery");
        let mut revoked = route_chat_tools(text, &specs, ToolRoutingMode::Active);
        efficiency::apply(
            &mut revoked,
            &specs,
            text,
            prior.as_ref(),
            &BTreeSet::new(),
            policy,
        );
        assert!(!revoked.active_names.contains("DataQuery"));
        assert!(policy
            .table_guidance(&revoked, text, next.allow_table_system())
            .system
            .is_none());
        forget(id);
    }

    #[test]
    fn token_window_retires_idle_tools_only_at_a_compaction_boundary() {
        let id = "token-window-expiry";
        let base = BTreeSet::from(["ToolSearch".into(), "DataQuery".into()]);
        let mut expanded = base.clone();
        expanded.insert("session_search".into());
        let mut t = Turn::default();
        t.begin(id, "same".into(), 0, true);
        t.save(&expanded, &base, true);
        // A newly discovered tool is carried past the first compression.
        t.compacted();
        assert_eq!(t.begin(id, "same".into(), 1, true), Some(expanded.clone()));
        t.save(&expanded, &base, true);
        assert_eq!(t.begin(id, "same".into(), 1, true), Some(expanded.clone()));
        t.save(&expanded, &base, true);
        assert_eq!(t.begin(id, "same".into(), 2, true), Some(base));
        assert!(t.allow_table_system());
        forget(id);
    }

    #[test]
    fn token_window_scope_resets_on_identity_policy_rollback_and_clear() {
        let id = "token-window-boundaries";
        let names = BTreeSet::from(["ToolSearch".into(), "DataQuery".into()]);
        let mut last_scope = None;
        for (identity, generation, enabled) in [
            ("project-a model-a read", 2, true),
            ("project-b model-a read", 3, true),
            ("project-b model-b read", 4, true),
            ("project-b model-b write", 5, true),
            ("project-b model-b write", 2, true),
            ("project-b model-b write", 3, false),
            ("project-b model-b write", 4, true),
        ] {
            let mut turn = Turn::default();
            assert!(turn
                .begin(id, identity.into(), generation, enabled)
                .is_none());
            assert_eq!(turn.cache_scope().is_some(), enabled);
            assert_ne!(turn.cache_scope(), last_scope);
            last_scope = turn.cache_scope();
            if enabled {
                turn.save(&names, &names, false);
            }
        }
        forget(id);
        let mut cleared = Turn::default();
        assert!(cleared
            .begin(id, "project-b model-b write".into(), 4, true)
            .is_none());
        assert_ne!(cleared.cache_scope(), last_scope);
        forget(id);
    }

    #[test]
    fn token_window_restores_only_this_sessions_last_routed_tool_order() {
        let id = "token-window-order";
        let mut turn = Turn::default();
        turn.begin(id, "permission-a".into(), 0, true);
        turn.send(
            "messages",
            &json!({"tools":[{"name":"ToolSearch"},{"name":"read_files"}]}),
        );
        assert_eq!(turn.sent_order, ["ToolSearch", "read_files"]);
        turn.send(
            "chat",
            &json!({"tools":[{"function":{"name":"read_files"}},
            {"function":{"name":"ToolSearch"}},{"function":{"name":"removed"}}]}),
        );
        turn.send("chat", &json!({"tools":[{"name":"auxiliary"}]}));
        turn.send("chat", &json!({"messages":[]}));
        let names = BTreeSet::from(["ToolSearch".to_owned(), "read_files".to_owned()]);
        assert!(turn.allow_table_system());
        turn.save(&names, &names, false);
        let mut next = Turn::default();
        assert_eq!(next.begin(id, "permission-a".into(), 1, true), Some(names));
        assert!(!next.allow_table_system());
        assert_eq!(
            next.window.lock().unwrap().order,
            ["read_files", "ToolSearch"]
        );
        assert!(!turn.report().to_string().contains("read_files"));
        assert!(next
            .begin("token-window-other", "permission-a".into(), 1, true)
            .is_none());
        assert!(next.window.lock().unwrap().order.is_empty());
        assert!(next.begin(id, "permission-b".into(), 2, true).is_none());
        assert!(next.allow_table_system());
        assert!(next.window.lock().unwrap().order.is_empty());
        forget(id);
        forget("token-window-other");
    }
    #[test]
    fn token_window_skill_changes_are_reversible() {
        let mut turn = Turn::default();
        let id = "token-window-skills";
        turn.begin(id, "same".into(), 0, true);
        let plan = aris_chat::route_chat_tools("", &[], aris_chat::ToolRoutingMode::Active);
        let policy = Policy {
            schemas: None,
            skills: Some(500),
            stabilize: true,
            shadow: false,
        };
        let mut initial = ["# Available skills\n- `/a` - one".to_owned()];
        turn.project(&mut initial, policy, &plan);
        let mut turn = Turn::default();
        turn.begin(id, "same".into(), 1, true);
        let mut expanded = [format!("{}\n- `/b` - two", initial[0])];
        let delta = turn.project(&mut expanded, policy, &plan).unwrap();
        assert_eq!(expanded, initial);
        assert!(delta.contains("/b"));
        let mut revoked = ["# Available skills\n- `/b` - two".to_owned()];
        assert!(turn.project(&mut revoked, policy, &plan).is_none());
        assert!(!revoked[0].contains("/a"));
        let mut moved = ["# Available skills\n## Project\n- `/b` - two".to_owned()];
        assert!(turn.project(&mut moved, policy, &plan).is_none());
        assert!(moved[0].contains("## Project"));
        assert!(turn.project(&mut [], policy, &plan).is_none());
        assert!(turn.window.lock().unwrap().skills.is_none());
        forget(id);
    }

    #[test]
    fn token_window_replay() {
        let mut turn = Turn::default();
        turn.begin("token-window-test", "one".into(), 0, true);
        let body = json!({"messages":[{"role":"user","content":"private"}]});
        turn.send("chat", &body);
        turn.send("chat", &body);
        turn.finish(
            true,
            Some(runtime::TokenUsage {
                input_tokens: 10,
                cache_read_input_tokens: 20,
                output_tokens: 7,
                ..Default::default()
            }),
        );
        let result = turn.report();
        assert_eq!(result["tokens"], 37);
        assert_eq!(result["measured"], 1);
        assert_eq!(result["attempts"][0]["outcome"], "resent");
        assert_eq!(result["attempts"][1]["estimate"]["change"], "identical");
        assert!(!result.to_string().contains("private"));
        let names = BTreeSet::from(["ToolSearch".into()]);
        turn.save(&names, &names, true);
        assert!(turn.allow_table_system());
        assert!(Turn::default()
            .begin("token-window-test", "one".into(), 0, true)
            .is_some());
        assert!(Turn::default()
            .begin("token-window-test", "two".into(), 0, true)
            .is_none());
        forget("token-window-test");
    }
}
