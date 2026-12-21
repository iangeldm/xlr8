//! The protocol against a fake server, and against a real one when
//! `XLR8_TEST_PG` names it (`postgres://user:password@host:port/database`).

use std::net::TcpListener;
use std::thread::JoinHandle;

use super::*;

fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(&(body.len() as u32 + 4).to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn auth(method: u32, rest: &[u8]) -> Vec<u8> {
    frame(b'R', &[&method.to_be_bytes()[..], rest].concat())
}

fn ready(status: u8) -> Vec<u8> {
    frame(b'Z', &[status])
}

/// Reads one message of the client; `startup` ones have no tag.
fn read(socket: &mut TcpStream, tagged: bool) -> (u8, Vec<u8>) {
    let mut head = [0; 5];
    let head = if tagged {
        socket.read_exact(&mut head).expect("head");
        (head[0], &head[1..])
    } else {
        socket.read_exact(&mut head[..4]).expect("head");
        (0, &head[..4])
    };
    let len = u32::from_be_bytes(head.1.try_into().expect("len")) as usize;
    let mut body = vec![0; len - 4];
    socket.read_exact(&mut body).expect("body");
    (head.0, body)
}

/// A server that runs `script` on its first connection.
fn server(script: impl FnOnce(&mut TcpStream) + Send + 'static) -> (PgParams, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let thread = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        read(&mut socket, false);
        script(&mut socket);
    });
    let params = PgParams {
        host: "127.0.0.1".into(),
        port,
        database: "d".into(),
        user: "u".into(),
        sslmode: SslMode::Disable,
    };
    (params, thread)
}

fn welcome(socket: &mut TcpStream) {
    let mut out = auth(0, &[]);
    out.extend(frame(b'S', b"server_version\x0016.2 (Debian)\0"));
    out.extend(frame(b'K', &[0, 0, 0, 7, 0, 0, 0, 9]));
    out.extend(ready(b'I'));
    socket.write_all(&out).expect("welcome");
}

fn password_of(secret: &str) -> SecretBytes {
    SecretBytes::new(secret.as_bytes().to_vec())
}

fn failed(result: Result<Pg, ConnectError>) -> DbError {
    match result {
        Err(ConnectError::Failed(err)) => err,
        Err(ConnectError::NeedsPassword) => panic!("asked for a password"),
        Ok(_) => panic!("connected"),
    }
}

#[test]
fn a_query_with_rows_notices_and_errors() {
    let (params, thread) = server(|socket| {
        welcome(socket);
        let (tag, body) = read(socket, true);
        assert_eq!((tag, body), (b'Q', b"select 1\0".to_vec()));
        let mut out = frame(b'N', b"Mhello\0\0");
        let mut columns = 3u16.to_be_bytes().to_vec();
        for (name, oid) in [("n", 23u32), ("t", 25), ("b", 17)] {
            columns.extend_from_slice(name.as_bytes());
            columns.push(0);
            columns.extend_from_slice(&[0; 6]);
            columns.extend_from_slice(&oid.to_be_bytes());
            columns.extend_from_slice(&[0; 8]);
        }
        out.extend(frame(b'T', &columns));
        let mut row = 3u16.to_be_bytes().to_vec();
        row.extend_from_slice(&1u32.to_be_bytes());
        row.push(b'7');
        row.extend_from_slice(&u32::MAX.to_be_bytes());
        row.extend_from_slice(&6u32.to_be_bytes());
        row.extend_from_slice(b"\\x0102");
        out.extend(frame(b'D', &row));
        out.extend(frame(b'S', b"TimeZone\0UTC\0"));
        out.extend(frame(b'C', b"SELECT 1\0"));
        out.extend(ready(b'I'));
        socket.write_all(&out).expect("rows");
        read(socket, true);
        let mut out = frame(b'E', b"C42601\0Msyntax error\0P3\0\0");
        out.extend(ready(b'E'));
        socket.write_all(&out).expect("error");
        read(socket, true);
    });
    let mut pg = Pg::connect(&params, None, false).expect("connect");
    assert_eq!(pg.version().expect("version"), "PostgreSQL 16.2");
    let mut got = Collect::new(10);
    pg.execute("select 1", &mut got).expect("select");
    assert_eq!(got.set.columns[0].type_name, "int4");
    assert_eq!(got.set.cell(0, 0), Some("7"));
    assert_eq!(got.set.cell(0, 1), None);
    assert_eq!(got.set.cell(0, 2), Some("<blob 2 bytes>"));
    let err = pg.execute("x", &mut Collect::new(1)).expect_err("error");
    assert_eq!(err.code.as_deref(), Some("42601"));
    assert_eq!(err.position, Some(3));
    assert!(pg.in_transaction());
    assert!(!err.lost);
    drop(pg);
    thread.join().expect("server");
}

#[test]
fn scram_md5_and_the_password_prompt() {
    let (params, thread) = server(|socket| {
        socket
            .write_all(&auth(10, b"SCRAM-SHA-256\0\0"))
            .expect("sasl");
    });
    assert!(matches!(
        Pg::connect(&params, None, false),
        Err(ConnectError::NeedsPassword)
    ));
    thread.join().expect("server");

    let (params, thread) = server(|socket| {
        socket.write_all(&auth(5, &[1, 2, 3, 4])).expect("md5");
        let (tag, body) = read(socket, true);
        let expected = auth::md5_password("u", b"secret", [1, 2, 3, 4]);
        assert_eq!(tag, b'p');
        assert_eq!(body, [expected.as_bytes(), &[0]].concat());
        welcome(socket);
    });
    Pg::connect(&params, Some(&password_of("secret")), false).expect("md5");
    thread.join().expect("server");
}

#[test]
fn a_cleartext_password_needs_tls() {
    let (params, thread) = server(|socket| {
        socket.write_all(&auth(3, &[])).expect("cleartext");
    });
    let err = failed(Pg::connect(&params, Some(&password_of("secret")), false));
    assert_eq!(
        err.message,
        "Server asks for a cleartext password over an unencrypted connection"
    );
    thread.join().expect("server");
}

#[test]
fn a_refused_login_and_a_closed_connection() {
    let (params, thread) = server(|socket| {
        let body = b"C28P01\0Mpassword authentication failed\0\0";
        socket.write_all(&frame(b'E', body)).expect("error");
    });
    let err = failed(Pg::connect(&params, None, false));
    assert_eq!(err.code.as_deref(), Some("28P01"));
    thread.join().expect("server");

    let (params, thread) = server(|socket| {
        welcome(socket);
        read(socket, true);
    });
    let mut pg = Pg::connect(&params, None, false).expect("connect");
    let err = pg
        .execute("select 1", &mut Collect::new(1))
        .expect_err("lost");
    assert!(err.lost, "{err}");
    thread.join().expect("server");
}

#[test]
fn production_sets_read_only_and_cancel_uses_its_own_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let thread = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        read(&mut socket, false);
        welcome(&mut socket);
        let (_, body) = read(&mut socket, true);
        assert_eq!(body, b"SET default_transaction_read_only = on\0");
        let mut out = frame(b'C', b"SET\0");
        out.extend(ready(b'I'));
        socket.write_all(&out).expect("set");
        read(&mut socket, true);
        let (mut cancel, _) = listener.accept().expect("cancel");
        let (_, body) = read(&mut cancel, false);
        assert_eq!(body, wire::cancel_request(7, 9)[4..]);
        drop(cancel);
        let mut out = frame(b'E', b"C57014\0Mcanceling statement\0\0");
        out.extend(ready(b'I'));
        socket.write_all(&out).expect("cancelled");
        read(&mut socket, true);
    });
    let params = PgParams {
        host: "127.0.0.1".into(),
        port,
        database: String::new(),
        user: "u".into(),
        sslmode: SslMode::Disable,
    };
    let mut pg = Pg::connect(&params, None, true).expect("connect");
    let cancel = pg.canceller();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancel();
    });
    let err = pg.execute("select pg_sleep(60)", &mut Collect::new(1));
    assert_eq!(err.expect_err("cancelled").code.as_deref(), Some("57014"));
    canceller.join().expect("canceller");
    drop(pg);
    thread.join().expect("server");
}

// ---------------------------------------------------------------------------
// Against a real server.

fn real(sslmode: SslMode) -> Option<(PgParams, SecretBytes)> {
    let url = std::env::var("XLR8_TEST_PG").ok()?;
    let url = url::Url::parse(&url).expect("XLR8_TEST_PG");
    let params = PgParams {
        host: url.host_str().expect("host").to_owned(),
        port: url.port().unwrap_or(5432),
        database: url.path().trim_start_matches('/').to_owned(),
        user: url.username().to_owned(),
        sslmode,
    };
    Some((params, password_of(url.password().unwrap_or_default())))
}

#[test]
fn real_server_queries_read_only_cancel_and_schema() {
    let Some((params, password)) = real(SslMode::Prefer) else {
        return;
    };
    let mut pg = Pg::connect(&params, Some(&password), false).expect("connect");
    assert!(pg.version().expect("version").starts_with("PostgreSQL "));
    for sql in [
        "DROP SCHEMA IF EXISTS xlr8_test CASCADE",
        "CREATE SCHEMA xlr8_test",
        "CREATE TABLE xlr8_test.a (id int PRIMARY KEY, name text NOT NULL, data bytea)",
        "INSERT INTO xlr8_test.a VALUES (1, 'ñ', '\\x0102')",
        "CREATE FUNCTION xlr8_test.w() RETURNS void LANGUAGE sql AS \
         $$ DELETE FROM xlr8_test.a $$",
    ] {
        pg.execute(sql, &mut Collect::new(1)).expect(sql);
    }
    let root = pg.schema(&SchemaPath::Root).expect("schemas");
    assert!(
        root.iter()
            .any(|i| i.name == "xlr8_test" && i.kind == ItemKind::Schema)
    );
    assert!(root.iter().any(|i| i.kind == ItemKind::SystemSchema));
    let columns = pg
        .schema(&SchemaPath::Table {
            schema: Some("xlr8_test".into()),
            name: "a".into(),
        })
        .expect("columns");
    assert!(columns[0].primary_key && columns[1].not_null);
    assert_eq!(columns[1].type_name, "text");

    // The row limit stops the query and the connection goes on.
    let mut got = Collect::new(10_000);
    pg.execute("SELECT generate_series(1, 1000000)", &mut got)
        .expect("limit");
    assert!(got.set.truncated);
    assert_eq!(got.set.rows(), 10_000);
    let err = pg
        .execute("SELECT * FROM nope", &mut Collect::new(1))
        .expect_err("missing table");
    assert_eq!(err.code.as_deref(), Some("42P01"));
    assert!(err.position.is_some());
    let err = pg
        .execute("COPY xlr8_test.a TO STDOUT", &mut Collect::new(1))
        .expect_err("copy");
    assert_eq!(err.message, "COPY is not supported");

    let cancel = pg.canceller();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        cancel();
    });
    let started = Instant::now();
    let err = pg
        .execute("SELECT pg_sleep(60)", &mut Collect::new(1))
        .expect_err("cancelled");
    assert_eq!(err.code.as_deref(), Some("57014"));
    assert!(started.elapsed() < Duration::from_secs(2));
    canceller.join().expect("canceller");

    let mut production = Pg::connect(&params, Some(&password), true).expect("production");
    for sql in [
        "INSERT INTO xlr8_test.a VALUES (2, 'x', NULL)",
        "UPDATE xlr8_test.a SET name = 'x'",
        "DELETE FROM xlr8_test.a",
        "CREATE TABLE xlr8_test.b (n int)",
        "SELECT xlr8_test.w()",
    ] {
        let err = production
            .execute(sql, &mut Collect::new(1))
            .expect_err(sql);
        assert_eq!(err.code.as_deref(), Some("25006"), "{sql}: {err}");
    }
    production.unlock_writes().expect("unlock");
    production
        .execute("SELECT xlr8_test.w()", &mut Collect::new(1))
        .expect("write");
    pg.execute("DROP SCHEMA xlr8_test CASCADE", &mut Collect::new(1))
        .expect("drop");
}

#[test]
fn real_server_password_methods_and_certificates() {
    let Some((params, password)) = real(SslMode::Disable) else {
        return;
    };
    let mut admin = Pg::connect(&params, Some(&password), false).expect("connect");
    let mut run = |sql: &str| {
        admin.execute(sql, &mut Collect::new(1)).expect(sql);
    };
    // SCRAM is the default of PostgreSQL 16; an MD5 role needs its method.
    run("DROP ROLE IF EXISTS xlr8_scram");
    run("CREATE ROLE xlr8_scram LOGIN PASSWORD 'pw'");
    let as_scram = PgParams {
        user: "xlr8_scram".into(),
        ..params.clone()
    };
    Pg::connect(&as_scram, Some(&password_of("pw")), false).expect("scram");
    let err = failed(Pg::connect(&as_scram, Some(&password_of("no")), false));
    assert_eq!(err.code.as_deref(), Some("28P01"));
    run("DROP ROLE xlr8_scram");
    // A role whose password is stored as MD5 (`pg_hba` says `md5`).
    run("DROP ROLE IF EXISTS xlr8_md5");
    run("SET password_encryption = 'md5'");
    run("CREATE ROLE xlr8_md5 LOGIN PASSWORD 'pw'");
    let as_md5 = PgParams {
        user: "xlr8_md5".into(),
        ..params.clone()
    };
    Pg::connect(&as_md5, Some(&password_of("pw")), false).expect("md5");
    run("DROP ROLE xlr8_md5");

    // The server's certificate is self-signed for another name: `require`
    // encrypts anyway, `verify-full` refuses it.
    let with = |sslmode| PgParams {
        sslmode,
        ..params.clone()
    };
    if Pg::connect(&with(SslMode::Require), Some(&password), false).is_ok() {
        let err = failed(Pg::connect(
            &with(SslMode::VerifyFull),
            Some(&password),
            false,
        ));
        assert!(err.message.starts_with("TLS:"), "{err}");
    }
}
