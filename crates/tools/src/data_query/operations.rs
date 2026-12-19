use super::{check_cancel, Row, Table};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Step {
    Filter {
        field: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        eq: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        gte: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        lte: Option<f64>,
    },
    Select {
        fields: Vec<String>,
    },
    Deduplicate {
        field: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        normalize: Option<Normalization>,
    },
    Aggregate {
        field: String,
        #[serde(default)]
        group_by: Vec<String>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Normalization {
    Doi,
    Lowercase,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Issue {
    step: usize,
    reason: String,
    source_rows: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_row: Option<usize>,
}

fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.trim().parse().ok())
        .filter(|x| x.is_finite())
}

fn missing(v: &Value) -> bool {
    v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty())
}

fn key(value: &Value, normalize: Option<&Normalization>) -> Result<Option<String>, String> {
    if missing(value) {
        return Ok(None);
    }
    if !value.is_string() && !value.is_boolean() && !value.is_number() {
        return Err("deduplicate expects a scalar key".into());
    }
    let Some(mode) = normalize else {
        return Ok(Some(value.to_string()));
    };
    let Some(raw) = value.as_str() else {
        return Err("normalization needs a text field".into());
    };
    let lower = raw.trim().to_lowercase();
    if matches!(mode, Normalization::Lowercase) {
        return Ok(Some(lower));
    }
    let doi = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ]
    .iter()
    .find_map(|prefix| lower.strip_prefix(prefix))
    .unwrap_or(&lower)
    .trim();
    // A shape check only. No external resolver is contacted.
    Ok(doi.split_once('/').and_then(|(prefix, suffix)| {
        let reg = prefix.strip_prefix("10.")?;
        (!reg.is_empty()
            && reg.bytes().all(|c| c.is_ascii_digit())
            && !suffix.is_empty()
            && !doi.chars().any(char::is_whitespace))
        .then(|| doi.to_owned())
    }))
}

pub(super) fn plain_doi(value: &Value) -> bool {
    value.is_null()
        || value.as_str() == Some("")
        || key(value, Some(&Normalization::Doi))
            .ok()
            .flatten()
            .as_deref()
            .is_some_and(|normalized| Some(normalized) == value.as_str())
}

pub(super) fn failed(data: &Map<String, Value>) -> bool {
    ["ok", "success"].iter().any(|key| {
        data.get(*key).is_some_and(|v| {
            v.as_bool() == Some(false)
                || v.as_str()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("false"))
        })
    }) || data.get("status").and_then(Value::as_str).is_some_and(|s| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "failed"
                | "failure"
                | "error"
                | "timeout"
                | "timed_out"
                | "cancelled"
                | "canceled"
                | "interrupted"
                | "skipped"
        )
    })
}

#[derive(Default)]
struct Group {
    labels: Map<String, Value>,
    ids: Vec<usize>,
    excluded: usize,
    n: u32,
    mean: f64,
    m2: f64,
    min: f64,
    max: f64,
}

impl Group {
    fn push(&mut self, value: f64, ids: Vec<usize>) -> Result<(), String> {
        if self.n == 0 {
            self.min = value;
            self.max = value;
        }
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.n += 1;
        let delta = value - self.mean;
        self.mean += delta / f64::from(self.n);
        self.m2 += delta * (value - self.mean);
        if !self.mean.is_finite() || !self.m2.is_finite() {
            return Err("numeric overflow in aggregate".into());
        }
        self.ids.extend(ids);
        Ok(())
    }

    fn finish(self) -> Row {
        let sd = (self.n > 1).then(|| (self.m2 / f64::from(self.n - 1)).sqrt());
        let mut data = self.labels;
        data.extend([
            ("count".into(), json!(self.n)),
            ("excluded".into(), json!(self.excluded)),
            ("mean".into(), json!((self.n > 0).then_some(self.mean))),
            ("min".into(), json!((self.n > 0).then_some(self.min))),
            ("max".into(), json!((self.n > 0).then_some(self.max))),
            ("sampleStdDev".into(), json!(sd)),
        ]);
        Row {
            data,
            source_rows: self.ids,
            failed: false,
        }
    }
}

fn ensure_fields(fields: &[String], available: &BTreeSet<String>) -> Result<(), String> {
    if fields.len() > 64 || fields.iter().collect::<BTreeSet<_>>().len() != fields.len() {
        return Err("provide at most 64 unique fields".into());
    }
    for field in fields {
        if !available.contains(field) {
            return Err(format!("unknown field {field:?}"));
        }
    }
    Ok(())
}

impl Table {
    fn issue(&mut self, reason: &str, row: Row, kept_row: Option<usize>) {
        self.issues.push(Issue {
            step: self.steps.len() + 1,
            reason: reason.into(),
            source_rows: row.source_rows,
            kept_row,
        });
    }

    pub(super) fn apply(&mut self, step: Step, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        let field = match &step {
            Step::Select { fields } => {
                if fields.is_empty() {
                    return Err("select needs fields".into());
                }
                ensure_fields(fields, &self.columns)?;
                None
            }
            Step::Filter {
                field,
                eq,
                gte,
                lte,
            } => {
                if eq.is_some() == (gte.is_some() || lte.is_some())
                    || matches!((gte,lte),(Some(lo),Some(hi)) if lo>hi)
                    || eq.as_ref().is_some_and(|v| v.is_array() || v.is_object())
                {
                    return Err("filter needs scalar eq or an inclusive gte/lte range".into());
                }
                Some(field)
            }
            Step::Deduplicate { field, .. } => Some(field),
            Step::Aggregate { field, group_by } => {
                ensure_fields(group_by, &self.columns)?;
                if group_by.iter().any(|f| STATS.contains(&f.as_str())) {
                    return Err("group_by collides with an output metric".into());
                }
                if self
                    .steps
                    .iter()
                    .any(|s| matches!(s, Step::Aggregate { .. }))
                {
                    return Err(
                        "aggregate the original records instead of re-aggregating means".into(),
                    );
                }
                Some(field)
            }
        };
        if let Some(field) = field {
            ensure_fields(std::slice::from_ref(field), &self.columns)?;
        }
        let mut seen = HashMap::new();
        let mut groups = BTreeMap::<String, Group>::new();
        const STATS: [&str; 6] = ["count", "excluded", "mean", "min", "max", "sampleStdDev"];
        for (index, mut row) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            if index % 256 == 0 {
                check_cancel(cancel)?;
            }
            let value = field.and_then(|f| row.data.get(f)).unwrap_or(&Value::Null);
            match &step {
                Step::Filter { eq, gte, lte, .. } => {
                    if missing(value) {
                        self.issue("missingFilterValue", row, None);
                    } else if let Some(want) = eq {
                        if value == want {
                            self.rows.push(row);
                        } else {
                            self.filtered += 1;
                        }
                    } else if let Some(n) = number(value) {
                        if gte.is_none_or(|lo| n >= lo) && lte.is_none_or(|hi| n <= hi) {
                            self.rows.push(row);
                        } else {
                            self.filtered += 1;
                        }
                    } else {
                        self.issue("invalidFilterNumber", row, None);
                    }
                }
                Step::Select { fields } => {
                    row.data.retain(|k, _| fields.contains(k));
                    self.rows.push(row);
                }
                Step::Deduplicate { normalize, .. } => {
                    if let Some(k) = key(value, normalize.as_ref())? {
                        if let Some(first) = seen.get(&k) {
                            self.issue("duplicate", row, *first);
                        } else {
                            seen.insert(k, row.source_rows.first().copied());
                            self.rows.push(row);
                        }
                    } else {
                        let reason = if missing(value) {
                            "missingKey"
                        } else {
                            "invalidDoi"
                        };
                        self.issue(reason, row, None);
                    }
                }
                Step::Aggregate { group_by, .. } => {
                    let mut labels = Map::new();
                    for name in group_by {
                        let v = row.data.get(name).unwrap_or(&Value::Null);
                        if missing(v) {
                            break;
                        }
                        if v.is_array() || v.is_object() {
                            return Err("group_by expects scalar fields".into());
                        }
                        labels.insert(name.clone(), v.clone());
                    }
                    if labels.len() != group_by.len() {
                        self.issue("missingGroup", row, None);
                        continue;
                    }
                    let group = groups
                        .entry(serde_json::to_string(&labels).map_err(|e| e.to_string())?)
                        .or_insert_with(|| Group {
                            labels,
                            ..Group::default()
                        });
                    if row.failed {
                        group.excluded += 1;
                        self.issue("failedRun", row, None);
                    } else if let Some(x) = number(value) {
                        group.push(x, row.source_rows)?;
                    } else {
                        group.excluded += 1;
                        self.issue("invalidMetric", row, None);
                    }
                }
            }
        }
        match &step {
            Step::Aggregate { group_by, .. } => {
                self.columns = group_by
                    .iter()
                    .cloned()
                    .chain(STATS.map(str::to_owned))
                    .collect();
                self.rows = groups.into_values().map(Group::finish).collect();
            }
            Step::Select { fields } => self.columns = fields.iter().cloned().collect(),
            _ => {}
        }
        self.steps.push(step);
        Ok(())
    }

    pub(super) fn issue_counts(&self) -> BTreeMap<&str, usize> {
        let mut counts = BTreeMap::new();
        for issue in &self.issues {
            *counts.entry(issue.reason.as_str()).or_default() += 1;
        }
        counts
    }
}
