use kumi_store::{studies::*, Store};
use serde_json::json;

fn track(id: u8, destination: &str) -> Fact {
    Fact { kind: "track".into(), key: id.to_string(), track: "Kick".into(), name: "Kick".into(), data: json!({"to":destination}) }
}

#[test]
fn a_refresh_changes_only_its_source_and_failed_or_older_scans_do_not_replace_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("study.db");
    let store = Store::open_studies(&path).unwrap();
    let first = store
        .write_wait(|c| {
            let mut snapshot = Snapshot::observed(vec![track(1, "Drums"), track(2, "Drums"), track(3, "Main")]);
            assert!(replace(c, &snapshot, None, 10)?);
            snapshot.source = Source::Saved;
            assert!(replace(c, &snapshot, None, 10)?);
            insert(
                c,
                &Report {
                    entry: Entry { id: "one".into(), at: 10, title: "My mix".into() },
                    producer: "These taps are intentional".into(),
                    analysis: "Both kick tracks feed the drums".into(),
                    discussion: false,
                    open_version: Some(1),
                    saved_version: Some(1),
                },
            )?;
            Ok(version(c, Source::Open)?.unwrap())
        })
        .unwrap();
    let old = first.clone();
    assert!(store
        .write_wait(move |c| {
            let broken = Snapshot::observed(vec![track(1, "Main"), track(1, "Drums")]);
            replace(c, &broken, Some(&old), 11)
        })
        .is_err());
    store
        .write_wait(move |c| {
            assert_eq!(version(c, Source::Open)?.as_ref(), Some(&first));
            let next = Snapshot::observed(vec![track(1, "Main"), track(2, "Drums")]);
            assert!(replace(c, &next, Some(&first), 12)?);
            assert!(!replace(c, &Snapshot::observed(vec![]), Some(&first), 13)?, "a stale scan");
            assert!(!replace(c, &next, version(c, Source::Open)?.as_ref(), 14)?, "an unchanged scan");
            Ok(())
        })
        .unwrap();
    drop(store);
    let reopened = Store::open_studies(&path).unwrap();
    reopened
        .read(|c| {
            let mut results = Vec::new();
            visit(c, Source::Open, 2, Some("track"), Some("kick"), |f| {
                results.push(f);
                true
            })?;
            assert_eq!(results, [track(1, "Main"), track(2, "Drums")]);
            assert_eq!(c.query_row("SELECT changed FROM facts WHERE source='open' AND key='2'", [], |r| r.get::<_, i64>(0))?, 1);
            assert_eq!(version(c, Source::Saved)?.unwrap().items, 3);
            let report = read(c, None)?.unwrap();
            assert_eq!(report.producer, "These taps are intentional");
            assert_eq!(report.open_version, Some(1));
            Ok(())
        })
        .unwrap();
    reopened
        .write_wait(|c| {
            assert!(forget(c, "one")?.is_some());
            assert!(!has_reports(c)?);
            assert_eq!(c.query_row("SELECT count(*) FROM facts", [], |r| r.get::<_, i64>(0))?, 0);
            Ok(())
        })
        .unwrap();
}
