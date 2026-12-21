# SPEC 37 — Cliente SQL para SQLite y PostgreSQL

> **Estado:** Implementado
> **Depende de:** SPEC 07 (paleta y atajos), SPEC 10 (centro de configuración), SPEC 13 (explorador Files), SPEC 14 (`session.json`), SPEC 16 (mosaico y panel de herramientas), SPEC 17 (`keyring`), SPEC 18 (editor de código), SPEC 20 (`--bench perf`), SPEC 22 (resaltado con `two-face`), SPEC 27 (maximizado por sesión), SPEC 28 (patrón del cliente de APIs y `rustls-native-certs`)
> **Fecha:** 2026-12-21
> **Versión:** v1.13.0
> **Objetivo:** Consultar bases SQLite y PostgreSQL desde xlr8, con conexiones guardadas, árbol de esquema, editor con resaltado y resultados virtualizados, sin coste alguno mientras no se use.

---

## Por qué existe esta spec

Hoy, para mirar una base de datos hay que salir de xlr8 o usar `psql`/`sqlite3` en una pestaña, sin árbol de esquema, sin tabla navegable y sin exportar. El cliente de APIs (SPEC 28) demostró el patrón: panel de herramientas más ventana en el mosaico, cargado solo al usarse.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Nada se crea al arrancar. `connections.json` no se lee, no se abre ninguna base, no hay hilos `sql-*` ni estado SQL en `App` hasta abrir la pestaña SQL del panel, una ventana SQL, la página SQL de Settings o un `.db` desde Files.
- El hilo de UI no abre bases, no hace E/S de red ni de archivo y no toca el keyring. Todo eso corre en hilos `sql-*`.
- No hay temporizadores nuevos, sondeos ni vigilantes de archivos. Una ventana SQL quieta no redibuja.
- Al cerrar la última ventana SQL y el panel, se cierran las conexiones, terminan los hilos y se libera la memoria de resultados y esquema.
- Quien no usa SQL no nota ningún cambio en arranque, memoria, CPU, GPU ni redibujados. Sin la feature `sql`, el binario no lleva nada de esto.
- Dependencias nuevas: solo `rusqlite` (con su `libsqlite3-sys`). PostgreSQL se habla con un protocolo propio sobre crates que ya están en el árbol.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app.

#### A. Feature de Cargo

1. **Feature `sql`**, en `default` junto a `browser` y `avif`. Activa `dep:rusqlite` y los módulos `src/sql/`, `src/app/sql_ui.rs`, `src/ui/sql/` y `src/ui/settings/sql.rs`.
2. **Sin la feature** (`--no-default-features` o `default-features = false`): no hay pestaña SQL, ni comandos de paleta, ni atajos, ni página de Settings, ni «Open in SQL» en Files. Un `session.json` con ventanas SQL las salta con `log::info`. Las claves `sql` de `config.json` se aceptan y se ignoran.
3. CI compila y pasa clippy y tests con y sin la feature.

#### B. Conexiones guardadas

4. **Dónde viven:** `<config_dir>/xlr8/sql/connections.json`. Se lee en un hilo `sql-io` al abrir la pestaña SQL, la página SQL de Settings o una ventana SQL restaurada, y se libera al cerrar todo. Nunca contiene contraseñas.
5. **Campos:** nombre, motor (`sqlite` / `postgres`), `production` y, según el motor:
   - SQLite: `path` (con `~` expandido al abrir).
   - PostgreSQL: `host`, `port` (5432), `database`, `user`, `sslmode` y `remember_password`.
   Ver **Modelo de datos**.
6. **Contraseña:** con **Remember password**, en el keyring del sistema, servicio `xlr8-sql`, cuenta `password:<id>`. Sin ella, se pide al conectar en un diálogo enmascarado y se guarda solo en memoria de esa conexión. El buffer se pone a cero al cerrarla. Renombrar no toca el keyring (la cuenta usa el `id`). Borrar la conexión borra su entrada.
7. **Sin keyring usable** (sin Secret Service, WSL): **Remember password** sale deshabilitado con el motivo, como en SPEC 17 y 36.
8. **Conexión temporal:** «Open in SQL» en un `.db`, `.sqlite` o `.sqlite3` de Files (menú contextual y doble clic) abre una ventana SQL contra ese archivo sin guardar la conexión. La ventana ofrece **Save connection**.
9. **Producción:** casilla `production`. Una conexión de producción lleva la insignia roja **PROD** en el panel, en el título de la ventana y en la barra del editor (sección E).

#### C. Pestaña SQL en el panel de herramientas

10. **`ToolsTab::Sql`**, junto a Files, Changes, Browser, API y Project. Cabecera con **New connection** y un filtro de nombre.
11. **Lista de conexiones:** nombre, motor como icono, insignia PROD. Menú contextual: **New query**, **Edit**, **Duplicate**, **Refresh schema**, **Disconnect**, **Delete** (con confirmación).
12. **Árbol de esquema perezoso:** expandir una conexión conecta en un hilo y carga solo el primer nivel; cada nivel se pide al expandirlo.
    - PostgreSQL: esquemas (sin `pg_catalog` ni `information_schema`, que salen bajo **System**) → **Tables** y **Views** → columnas.
    - SQLite: **Tables** y **Views** → columnas (bases adjuntas no).
    - Columna: nombre, tipo, `NOT NULL` y clave primaria como iconos.
13. **Acciones del árbol:** doble clic en una tabla abre una ventana con `SELECT * FROM <tabla> LIMIT 100;` sin ejecutarlo. **Copy name** copia el identificador citado.
14. **Estados:** «Connecting…», el error del motor en una línea con **Retry**, y «Disconnected» tras **Disconnect**. Al colapsar una conexión, sus nodos hijos se liberan.

#### D. Ventana SQL en el mosaico

15. **`TabView::Sql(Box<SqlWindow>)`**, con las mismas reglas que una ventana de editor (maximizado por sesión de SPEC 27 incluido). Título: nombre de la conexión, más `●` si el texto cambió desde la última ejecución o desde abrirla.
16. **Barra superior:** selector de conexión, **Run**, **Run all**, **Cancel** (solo con una consulta en curso), insignia PROD y, en producción, **Unlock writes**.
17. **Editor:** el editor de código de SPEC 18/22 con un buffer en memoria y la gramática SQL del conjunto de `two-face` ya embebido. Sin autocompletado.
18. **Resultados** abajo, con divisor arrastrable (sección F). Debajo, una línea de estado: filas, filas afectadas o `OK`, y el tiempo.
19. **Varias ventanas** pueden usar la misma conexión guardada; cada ventana tiene su propia conexión al motor (sección G).

#### E. Solo lectura en producción

20. **Aplicado por el motor, no por el texto:**
    - PostgreSQL: tras autenticar se envía `SET default_transaction_read_only = on`.
    - SQLite: se abre con `SQLITE_OPEN_READONLY` (más `PRAGMA query_only = 1`).
    Cualquier escritura falla con el error del propio motor, que se muestra tal cual.
21. **Unlock writes:** pide confirmación («Allow writes on <nombre> until this window closes?»). Al aceptar, PostgreSQL ejecuta `SET default_transaction_read_only = off` y SQLite reabre en lectura y escritura. La insignia pasa a **PROD · WRITES ON** en ámbar. Dura hasta cerrar la ventana; una ventana nueva, una reconexión o una restauración vuelven a solo lectura.
22. **Conexiones no marcadas** abren en lectura y escritura, sin insignia.
23. **Sin transacciones implícitas:** cada sentencia va en autocommit. Un `BEGIN` del usuario abre una transacción que sigue abierta en esa conexión; cerrar la ventana con una transacción abierta pide confirmación y hace `ROLLBACK`.

#### F. Ejecución y resultados

24. **Run** (`ctrl+enter`, `cmd+enter` en macOS): ejecuta la selección o, sin selección, la sentencia bajo el cursor. La sentencia se delimita por `;` fuera de comillas, `$$`, comentarios y cadenas, con un separador propio (`src/sql/split.rs`).
25. **Run all** (`ctrl+shift+enter`): ejecuta todo el buffer. Se muestra el resultado de la última sentencia que devuelve filas, y en la línea de estado «N statements».
26. **Una consulta a la vez por ventana.** Mientras corre, **Run** queda deshabilitado y la barra muestra el tiempo transcurrido (repintado solo mientras corre, como los indicadores existentes).
27. **Cancel:** PostgreSQL envía `CancelRequest` por una conexión aparte; SQLite llama a `sqlite3_interrupt`. **Timeout** configurable (`sql.query_timeout_secs`, 30 s; 0 = sin límite) que cancela igual y muestra «Query timed out after N s».
28. **Tope de filas:** se cargan hasta `sql.max_rows` (10 000). Si hay más, el resto no se lee (PG: se cancela la consulta tras el tope; SQLite: se deja de avanzar) y se muestra «10,000 rows shown · more available». Las sentencias que no devuelven filas muestran las filas afectadas.
29. **Formato de celdas:** todo valor se guarda como texto UTF-8 (PG en formato texto; SQLite convertido). `NULL` se distingue y se pinta en gris. Un `BLOB` o `bytea` se muestra como `<blob N bytes>` y se exporta en hexadecimal. Las celdas se cortan a `sql.max_cell_chars` (500) al pintar; la celda completa sigue en memoria hasta ese tope y lo excedido se marca con `…`.
30. **Tabla virtualizada:** solo se dan forma (shaping) y se pintan las filas y columnas visibles. Cabecera fija con nombre y tipo. Ancho de columna inicial por las primeras 200 filas, redimensionable con arrastre. Selección de celda, fila o rango; `ctrl+c` copia como TSV.
31. **Exportar CSV / JSON:** botón **Export** en la cabecera de resultados. Elige archivo con `rfd` y **vuelve a ejecutar la sentencia** en un hilo `sql-export` con su propia conexión, escribiendo cada fila al archivo según llega, sin tope y sin guardarla en memoria. CSV según RFC 4180 con cabecera; JSON como array de objetos, `NULL` como `null` y los números de PG (`int*`, `float*`, `numeric`) como números. Progreso en filas, **Cancel**, y al terminar «Exported N rows · Open folder». En una conexión de producción con escrituras bloqueadas, la reejecución también es de solo lectura.
32. **Errores:** el mensaje del motor; en PostgreSQL, con `SQLSTATE`, y la posición marcada en el editor si llega `P` (posición).

#### G. Conexiones al motor e hilos

33. **Un hilo `sql-conn-<n>` por ventana con conexión abierta.** Abre la conexión al primer **Run**, la mantiene mientras la ventana existe y termina al cerrarla. Se comunica con la UI por canal y `UserEvent::Sql(..)`.
34. **El árbol** usa un hilo `sql-schema` por conexión expandida, con su propia conexión, que termina al colapsar o tras 60 s sin peticiones (sin temporizador: el hilo espera en el canal con `recv_timeout`).
35. **Desconexión:** si el servidor cierra la conexión, la ventana lo muestra («Connection lost · Reconnect») y el siguiente **Run** reconecta. No hay reintentos automáticos.
36. **Al cerrar** la última ventana SQL y la pestaña SQL, no queda ningún hilo `sql-*` y se libera `connections.json`, el árbol y los resultados.

#### H. PostgreSQL: protocolo propio

37. **Protocolo v3** (`src/sql/pg/`), solo el flujo de **simple query**. Bloqueante, sobre `std::net::TcpStream` con timeout de conexión de 10 s.
38. **Autenticación:** `trust`, contraseña en claro (solo sobre TLS; sin TLS se rechaza con «Server asks for a cleartext password over an unencrypted connection»), MD5 (implementación propia de MD5, ~100 líneas con vectores RFC 1321) y SCRAM-SHA-256 (`ring`: HMAC, PBKDF2 y SHA-256; sin channel binding). GSSAPI, SSPI y certificados de cliente no.
39. **TLS:** `sslmode` `disable`, `prefer` (por defecto), `require` y `verify-full`, con `rustls`. Raíces: `webpki-roots` más los certificados del sistema leídos con `rustls-native-certs` al primer uso, como SPEC 28. `require` cifra sin verificar el certificado, como `libpq`.
40. **Mensajes soportados:** `StartupMessage`, `SSLRequest`, `Authentication*`, `ParameterStatus`, `BackendKeyData`, `ReadyForQuery`, `RowDescription`, `DataRow`, `CommandComplete`, `EmptyQueryResponse`, `ErrorResponse`, `NoticeResponse` (se registran en `log::debug`), `CopyInResponse`/`CopyOutResponse` (se rechazan con «COPY is not supported»), `Terminate` y `CancelRequest`.
41. **Tipos:** el OID de cada columna se traduce a nombre con una tabla fija de los tipos integrados; el resto se muestra como `oid:<n>`.

#### I. SQLite

42. `rusqlite` con `bundled` y sin features extra. Se abre con `SQLITE_OPEN_NO_MUTEX` (cada conexión vive en un solo hilo) y `busy_timeout` de 5 s.
43. Un archivo que no es SQLite muestra «file is not a database» y la ventana queda sin conexión.

#### J. Historial de consultas

44. **Dónde:** `<data_dir>/xlr8/sql/history/<id>.jsonl`, una línea por ejecución: texto, momento, duración, filas o error. Las conexiones temporales usan como `id` el hash de la ruta canónica.
45. **Escritura:** se añade en el hilo de la conexión tras cada **Run**. Se recorta a `sql.history_limit` (1 000) reescribiendo el archivo cuando supera el tope en un 10 %.
46. **Lista:** botón **History** en la barra de la ventana, con un desplegable de las últimas 1 000 de esa conexión y filtro difuso existente. Se lee al abrirlo en `sql-io` y se libera al cerrarlo. Elegir una entrada la inserta en el editor; `shift` + clic la ejecuta.
47. **No se guardan** sentencias que contienen `PASSWORD` como palabra (`ALTER ROLE … PASSWORD …`, `CREATE USER … PASSWORD …`). Se anota en el historial «statement not saved (contains a password)».

#### K. Sesión, paleta, atajos y Settings

48. **`session.json`:** cada ventana SQL guarda el `id` de la conexión (o la ruta, si es temporal) y el texto del editor, hasta 256 KB. Al restaurar no se conecta: la ventana muestra el texto y conecta al primer **Run**. Una conexión que ya no existe deja la ventana con «Connection not found» y el selector abierto.
49. **Paleta:** `SQL: Open Panel`, `SQL: New Query`, `SQL: New Connection`, `SQL: Run`, `SQL: Run All`, `SQL: Cancel`.
50. **Atajos** en `src/bindings.rs` y en la página Keybindings: `sql_run` (`ctrl+enter` / `cmd+enter`), `sql_run_all` (`ctrl+shift+enter` / `cmd+shift+enter`), activos solo con el foco en una ventana SQL, y `toggle_sql_panel` sin combinación por defecto.
51. **Settings:** página nueva **SQL** (`SettingsPage::Sql`):
    - Conexiones: lista y formulario (nombre, motor, ruta con selector de archivo o host/puerto/base/usuario/`sslmode`, **Production**, **Remember password** con campo enmascarado), **Test Connection** (en `sql-test`, timeout 10 s: «Connected · PostgreSQL 16.2» o el error) y **Delete**. Validación en el campo: nombre vacío o repetido, puerto fuera de 1–65535, ruta vacía.
    - Opciones de `config.json` → `sql`: `max_rows`, `query_timeout_secs`, `max_cell_chars`, `history_limit`. Se aplican en caliente con `src/config/patch.rs` y la búsqueda de Settings las encuentra.

#### L. Medición y release v1.13.0

52. Línea base de v1.12.0 antes de tocar código, en `docs/PERFORMANCE.md`: `--bench perf` (6), `--bench` (6), `--bench typing` (3) y tamaño del binario con y sin `--no-default-features`.
53. Escenario nuevo `xlr8 --bench sql` (ver **Modelo de datos**).
54. `Cargo.toml` a `1.13.0` y `CHANGELOG.md`. Se actualizan `README.md`, `docs/configuration.md`, `docs/shortcuts.md`, `docs/sessions.md`, `docs/PERFORMANCE.md` y `THIRD_PARTY_LICENSES.md` (SQLite es dominio público; `rusqlite` MIT). Se crea `docs/sql-client.md`.
55. `docs/ROADMAP.md` y `docs/ROADMAP-SPECS.md`: la 37 pasa a hecha.
56. `schemas/config.schema.json` regenerado y esquema nuevo `schemas/sql-connections.schema.json`.
57. Website: `release.ts` (después de publicar el tag), blog `v1-13-0.md` y docs del cliente SQL, en inglés y español.

### Fuera de alcance

- Otros motores (MySQL, MariaDB, SQL Server, Oracle, DuckDB…).
- Diseñador de esquemas, migraciones y edición de celdas o filas.
- Autocompletado de tablas y columnas en el editor (va a `docs/ROADMAP.md`).
- Varios resultados a la vez para un script con varias consultas.
- Paginación con cursor más allá de `max_rows`.
- Extended query protocol, sentencias preparadas con parámetros, `COPY`, `LISTEN/NOTIFY`.
- GSSAPI, SSPI, certificados de cliente (mTLS), `sslrootcert` propio y channel binding.
- Conexiones por túnel SSH desde el formulario (se puede usar un reenvío de un perfil SSH de SPEC 36).
- Bases adjuntas de SQLite en el árbol, extensiones cargables y cifrado (SQLCipher).
- Plan de ejecución visual (`EXPLAIN` funciona como texto).
- Conexiones compartidas por proyecto en el repo.
- Ventanas SQL en Remote (SPEC 29–33).

---

## Modelo de datos

### `connections.json` (`src/sql/store.rs`)

```rust
#[derive(Serialize, Deserialize)]
pub struct SqlConnections {
    pub version: u32,                    // 1
    #[serde(default)]
    pub connections: Vec<SqlConnection>,
}

#[derive(Serialize, Deserialize)]
pub struct SqlConnection {
    /// 16 hex digits, stable across renames; keyring account and history file.
    pub id: String,
    pub name: String,                    // unique, non-empty
    #[serde(default)]
    pub production: bool,
    #[serde(flatten)]
    pub target: SqlTarget,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "engine", rename_all = "snake_case")]
pub enum SqlTarget {
    Sqlite { path: String },
    Postgres {
        host: String,
        #[serde(default = "pg_port")]    // 5432
        port: u16,
        database: String,
        user: String,
        #[serde(default)]
        sslmode: SslMode,
        #[serde(default)]
        remember_password: bool,
    },
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode { Disable, #[default] Prefer, Require, VerifyFull }
```

Ejemplo:

```json
{
  "version": 1,
  "connections": [
    { "id": "4f2a9c01d3e8b7a6", "name": "local app", "engine": "sqlite", "path": "~/dev/app/data.db" },
    {
      "id": "9b1e07c2aa5f3d40", "name": "orders prod", "production": true,
      "engine": "postgres", "host": "db.example.com", "port": 5432,
      "database": "orders", "user": "readonly", "sslmode": "verify-full",
      "remember_password": true
    }
  ]
}
```

Reglas: una conexión inválida (nombre vacío o repetido, puerto 0, `id` mal formado) se descarta con aviso y el resto se carga. Un archivo ilegible se renombra a `connections.json.bad` y se empieza vacío, avisando. Se escribe con el patrón atómico de `src/persist.rs`.

### `config.json` (`src/config/schema.rs`)

`Config` gana `sql: SqlConfig`. `CONFIG_VERSION` no cambia.

```rust
pub struct SqlConfig {
    #[serde(default = "d_10000")]  pub max_rows: u32,            // 100..=1_000_000
    #[serde(default = "d_30")]     pub query_timeout_secs: u32,  // 0 = none
    #[serde(default = "d_500")]    pub max_cell_chars: u32,      // 50..=100_000
    #[serde(default = "d_1000")]   pub history_limit: u32,       // 0 = no history
}
```

### Historial (`<data_dir>/xlr8/sql/history/<id>.jsonl`)

```rust
#[derive(Serialize, Deserialize)]
pub struct HistoryEntry {
    pub sql: String,
    pub at: SystemTime,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,               // returned or affected
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,           // first line only
}
```

### Resultados en memoria (`src/sql/result.rs`)

Un único bloque de texto por resultado, sin un `String` por celda:

```rust
pub struct ResultSet {
    pub columns: Vec<Column>,            // name, type name
    /// All cell text back to back.
    pub text: String,
    /// Per cell: start in `text` and length; `u32::MAX` length = NULL.
    pub cells: Vec<(u32, u32)>,          // rows * columns
    pub truncated: bool,                 // more than max_rows
}
```

10 000 filas × 10 columnas de 20 bytes ocupan unos 2,8 MB. El texto se da forma solo para las celdas visibles, con una caché de 512 líneas formadas por ventana que se vacía al cambiar de resultado.

### Estado en memoria

```rust
/// `App.sql: Option<Box<SqlState>>`: `None` until first use and again after
/// closing the panel and every SQL window.
pub struct SqlState {
    pub connections: Vec<SqlConnection>,
    pub tree: HashMap<String, SchemaNode>,   // only expanded connections
    pub workers: HashMap<String, SchemaWorker>,
}

pub struct SqlWindow {
    pub connection: SqlWindowTarget,     // saved id or temporary path
    pub editor: EditorBuffer,            // SPEC 18 buffer, SQL syntax
    pub result: Option<ResultSet>,
    pub status: RunStatus,               // Idle, Running { since }, Done, Error, Lost
    pub writes_unlocked: bool,
    pub worker: Option<ConnWorker>,      // `sql-conn-<n>` thread handle and channel
}
```

- `TabView` gana `Sql(Box<SqlWindow>)` y `ToolsTab` gana `Sql`, ambos detrás de `#[cfg(feature = "sql")]`.
- `UserEvent` gana `Sql(SqlEvent)` con `ConnectionsLoaded`, `SchemaLoaded`, `RunStarted`, `RunDone`, `RunFailed`, `ExportProgress`, `ExportDone`, `HistoryLoaded`, `TestDone` y `ConnectionLost`.
- La contraseña viaja en `SecretBytes` (SPEC 36), que se pone a cero en `Drop`.

### `session.json` (`src/restore/model.rs`)

`ViewSnapshot` gana una variante, con `#[cfg_attr]` para que el campo exista siempre en el formato:

```rust
Sql {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    connection: Option<String>,          // saved connection id
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,               // temporary SQLite file
    text: String,                        // ≤ 256 KB, cut at a char boundary
}
```

`SESSION_VERSION` no cambia. Un xlr8 anterior no conoce `kind: "sql"`: se comprueba que esa pestaña se salta sin perder el resto de la sesión (test con un `session.json` de v1.13.0 leído por el modelo de v1.12.0); si no se salta, la variante se guarda fuera de `view`, en un campo `sql` opcional de `TabSnapshot`.

### `--bench sql` (`src/app/bench_sql_ui.rs`)

Sin servidor para la parte SQLite. Genera en una carpeta temporal una base de 200 tablas (10 columnas cada una) y una tabla `big` de 1 000 000 filas. La parte PostgreSQL se ejecuta solo si existe `XLR8_BENCH_PG` con una URL; si no, el informe dice «skipped».

| Métrica | Qué mide | Límite |
| --- | --- | --- |
| `sql_panel_open_ms` | De abrir la pestaña SQL a ver las conexiones, con 50 guardadas. | ≤ 16 ms |
| `sql_tree_expand_ms` | De expandir la base de 200 tablas a ver la lista. | ≤ 50 ms |
| `sql_first_rows_ms` | `SELECT * FROM big` hasta ver las primeras filas. | ≤ 100 ms |
| `sql_load_10k_ms` | Hasta cargar las 10 000 filas del tope. | ≤ 300 ms |
| `sql_frame_p99_ms` | Desplazar los 10 000 resultados de arriba abajo. | < 8 ms |
| `sql_result_bytes` | Memoria del `ResultSet` de 10 000 × 10. | ≤ 4 MB |
| `sql_export_csv_rows_per_s` | Exportar `big` entero a CSV. | ≥ 300 000 |
| `sql_export_peak_rss_delta` | Subida de RSS durante esa exportación. | ≤ 8 MB |
| `sql_rss_after_close_bytes` | RSS 10 s después de cerrar el panel y las ventanas. | ≤ reposo + 3 MB |
| `sql_threads_after_close` | Hilos `sql-*` 10 s después de cerrar. | 0 |

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/sql/mod.rs` | `SqlState`, eventos, arranque y parada de hilos |
| `src/sql/store.rs` | `connections.json`, validación e historial |
| `src/sql/secret.rs` | Keyring `xlr8-sql` |
| `src/sql/split.rs` | Separador de sentencias y sentencia bajo el cursor |
| `src/sql/result.rs` | `ResultSet` y conversión de valores |
| `src/sql/export.rs` | CSV y JSON en streaming |
| `src/sql/sqlite.rs` | Conexión, consulta, interrupción y esquema de SQLite |
| `src/sql/pg/mod.rs` | Conexión, consulta, cancelación y esquema de PostgreSQL |
| `src/sql/pg/wire.rs` | Codificación y decodificación de mensajes |
| `src/sql/pg/auth.rs` | MD5 y SCRAM-SHA-256 |
| `src/sql/pg/tls.rs` | `SSLRequest` y `rustls` por `sslmode` |
| `src/sql/pg/types.rs` | OID → nombre de tipo |
| `src/app/sql_ui.rs` | Integración con `App`, ventana, paleta y Files |
| `src/ui/sql/` | Panel, árbol, barra, tabla de resultados |
| `src/ui/settings/sql.rs` | Página SQL de Settings |
| `src/app/bench_sql_ui.rs` | Escenario `--bench sql` |

**Dependencias nuevas:**

| Crate | Por qué | Peso estimado |
| --- | --- | --- |
| `rusqlite` (`bundled`, sin features) + `libsqlite3-sys` | SQLite en C compilado desde fuente, igual en los tres SO. `cc` ya está en el árbol. | ~+900 KB a +1,1 MB |

PostgreSQL no añade crates: `ring`, `rustls`, `webpki-roots`, `rustls-native-certs` y `base64` ya son dependencias directas. Si `rusqlite` arrastra algún crate más (p. ej. `hashlink`, `fallible-iterator`), se documenta en el paso 2 con su peso; si pasan de 50 KB juntos, se evalúa `libsqlite3-sys` con FFI propia.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, y lo mismo con `--no-default-features`.

1. **Línea base.** Compilar v1.12.0 en release. Medir `--bench perf` (6), `--bench` (6), `--bench typing` (3) y el tamaño del binario con y sin features por defecto. Registrar en `docs/PERFORMANCE.md`.
2. **Feature y dependencia.** Añadir la feature `sql` con `rusqlite`. Medir el binario con un `use` mínimo que abra una base en memoria (para que el enlazador no la quite). Anotar el peso real en `docs/PERFORMANCE.md`; si supera 1,3 MB, probar `SQLITE_OMIT_*` (`LOAD_EXTENSION`, `DEPRECATED`, `SHARED_CACHE`, `PROGRESS_CALLBACK` no) antes de seguir.
3. **Modelo y almacenamiento** (`store.rs`, `secret.rs`): `connections.json`, `SqlConfig` en `config.json`, esquemas JSON. Tests de conexiones válidas, repetidas, con puerto 0, archivo corrupto y escritura atómica.
4. **Separador** (`split.rs`). Tests: `;` dentro de `'…'`, `"…"`, `$$…$$`, `$tag$…$tag$`, `--` y `/* */` anidados; sentencia bajo el cursor al principio, en medio, al final y en líneas en blanco.
5. **SQLite** (`sqlite.rs`, `result.rs`): abrir, consultar con tope, interrumpir, esquema, solo lectura y `query_only`. Tests con bases en memoria y en archivo, `NULL`, `BLOB`, UTF-8, tope de filas y escritura rechazada en producción.
6. **PostgreSQL, protocolo** (`pg/wire.rs`, `pg/auth.rs`, `pg/types.rs`): mensajes, MD5 con vectores RFC 1321, SCRAM con el vector de RFC 7677. Tests unitarios sin servidor, más un servidor falso en un hilo para el flujo de arranque, errores y cancelación.
7. **PostgreSQL, conexión y TLS** (`pg/mod.rs`, `pg/tls.rs`): los cuatro `sslmode`, rechazo de contraseña en claro sin TLS, `default_transaction_read_only`, `CancelRequest` y tope de filas. Tests de integración contra un PostgreSQL real solo con `XLR8_TEST_PG`. CI: servicio `postgres:16` en el job de Ubuntu con esa variable.
8. **Hilos y eventos** (`mod.rs`): `sql-io`, `sql-conn-<n>`, `sql-schema`, `sql-test`, `sql-export`; parada al cerrar. Test: tras abrir y cerrar ventana y panel, `App.sql` es `None` y no hay hilos `sql-*`.
9. **Pestaña SQL del panel:** lista, árbol perezoso, estados, menú contextual y liberación al colapsar.
10. **Ventana SQL:** `TabView::Sql`, editor con resaltado, barra, **Run**, **Run all**, **Cancel**, timeout, línea de estado y errores con posición.
11. **Tabla de resultados:** `ResultSet`, virtualización, caché de formas, cabecera fija, ancho y redimensionado, selección y copia TSV.
12. **Medida intermedia:** `--bench perf` y tamaño del binario con y sin la feature.
13. **Producción:** insignias, solo lectura por motor, **Unlock writes** con confirmación y transacción abierta al cerrar.
14. **Exportar** (`export.rs`): CSV y JSON en streaming, progreso, cancelación y «Open folder». Tests de escape CSV (comas, comillas, saltos de línea), JSON con `NULL`, números y blobs.
15. **Historial:** escritura, recorte, desplegable, filtro y exclusión de sentencias con `PASSWORD`.
16. **Files, paleta y atajos:** «Open in SQL», doble clic en `.db`/`.sqlite`/`.sqlite3`, conexión temporal y **Save connection**. Comandos y atajos.
17. **Settings:** página SQL, formulario, validación, **Test Connection**, **Delete** con borrado del keyring y opciones en caliente.
18. **`session.json`:** guardar y restaurar ventanas SQL sin conectar. Tests con un archivo de v1.12.0, con una conexión borrada y con el modelo de v1.12.0 leyendo uno de v1.13.0.
19. **`--bench sql`**, medición final con los binarios alternados, documentación y release v1.13.0.

---

## Criterios de aceptación

### Rendimiento

Máquina de referencia, Windows, binario release. Medianas de ejecuciones alternadas frente a la línea base del paso 1.

- [ ] Con la feature `sql`, el binario crece ≤ 1 572 864 B (1,5 MB). `Cargo.lock` solo gana `rusqlite`, `libsqlite3-sys` y sus dependencias documentadas en el paso 2. — _**No cumplido:** +1 660 416 B (con SQLite ya recortado). Quitar FTS5 bajaría del límite; decide el usuario._
- [ ] Con `--no-default-features`, el binario crece ≤ 4 096 B frente a la línea base con las mismas flags. — _**No cumplido:** +23 552 B (claves de `config.json`, formato de sesión y nombres de atajos, que existen sin la feature)._
- [x] `first_frame_ms` ≤ +3 % (6 ejecuciones alternadas).
- [x] `idle_rss_bytes` e `idle_private_bytes` ≤ +1 %.
- [x] `idle_threads` igual que antes.
- [x] `idle_redraws` = 0 y no sube respecto a la línea base.
- [ ] `idle_cpu_pct` ≤ +0,1 puntos. — _**No concluyente:** 1,56 → 1,72 (rango 1,25–2,81); un tick del reloj de CPU son 0,3 puntos._
- [x] `key_to_present_editor_ms_p99` y `key_to_present_classic_ms_p99` ≤ +3 %, en una pestaña local.
- [x] `mb_per_s` ≥ −2 % en una pestaña local.
- [ ] Al arrancar sin abrir nada de SQL, xlr8 no lee `sql/connections.json` ni nada bajo `sql/` (comprobado con Process Monitor o `strace`), y no hay hilos `sql-*` (test). — _Por código y `idle_threads` igual; sin comprobar con Process Monitor._
- [ ] Cumple todos los límites de `--bench sql` de la tabla del **Modelo de datos**. — _**No cumplido:** `sql_rss_after_close_bytes` +8,0 MB (límite +3 MB). Ver `docs/PERFORMANCE.md`._
- [x] Una ventana SQL con 10 000 filas cargadas, quieta durante 10 s, hace 0 redibujados.
- [x] Entre el segundo y el décimo ciclo de abrir una ventana, ejecutar `SELECT * FROM big` y cerrarla, el RSS crece ≤ 256 KB.

### Conexiones y árbol

- [ ] Una conexión SQLite y una PostgreSQL creadas en Settings aparecen en el panel, sobreviven a reiniciar xlr8 y **Test Connection** da «Connected» con la versión del servidor. — _Pendiente de prueba manual con un servidor real._
- [ ] Con **Remember password**, la contraseña no aparece en `connections.json`, `config.json`, `session.json`, el historial ni el log, y conectar no la pide. Borrar la conexión borra su entrada del keyring. — _Pendiente de prueba manual (llavero + servidor real)._
- [ ] Sin **Remember password**, la contraseña se pide al conectar y no se guarda en disco. — _Por código; pendiente de prueba manual._
- [ ] Expandir una base PostgreSQL muestra los esquemas del usuario, y `pg_catalog`/`information_schema` bajo **System**. Las columnas muestran tipo, `NOT NULL` y clave primaria. — _Test contra servidor real en CI (corre al hacer push)._
- [x] Doble clic en una tabla abre una ventana con `SELECT * FROM <tabla> LIMIT 100;` sin ejecutarlo; el identificador va citado si lo necesita.
- [ ] Doble clic en un `.sqlite` de Files abre una ventana contra él sin guardar la conexión; **Save connection** la guarda. — _Pendiente de prueba manual._
- [ ] Conectar a PostgreSQL con `trust`, MD5 y SCRAM-SHA-256 funciona; con contraseña en claro y `sslmode: disable` se rechaza con el mensaje del punto 38. (tests con `XLR8_TEST_PG` y servidor falso) — _Servidor falso en tests; MD5 y SCRAM contra PostgreSQL 16 en CI (corre al hacer push)._
- [ ] `verify-full` contra un certificado con otro nombre falla; `require` contra el mismo conecta. — _Test en CI (corre al hacer push)._

### Ejecución y resultados

- [ ] `ctrl+enter` con el cursor en la segunda de tres sentencias ejecuta solo esa; con una selección, solo la selección; `ctrl+shift+enter` ejecuta las tres y muestra el resultado de la última con filas. — _Cubierto por tests; pendiente de prueba manual._
- [ ] `SELECT pg_sleep(60)` se detiene con **Cancel** en ≤ 1 s, y con `query_timeout_secs: 2` se corta solo a los 2 s con su mensaje. — _Cancelación con servidor falso y en CI; timeout pendiente de prueba manual._
- [ ] Una consulta de 1 000 000 filas muestra 10 000 y «more available», sin que el RSS suba más de lo que marca `sql_result_bytes`. — _Con SQLite cumplido (`--bench sql`); PostgreSQL en CI._
- [x] `NULL` se ve distinto de la cadena `'NULL'`; un `bytea` o `BLOB` sale como `<blob N bytes>`; una celda de 10 000 caracteres se corta al pintar.
- [ ] Un error de sintaxis en PostgreSQL muestra `SQLSTATE` y marca la posición en el editor. — _Cubierto por tests; marca en el editor pendiente de prueba manual._
- [ ] Exportar a CSV `big` (1 000 000 filas) produce un archivo que `sqlite3 -csv` reimporta con el mismo número de filas y celdas iguales; exportar a JSON produce JSON válido con `null` y números sin comillas. — _1 000 000 filas exportadas y escape cubierto por tests; sin reimportar con `sqlite3`._
- [ ] La UI sigue respondiendo (frames < 16 ms) durante una consulta y durante una exportación. — _Frames p99 4 ms en `--bench sql`, que incluye la exportación._
- [ ] Cortar la red con una ventana abierta muestra «Connection lost · Reconnect» al siguiente uso, sin colgar la UI. — _Pendiente de prueba manual._

### Producción

- [ ] En una conexión de producción, `INSERT`, `UPDATE`, `DELETE`, `CREATE` y una función que escribe fallan con el error del motor, en SQLite y en PostgreSQL. — _SQLite en tests; PostgreSQL en CI._
- [ ] **Unlock writes** pide confirmación, permite escribir en esa ventana y en ninguna otra, y una ventana nueva o restaurada vuelve a solo lectura. — _Pendiente de prueba manual._
- [ ] La insignia **PROD** se ve en el panel, en el título y en la barra; con escrituras activas, **PROD · WRITES ON**. — _Panel, título y barra vistos en pantalla; **WRITES ON** pendiente de prueba manual._
- [ ] Cerrar una ventana con un `BEGIN` sin cerrar pide confirmación y hace `ROLLBACK`. — _Pendiente de prueba manual._

### Historial, sesión y Settings

- [ ] Cada ejecución entra en el historial de su conexión con duración y filas; el desplegable filtra y reinserta; `ALTER ROLE x PASSWORD 'y'` no se guarda. — _Historial y exclusión de `PASSWORD` en tests; desplegable pendiente de prueba manual._
- [x] El historial no pasa de `history_limit` + 10 % líneas.
- [ ] Tras cerrar y abrir xlr8, cada ventana SQL vuelve con su conexión y su texto, sin conectar hasta **Run**. Una ventana de una conexión borrada muestra «Connection not found». — _Pendiente de prueba manual._
- [x] Un `session.json` de v1.12.0 se abre sin avisos, y el modelo de v1.12.0 lee uno de v1.13.0 sin perder las demás pestañas. (tests)
- [ ] Cambiar `max_rows`, `query_timeout_secs` y `max_cell_chars` en Settings se aplica sin reiniciar. — _Por código; pendiente de prueba manual._

### Cierre

- [x] Con la feature desactivada no hay rastro de SQL en la UI, y todo lo demás funciona.
- [ ] Las pestañas, el editor, el cliente de APIs, Files, SSH y todas las funciones anteriores siguen funcionando. — _Tests existentes en verde; pendiente de uso manual._
- [ ] CI pasa en Windows, Ubuntu y macOS, con y sin la feature, incluidos los tests contra PostgreSQL en Ubuntu. — _Pendiente del push._

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** protocolo PostgreSQL propio sobre `ring` y `rustls`. **No:** el crate `postgres`, que arrastra tokio con red y unos 1,5–2 MB. **No:** `postgres-protocol`, que añade crates (`md-5`, `stringprep`…) por poco ahorro de código.
- **Sí:** `rusqlite` con `bundled`. **No:** `libsqlite3-sys` con FFI propia, que ahorra unos 30 KB a cambio de `unsafe` nuestro. **No:** SQLite del sistema, que Windows no trae.
- **Sí:** feature `sql` en `default`, como `browser` y `avif`. Las releases la incluyen.
- **Sí:** pestaña SQL en el panel de herramientas y ventana en el mosaico, como el cliente de APIs.
- **Sí:** `connections.json` e historial `.jsonl` propios, leídos solo al usarse. **No:** `config.json`, que se parsea en cada arranque. **No:** archivos por proyecto en el repo.
- **Sí:** tope de filas en memoria y exportación que reejecuta en streaming. **No:** exportar solo lo visible. **No:** paginación con cursor, que deja la conexión y la transacción ocupadas.
- **Sí:** solo lectura impuesta por el motor, con **Unlock writes** temporal y confirmado. **No:** detectar escrituras por el texto, frágil con CTEs y funciones.
- **Sí:** `sslmode` `disable`/`prefer`/`require`/`verify-full`. **No:** certificados de cliente.
- **Sí:** **Run** sobre la selección o la sentencia bajo el cursor, **Run all**, **Cancel** y timeout de 30 s. Una consulta a la vez por ventana.
- **Sí:** el editor de SPEC 18/22 con la gramática SQL ya embebida. **No:** autocompletado en esta spec.
- **Sí:** «Open in SQL» desde Files, ventanas restauradas sin conectar, paleta, atajos y página SQL en Settings.
- **Sí:** límites estándar: binario ≤ +1,5 MB con la feature y ≤ +4 KB sin ella, `first_frame_ms` ≤ +3 %, memoria en reposo ≤ +1 %, RSS ≤ +3 MB tras cerrar.
- **Sí:** v1.13.0, la versión prevista en `docs/ROADMAP-SPECS.md`.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** solo el simple query protocol de PostgreSQL, en formato texto. Admite varias sentencias, transmite fila a fila (exportar sin memoria) y evita el extended protocol. **No:** formato binario, que exige un decodificador por tipo.
- **Sí:** un `ResultSet` con todo el texto en un solo `String` y offsets `(u32, u32)`. **No:** `Vec<Vec<Option<String>>>`, que cuesta 24 B más una reserva por celda.
- **Sí:** un hilo y una conexión por ventana, vivos mientras la ventana exista. **No:** un pool, que mantiene conexiones sin ventana. **No:** conectar en cada **Run**, que paga TLS y SCRAM (~50–200 ms) cada vez y pierde las transacciones.
- **Sí:** el hilo `sql-schema` termina tras 60 s sin peticiones con `recv_timeout`. **No:** un temporizador de la UI.
- **Sí:** MD5 propio (~100 líneas, con vectores RFC 1321). **No:** el crate `md-5` por un solo uso.
- **Sí:** rechazar la contraseña en claro sin TLS. Un servidor que la pide sin cifrar expone la contraseña.
- **Sí:** autocommit por defecto; un `BEGIN` explícito queda abierto y se hace `ROLLBACK` confirmado al cerrar.
- **Sí:** cuentas del keyring por `id` estable (`password:<id>`). Renombrar no mueve secretos. **No:** por nombre, como SPEC 36, que obliga a mover entradas al renombrar.
- **Sí:** no guardar en el historial sentencias con la palabra `PASSWORD`.
- **Sí:** `COPY`, `LISTEN` y el resto de flujos no soportados fallan con un mensaje claro en vez de colgar.
- **Sí:** la ventana SQL guarda hasta 256 KB de texto en `session.json`. **No:** guardar resultados.
- **Sí:** reutilizar `SecretBytes` de SPEC 36 y el patrón de escritura atómica de `src/persist.rs`.

---

## Desviaciones de la implementación

Pendientes de aprobación del usuario:

- **Límites no cumplidos:** tamaño del binario con y sin la feature y RSS tras cerrar (ver criterios).
- **SQLite recortado:** `LIBSQLITE3_FLAGS` sin FTS3, RTREE, STAT4, DBSTAT ni extensiones cargables, y `opt-level = "s"`. FTS5 y JSON se mantienen.
- **`rusqlite` con `column_decltype`** (sin crates nuevos): el tipo de cada columna lo necesita.
- **`session.json`:** las ventanas van en un campo `sql_windows` de la sesión, no en `ViewSnapshot`. Las ventanas de visor no se guardan y un xlr8 antiguo habría apartado el archivo entero ante una variante desconocida.
- **Exportar** usa siempre una conexión de solo lectura, también fuera de producción: reejecutar no puede escribir dos veces.
- **PostgreSQL, tope de filas:** solo se cancela una lectura simple fuera de una transacción; en el resto se leen y descartan las filas, para no deshacer escrituras.
- **`Ctrl+Shift+Enter`** en una ventana SQL es **Run all** (no maximiza).
- **Caché de texto formado:** la compartida de la app (2048 entradas), no una de 512 por ventana.
- **Módulos extra:** `src/sql/engine.rs` y `src/sql/mark.rs`.
- **Commits:** los pasos 2 a 8 van uno por uno; la interfaz (9–11, 13 y 15–19) se escribió junta y va en un solo commit.
- **Sin probar** contra un proveedor gestionado (Neon, Supabase, RDS), como pedía la tabla de riesgos.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| `rusqlite` + SQLite pesa más de lo estimado. | El paso 2 lo mide antes de escribir nada más. Si pasa de 1,3 MB se prueban `SQLITE_OMIT_*`; si sigue alto, se para y se decide con el usuario. |
| Errores sutiles en el protocolo PostgreSQL propio (SCRAM, TLS, mensajes asíncronos como `NoticeResponse` o `ParameterStatus` a mitad de consulta). | Vectores de RFC 7677 y 1321, servidor falso en tests, y tests contra PostgreSQL 16 real en CI. El lector trata cualquier mensaje asíncrono en cualquier momento. |
| Proveedores gestionados (Neon, Supabase, RDS) exigen SNI, `verify-full` o pgbouncer con reglas propias. | SNI siempre con `rustls`. Se prueba contra al menos un servicio gestionado antes del release y se documentan los límites en `docs/sql-client.md`. |
| Compilar SQLite en C falla en algún runner o cruza mal en macOS universal. | `cc` ya compila `dav1d` en CI (SPEC 23). Se añade el job sin la feature como red de seguridad. |
| Un resultado con celdas enormes dispara la memoria antes del tope de filas. | Además de `max_rows`, cada celda se corta a 64 KB en memoria y el `ResultSet` se detiene a 64 MB con «result too large · export instead». |
| El separador de sentencias se equivoca con sintaxis rara (`$tag$`, `E'…'`, `BEGIN … END` de SQLite en triggers). | Tests de cada caso; con selección se ejecuta exactamente lo seleccionado. Un fallo solo afecta a qué se envía, y el motor lo rechaza si está mal. |
| **Unlock writes** se olvida activo en una ventana de producción. | Dura solo hasta cerrar la ventana, la insignia ámbar no se oculta y no se restaura con la sesión. |
| El keyring tarda o pide desbloqueo. | Se lee en el hilo de la conexión; la UI no espera. Sin respuesta en 30 s se pide la contraseña. |
| Cerrar todo no devuelve toda la memoria, como en las SPEC 28 y 36. | Límite de ≤ +3 MB y criterio aparte de que no crece por ciclo. |

---

## Qué **no** entra en esta spec

- Otros motores, diseñador de esquemas, migraciones y edición de celdas.
- Autocompletado SQL, varios resultados a la vez y paginación con cursor.
- Extended protocol, parámetros, `COPY`, `LISTEN/NOTIFY`, GSSAPI, SSPI y mTLS.
- Túnel SSH en el formulario, bases adjuntas, extensiones y SQLCipher.
- `EXPLAIN` visual, conexiones por proyecto y ventanas SQL en Remote.

Cada una, si llega, va en su propia spec.
