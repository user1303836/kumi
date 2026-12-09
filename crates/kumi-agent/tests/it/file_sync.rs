//! Once a turn, Kumi looks at the files an older Kumi open beside it writes, and brings in what changed.
use futures::FutureExt;
use kumi_agent::core::{file_sync::FileSync, store_client::StoreClient, store_import::JsonFiles};
use kumi_store::{notes, Connection, Kept, Scope};
use std::{path::Path, time::Duration};

fn files(root: &Path) -> JsonFiles {
    JsonFiles {
        memory: root.join("memory.json"),
        projects: root.join("projects"),
        techniques: root.join("techniques.json"),
        playbook: root.join("playbook.json"),
        gaps: root.join("gaps.jsonl"),
    }
}
const ONE: &str = r#"{"version":1,"notes":[{"id":"p1","text":"Likes short reverbs","at":100}]}"#;
const TWO: &str = r#"{"version":1,"notes":[{"id":"p1","text":"Likes short reverbs","at":100},{"id":"p2","text":"Works at 140","at":200}]}"#;
const THREE: &str = r#"{"version":1,"notes":[{"id":"p1","text":"Likes short reverbs","at":100},{"id":"p2","text":"Works at 140","at":200},{"id":"p3","text":"Uses analog tape","at":300}]}"#;

#[tokio::test]
async fn a_look_brings_in_what_changed_once_and_passes_over_files_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let files = files(dir.path());
    std::fs::write(&files.memory, ONE).unwrap();
    let (client, _) = StoreClient::open(dir.path().join("kumi.db"), files.clone(), 1).await.unwrap();
    let sync = FileSync::new(client, files.clone(), &[]);
    assert_eq!(
        sync.look().await.unwrap().map(|looked| looked.brought_in),
        Some(Default::default()),
        "the first look reads them as they are"
    );
    assert_eq!(sync.look().await.unwrap(), None, "and the next sees nothing changed");
    std::fs::write(&files.memory, TWO).unwrap();
    let looked = sync.look().await.unwrap().unwrap();
    assert_eq!(looked.brought_in.notes, Kept { added: 1, changed: 0, archived: 0, both: 0 });
    assert_eq!(looked.brought_in.sentence().as_deref(), Some("Brought in changes made with the older Kumi: 1 note added."));
    assert_eq!(sync.look().await.unwrap(), None);
}

#[tokio::test]
async fn a_look_under_way_isnt_started_again() {
    let dir = tempfile::tempdir().unwrap();
    let files = files(dir.path());
    std::fs::write(&files.memory, ONE).unwrap();
    let (client, _) = StoreClient::open(dir.path().join("kumi.db"), files.clone(), 1).await.unwrap();
    let sync = FileSync::new(client, files.clone(), &[]);
    std::fs::write(&files.memory, TWO).unwrap();
    // Another Kumi holds the database's write lock, so the first look waits for it.
    let other = Connection::open(dir.path().join("kumi.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let first = tokio::spawn({
        let sync = sync.clone();
        async move { sync.look().await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(sync.look().await.unwrap(), None, "a look is under way");
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(first.await.unwrap().unwrap().unwrap().brought_in.notes, Kept { added: 1, changed: 0, archived: 0, both: 0 });
}

#[tokio::test]
async fn a_file_that_isnt_whole_is_named_once_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let files = files(dir.path());
    std::fs::write(&files.memory, ONE).unwrap();
    let (client, _) = StoreClient::open(dir.path().join("kumi.db"), files.clone(), 1).await.unwrap();
    let sync = FileSync::new(client, files.clone(), &[]);
    std::fs::write(&files.memory, r#"{"version":1,"notes":[{"id":"p1""#).unwrap();
    assert_eq!(sync.look().await.unwrap().unwrap().not_whole, [files.memory.clone()]);
    // Still not whole, changed again: not named again.
    std::fs::write(&files.memory, r#"{"version":1,"notes":[{"id":"p1","te"#).unwrap();
    assert!(sync.look().await.unwrap().unwrap().not_whole.is_empty());
}

#[tokio::test]
async fn cancelling_a_look_mid_await_still_lets_the_next_look_run() {
    let dir = tempfile::tempdir().unwrap();
    let files = files(dir.path());
    std::fs::write(&files.memory, ONE).unwrap();
    let (client, _) = StoreClient::open(dir.path().join("kumi.db"), files.clone(), 1).await.unwrap();
    let sync = FileSync::new(client, files.clone(), &[]);
    assert!(sync.look().await.unwrap().is_some());

    std::fs::write(&files.memory, TWO).unwrap();
    // Hold the database write lock so the blocking look cannot finish before its future is dropped.
    let other = Connection::open(dir.path().join("kumi.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    // Poll once to acquire `looking` and spawn the blocking task, then drop the future mid-await.
    assert!(sync.look().now_or_never().is_none());
    assert_eq!(sync.look().await.unwrap(), None, "detached blocking look is still in flight");

    // Release the lock so the detached blocking task finishes importing TWO and drops its guard.
    other.execute_batch("ROLLBACK").unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if notes::in_use(&other, &Scope::Global).unwrap().iter().any(|note| note.label == "p2") {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached blocking look should finish importing TWO");

    // A later change must still be imported rather than staying permanently disabled.
    std::fs::write(&files.memory, THREE).unwrap();
    let looked = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(looked) = sync.look().await.unwrap() {
                return looked;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("next look should run after the cancelled look releases its guard");
    assert_eq!(looked.brought_in.notes, Kept { added: 1, changed: 0, archived: 0, both: 0 });
}
