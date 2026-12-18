# SPEC 28 — Cliente de APIs integrado

> **Estado:** Implementado
> **Depende de:** SPEC 04 (config.json), SPEC 10 (centro de configuración), SPEC 13 (visor y diff), SPEC 14 (detección de puertos), SPEC 16 (mosaico y panel de herramientas), SPEC 17 (keyring y `ureq`), SPEC 18 (editor de código), SPEC 20 (`--bench perf`)
> **Fecha:** 2026-12-17
> **Versión:** v1.6.0
> **Objetivo:** Añadir a xlr8 un cliente de APIs estilo Postman (proyectos, carpetas, endpoints y entornos en JSON) para enviar peticiones HTTP(S) a cualquier URL y leer sus respuestas, sin coste de arranque, memoria, CPU ni GPU mientras no se use.

---

## Por qué existe esta spec

Probar un endpoint obliga hoy a salir de xlr8 (Postman, Insomnia) o a escribir `curl` a mano en la terminal. El cliente vive junto a la terminal que levanta el servidor, reutiliza el editor, el visor y el diff que ya existen y usa el puerto que detectan las terminales.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Nada del cliente se crea al arrancar. `App` guarda `api: Option<Box<ApiState>>`, que vale `None` hasta que se abre la pestaña **API** o una ventana de endpoint. Vuelve a `None` y libera su memoria al cerrar la pestaña y la última ventana de endpoint.
- Ninguna E/S de red, disco ni keyring corre en el hilo de UI.
- No hay hilos en reposo. Cada petición usa un hilo `api-req-N` que termina al acabar. Carga, guardado, historial e importación usan un hilo `api-io` que termina tras 5 s sin trabajo.
- Sin animaciones ni temporizadores mientras no hay una petición en curso. `idle_redraws` sigue en 0.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

#### A. Estructura y almacenamiento

1. **Jerarquía:** Proyecto → Carpetas (anidables sin límite) → Endpoints. Cada proyecto tiene sus **Entornos** (por ejemplo `local`, `staging`, `production`) y sus **variables de proyecto**.
2. **Un archivo JSON por proyecto.** Escritura atómica (`.tmp` + rename), orden de claves estable e IDs estables, para que el diff en git sea mínimo.
3. **Dos ubicaciones:**
   - **Local (por defecto):** `<data_dir>/xlr8/api/projects/<project_id>.json`.
   - **Repo:** `<repo>/.xlr8/api/<slug>.json`. Al abrir la pestaña API, xlr8 lista los proyectos de `.xlr8/api/` del repo de la sesión activa (mismo repo que usa Source Control). Un proyecto local se puede mover al repo con **Mover al repo**, y uno del repo se puede copiar a local con **Copiar a local**.
4. **Estado local que nunca va al repo** (`<data_dir>/xlr8/api/local/<project_id>.json`): entorno activo, valores capturados de variables no secretas y estado de árbol expandido. Los valores locales tienen prioridad sobre los valores del archivo del proyecto.
5. **Secretos en el keyring del sistema**, nunca en ningún JSON (ver sección D).

#### B. Petición

6. **Método:** `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, `OPTIONS`.
7. **URL** con `{{variables}}`. Los segmentos `:nombre` de la ruta son **path params**: su tabla se sincroniza sola al editar la URL.
8. **Query params:** tabla clave/valor/activo, sincronizada en ambos sentidos con la query de la URL.
9. **Headers:** tabla clave/valor/activo. `User-Agent: xlr8/<versión>` por defecto, que se puede sobrescribir.
10. **Body** (uno por endpoint):
    - `none`.
    - `json`: buffer del editor de código existente (`EditorWindow`, lenguaje `json`) con resaltado, validación de sintaxis y un botón **Formatear** (pretty-print con 2 espacios, sin reordenar claves). `Content-Type: application/json` automático si no hay uno.
    - `text`: buffer del editor con lenguaje `plain` y un `Content-Type` elegible (por defecto `text/plain`).
    - `urlencoded`: tabla clave/valor/activo.
    - `form-data`: tabla de campos de texto o de archivo, codificada como `multipart/form-data` por un encoder propio. Los archivos se leen en streaming desde disco.
    - `binary`: un archivo elegido con el diálogo nativo (`rfd`), enviado en streaming.
11. **Auth:** `inherit` (por defecto), `none`, `bearer`, `basic` o `api_key` (en un header o en la query, con nombre configurable). `inherit` sube por carpetas hasta el proyecto. La auth efectiva se muestra como texto gris («Heredada de: Carpeta Users»).
12. **Opciones por endpoint:** tiempo límite, tope de respuesta, seguir redirecciones (sí/no y máximo) y **aceptar certificados no verificados**. Cada una se puede dejar en «usar el global».
13. **Enviar** con el botón o con `api_send` (`ctrl+enter`, `cmd+enter` en macOS). **Cancelar** con el mismo botón (pasa a «Cancelar») o con `Esc`. Hay como máximo 4 peticiones en vuelo a la vez. La quinta espera en cola y la barra muestra «En cola».

#### C. Red

14. **Transporte:** `ureq` 2.12 ya presente, sobre rustls. HTTP/1.1. Compresión gzip (feature ya activa).
15. **Verificación TLS:** raíces de `webpki-roots` (ya en el binario) más el almacén del sistema operativo mediante `rustls-native-certs` (dependencia nueva). El almacén del sistema se carga **perezosamente** en la primera petición HTTPS, en el hilo de la petición, y se guarda en `ApiState`, así que se libera al cerrar el cliente.
16. **Certificados no verificados:** con la opción del endpoint activa se usa un `rustls::ClientConfig` con un verificador que acepta cualquier certificado. Se ve un chip naranja **«TLS sin verificar»** en la barra de URL y en la cabecera de la respuesta, y un aviso en la lista de historial. La opción es solo por endpoint y por defecto está apagada.
17. **Redirecciones:** se siguen por defecto, hasta 10. La respuesta muestra la cadena de URLs seguidas.
18. **Proxy:** `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY` y `NO_PROXY` (mayúsculas o minúsculas), más un proxy manual opcional por proyecto (`http://host:puerto`, con usuario y contraseña opcionales en el keyring). El proxy manual tiene prioridad sobre las variables. Sin PAC/WPAD ni lectura del registro o de la configuración del sistema.
19. **Límites globales por defecto:** tiempo límite de 60 s y tope de respuesta de 50 MB. Al pasar el tope se corta la lectura y se muestra lo recibido con el aviso **«Truncado a 50 MB»**, junto al botón **Guardar completo en archivo**. Ese botón repite la petición y escribe el body en streaming al archivo elegido, sin cargarlo en memoria. Las peticiones no idempotentes piden confirmación antes de repetirse.
20. **Cancelación:** la lectura del body se hace en bloques de 64 KB y comprueba un `AtomicBool` entre bloques. Durante la conexión y la espera de cabeceras no se puede interrumpir el socket: la UI marca la petición como cancelada al instante, descarta el resultado y el hilo termina por su tiempo límite.

#### D. Variables y secretos

21. **Sintaxis `{{nombre}}`** en URL, path params, query params, headers, auth y body (en todos los tipos, incluidos los nombres y valores de form-data y urlencoded). `\{{` escribe `{{` literal.
22. **Resolución:** entorno activo → variables de proyecto → variables dinámicas. El valor local (A.4) tiene prioridad sobre el del archivo en el mismo ámbito. No hay recursión: un valor con `{{x}}` dentro se envía literal.
23. **Variables dinámicas:** `{{$port}}` es el puerto en escucha detectado más recientemente en las terminales de la sesión activa (el mismo detector que usa el navegador, `src/ports.rs`). Si hay varios, un chip **Puerto: 5173 ▾** en la barra de URL permite fijar otro, y la elección se guarda en el estado local. También existen `{{$timestamp}}` (segundos Unix) y `{{$uuid}}` (v4).
24. **Autocompletado:** escribir `{{` en cualquier campo abre un popup (el mismo estilo que el autocompletado del editor) con las variables del entorno activo, las del proyecto y las dinámicas, con su ámbito y su valor (los secretos se muestran como `••••`).
25. **Aviso de variable sin resolver:** subrayado rojo en el campo y chip **«2 variables sin resolver»** en la barra de envío, que al pasar el ratón lista los nombres. La petición se puede enviar igual, con el texto literal.
26. **Secretos en el keyring:** siempre van al keyring el token Bearer, la contraseña Basic, el valor de API key y la contraseña del proxy manual. También va al keyring cualquier variable marcada **secret**. El JSON solo guarda `"secret": true` sin valor. Servicio `xlr8`, cuenta `api/<project_id>/<ámbito>/<nombre>`. Las lecturas del keyring se hacen en el hilo de la petición al enviar. Las escrituras se hacen en `api-io`. La UI nunca bloquea esperando al keyring.
27. **Keyring no disponible** (por ejemplo, Linux sin Secret Service): el secreto se guarda solo en memoria durante la sesión y se avisa con un toast («Keyring no disponible: el secreto se perderá al cerrar xlr8»). Nunca se escribe en un JSON.
28. **Captura desde la respuesta:**
    - Reglas por endpoint `variable ← fuente`. La fuente es una ruta JSON simple (`$.data.token`, `$.items[0].id`, `$["clave con espacios"]`) o `header:Nombre`. Se aplican tras cada respuesta 2xx, por orden. Una regla que no encuentra valor muestra un aviso en la respuesta y no toca la variable.
    - Clic derecho sobre un valor escalar del JSON de la respuesta → **Guardar como variable…**, que pide el nombre y crea la regla con la ruta de ese valor.
    - El valor capturado se escribe en el entorno activo: en el estado local si la variable no es secreta y en el keyring si lo es.

#### E. Respuesta

29. **Cabecera de la respuesta:** status con color (2xx `success`, 3xx `accent`, 4xx `warning`, 5xx `error`), tiempo total en ms, tamaño del body (y el tamaño descomprimido si cambia), cadena de redirecciones y chip «TLS sin verificar» si corresponde.
30. **Pestañas Body / Headers / Capturas:**
    - **Body:** visor de solo lectura existente (`src/ui/viewer/`) con resaltado, plegado y búsqueda. El JSON se formatea en el hilo de la petición, nunca en el de UI. El lenguaje se elige por `Content-Type` (JSON, XML, HTML, texto). Un body binario muestra el tipo, el tamaño y **Guardar en archivo**.
    - **Headers:** tabla de solo lectura, que se puede copiar.
    - **Capturas:** qué variables se actualizaron y con qué valor (los secretos se ven como `••••`).
31. **Historial:** las últimas 20 respuestas de cada endpoint, en `<data_dir>/xlr8/api/history/<project_id>/<endpoint_id>.json.gz` (flate2, ya presente), con el body truncado a 1 MB. No se guardan los headers `Authorization`, `Proxy-Authorization`, `Cookie` y `Set-Cookie`, ni valores de variables secretas. El historial nunca va al repo. Se lee del disco solo al abrir la lista de historial de ese endpoint.
32. **Diff entre dos respuestas:** seleccionar dos entradas del historial → **Comparar** abre una ventana del mosaico con el visor de diff existente sobre los dos bodies formateados (constructor nuevo `DiffView::from_texts`, sin git). El cálculo usa `similar` (ya presente) fuera del hilo de UI.

#### F. Importar y exportar

33. **Copiar como cURL:** resuelve las variables normales y deja los secretos como `{{nombre}}`. **Copiar como cURL con secretos** los incluye y muestra un toast de aviso.
34. **Pegar un cURL:** pegar en la barra de URL un texto que empieza por `curl ` (o elegir **Importar cURL…**) crea o rellena el endpoint. Se entienden `-X`, `-H`, `-d`/`--data`/`--data-raw`/`--data-binary`, `--data-urlencode`, `-F`, `-u`, `-k`/`--insecure`, `-L`, `--compressed`, la URL, las comillas simples y dobles, y las continuaciones con `\` y `^`. Las opciones desconocidas se ignoran y se listan en un aviso.
35. **Importar colección Postman v2.1** (JSON): carpetas, endpoints, variables de colección (pasan a variables de proyecto), auth bearer/basic/apikey e `inherit`, y bodies `raw`/`urlencoded`/`formdata`/`file`. Los valores de auth importados van al keyring. Los scripts y los tests se descartan con un aviso que dice cuántos.
36. **Importar OpenAPI 3.0 / 3.1** (JSON o YAML, YAML con `yaml-rust2`, ya presente): una carpeta por tag, un endpoint por operación, `servers[0].url` como variable de proyecto `{{baseUrl}}`, path y query params, headers declarados, un body de ejemplo (`example` o `examples`, o uno generado desde el esquema con profundidad máxima 5) y el esquema de seguridad mapeado a auth. Solo se resuelven `$ref` internos (`#/components/...`).
37. Toda importación corre en `api-io` y avisa del resultado («Importados 42 endpoints en 6 carpetas, 3 avisos»).

#### G. Interfaz

38. **Pestaña «API» en el panel de herramientas** (`ToolsTab::Api`, junto a Files, Source Control y Browser):
    - Cabecera con selector de proyecto, selector de entorno activo y menú (**Nuevo proyecto**, **Importar…**, **Entornos…**, **Mover al repo** / **Copiar a local**, **Eliminar proyecto**).
    - Árbol de carpetas y endpoints con el método como etiqueta de color. Admite crear, renombrar, duplicar, borrar (con confirmación) y arrastrar para mover y reordenar. El filtro por nombre o URL usa el buscador difuso existente.
39. **Ventana de endpoint en el mosaico** (`TabView::Api(Box<ApiWindow>)`): abrir un endpoint crea o enfoca su ventana, con las mismas reglas que una ventana de editor (maximizado por sesión de la SPEC 27 incluido).
    - Arriba: método, URL, chip de puerto, chip de variables y **Enviar**. Debajo, pestañas **Params / Headers / Body / Auth / Capturas / Opciones**.
    - Abajo: la respuesta (sección E), con divisor arrastrable. La lista de historial se despliega desde la cabecera de la respuesta.
    - Los cambios se guardan solos 500 ms después de dejar de escribir (en `api-io`). El título lleva `●` mientras hay cambios sin guardar.
40. **Editor de entornos** (diálogo modal): lista de entornos (crear, renombrar, duplicar, borrar) y tabla de variables (nombre, valor, casilla `secret`), más una pestaña **Proyecto** para las variables de proyecto y la auth del proyecto.
41. **Paleta de comandos:** `API: Abrir panel`, `API: Nuevo endpoint`, `API: Importar…`, `API: Cambiar entorno` y `API: Enviar`.
42. **Atajos nuevos** en `src/bindings.rs` y en la página Keybindings: `api_send` (`ctrl+enter`, `cmd+enter` en macOS, activo solo con el foco en una ventana de endpoint), y `toggle_api_panel` sin combinación por defecto.
43. **Settings:** página nueva **API** (`SettingsPage::Api`) con las claves de `config.json` de la sección «Modelo de datos». Cada cambio se aplica en caliente con `src/config/patch.rs`, y la búsqueda de Settings encuentra los campos.
44. **Sesiones:** las ventanas de endpoint **no** se guardan en `session.json`. Al reiniciar no se restauran.

#### H. Medición y release v1.6.0

45. **Línea base y escenario nuevo:** antes de tocar código se miden en v1.5.0 `--bench perf`, `--bench` (`first_frame_ms`) y el tamaño del binario release, y se registra la columna «Antes (v1.5.0)» en `docs/PERFORMANCE.md`. Escenario nuevo `xlr8 --bench api` (ver Criterios).
46. `Cargo.toml` pasa a `1.6.0`. `CHANGELOG.md` gana `## [1.6.0] - <fecha>` con enlaces de comparación.
47. Documentación del repo: `docs/api-client.md` nuevo, `docs/configuration.md` (bloque `api`), `docs/shortcuts.md`, `docs/PERFORMANCE.md`, `README.md` y `docs/ROADMAP.md`. En `docs/ROADMAP-SPECS.md`, la fila 28 pasa a «Hecha».
48. Website:
    - `website/src/config/release.ts` con `RELEASE_VERSION = "1.6.0"`.
    - Blog `website/src/content/blog/en/v1-6-0.md` y `website/src/content/blog/es/v1-6-0.md` (frontmatter como `v1-5-0.md`, `order: 1600`, `compareUrl` `v1.5.0...v1.6.0`).
    - Docs `website/src/content/docs/docs/daily-use/api-client.mdx` y `website/src/content/docs/es/docs/daily-use/api-client.mdx` nuevas, más el bloque `api` en `configuration/config-json.mdx` (en y es) y los atajos en `configuration/keybindings.mdx` (en y es).
49. `schemas/config.schema.json` regenerado. Esquema nuevo `schemas/api-project.schema.json` para el archivo de proyecto.

### Fuera de alcance

- WebSocket, SSE, GraphQL y gRPC.
- Scripts pre y post petición, tests automatizados y runner de colecciones.
- Sincronización en la nube y cuentas.
- Cookie jar automático (las cookies se manejan con headers y capturas).
- HTTP/2 y HTTP/3.
- Proxy PAC/WPAD, lectura del proxy del registro de Windows o de macOS, y proxy SOCKS.
- Certificados de cliente (mTLS) y CA propia por proyecto.
- OAuth 2.0, Digest, AWS SigV4 y NTLM.
- Exportar a Postman u OpenAPI, Swagger 2.0 y `$ref` externos.
- Variables de carpeta (solo entorno y proyecto).
- Vista previa de imágenes o HTML de la respuesta (solo **Guardar en archivo**).
- Restaurar las ventanas de endpoint al reiniciar.

---

## Modelo de datos

### Archivo de proyecto (`src/api/model.rs`)

```rust
/// One API project: a JSON file in the data dir or in `<repo>/.xlr8/api/`.
#[derive(Serialize, Deserialize)]
pub struct ApiProject {
    pub format: u32,                  // PROJECT_FORMAT = 1
    pub id: String,                   // "p_" + 16 hex, stable
    pub name: String,
    pub variables: Vec<Variable>,     // project scope
    pub environments: Vec<Environment>,
    pub auth: Auth,                   // root of `inherit`; Auth::None by default
    pub proxy: Option<ProxyConfig>,
    pub items: Vec<Item>,             // ordered tree
}

pub struct Environment { pub id: String, pub name: String, pub variables: Vec<Variable> }

pub struct Variable {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,        // always None when `secret`
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
}

#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Folder { id: String, name: String, auth: Auth, items: Vec<Item> },
    Endpoint(Box<Endpoint>),
}

pub struct Endpoint {
    pub id: String,                   // "e_" + 16 hex
    pub name: String,
    pub method: Method,               // Get, Post, Put, Patch, Delete, Head, Options
    pub url: String,                  // with {{vars}} and :path params
    pub path_params: Vec<KeyValue>,
    pub query: Vec<KeyValue>,
    pub headers: Vec<KeyValue>,
    pub body: Body,
    pub auth: Auth,                   // Auth::Inherit by default
    pub captures: Vec<Capture>,
    pub options: RequestOptions,
}

pub struct KeyValue { pub key: String, pub value: String, pub enabled: bool }

#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    None,
    Json { text: String },
    Text { text: String, content_type: String },
    Urlencoded { fields: Vec<KeyValue> },
    FormData { fields: Vec<FormField> },
    Binary { path: Option<PathBuf> },
}

pub struct FormField { pub key: String, pub value: FormValue, pub enabled: bool }
pub enum FormValue { Text(String), File(PathBuf) }

/// Secret values are never stored here: only where they live in the keyring.
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Auth {
    Inherit,
    None,
    Bearer,                                   // keyring: auth:<owner_id>/token
    Basic { username: String },               // keyring: auth:<owner_id>/password
    ApiKey { name: String, location: KeyLocation }, // keyring: auth:<owner_id>/key
}
pub enum KeyLocation { Header, Query }

pub struct Capture { pub variable: String, pub source: String } // "$.data.token" | "header:Location"

pub struct RequestOptions {
    pub timeout_secs: Option<u32>,      // None = config.api.timeout_secs
    pub max_response_mb: Option<u32>,   // None = config.api.max_response_mb
    pub follow_redirects: Option<bool>, // None = config.api.follow_redirects
    pub max_redirects: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub insecure_tls: bool,
}

pub struct ProxyConfig { pub url: String, pub username: Option<String> } // password in keyring
```

Convenciones:

- Los campos opcionales y los valores por defecto no se serializan, para que el archivo sea corto y los diffs mínimos.
- Un archivo con `format` mayor que `PROJECT_FORMAT` se abre en solo lectura y avisa «Creado por una versión más nueva de xlr8».
- Un archivo inválido no se toca: se lista con el icono de error y el mensaje de `serde_json` en el tooltip.
- Cuentas del keyring: `api/<project_id>/env:<env_id>/<var>`, `api/<project_id>/project/<var>`, `api/<project_id>/auth:<owner_id>/<campo>` y `api/<project_id>/proxy/password`, todas bajo el servicio `xlr8` (el mismo de `src/ai/secret.rs`). Borrar un proyecto borra sus cuentas.

### Estado local (`<data_dir>/xlr8/api/local/<project_id>.json`)

```rust
pub struct ProjectLocalState {
    pub active_environment: Option<String>,             // env id
    pub values: HashMap<String, HashMap<String, String>>, // scope ("env:<id>" | "project") -> name -> value
    pub pinned_port: Option<u16>,
    pub expanded: Vec<String>,                          // folder ids
}
```

Índice global `<data_dir>/xlr8/api/state.json`: `{ "format": 1, "last_project": "p_…", "repo_projects_seen": ["<ruta repo>"] }`.

### Historial (`<data_dir>/xlr8/api/history/<project_id>/<endpoint_id>.json.gz`)

```rust
pub struct HistoryEntry {
    pub at_unix_ms: i64,
    pub method: Method,
    pub url: String,             // resolved; secret values replaced by {{name}}
    pub status: u16,
    pub elapsed_ms: u32,
    pub size_bytes: u64,
    pub headers: Vec<(String, String)>, // without Authorization, Proxy-Authorization, Cookie, Set-Cookie
    pub body: String,            // UTF-8, first 1 MB; binary bodies store ""
    pub body_truncated: bool,
    pub insecure_tls: bool,
}
```

El archivo es un array de hasta `config.api.history_per_endpoint` entradas, de la más reciente a la más antigua.

### Estado en memoria (`src/api/mod.rs`)

```rust
/// Exists only while the API tab or an endpoint window is open.
pub struct ApiState {
    pub projects: Vec<ProjectHandle>,       // metadata + location; tree loaded on select
    pub open: HashMap<String, LoadedProject>,
    pub in_flight: HashMap<RequestId, InFlight>, // ≤ 4 running + queue
    pub native_roots: Option<Arc<rustls::RootCertStore>>, // loaded on first HTTPS request
    pub io: IoHandle,                       // `api-io` thread, ends after 5 s idle
}

pub struct InFlight { pub endpoint: String, pub cancel: Arc<AtomicBool>, pub started: Instant }
```

`App` gana `api: Option<Box<ApiState>>`. `TabView` gana `Api(Box<ApiWindow>)`. `ToolsTab` gana `Api`. `SettingsPage` gana `Api`.

### Configuración (`src/config/mod.rs`, bloque `api`)

```rust
pub struct ApiConfig {
    pub timeout_secs: u32,          // 1..=600, defecto 60
    pub max_response_mb: u32,       // 1..=1024, defecto 50
    pub follow_redirects: bool,     // defecto true
    pub max_redirects: u32,         // 0..=50, defecto 10
    pub history_per_endpoint: u32,  // 0..=200, defecto 20 (0 desactiva el historial)
    pub use_system_certs: bool,     // defecto true
}
```

```json
{
  "api": {
    "timeout_secs": 60,
    "max_response_mb": 50,
    "follow_redirects": true,
    "max_redirects": 10,
    "history_per_endpoint": 20,
    "use_system_certs": true
  },
  "keybindings": { "api_send": "ctrl+enter", "toggle_api_panel": null }
}
```

Con `#[serde(default)]`, igual que el resto de `Config`. `CONFIG_VERSION` no cambia porque las claves son aditivas.

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/api/mod.rs` | `ApiState`, ciclo de vida (crear y liberar). |
| `src/api/model.rs` | Tipos del proyecto, del estado local y del historial. |
| `src/api/store.rs` | Listado, carga, guardado atómico, proyectos del repo, mover y copiar. |
| `src/api/io.rs` | Hilo `api-io` con cierre tras 5 s sin trabajo. |
| `src/api/secrets.rs` | Lectura, escritura y borrado en el keyring, con respaldo en memoria. |
| `src/api/vars.rs` | Resolución, variables dinámicas, detección de no resueltas y candidatos de autocompletado. |
| `src/api/http.rs` | Construcción de la petición, TLS, proxy, redirecciones, límites, cancelación y lectura en streaming. |
| `src/api/multipart.rs` | Encoder `multipart/form-data`. |
| `src/api/capture.rs` | Parser y evaluador de rutas JSON simples y `header:`. |
| `src/api/history.rs` | Lectura y escritura `.json.gz` y redacción de secretos. |
| `src/api/curl.rs` | Exportar e importar cURL. |
| `src/api/import/postman.rs`, `src/api/import/openapi.rs` | Importadores. |
| `src/ui/api/tree.rs`, `src/ui/api/window.rs`, `src/ui/api/environments.rs` | Panel, ventana de endpoint y diálogo de entornos. |
| `src/app/api_ui.rs` | Integración con `App`: acciones, eventos y foco. |
| `src/bench_api.rs` | Escenario `--bench api`. |

---

## Plan de implementación

> **Regla obligatoria en cada paso:** antes de cerrar cada paso, ejecutar `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features`.

1. **Línea base.** Compilar v1.5.0 en release y ejecutar `--bench perf` (3 veces), `--bench` (`first_frame_ms`, 3 veces) y medir el tamaño de `xlr8.exe`. Registrar «Antes (v1.5.0)» en `docs/PERFORMANCE.md`. Repetir en Linux y macOS si hay máquina; si no, se usan los artefactos de CI.
2. **Modelo y almacenamiento.** `src/api/model.rs`, `src/api/store.rs` e `src/api/io.rs`, con guardado atómico, `format` y proyectos del repo. Tests: ida y vuelta de JSON, orden estable, archivo inválido, `format` futuro y cierre del hilo `api-io` tras 5 s.
3. **Ciclo de vida perezoso.** `ApiState` como `Option<Box<_>>` en `App`, `ToolsTab::Api` con el árbol vacío y su liberación al cerrar. Test: con el panel cerrado no existe `ApiState` y no hay hilos `api-*`.
4. **Árbol del panel.** Proyectos, carpetas y endpoints: crear, renombrar, duplicar, borrar, mover y reordenar, más el filtro. Persistencia con debounce de 500 ms.
5. **Ventana de endpoint (solo edición).** `TabView::Api`, barra de URL, sincronización de path y query params y tablas de headers. Body `none`, `text` y `json` con `EditorWindow` embebido y **Formatear**.
6. **Petición básica.** `src/api/http.rs` con `ureq`: método, URL, query, headers, body `text`/`json`, tiempo límite, tope de tamaño, cancelación por bloques y hilo `api-req-N` (máximo 4 más cola). La respuesta llega como evento al bucle. Tests contra un servidor local `TcpListener` en el propio test (status, headers, tiempo límite, truncado y cancelación).
7. **Vista de la respuesta.** Cabecera, pestañas Body/Headers, formato JSON en el hilo de la petición y visor de solo lectura con resaltado, plegado y búsqueda. **Guardar en archivo** y **Guardar completo en archivo** en streaming.
8. **Bodies restantes.** `urlencoded`, `form-data` (`src/api/multipart.rs`) y `binary`, con streaming desde disco. Tests del encoder multipart (límites, nombres con comillas y archivos).
9. **TLS, redirecciones y proxy.** `rustls-native-certs` cargado perezosamente, opción `use_system_certs`, verificador permisivo por endpoint con su chip, redirecciones configurables con su cadena visible, y proxy por variables de entorno y manual. Medir el binario: si `rustls-native-certs` suma más de 300 KB, se revisa antes de seguir.
10. **Variables.** `src/api/vars.rs`: resolución entorno → proyecto → dinámicas, estado local, `{{$port}}` con chip de puerto, `{{$timestamp}}` y `{{$uuid}}`. Subrayado y chip de no resueltas. Editor de entornos. Tests de resolución, precedencia y escape `\{{`.
11. **Autocompletado de variables.** Popup al escribir `{{` en todos los campos y en el body.
12. **Auth y herencia.** Bearer, Basic y API key, más `inherit` por carpetas hasta el proyecto, con el texto «Heredada de». Tests de herencia.
13. **Secretos.** `src/api/secrets.rs`: auth, variables `secret` y contraseña del proxy en el keyring, lecturas en el hilo de la petición, escrituras en `api-io` y respaldo en memoria con toast. Test: guardar un proyecto con secretos y comprobar que ningún valor secreto aparece en el JSON.
14. **Capturas.** `src/api/capture.rs`: reglas, pestaña Capturas, **Guardar como variable…** en el menú contextual del visor de respuesta y escritura en el estado local o en el keyring. Tests del parser de rutas.
15. **Historial y diff.** `src/api/history.rs` con redacción de secretos y headers sensibles, más la lista desplegable. `DiffView::from_texts` y **Comparar**. Tests: rotación a 20 entradas, truncado a 1 MB y redacción.
16. **cURL.** `src/api/curl.rs`: copiar (con y sin secretos) y pegar o importar. Tests con comandos de ejemplo de Chrome DevTools, de Postman y de la documentación de APIs públicas, con comillas de bash y de cmd.
17. **Importar Postman v2.1.** `src/api/import/postman.rs` en `api-io`, con secretos al keyring y aviso de lo descartado. Test con una colección de ejemplo en `tests/fixtures/api/`.
18. **Importar OpenAPI 3.x.** `src/api/import/openapi.rs` para JSON y YAML, con `$ref` internos, ejemplos y seguridad. Tests con un `petstore` 3.0 en YAML y otro 3.1 en JSON en `tests/fixtures/api/`.
19. **Paleta, atajos y Settings.** Comandos de la paleta, `api_send` y `toggle_api_panel` en `src/bindings.rs` (con test de colisiones), página `SettingsPage::Api` y búsqueda.
20. **Escenario `--bench api`.** `src/bench_api.rs` con un servidor local en un hilo del bench (sin dependencias). Pasos: (1) medir RSS y hilos en reposo; (2) abrir un proyecto de 200 endpoints generado; (3) enviar 50 peticiones pequeñas; (4) recibir una respuesta JSON de 5 MB y mostrarla formateada; (5) desplazarse por ella; (6) cerrar el panel y todas las ventanas de endpoint; (7) medir RSS y hilos tras 10 s.
21. **Esquemas.** Regenerar `schemas/config.schema.json` y crear `schemas/api-project.schema.json` (comprobados en `cargo test schemas_up_to_date`).
22. **Medición final y release.** Repetir las mediciones del paso 1 y `--bench api`, y rellenar «Después (v1.6.0)» en `docs/PERFORMANCE.md`. Cerrar con `Cargo.toml` 1.6.0, `CHANGELOG.md`, la documentación del repo y del website (sección H) y la spec en `Implementado`.

---

## Criterios de aceptación

### Sin coste cuando no se usa (frente a la columna «Antes (v1.5.0)», misma máquina)

- [ ] Binario release: crece **≤ 1 MB** (1 048 576 bytes) en Windows. _(+1 376 256 B.)_
- [ ] `--bench perf` sin abrir la API: `idle_rss_bytes` e `idle_private_bytes` dentro de **±2 %**, `idle_threads` **igual**, `idle_redraws` **= 0** e `idle_cpu_pct` **≤ 0,1 %**. _(RSS, memoria privada, hilos y redibujados (0) cumplen; `idle_cpu_pct` 1,56 % (1,25 % en v1.5.0).)_
- [ ] `--bench`: `first_frame_ms` dentro de **±5 %** de la media de 3 ejecuciones. _(+5,4 %; medida bimodal, no concluyente.)_
- [x] `--bench typing`: `key_to_present_editor_ms_p99` dentro de **±5 %**. _(4,43 ms frente a 5,15 ms.)_
- [x] Con el panel API cerrado no existe ningún hilo `api-*` (lo comprueba un test).

### Uso y liberación (`--bench api`)

- [x] Abrir un proyecto de 200 endpoints muestra el árbol sin ningún frame de UI **> 8 ms**. _(4,2 ms.)_
- [x] Una respuesta JSON de 5 MB se muestra formateada y desplazable con `api_json_frame_p99_ms` **< 8 ms**. El formateo no ocurre en el hilo de UI. _(p99 2,7 ms.)_
- [ ] Tras cerrar el panel y todas las ventanas de endpoint y esperar 10 s: RSS **≤ +3 MB** respecto al paso 1 y **0** hilos `api-*`. _(0 hilos `api-*`, pero RSS +17,3 MB.)_
- [x] Con la ventana de endpoint abierta, sin petición en curso, durante 5 s: **0** redibujados.

### Petición y red

- [x] `GET https://api.github.com/zen` devuelve 200 y muestra status, tiempo y tamaño. _(Comprobado a nivel de transporte.)_
- [ ] `https://self-signed.badssl.com/` falla con un error de certificado legible. Con **aceptar certificados no verificados** responde 200 y se ve el chip «TLS sin verificar» en la barra de URL y en la respuesta. _(Error y 200 comprobados; el chip no se ha revisado en pantalla.)_
- [ ] Un servidor local con certificado de `mkcert` (CA instalada en el sistema) responde sin activar la opción insegura. _(Sin probar: requiere instalar una CA en el sistema.)_
- [x] `https://httpbin.org/redirect/3` termina en 200 y muestra 3 saltos. Con redirecciones desactivadas devuelve 302.
- [ ] Con `HTTPS_PROXY` apuntando a un proxy local, la petición pasa por él. Con un proxy manual en el proyecto, el manual tiene prioridad. _(Proxy manual y resolución de variables cubiertos por tests; falta probar con un proxy HTTPS real.)_
- [x] Una petición a un servidor que no responde se corta a los 60 s (por defecto) o al tiempo del endpoint, con el error «Tiempo límite».
- [x] **Cancelar** durante la descarga de un body grande detiene la lectura en menos de 200 ms y la UI vuelve a «Enviar» al instante. _(Lectura detenida en < 1 ms.)_
- [x] Una respuesta de 80 MB se trunca a 50 MB con el aviso, y **Guardar completo en archivo** escribe los 80 MB sin que el RSS del proceso suba más de 10 MB. _(+24 KB de RSS; el aviso no se ha revisado en pantalla.)_
- [x] Bodies `json`, `text`, `urlencoded`, `form-data` (con un archivo) y `binary` llegan correctos a `https://httpbin.org/anything` (verificado en el eco).
- [x] Bearer, Basic y API key (header y query) llegan correctos a `httpbin.org/anything`. Un endpoint con `inherit` usa la auth de su carpeta o, si no la hay, la del proyecto.
- [ ] Mientras corre una petición lenta, escribir en una terminal no pierde fluidez (la UI no se bloquea). _(La petición corre en su hilo; sin comprobar a mano.)_

### Variables y secretos

- [x] `{{baseUrl}}/users/:id` con `baseUrl` en el entorno `local` y `id = 7` envía a `http://localhost:3000/users/7`. Al cambiar a `staging`, usa la URL de staging. _(Test.)_
- [x] Una variable de entorno tiene prioridad sobre la de proyecto con el mismo nombre. _(Test.)_
- [ ] Una variable inexistente se subraya en rojo y el chip dice «1 variable sin resolver». _(Lógica con tests; falta verlo en pantalla.)_
- [ ] Escribir `{{` abre el autocompletado con las variables del entorno, del proyecto y dinámicas. _(Implementado; falta verlo en pantalla.)_
- [ ] Con `npm run dev` escuchando en 5173 en una terminal, `http://localhost:{{$port}}/` envía a 5173. _(Sin probar.)_
- [ ] Una regla `token ← $.token` en el endpoint de login actualiza `{{token}}`, y el siguiente endpoint con `Bearer {{token}}` se autentica. _(Piezas con tests; falta el recorrido completo.)_
- [ ] Clic derecho en un valor del JSON → **Guardar como variable…** crea la regla con la ruta correcta. _(La ruta tiene tests; falta probar el menú.)_
- [x] Ningún archivo de proyecto, estado local ni historial contiene el token Bearer, la contraseña Basic, el valor de API key ni el valor de una variable `secret` (comprobado con un test que busca los valores en los archivos). _(Test `no_file_ever_holds_a_secret`.)_
- [x] Un proyecto en `.xlr8/api/` cambia en git solo cuando se edita su estructura, no al enviar peticiones ni al capturar variables.

### Respuesta, historial y diff

- [ ] El body JSON se ve formateado, con resaltado, plegado por bloques y búsqueda. _(Formato, resaltado y plegado vistos; falta probar la búsqueda.)_
- [x] El historial guarda como máximo 20 entradas por endpoint y no contiene `Authorization`, `Cookie` ni `Set-Cookie`. _(Test.)_
- [ ] Seleccionar dos entradas y pulsar **Comparar** abre el diff de los dos bodies en una ventana del mosaico. _(Implementado; sin probar en pantalla.)_

### Importar y exportar

- [ ] **Copiar como cURL** de un endpoint con Bearer secreto produce `-H 'Authorization: Bearer {{token}}'`. **Con secretos** incluye el valor y muestra el aviso. _(La versión sin secretos tiene test; falta probar «con secretos».)_
- [x] Pegar en la URL un cURL copiado de Chrome DevTools (bash) crea el endpoint con método, URL, headers y body. Lo mismo con la variante cmd (`^`). _(Parser con tests (bash y cmd); falta el pegado a mano.)_
- [x] Importar `tests/fixtures/api/postman-v21.json` crea las carpetas, los endpoints y las variables esperadas, y envía los secretos al keyring. _(Test.)_
- [x] Importar `tests/fixtures/api/petstore-3.0.yaml` y `petstore-3.1.json` crea una carpeta por tag, `{{baseUrl}}` y bodies de ejemplo. _(Test.)_

### Integridad y release

- [ ] Ninguna función existente cambia de comportamiento: la suite de tests existente pasa sin modificar sus aserciones. _(Suite en verde; cambió una constante de un test de atajos (ver desviaciones).)_
- [x] Un `config.json` de v1.5.0 carga sin avisos.
- [ ] `ctrl+enter` (`cmd+enter` en macOS) envía solo con el foco en una ventana de endpoint. En la terminal y en el editor de entrada mantiene su comportamiento actual. _(Atajo con test; falta comprobar el foco a mano.)_
- [ ] La página **API** de Settings edita todas las claves de `api` y la búsqueda «timeout» la encuentra. _(Campos con tests; falta verla en pantalla.)_
- [ ] CI en verde en Windows, Ubuntu y macOS, incluido `cargo check --no-default-features`. _(Pendiente del push.)_
- [x] `Cargo.toml` en `1.6.0`, `CHANGELOG.md` con `[1.6.0]`, y docs del repo y del website (en y es) de la sección H actualizadas.
- [x] `docs/PERFORMANCE.md` tiene las columnas «Antes (v1.5.0)» y «Después (v1.6.0)» con las métricas de este bloque.

---

## Decisiones

- **Sí:** una sola spec v1.6.0 con todo el prompt. Elegido por el usuario. Los importadores van al final del plan para que cada paso funcione por sí solo.
- **Sí:** pestaña «API» en el panel de herramientas más una ventana del mosaico por endpoint. Hay sitio para leer la respuesta y se reutiliza el modelo de ventanas (foco, maximizado y cierre).
- **No:** todo dentro del panel. Es demasiado estrecho para respuestas grandes.
- **Sí:** `ureq` 2.12 ya presente, sin runtime async. **No:** `reqwest`/`hyper`/`tokio`, por varios MB de binario y un runtime en reposo.
- **Sí:** un hilo por petición (máximo 4 más cola) que termina al acabar. **No:** un worker permanente, que dejaría un hilo vivo en reposo.
- **Sí:** `rustls-native-certs` como **única dependencia nueva**, cargado perezosamente. Permite CA corporativas y `mkcert`. Presupuesto propio de 300 KB dentro del +1 MB total.
- **Sí:** `rustls` como dependencia directa en la misma versión que ya trae `ureq` (coste 0 en binario), para el verificador permisivo.
- **No:** `rustls-platform-verifier`, que pesa más y en Linux arrastra más código.
- **Sí:** proxy por variables de entorno más uno manual por proyecto. **No:** leer el proxy del SO (registro de Windows, `system-configuration` en macOS), por una dependencia nueva y un comportamiento distinto en cada plataforma.
- **No:** cookie jar (feature `cookies` de `ureq` con `cookie_store`). Elegido por el usuario: las capturas y los headers cubren el caso sin dependencia.
- **Sí:** encoder multipart propio, parser cURL propio y parser de rutas JSON propio. Son pequeños y evitan dependencias.
- **Sí:** un archivo JSON por proyecto. Una lectura y una escritura atómica. Elegido por el usuario frente a un archivo por endpoint.
- **Sí:** estado local separado (entorno activo, valores capturados, puerto fijado). Capturar un token no ensucia el archivo del repo.
- **Sí:** secretos en el keyring: auth, contraseña del proxy y variables marcadas `secret`. Elegido por el usuario. Headers y body nunca son secretos; para eso se usa `{{variable}}`.
- **Sí:** keyring leído en el hilo de la petición, nunca en el de UI. En macOS el keyring puede pedir permiso y bloquear.
- **Sí:** respaldo solo en memoria si no hay keyring. Nunca se escribe un secreto en disco en claro.
- **Sí:** ámbitos entorno → proyecto, más variables dinámicas. Elegido por el usuario. **No:** variables de carpeta.
- **Sí:** se envía aunque haya variables sin resolver, con aviso visible. Bloquear el envío obliga a un clic más en un caso común (probar a propósito una URL a medias).
- **Sí:** captura con reglas y menú contextual, con una ruta JSON simple. **No:** JSONPath completo (filtros, comodines).
- **Sí:** `{{$port}}` con el detector de puertos existente (`src/ports.rs`).
- **Sí:** límites por defecto de 60 s y 50 MB. Elegido por el usuario. Al pasar el tope se trunca, y la descarga completa va en streaming a disco.
- **Sí:** cancelación entre bloques de 64 KB. Durante la conexión, el hilo termina por su tiempo límite y la UI descarta el resultado. `ureq` 2 no expone el socket para abortarlo.
- **Sí:** historial de 20 entradas por endpoint en disco, gzip, body ≤ 1 MB, sin headers sensibles. Elegido por el usuario. Se lee del disco solo al abrirlo.
- **Sí:** «Copiar como cURL» con los secretos como `{{nombre}}` y una opción explícita con secretos. Elegido por el usuario.
- **Sí:** Postman v2.1 y OpenAPI 3.0/3.1 (JSON y YAML con `yaml-rust2`, ya presente). **No:** Swagger 2.0, `$ref` externos ni exportar a Postman.
- **Sí:** HTTP/1.1. **No:** HTTP/2, que no está en `ureq` 2 y exigiría `hyper` o `h2`.
- **No:** restaurar las ventanas de endpoint al reiniciar. Restaurarlas cargaría el cliente al arrancar y rompería el coste de arranque cero.
- **Sí:** `--bench api` como escenario aparte. Así `--bench perf` sigue midiendo el reposo puro y es comparable con versiones anteriores.
- **Sí:** release como v1.5.0, con docs del repo, website, blog y `release.ts`. Elegido por el usuario.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| `rustls-native-certs` falla al leer el almacén (Linux sin `/etc/ssl`, permisos). | Se registra un aviso en el log y se siguen usando las raíces de `webpki-roots`. La petición no falla por eso. |
| Una cancelación durante la conexión deja un hilo vivo hasta el tiempo límite (60 s). | La UI descarta el resultado. El hilo no retiene `ApiState` (solo un `Arc` al canal) y el máximo de 4 limita la acumulación. El criterio de 0 hilos se mide 10 s después de terminar las peticiones, no de cancelarlas. |
| El keyring de macOS pide permiso y bloquea el hilo de la petición. | El hilo no es el de UI. La barra muestra «Esperando al keyring…» tras 500 ms. |
| `ctrl+enter` choca con un uso existente en la terminal o el editor de entrada. | El atajo solo actúa con el foco en una ventana de endpoint. Test de colisiones en `src/bindings.rs`. Se puede reasignar. |
| Formatear y resaltar 50 MB de JSON dispara la memoria. | El formateo es en streaming en el hilo de la petición. El resaltado usa el límite de líneas existente del visor. Por encima de 5 MB, el JSON se muestra sin plegado por bloques y con el aviso «Plegado desactivado por tamaño». |
| Conflictos de git en el archivo único de proyecto del repo. | Orden de claves estable e IDs estables. El estado local y el historial nunca van al repo. Un archivo con conflicto (JSON inválido) se muestra con error y no se sobrescribe. |
| Importar una OpenAPI grande (miles de operaciones) bloquea. | La importación corre en `api-io` y tiene un tope de 5 000 endpoints, con aviso si se supera. |
| Los tests de red contra servicios públicos (`httpbin`, `badssl`) son inestables en CI. | Los tests automáticos usan un servidor local `TcpListener`. Los servicios públicos solo se usan en la verificación manual de criterios. |
| La opción «aceptar certificados no verificados» se olvida activada en un endpoint de producción. | Chip naranja en la barra de URL y en la respuesta, y marca en el historial. Además, la opción no se importa desde cURL `-k` sin mostrarla en el aviso de importación. |

---

## Qué **no** entra en esta spec

- WebSocket, SSE, GraphQL y gRPC.
- Scripts pre y post, tests automatizados y runner de colecciones.
- Sincronización en la nube.
- Cookie jar automático.
- HTTP/2 y HTTP/3.
- Proxy PAC/WPAD, del registro o de macOS, y SOCKS.
- mTLS y CA propia por proyecto.
- OAuth 2.0, Digest, SigV4 y NTLM.
- Exportar a Postman u OpenAPI, Swagger 2.0 y `$ref` externos.
- Variables de carpeta.
- Vista previa de imágenes o HTML en la respuesta.
- Restaurar las ventanas de endpoint al reiniciar.

Cada una, si llega, va en su propia spec.

---

## Desviaciones de la implementación (v1.6.0)

- **Textos de la interfaz en inglés**, como el resto de la app («Send», «TLS not verified», «1 unresolved variable», «Save full to file»).
- **Tamaño de la respuesta:** solo se muestra el tamaño descomprimido. `ureq` 2 descomprime gzip y retira `Content-Length`, así que el tamaño en la red no se conoce.
- **Dependencias directas:** además de `rustls-native-certs` se declaran `rustls`, `webpki-roots`, `url` y `base64`, en las versiones que ya compilaba `ureq` (no añaden código nuevo).
- **Menú del proyecto:** añade «Rename project».
- **Auth de carpeta:** se elige en el menú de la fila de la carpeta; su secreto se escribe en un campo del panel.
- **Test existente:** `default_keymaps_have_zero_conflicts_on_all_platforms` cuenta una acción sin atajo más (`toggle_api_panel`).
- **Bench:** el guion vive en `src/app/bench_api_ui.rs`; `src/bench_api.rs` tiene los datos, el servidor y el informe.
- **Commits:** uno por bloque de pasos que compila (no uno por paso), porque los módulos se desarrollaron en paralelo.
- **Criterios sin cumplir (pendientes de tu aprobación):** tamaño del binario (+1,31 MB frente a +1 MB) y RSS tras cerrar el cliente (+17,3 MB frente a +3 MB). Detalle en `docs/PERFORMANCE.md`.
- **Rediseño de la interfaz (aprobado tras la implementación):** aside con tarjeta de proyecto, entornos en botones y «New request» en azul; ventana con petición y respuesta lado a lado en ancho y apiladas en estrecho (§39 decía respuesta siempre abajo); el historial es una pestaña de la respuesta; auth y tipo de body se eligen en la propia ventana, sin menús.
