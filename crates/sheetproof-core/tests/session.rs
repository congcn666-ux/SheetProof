#![cfg(windows)]
use sheetproof_core::{
    engine::{Code, Session, Stage},
    policy::Policy,
    stats::State,
};
use std::{
    fs::{self, File},
    os::windows::fs::OpenOptionsExt,
    path::Path,
};
const SOURCE: &[u8] = include_bytes!("../../../fixtures/synthetic/m0-02-source.xlsx");
const EXACT: &[u8] = include_bytes!("../../../fixtures/synthetic/m3-05-exact.xlsx");
const POLICY: &[u8] = include_bytes!("../../../fixtures/policies/t01.json");

#[test]
fn selected_inputs_retry_with_independent_cancellation_and_read_meter() {
    use sheetproof_core::{
        engine::{Role, ScanControl},
        package::SelectedInput,
    };
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("source.xlsx");
    let b = dir.path().join("published.xlsx");
    fs::write(&a, SOURCE).unwrap();
    fs::write(&b, EXACT).unwrap();
    let control = ScanControl::default();
    let src = SelectedInput::open(&a, Role::Source, &control).unwrap();
    let dst = SelectedInput::open(&b, Role::Published, &control).unwrap();
    let p = Policy::parse(POLICY).unwrap();
    let first = Session::new(&p);
    let stop = first.cancellation();
    let meter = first.read_meter();
    let err = first
        .run_selected(&src, &dst, |event| {
            if event.stage == Stage::Source {
                stop.cancel()
            }
        })
        .err()
        .unwrap();
    assert_eq!(err.code, Code::Cancelled);
    let previous = meter.expanded_bytes();
    assert!(previous > 0);
    let retry = Session::new(&p);
    let fresh = retry.read_meter();
    assert_eq!(fresh.expanded_bytes(), 0);
    let report = retry.run_selected(&src, &dst, |_| stop.cancel()).unwrap();
    assert_eq!(report.assessment().runtime_exit(), 0);
    assert!(fresh.expanded_bytes() > previous);
    assert_eq!(meter.expanded_bytes(), previous);
    let duplicate = Session::new(&p)
        .run_selected(&src, &src, |_| {})
        .err()
        .unwrap();
    assert_eq!(duplicate.code, Code::SameFile);
    drop((src, dst));
    exclusive(&a);
    exclusive(&b);
}

fn exclusive(path: &Path) {
    File::options().read(true).share_mode(0).open(path).unwrap();
}
#[test]
fn cancellation_releases_inputs_and_progress_never_crosses_runs() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("source.xlsx");
    let b = dir.path().join("published.xlsx");
    fs::write(&a, SOURCE).unwrap();
    fs::write(&b, EXACT).unwrap();
    let p = Policy::parse(POLICY).unwrap();
    let cancelled = Session::new(&p);
    let previous = cancelled.id();
    let stop = cancelled.cancellation();
    let e = cancelled
        .run(&a, &b, |event| {
            assert_eq!(event.id, previous);
            if event.stage == Stage::Privacy {
                stop.cancel()
            }
        })
        .err()
        .unwrap();
    assert_eq!(e.code, Code::Cancelled);
    exclusive(&a);
    exclusive(&b);

    let valid = Session::new(&p);
    let id = valid.id();
    assert_ne!(id, previous);
    let mut stages = Vec::new();
    let report = valid
        .run(&a, &b, |event| {
            assert_eq!(event.id, id);
            stop.cancel();
            stages.push(event.stage);
        })
        .unwrap();
    assert_eq!(
        stages,
        [
            Stage::Preflight,
            Stage::Source,
            Stage::Privacy,
            Stage::Statistics,
            Stage::Recheck
        ]
    );
    assert_eq!(report.id, id);
    assert_eq!(report.fields[0].distinct, 2);
    assert_eq!(report.assessment().runtime_exit(), 0);
    let summary = report.privacy.summary();
    assert_eq!(
        (
            summary.exact_groups,
            summary.review_groups,
            summary.uncovered
        ),
        (0, 0, 0)
    );
    let stats = report.statistics.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(stats.totals().declared.amount.state, State::Equal);
    assert!(stats
        .groups()
        .all(|g| g.count.state == State::Equal && g.amount.state == State::Equal));
    exclusive(&a);
    exclusive(&b);
    assert_eq!(fs::read(&a).unwrap(), SOURCE);
    assert_eq!(fs::read(&b).unwrap(), EXACT);

    let late = Session::new(&p);
    let cancel = late.cancellation();
    let err = late
        .run(&a, &b, |event| {
            if event.stage == Stage::Recheck {
                cancel.cancel()
            }
        })
        .err()
        .unwrap();
    assert_eq!(err.code, Code::Cancelled);
    exclusive(&a);
    exclusive(&b);
}
#[test]
fn read_failure_and_skipped_statistics_do_not_skip_privacy() {
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("a.xlsx");
    let b = dir.path().join("b.xlsx");
    fs::write(&a, SOURCE).unwrap();
    fs::write(&b, b"bad").unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(POLICY).unwrap();
    doc["statistics"] = "off".into();
    doc["automation"]["require_statistics"] = false.into();
    let policy = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let locked = File::options().read(true).share_mode(0).open(&b).unwrap();
    let failure = Session::new(&policy).run(&a, &b, |_| {}).err().unwrap();
    assert_eq!(failure.code, Code::ReadFailed);
    exclusive(&a);
    drop(locked);
    exclusive(&b);
    assert!(Session::new(&policy).run(&a, &b, |_| {}).is_err());
    exclusive(&a);
    exclusive(&b);
    fs::write(
        &b,
        include_bytes!("../../../fixtures/synthetic/m0-03-pivot-hidden.xlsx"),
    )
    .unwrap();
    let report = Session::new(&policy)
        .run(&a, &b, |e| assert_ne!(e.stage, Stage::Statistics))
        .unwrap();
    let decision = report.assessment();
    assert_eq!(
        decision.privacy,
        sheetproof_core::engine::Privacy::Suspected
    );
    assert_eq!(decision.runtime_exit(), 3, "{decision:?}");
    assert!(report.statistics.unwrap().is_none());
    // S001、S002 均为短值。同一缓存的记录与字典按逻辑位置聚合。
    let summary = report.privacy.summary();
    assert_eq!((summary.exact_groups, summary.review_groups), (0, 2));
    for unit in [
        sheetproof_core::privacy::Unit::Cell,
        sheetproof_core::privacy::Unit::Record,
    ] {
        let g = report
            .privacy
            .groups
            .iter()
            .find(|g| g.unit == unit)
            .unwrap();
        assert_eq!((g.positions, g.distinct), (4, 2));
    }
    assert_eq!(report.privacy.caches[0].matched_rows, 4);
    exclusive(&a);
    exclusive(&b);
}

#[test]
fn local_pages_link_a_value_across_hidden_cells_and_pivot_records() {
    use sheetproof_core::privacy::{Site, Unit};
    let dir = tempfile::tempdir_in(".").unwrap();
    let a = dir.path().join("a.xlsx");
    let b = dir.path().join("b.xlsx");
    fs::write(&a, SOURCE).unwrap();
    fs::write(
        &b,
        include_bytes!("../../../fixtures/synthetic/m0-03-pivot-hidden.xlsx"),
    )
    .unwrap();
    let mut doc: serde_json::Value = serde_json::from_slice(POLICY).unwrap();
    doc["statistics"] = "off".into();
    doc["automation"]["require_statistics"] = false.into();
    let p = Policy::parse(&serde_json::to_vec(&doc).unwrap()).unwrap();
    let run = || Session::new(&p).run(&a, &b, |_| {}).unwrap();
    let r = run();
    let view = r.privacy.local();
    assert_eq!(view.distinct(1), 2);
    let one = view.findings(0, 1);
    assert_eq!((one.total, one.items.len()), (2, 1));
    assert_eq!(view.findings(1, 1).items.len(), 1);
    assert!(view.findings(usize::MAX, 99).items.is_empty());
    let all = view.findings(0, 50);
    let cell = all
        .items
        .iter()
        .flat_map(|g| &g.evidence)
        .find(|d| d.unit == Unit::Cell)
        .unwrap();
    assert_eq!(cell.positions, 4);
    assert!(!cell.lower_bound && !cell.samples_truncated);
    let ex = &cell.samples[0];
    assert!(matches!(ex.site,Site::Cell(s) if s.shared_index.is_some()));
    let linked = view.linked(1, ex.hit.value_id, 0, 10);
    assert_eq!(linked.total, 2);
    let cache = linked
        .items
        .iter()
        .find(|d| d.unit == Unit::Record)
        .unwrap();
    assert!(matches!(cache.example.unwrap().site, Site::Record(_)));
    let definition = cache.definition.unwrap();
    let users = view.consumers(definition, 0, 10);
    assert_eq!(users.total, 1);
    assert!(users.items[0].location.is_some());
    assert_eq!(
        r.labels.sheet(users.items[0].sheet).unwrap().name,
        "学院汇总"
    );
    assert!(r.labels.sheet(usize::MAX).is_none());
    let Site::Cell(cell) = ex.site else { panic!() };
    assert_eq!(r.labels.sheet(cell.part).unwrap().name, "获奖明细");
    assert_eq!(r.labels.field(1), Some("学号"));
    assert_eq!(r.labels.field(0), None);
    assert_eq!(r.labels.statistics, "统计未请求");
    let signature = |report: &sheetproof_core::engine::CheckReport| {
        report
            .privacy
            .local()
            .findings(0, 50)
            .items
            .iter()
            .map(|g| (g.rule, g.field, g.location, g.advice))
            .collect::<Vec<_>>()
    };
    assert_eq!(signature(&r), signature(&run()));
    fs::write(
        &b,
        include_bytes!("../../../fixtures/synthetic/m0-06-broken-link.xlsx"),
    )
    .unwrap();
    let broken = run();
    let v = broken.privacy.local();
    let groups = v.findings(0, 50);
    assert!(groups
        .items
        .iter()
        .flat_map(|g| &g.evidence)
        .any(|e| e.unit == Unit::DictionaryItem));
    assert!(groups
        .items
        .iter()
        .flat_map(|g| &g.evidence)
        .all(|e| e.unit != Unit::Record));
    assert!(broken.privacy.caches[0].records.is_none());
}
