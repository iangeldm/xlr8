//! The threads: what a window asks, what comes back and that they all end.

use std::sync::mpsc::Receiver;

use super::*;

/// The thread count is shared by the whole test binary.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn events() -> (Sink, Receiver<SqlEvent>) {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |event| {
        let _ = lock(&tx).send(event);
    });
    (sink, rx)
}

fn next(rx: &Receiver<SqlEvent>) -> SqlEvent {
    rx.recv_timeout(Duration::from_secs(10)).expect("event")
}

fn wait_for_no_threads() {
    let started = Instant::now();
    while threads::live(ExtensionId::Sql) > 0 {
        assert!(started.elapsed() < Duration::from_secs(10), "threads left");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_window_runs_exports_and_leaves_no_threads() {
    let _one = lock(&ONE_AT_A_TIME);
    let dir = std::env::temp_dir().join(format!("xlr8-sql-threads-{}", store::new_id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let db = dir.join("t.db");
    rusqlite::Connection::open(&db)
        .expect("create")
        .execute_batch("CREATE TABLE a (n INTEGER); INSERT INTO a VALUES (1), (2), (3);")
        .expect("script");
    let (sink, rx) = events();
    let mut state = SqlState::new(dir.clone(), dir.clone(), Arc::clone(&sink));
    assert!(matches!(next(&rx), SqlEvent::ConnectionsLoaded { .. }));

    let connection = SqlConnection::temporary(&db);
    state.schema(&connection, SchemaPath::Root);
    let SqlEvent::SchemaLoaded { result, .. } = next(&rx) else {
        panic!("schema");
    };
    assert_eq!(result.expect("tables")[0].name, "a");

    let worker = ConnWorker::start(state.next_window(), state.sink());
    let sql = "SELECT n FROM a ORDER BY n";
    worker.run(RunJob {
        connection: connection.clone(),
        statements: vec![(0, "BEGIN".into()), (7, sql.into()), (40, "nope".into())],
        max_rows: 2,
        password: None,
        writes: false,
        history_limit: 100,
        data_dir: dir.clone(),
    });
    let SqlEvent::RunDone { report, .. } = next(&rx) else {
        panic!("run");
    };
    assert_eq!(report.statements, 2);
    assert_eq!(report.error_at, 40);
    assert!(report.error.is_some());
    assert!(report.in_transaction && worker.in_transaction());
    let (set, ran) = report.result.expect("rows");
    assert_eq!((set.rows(), set.truncated, ran.as_str()), (2, true, sql));
    state.load_history(1, connection.clone());
    let SqlEvent::HistoryLoaded { entries, .. } = next(&rx) else {
        panic!("history");
    };
    assert_eq!(entries.len(), 3);

    let out = dir.join("out.csv");
    let export = start_export(
        1,
        connection.clone(),
        None,
        sql.into(),
        out.clone(),
        state.sink(),
    );
    let SqlEvent::ExportDone { result, .. } = next(&rx) else {
        panic!("export");
    };
    assert_eq!(result.expect("exported").0, 3);
    assert_eq!(
        std::fs::read_to_string(&out).expect("csv"),
        "n\r\n1\r\n2\r\n3\r\n"
    );

    // An export never writes.
    let _ = start_export(
        1,
        connection,
        None,
        "DELETE FROM a".into(),
        out.clone(),
        state.sink(),
    );
    let SqlEvent::ExportDone { result, .. } = next(&rx) else {
        panic!("export");
    };
    assert!(result.is_err());
    // The file it was going to replace is still there, and nothing else.
    assert!(std::fs::read_to_string(&out).is_ok_and(|t| t.starts_with("n\r\n1")));
    let left = std::fs::read_dir(&dir).expect("dir").flatten();
    assert!(
        !left
            .into_iter()
            .any(|e| { e.file_name().to_string_lossy().starts_with(".xlr8-tmp") })
    );

    drop((worker, export, state));
    wait_for_no_threads();
    let _ = std::fs::remove_dir_all(dir);
}
