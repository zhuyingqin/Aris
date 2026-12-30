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
        resources: ShardResources::default(),
        retries: 0,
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

/// A node where only slots bind: one CPU per unsized shard, enough of them.
fn node(id: &str, slots: usize, cpus: usize) -> NodeAvailability {
    let mut node = NodeAvailability::with_slots(id, &id.to_uppercase(), true, slots, cpus, cpus);
    node.free_cpus = cpus.max(slots);
    node
}

const GB: u64 = 1024 * 1024 * 1024;

/// A node with known memory and CUDA devices, nothing reserved.
fn sized_node(id: &str, slots: usize, cpus: usize, memory_gb: u64, gpus: usize) -> NodeAvailability {
    let mut node = NodeAvailability::with_slots(id, &id.to_uppercase(), true, slots, cpus, slots);
    node.memory_bytes = Some(memory_gb * GB);
    node.free_memory_bytes = Some(memory_gb * GB);
    node.gpu_count = Some(gpus);
    node.free_gpus = (0..gpus).collect();
    node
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

#[test]
fn a_failed_shard_is_retried_elsewhere_only_when_the_batch_asks() {
    // Without retries a failure is evidence and stays.
    let mut plain = batch(replicate_spec(2));
    let placed = plain.plan(&[node("a", 1, 4), node("b", 1, 4)]);
    let jobs = start_all(&mut plain, &placed);
    assert_eq!(
        plain.finish_attempt(jobs[0], ComputeJobStatus::Failed, None, true, 3),
        AttemptOutcome::Settled(ShardState::Failed)
    );

    let mut spec = sweep_spec();
    spec.matrix = BTreeMap::from([("seed".into(), vec![json!(0)])]);
    spec.retries = 2;
    let mut retried = batch(spec);
    let placed = retried.plan(&[node("a", 1, 4), node("b", 1, 2)]);
    let first = start_all(&mut retried, &placed);
    assert_eq!(retried.shards[0].attempts[0].node_id, "a", "more CPUs wins first");
    assert_eq!(
        retried.finish_attempt(first[0], ComputeJobStatus::TimedOut, None, true, 3),
        AttemptOutcome::Requeued
    );
    // The retry prefers the other machine even though `a` is bigger...
    let second = retried.plan(&[node("a", 1, 4), node("b", 1, 2)]);
    assert_eq!(second[0].node_id, "b");
    let second = start_all(&mut retried, &second);
    retried.finish_attempt(second[0], ComputeJobStatus::Failed, None, true, 4);
    // ...but goes back to `a` when nothing else is free.
    let third = retried.plan(&[node("a", 1, 4)]);
    assert_eq!(third[0].node_id, "a");
    let third = start_all(&mut retried, &third);
    assert_eq!(
        retried.finish_attempt(third[0], ComputeJobStatus::Failed, None, true, 5),
        AttemptOutcome::Settled(ShardState::Failed),
        "two retries used up"
    );
    assert_eq!(retried.shards[0].attempts.len(), 3);
    assert_eq!(retried.shards[0].reassignments, 0, "retries are not reassignments");
    assert!(expand_shards(&BatchSpec { retries: MAX_RETRIES + 1, ..sweep_spec() }).is_err());
}

#[test]
fn shards_are_placed_only_where_their_cpus_memory_and_gpus_are_free() {
    let mut spec = sweep_spec();
    spec.resources = ShardResources {
        cpus: Some(4),
        memory_bytes: Some(10 * GB),
        gpus: 1,
    };
    let mut record = batch(spec);
    let placements = record.plan(&[
        // Plenty of slots, but 8 CPUs, 32 GB and 2 GPUs: two shards.
        sized_node("ws", 8, 8, 32, 2),
        // Enough CPUs and memory, no GPU.
        sized_node("cpu-box", 8, 64, 256, 0),
    ]);
    assert_eq!(placements.len(), 2);
    assert!(placements.iter().all(|placement| placement.node_id == "ws"));
    assert_eq!(placements[0].gpu_indices, vec![0]);
    assert_eq!(placements[1].gpu_indices, vec![1]);
    assert_eq!(placements[0].cpus, 4);
    assert_eq!(placements[0].memory_bytes, Some(10 * GB));
    start_all(&mut record, &placements);
    assert_eq!(record.running_attempts()[1].gpu_indices, vec![1]);
    assert_eq!(record.running_attempts()[0].cpus, 4);

    // A node whose GPUs are unknown takes no GPU shard; one that is offline
    // keeps the shards waiting instead of declaring them unplaceable.
    let mut unknown = NodeAvailability::with_slots("old", "OLD", true, 4, 16, 4);
    unknown.free_cpus = 16;
    let mut offline = unknown.clone();
    offline.node_id = "away".into();
    offline.online = false;
    let mut waiting = batch(BatchSpec {
        resources: ShardResources { gpus: 1, ..ShardResources::default() },
        ..sweep_spec()
    });
    assert!(waiting.plan(&[unknown.clone(), offline]).is_empty());
    assert!(waiting.shards.iter().all(|shard| shard.state == ShardState::Queued));
    // With only the online, GPU-less view left, nothing can ever fit.
    assert!(waiting.plan(&[sized_node("cpu-box", 8, 64, 256, 0)]).is_empty());
    assert!(waiting.shards.iter().all(|shard| shard.state == ShardState::Lost));
    assert!(waiting.shards[0].note.as_deref().unwrap_or("").contains("GPUs"));
}

#[test]
fn unsized_shards_take_the_fair_share_of_cpus() {
    // 16 CPUs over 4 slots: each unsized shard reserves 4.
    let mut node = NodeAvailability::with_slots("a", "A", true, 4, 16, 4);
    assert_eq!(node.default_cpus, 4);
    node.free_cpus = 8; // two shards of another batch already reserve 8
    let mut record = batch(sweep_spec());
    let placements = record.plan(&[node]);
    assert_eq!(placements.len(), 2);
    assert!(placements.iter().all(|placement| placement.cpus == 4));
}

#[test]
fn the_placement_exports_thread_counts_and_cuda_devices() {
    let placement = Placement {
        shard_index: 0,
        run_seq: 1,
        node_id: "ws".into(),
        node_name: "WS".into(),
        cpus: 4,
        memory_bytes: None,
        gpu_indices: vec![1, 3],
    };
    let mut environment = BTreeMap::from([("OMP_NUM_THREADS".to_string(), "2".to_string())]);
    apply_placement_environment(&mut environment, &placement);
    assert_eq!(environment["SOMNIQ_CPUS"], "4");
    assert_eq!(environment["OMP_NUM_THREADS"], "2", "the batch's own setting wins");
    assert_eq!(environment["MKL_NUM_THREADS"], "4");
    assert_eq!(environment["CUDA_VISIBLE_DEVICES"], "1,3");
    assert_eq!(environment["CUDA_DEVICE_ORDER"], "PCI_BUS_ID");

    let mut cpu_only = BTreeMap::new();
    apply_placement_environment(&mut cpu_only, &Placement { gpu_indices: Vec::new(), ..placement });
    assert!(!cpu_only.contains_key("CUDA_VISIBLE_DEVICES"), "CPU shards see the GPUs untouched");
}

#[test]
fn records_from_before_reservations_still_load() {
    let mut record = batch(sweep_spec());
    let placed = record.plan(&[node("a", 1, 4)]);
    let jobs = start_all(&mut record, &placed);
    let mut value = serde_json::to_value(&record).expect("json");
    for shard in value["shards"].as_array_mut().expect("shards") {
        let shard = shard.as_object_mut().expect("shard");
        shard.remove("retriesUsed");
        for attempt in shard["attempts"].as_array_mut().expect("attempts") {
            attempt.as_object_mut().expect("attempt").remove("cpus");
        }
    }
    value["spec"].as_object_mut().expect("spec").remove("retries");
    value["spec"].as_object_mut().expect("spec").remove("resources");
    let old: BatchRecord = serde_json::from_value(value).expect("old record loads");
    assert_eq!(old.spec.retries, 0);
    assert_eq!(old.running_attempts()[0].job_id, jobs[0]);
    assert_eq!(old.running_attempts()[0].cpus, 0);
}
