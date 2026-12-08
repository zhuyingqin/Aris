use super::*;
use serde_json::json;

fn python() -> ComputeWorkload {
    ComputeWorkload::Python {
        entrypoint: "train.py".into(),
        args: vec!["--seed".into(), "{seed}".into(), "--lr={lr}".into()],
        interpreter: None,
    }
}

fn sweep_spec() -> BatchSpec {
    BatchSpec {
        display_name: "seeds".into(),
        mode: BatchMode::Sweep,
        workload: python(),
        working_directory: String::new(),
        environment: BTreeMap::new(),
        artifact_globs: Vec::new(),
        limits: ComputeResourceLimits::default(),
        matrix: BTreeMap::from([
            ("seed".into(), vec![json!(0), json!(1), json!(2)]),
            ("lr".into(), vec![json!(0.001), json!("3e-4")]),
        ]),
        replicas: 0,
        nodes: None,
        metric_tolerance: None,
    }
}

fn replicate_spec(replicas: usize) -> BatchSpec {
    BatchSpec {
        mode: BatchMode::Replicate,
        matrix: BTreeMap::new(),
        replicas,
        ..sweep_spec()
    }
}

fn source() -> BatchSource {
    BatchSource {
        sha256: "ab".repeat(32),
        size_bytes: 10,
        bundle_path: ".somniq/compute/batches/b/source.zip".into(),
    }
}

fn batch(spec: BatchSpec) -> BatchRecord {
    let shards = expand_shards(&spec).expect("expand");
    BatchRecord::new("b-1".into(), "p".into(), spec, shards, source(), 1)
}

fn node(id: &str, slots: usize, cpus: usize) -> NodeAvailability {
    NodeAvailability {
        node_id: id.into(),
        node_name: id.to_uppercase(),
        online: true,
        free_slots: slots,
        logical_cpus: cpus,
    }
}

fn start_all(batch: &mut BatchRecord, placements: &[Placement]) -> Vec<ComputeJobId> {
    placements
        .iter()
        .map(|placement| {
            let job = ComputeJobId::new();
            batch.start_attempt(placement, job, 2);
            job
        })
        .collect()
}

fn ok_result(metrics: Value, artifact_sha: &str, env: &str) -> AttemptResult {
    AttemptResult {
        exit_code: Some(0),
        duration_ms: Some(10),
        metrics: serde_json::from_value(metrics).expect("metrics"),
        artifacts: vec![ComputeArtifact {
            path: "out/result.json".into(),
            size_bytes: 3,
            sha256: artifact_sha.into(),
            media_type: None,
        }],
        environment_fingerprint: Some(env.into()),
        worker_name: None,
        error: None,
    }
}

#[test]
fn sweep_expands_the_cartesian_product_and_substitutes_parameters() {
    let spec = sweep_spec();
    let shards = expand_shards(&spec).expect("expand");
    assert_eq!(shards.len(), 6);
    let (workload, env) = shard_job(&spec, &shards[1], shards.len());
    let ComputeWorkload::Python { args, .. } = workload else {
        panic!("python workload");
    };
    // BTreeMap order: lr varies slowest, seed fastest.
    assert_eq!(args, ["--seed", "1", "--lr=0.001"]);
    assert_eq!(env["SOMNIQ_PARAM_SEED"], "1");
    assert_eq!(env["SOMNIQ_PARAM_LR"], "0.001");
    assert_eq!(env["SOMNIQ_SHARD_INDEX"], "1");
    assert_eq!(env["SOMNIQ_SHARD_COUNT"], "6");
    assert_eq!(shards[1].label, "lr=0.001, seed=1");
}

#[test]
fn invalid_specs_are_refused_before_anything_runs() {
    let mut spec = sweep_spec();
    spec.matrix.insert("bad-name".into(), vec![json!(1)]);
    assert!(expand_shards(&spec).is_err());
    let mut spec = sweep_spec();
    spec.matrix.insert("big".into(), (0..100).map(|i| json!(i)).collect());
    assert!(expand_shards(&spec).is_err(), "600 shards exceeds the limit");
    assert!(expand_shards(&replicate_spec(1)).is_err());
    let mut spec = replicate_spec(2);
    spec.matrix.insert("seed".into(), vec![json!(1)]);
    assert!(expand_shards(&spec).is_err());
}

#[test]
fn placement_fills_free_slots_and_queues_the_rest() {
    let mut batch = batch(sweep_spec());
    let nodes = [node("local", 1, 8), node("peer-a", 2, 16), node("peer-b", 0, 32)];
    let placements = batch.plan(&nodes);
    assert_eq!(placements.len(), 3);
    assert_eq!(placements[0].node_id, "peer-a", "most free slots first");
    let on_a = placements.iter().filter(|p| p.node_id == "peer-a").count();
    assert_eq!(on_a, 2);
    assert!(placements.iter().all(|p| p.node_id != "peer-b"));
    start_all(&mut batch, &placements);
    let queued = batch
        .shards
        .iter()
        .filter(|s| s.state == ShardState::Queued)
        .count();
    assert_eq!(queued, 3);
}

#[test]
fn a_lost_shard_moves_to_another_node_and_late_results_are_stale() {
    let mut batch = batch(sweep_spec());
    let placements = batch.plan(&[node("peer-a", 6, 8)]);
    let jobs = start_all(&mut batch, &placements);
    let outcome = batch.finish_attempt(jobs[0], ComputeJobStatus::Lost, None, true, 3);
    assert_eq!(outcome, AttemptOutcome::Requeued);
    assert!(batch.shards[0].excluded_nodes.contains("peer-a"));

    // Only peer-a free: the lost shard may not go back there.
    let replan = batch.plan(&[node("peer-a", 1, 8), node("peer-b", 0, 8)]);
    assert!(replan.is_empty());
    let replan = batch.plan(&[node("peer-a", 1, 8), node("peer-b", 1, 8)]);
    assert_eq!(replan.len(), 1);
    assert_eq!(replan[0].node_id, "peer-b");
    assert_eq!(replan[0].run_seq, 2);
    let new_job = start_all(&mut batch, &replan)[0];

    // The old worker comes back and reports success: ignored for the shard.
    let late = batch.finish_attempt(
        jobs[0],
        ComputeJobStatus::Succeeded,
        Some(ok_result(json!({}), "1", "e")),
        true,
        4,
    );
    assert_eq!(late, AttemptOutcome::Stale);
    assert_eq!(batch.shards[0].state, ShardState::Running);
    let current = batch.finish_attempt(new_job, ComputeJobStatus::Failed, None, true, 5);
    assert_eq!(current, AttemptOutcome::Settled(ShardState::Failed));
    assert_eq!(batch.shards[0].attempts.len(), 2);
}

#[test]
fn code_failures_are_never_retried_and_reassignment_is_bounded() {
    let mut batch = batch(sweep_spec());
    let nodes: Vec<_> = (0..5).map(|i| node(&format!("n{i}"), 1, 8)).collect();
    let mut placements = batch.plan(&nodes);
    let jobs = start_all(&mut batch, &placements);
    assert_eq!(
        batch.finish_attempt(jobs[1], ComputeJobStatus::Failed, None, true, 3),
        AttemptOutcome::Settled(ShardState::Failed)
    );
    // Shard 0 is lost three times: two moves, then it stays lost.
    let mut job = jobs[0];
    for expected in [
        AttemptOutcome::Requeued,
        AttemptOutcome::Requeued,
        AttemptOutcome::Settled(ShardState::Lost),
    ] {
        assert_eq!(
            batch.finish_attempt(job, ComputeJobStatus::Lost, None, true, 3),
            expected
        );
        if expected == AttemptOutcome::Requeued {
            placements = batch.plan(&[node("fresh", 8, 8), node("fresh2", 8, 8)]);
            let first = placements
                .iter()
                .find(|p| p.shard_index == 0)
                .expect("shard 0 placed")
                .clone();
            job = ComputeJobId::new();
            batch.start_attempt(&first, job, 4);
        }
    }
    assert_eq!(batch.shards[0].reassignments, MAX_REASSIGNMENTS);
}

#[test]
fn a_full_worker_requeues_without_penalty() {
    let mut batch = batch(sweep_spec());
    let placements = batch.plan(&[node("peer-a", 1, 8)]);
    let jobs = start_all(&mut batch, &placements);
    let outcome = batch.finish_attempt(jobs[0], ComputeJobStatus::Lost, None, false, 3);
    assert_eq!(outcome, AttemptOutcome::Requeued);
    assert_eq!(batch.shards[0].reassignments, 0);
    assert!(batch.shards[0].excluded_nodes.is_empty());
}

#[test]
fn replicas_land_on_distinct_machines() {
    let mut batch = batch(replicate_spec(3));
    let placements = batch.plan(&[node("local", 4, 8), node("peer-a", 4, 8)]);
    assert_eq!(placements.len(), 2, "only two machines for three replicas");
    let nodes: BTreeSet<_> = placements.iter().map(|p| p.node_id.clone()).collect();
    assert_eq!(nodes.len(), 2);
    start_all(&mut batch, &placements);
    // With every known machine taken, the third replica can never run.
    let more = batch.plan(&[node("local", 4, 8), node("peer-a", 4, 8)]);
    assert!(more.is_empty());
    assert_eq!(batch.shards[2].state, ShardState::Lost);
    assert!(batch.shards[2].note.as_deref().unwrap().contains("distinct"));
}

#[test]
fn an_offline_machine_keeps_a_replica_waiting_instead_of_lost() {
    let mut batch = batch(replicate_spec(2));
    let mut offline = node("peer-b", 1, 8);
    offline.online = false;
    let placements = batch.plan(&[node("local", 4, 8), offline.clone()]);
    assert_eq!(placements.len(), 1);
    start_all(&mut batch, &placements);
    assert!(batch.plan(&[node("local", 4, 8), offline]).is_empty());
    assert_eq!(batch.shards[1].state, ShardState::Queued);
}

#[test]
fn node_allowlist_is_respected() {
    let mut spec = sweep_spec();
    spec.nodes = Some(vec!["peer-a".into()]);
    let mut batch = batch(spec);
    let placements = batch.plan(&[node("local", 9, 8), node("peer-a", 1, 8)]);
    assert_eq!(placements.len(), 1);
    assert_eq!(placements[0].node_id, "peer-a");
}

#[test]
fn replication_summary_compares_artifacts_metrics_and_environments() {
    let mut spec = replicate_spec(3);
    spec.metric_tolerance = Some(0.01);
    let mut batch = batch(spec);
    let placements = batch.plan(&[node("a", 1, 8), node("b", 1, 8), node("c", 1, 8)]);
    let jobs = start_all(&mut batch, &placements);
    batch.finish_attempt(
        jobs[0],
        ComputeJobStatus::Succeeded,
        Some(ok_result(json!({"acc": 0.900, "tag": "x"}), "s1", "env-1")),
        true,
        3,
    );
    batch.finish_attempt(
        jobs[1],
        ComputeJobStatus::Succeeded,
        Some(ok_result(json!({"acc": 0.905, "tag": "x"}), "s1", "env-1")),
        true,
        3,
    );
    let consistent = batch.summary();
    assert_eq!(
        consistent.replication.as_ref().unwrap().verdict,
        ReplicationVerdict::Consistent,
        "0.5% apart is within a 1% tolerance"
    );
    batch.finish_attempt(
        jobs[2],
        ComputeJobStatus::Succeeded,
        Some(ok_result(json!({"acc": 0.7, "tag": "x"}), "s2", "env-2")),
        true,
        3,
    );
    assert_eq!(batch.status, BatchStatus::Completed);
    let summary = batch.summary();
    let report = summary.replication.expect("replication report");
    assert_eq!(report.verdict, ReplicationVerdict::Diverged);
    assert!(report.environments_differ);
    assert!(report.differences.iter().any(|d| d.contains("out/result.json")));
    assert!(report.differences.iter().any(|d| d.starts_with("metric acc")));
    assert_eq!(summary.acceptance, "not_evaluated");
    assert_eq!(summary.counts["succeeded"], 3);
}

#[test]
fn a_single_surviving_replica_is_insufficient_evidence() {
    let mut batch = batch(replicate_spec(2));
    let placements = batch.plan(&[node("a", 1, 8), node("b", 1, 8)]);
    let jobs = start_all(&mut batch, &placements);
    batch.finish_attempt(
        jobs[0],
        ComputeJobStatus::Succeeded,
        Some(ok_result(json!({}), "s", "e")),
        true,
        3,
    );
    batch.finish_attempt(jobs[1], ComputeJobStatus::Failed, None, true, 3);
    let report = batch.summary().replication.expect("report");
    assert_eq!(report.verdict, ReplicationVerdict::Insufficient);
}

#[test]
fn cancel_settles_queued_shards_and_returns_running_jobs() {
    let mut batch = batch(sweep_spec());
    let placements = batch.plan(&[node("a", 2, 8)]);
    let jobs = start_all(&mut batch, &placements);
    let running = batch.cancel(None, 5);
    assert_eq!(running.len(), 2);
    assert_eq!(batch.status, BatchStatus::Cancelled);
    assert!(batch.plan(&[node("a", 9, 8)]).is_empty());
    assert!(batch.is_active(), "two shards still running");
    for job in jobs {
        batch.finish_attempt(job, ComputeJobStatus::Cancelled, None, true, 6);
    }
    assert!(!batch.is_active());
}

#[test]
fn the_store_round_trips_and_writes_a_summary_once_settled() {
    let temp = tempfile::tempdir().expect("tempdir");
    let store = BatchStore::new(temp.path());
    let mut record = batch(replicate_spec(2));
    store.save(&record).expect("save");
    assert!(!store.summary_path(&record.id).exists());
    assert_eq!(store.get(&record.id).expect("get"), record);
    record.cancel(None, 9);
    store.save(&record).expect("save");
    assert!(store.summary_path(&record.id).exists());
    assert_eq!(store.list().expect("list").len(), 1);
    assert!(store.get("../escape").is_err());
}
