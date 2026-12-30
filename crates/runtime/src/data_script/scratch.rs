//! A scratchpad belongs to one run_turn stack frame. Nothing is serialized
//! into session history; a fork, rewind or subsequent turn starts empty.
use super::*;
use std::path::Path;

#[derive(Clone, Default)]
pub(crate) struct Scratch(BTreeMap<String, Entry>);
#[derive(Clone)]
struct Entry {
    binding: String,
    parent: String,
    value: Value,
    revisions: BTreeMap<String, String>,
}

impl Scratch {
    pub(super) fn binding(req: &Request, root: Option<&Path>) -> Option<String> {
        let root = crate::canonicalize(root?).ok()?;
        let mut paths = req.paths.clone();
        paths.sort();
        let mut sources = req.sources.clone();
        sources.sort();
        Some(crate::content_revision(
            json!([root.to_str()?, paths, sources])
                .to_string()
                .as_bytes(),
        ))
    }

    pub(super) fn commit(
        &mut self,
        report: &Report,
        binding: Option<String>,
        parent: &str,
    ) -> Result<(), String> {
        if report.staged.is_empty() {
            return Ok(());
        }
        let binding = binding.ok_or("store unavailable")?;
        if report.unversioned || report.revisions.is_empty() || report.revisions.len() > 32 {
            return Err("store requires versioned reads or queries only (up to 32 files)".into());
        }
        let mut next = self.clone();
        for (key, value) in &report.staged {
            next.0.insert(
                key.clone(),
                Entry {
                    binding: binding.clone(),
                    parent: parent.into(),
                    value: value.clone(),
                    revisions: report.revisions.clone(),
                },
            );
        }
        if next.0.len() > 8 {
            return Err("store key limit reached".into());
        }
        *self = next;
        Ok(())
    }

    pub(super) fn access(
        &self,
        op: &str,
        args: &Value,
        binding: Option<&str>,
        host: &impl Host,
        report: &mut Report,
        deadline: Instant,
    ) -> Result<Value, String> {
        report.accesses += 1;
        if report.accesses > 16 {
            return Err("store access limit reached".into());
        }
        let key = args["key"]
            .as_str()
            .filter(|k| {
                !k.is_empty()
                    && k.len() <= 48
                    && k.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            })
            .ok_or("invalid store key")?;
        let binding = binding.ok_or("store unavailable")?;
        if op == "store" {
            let value = args.get("value").ok_or("missing store value")?;
            if value.to_string().len() > 4096 {
                return Err("store value exceeds 4096 bytes".into());
            }
            report.staged.insert(key.into(), value.clone());
            return Ok(json!(true));
        }
        let entry = self
            .0
            .get(key)
            .filter(|e| e.binding == binding)
            .ok_or("missing or out-of-scope store entry")?;
        let root = crate::canonicalize(host.workspace().ok_or("no workspace")?)
            .map_err(|_| "missing workspace")?;
        let files = crate::file_ops::FileContext::new(Some(host.session()));
        for (path, revision) in &entry.revisions {
            if host.cancelled() || Instant::now() >= deadline {
                return Err("store verification interrupted".into());
            }
            if !bridge::valid_path(path) || !files.matches_revision(&root.join(path), revision) {
                return Err("stored source changed or unavailable".into());
            }
            if report
                .revisions
                .insert(path.clone(), revision.clone())
                .is_some_and(|old| old != *revision)
            {
                return Err("source changed during script".into());
            }
        }
        report.loaded.insert(entry.parent.clone());
        Ok(entry.value.clone())
    }
}
