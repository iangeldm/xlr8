---
id: 42
title: "Extensiones"
status: in-progress
type: feature
size: large
currentVersion: 1.15.3
targetVersion: 1.16.0
dependsOn: []
newDependencies: []
branch: null
createdAt: 2026-12-25
approvedAt: 2026-12-25
implementedAt: null
---

# Spec 42: Extensiones

> Una vista para activar y desactivar nueve funciones opcionales de xlr8, de modo que una desactivada no se vea ni consuma nada.

## Por qué

xlr8 incluye cliente de APIs, SQL, navegador, Remote, SSH y ayudas de código. Quien solo quiere una terminal ve todo eso en menús, paleta y Settings, y paga los hilos, procesos y memoria de lo que llega a usar. Hoy algunos no se liberan nunca: `ai-worker` y `port-probe` siguen vivos hasta cerrar el programa.

El ahorro real está en lo que se usa. En reposo, casi todo se crea ya bajo demanda, así que desactivar algo que nunca se abre apenas cambia los ~250 MB de base. Bajar esa base es la SPEC 43.

## Alcance

**Dentro**

- Nueve extensiones incluidas en el binario, con un interruptor cada una (ver «Las nueve extensiones»).
- Vista **Extensions**: buscador, lista, detalle, estado, consumo en vivo e interruptor. Se abre con un icono de la barra superior, el menú `xlr8` y la paleta.
- Activar y desactivar sin reiniciar, en todas.
- Desactivada: sin rastro en el sidebar, los menús, la paleta, los atajos ni Settings, y sin hilos, procesos, temporizadores, estado ni recursos de GPU propios.
- Aviso previo si hay trabajo abierto, y cierre ordenado. Datos y configuración se conservan.
- Las ventanas de consulta SQL se guardan y vuelven al reactivar SQL.
- Instalación nueva: las nueve desactivadas. Actualización: sigue activo lo que se usaba.
- La página Settings › Extensions desaparece. Sus instaladores de servidores y de Biome pasan al detalle de Language Servers y de Linters & Formatters.
- Botón **Turn on** en tres sitios: al abrir una base de datos SQLite, al abrir código sin Language Servers y en una pestaña SSH restaurada. Una línea en la bienvenida.
- Detección de puertos solo mientras Browser o API Client estén activas.
- `--bench extensions` y `scripts/bench-extensions.ps1`, con los resultados en `docs/PERFORMANCE.md`.

**Fuera**

- Descargar extensiones, tienda y código de terceros.
- Reducir el tamaño del binario.
- Bajar la memoria base y cambiar de asignador: SPEC 43.
- Hacer opcionales Markdown, imágenes, PDF, búsqueda en el proyecto, Stats, historial o notificaciones. Son parte del núcleo.
- Perfiles de extensiones por proyecto o por ventana.
- Activar extensiones desde el teléfono con Remote.

## Las nueve extensiones

Siempre activos: terminal, Files (con editor y visores), Changes con control de versiones, y Project.

| Id en `config.json` | Nombre | Qué deja de existir al desactivarla | Ahorro conocido |
| --- | --- | --- | --- |
| `api` | API Client | Pestaña API, ventanas de petición, hilos `api-io` y `api-req-N` | Por medir en el paso 15 |
| `sql` | SQL Client | Pestaña SQL, ventanas de consulta, conexiones, hilos `sql-*`, resultados en memoria | +8,0 MB tras cerrar (SPEC 37), más los resultados abiertos |
| `browser` | Browser | Pestaña Browser, WebView y sus procesos, Live Preview | Procesos del WebView, por medir |
| `remote` | Remote | Servidor, hilos `remote-*`, página de Settings, punto de estado | +4,2 MB tras cerrar (SPEC 29) |
| `ssh` | SSH | Perfiles y hosts SSH, procesos `ssh`, redirecciones, lectura de `~/.ssh/config` | +9,5 MB tras cerrar (SPEC 36) |
| `language_servers` | Language Servers | `lsp-manager`, `lsp-r-*`, `lsp-w-*` y los procesos de los servidores | Procesos de los servidores, por medir |
| `linters` | Linters & Formatters | Procesos de linters y formateadores, hilo `lint-fmt` y los de `RunCli` | Procesos lanzados, por medir |
| `ai_commit` | AI Commit Messages | Botón de IA en Changes, `ai-worker`, consultas al llavero | 1 hilo |
| `utilities` | Text Utilities | Entradas «Utility» de la paleta | Ninguno medible: son funciones puras. Solo despeja la paleta |

Dependencias. Ninguna es obligatoria: activar o desactivar una nunca cambia otra.

| Relación | Si falta la otra |
| --- | --- |
| SSH, Project, enlaces de Markdown y URL locales de la terminal → Browser | Abren el navegador del sistema |
| Vista previa de HTML (Live Preview) → Browser | Se oculta: es parte de Browser |
| Detección de puertos → Browser o API Client | Con las dos desactivadas no se escanea la salida ni existe `port-probe`. Project sigue mostrando los puertos de los procesos de cada terminal; pierde los de procesos ajenos (Docker, WSL) |
| Redirecciones SSH → comprobación de puertos | SSH usa `port-probe` por su cuenta mientras tenga una comprobación pendiente |
| Linters → Language Servers | Sin servidores, `suppress_redundant_cli_linters` no aplica y se ejecutan también `tsc` y `cargo` |
| Files «Open in SQL» → SQL Client | El archivo muestra una tarjeta con **Turn on** |

Se quedan en el núcleo aunque compartan código: validación local, plegado y variables CSS de `lint-worker`; completado por palabras y snippets; uso de IA en Stats; `src/project/ports.rs`.

## Contexto del proyecto

- **Vista a imitar:** Stats. `Prompt::Stats(StatsPanelState)`, `src/ui/stats/mod.rs`, y su tratamiento en `src/app/pointer_ui.rs`, `keys_ui.rs`, `frame_chrome_ui.rs`, `frame_panes_ui.rs` y `browser_ui.rs`.
- **Ciclo de vida a imitar:** `api_wanted`/`api_ensure`/`api_release` en `src/app/api_ui.rs` y `sql_wanted`/`sql_ensure`/`sql_release` en `src/app/sql_ui.rs`.
- **Escribir configuración:** `ConfigPatch::for_value` y `SettingsJob::Patch`, como `set_remote_enabled` en `src/app/remote_ui.rs`. Recarga en caliente: `src/config/watcher.rs` y `apply_settings` en `src/app/settings_ui.rs`.
- **Estado local:** `src/app_state.rs` (`state.json`).
- **Diálogos:** `ConfirmDialog<T>` en `src/ui/confirm_dialog.rs`.
- **Atajos:** `Action` y `Keymap` en `src/bindings.rs`. `Action::is_available()` ya excluye las acciones de SQL sin la feature.
- **Instaladores actuales:** `EXTENSIONS` en `src/lsp/extensions.rs` y `render_extensions` en `src/ui/settings/pages.rs`. Son herramientas externas, no las extensiones de esta spec.
- **Benches:** `src/bench*.rs` y `src/app/bench_*.rs`. Las ventanas de prueba van en el monitor izquierdo.
- Textos de la interfaz, código, comentarios y commits en inglés. Sin `unwrap()` en rutas que pueden fallar. Nada bloqueante en el hilo de UI.

## Solución técnica

### Catálogo y estado

`src/extensions/mod.rs` (nuevo) contiene:

```rust
pub enum ExtensionId { Api, Sql, Browser, Remote, Ssh, LanguageServers, Linters, AiCommit, Utilities }

pub struct ExtensionSpec {
    pub id: ExtensionId,
    pub key: &'static str,          // "api", "sql"…
    pub name: &'static str,
    pub summary: &'static str,      // one line, in the list
    pub description: &'static str,  // in the detail
    pub adds: &'static [&'static str],
    pub works_with: &'static [(ExtensionId, &'static str)],
    pub icon: Icon,
}

/// One bit per extension; `Copy`.
pub struct ExtensionSet(u16);

pub enum ExtensionState { Off, On, TurningOff }
```

- `ExtensionId::ALL` omite `Sql` sin la feature `sql` y `Browser` sin la feature `browser`.
- `App.extensions: ExtensionSet` es lo que está activo de verdad. Una extensión en `TurningOff` sigue en el conjunto.
- `App.extension_on(id)` es la única pregunta que hace el resto del código. Es una operación de bits: no añade coste al dibujo.
- La lectura de cada PTY no gana ninguna comprobación. Sigue usando los atómicos que ya existen.

### Dónde deja de aparecer

| Superficie | Cambio |
| --- | --- |
| Atajos | `Action::extension() -> Option<ExtensionId>`. `Keymap::from_config` recibe el `ExtensionSet` y salta las acciones desactivadas. Su combinación queda libre: la tecla llega al programa de la terminal, o a otra acción que la use. Se reconstruye al cambiar el conjunto |
| Paleta | `action_entries` en `src/app/palette_ui.rs` filtra acciones, órdenes de Browser, API, SQL y servidores de lenguaje, `OpenPort`, utilidades, perfiles SSH y páginas de Settings |
| Sidebar | `ToolsTab::extension()`. `TOOLS_TABS` y `tools_tips` pasan de tamaño fijo a lista filtrada. Si la pestaña visible desaparece, se muestra Files |
| Menú `xlr8` | `rows()` en `src/app/app_menu.rs` omite Browser y Remote |
| Settings | `SettingsPage::extension()` para Ssh, Api, Sql y Remote. `extension_of_field(path)` en `src/ui/settings/fields.rs` para los campos sueltos: `browser.*` (Session), `source_control.ai.*` (Source Control), `code_editor.lsp.*`, `code_editor.lint_on_save`, `code_editor.format_on_save`, `code_editor.linters` y `code_editor.formatters` (Files). Afecta a la página, al buscador y a Keybindings |
| Menús contextuales | «Open in SQL» y «Live Preview» en `src/app/files_ui.rs`; previsualización de HTML en el visor; «Format» y «Run linter» |
| Changes | Botón de IA de `src/ui/scm/view.rs`. `ai_ask_key_status` no se llama |

Asignación de acciones: `ApiSend` y `ToggleApiPanel` a API; `SqlRun`, `SqlRunAll` y `ToggleSqlPanel` a SQL; `OpenBrowser` a Browser; `RemoteStop` a Remote; `EditorFormat` y `EditorRunLinter` a Linters; `GitGenerateMessage` a AI Commit Messages. Las demás son del núcleo.

`browser.detect_ports` se muestra si Browser o API Client están activas.

### Activar

1. Se añade el bit y se guarda `extensions.<key>: true`.
2. Se reconstruyen el `Keymap` y las listas filtradas.
3. Se redibuja. No se abre ningún panel ni se arranca nada: cada función sigue creándose al usarla.

Casos propios:

- **Language Servers:** pone `code_editor.lsp.enabled` en `true` si estaba en `false`; si no, activarla no haría nada. Después abre en el servidor los archivos ya abiertos.
- **Remote:** no empieza a escuchar. `remote.enabled` queda en `false` hasta que el usuario lo encienda.
- **SQL:** reabre las ventanas guardadas, sin conectar ni ejecutar.

### Desactivar desde la vista

`src/app/extensions_ui.rs` (nuevo) reúne el proceso:

1. `extension_work(id) -> Vec<String>` enumera el trabajo abierto.
2. Si hay alguno, aparece `Prompt::ExtensionConfirm` con el título «Turn off SQL Client?», la lista y los botones **Cancel** y **Turn off**. El foco empieza en **Cancel**.
3. `extension_release(id)` cierra y libera.
4. Si la liberación falla (solo API puede, al guardar en disco), la extensión sigue activa y un aviso dice por qué.
5. Se quita el bit, se guarda `extensions.<key>: false` y se reconstruyen las listas.

| Extensión | Qué cuenta como trabajo abierto | Cómo se cierra |
| --- | --- | --- |
| API Client | Peticiones en curso y ventanas de petición | Se cancelan las peticiones, se escriben los cambios pendientes y se cierran las ventanas. Las respuestas en pantalla se pierden |
| SQL Client | Ventanas de consulta, consultas en curso, transacciones abiertas y exportaciones | Se cancelan consultas y exportaciones, y se revierten las transacciones. Las ventanas se guardan y se cierran, y se sueltan las conexiones |
| Browser | Página cargada y Live Preview | Se destruye el WebView y se para `LivePreviewServer`. La página no se reabre. Cookies y datos de sitios se conservan |
| Remote | Servidor en marcha, con el número de dispositivos conectados | `set_remote_enabled(false)` y `remote_shutdown(true)`. Los dispositivos aprobados se conservan |
| SSH | Pestañas SSH conectadas, marcando las que ejecutan algo | Ctrl+C y, si no paran a tiempo, cierre forzado, con los plazos de `src/shutdown.rs`. La pestaña conserva su salida |
| Language Servers | Nada | Se suelta `LspManager`, que termina los servidores. Se quitan sus diagnósticos, sugerencias y colores |
| Linters & Formatters | Nada | Se cancelan `RunCli` y `Format`, y se quitan los diagnósticos de línea de comandos |
| AI Commit Messages | Nada | Se cancela la generación y se suelta `AiWorker`. El mensaje escrito se conserva |
| Text Utilities | Nada | Se cierra la utilidad abierta en la paleta |

Un formateo con guardado pendiente (`format_then_save`) guarda el archivo sin formatear. Nunca se pierde un guardado.

Mientras se instala o desinstala una herramienta, el interruptor de su extensión está deshabilitado con el texto «Installing…».

### Desactivar desde fuera de la vista

El cambio puede llegar editando `config.json` a mano, importando ajustes o desde otra ventana de xlr8.

- Sin trabajo abierto se aplica al momento.
- Con trabajo abierto no hay diálogo ni se cierra nada. La extensión pasa a `TurningOff`, un aviso dice «SQL Client turns off when you close its windows» y se apaga cuando su trabajo termina. Se comprueba al cerrar una pestaña o al terminar una tarea, sin temporizador.
- En `TurningOff`, la vista muestra «Turning off» y el botón **Turn off now**, que lleva al diálogo.
- Si vuelve a ponerse en `true`, se cancela y sigue activa.
- Un cierre del programa en `TurningOff` arranca la próxima vez con la extensión desactivada.

### SSH desactivada

- `merged_profiles` no incluye perfiles con `ssh`, y `scan_ssh` y `spawn_scan` no se llaman.
- Las pestañas SSH, abiertas o restauradas, muestran la barra «SSH is off» con **Turn on**. Al pulsarlo, la barra pasa a la normal con **Reconnect**: no conecta sola.
- `on_ssh_exit` no cierra la pestaña cuando el final lo causa la desactivación, aunque el código sea 0.
- Si `default_profile` o `--profile` nombran un perfil SSH, se abre el perfil de la plataforma con el aviso «SSH is off: opened <perfil>».
- Escribir `ssh host` en una terminal funciona como siempre.

### SQL desactivada

- `SqlUi.restore` conserva las ventanas guardadas y `sql_snapshot()` las devuelve tal cual, de modo que cada guardado de sesión las mantiene.
- `sql_restore_pending` no hace nada con la extensión desactivada.
- Al desactivar con ventanas abiertas, su instantánea pasa a `SqlUi.restore`. El límite actual de 256 KB por ventana no cambia; el diálogo avisa de las que lo superan.
- Abrir un `.db`, `.sqlite` o `.sqlite3` muestra el visor con la tarjeta «SQLite database», «Turn on SQL Client to browse it.» y **Turn on**. Al pulsarlo, activa SQL, cierra esa vista y abre el archivo en el cliente. Sin la feature `sql` se ve el aviso de archivo binario de hoy.

### La vista

- **Icono:** `Icon::Blocks` (Lucide `blocks`), a la derecha de la barra superior, tras el botón de actualización y antes de los botones de ventana. Es la única excepción a la barra sin iconos de la SPEC 40. Se oculta si la ventana mide menos de 600 px lógicos; quedan el menú y la paleta. Consejo: «Extensions».
- **Menú `xlr8`:** fila «Extensions», después de «Settings».
- **Paleta y atajo:** `Action::OpenExtensions` (`open_extensions`), sin combinación por defecto.
- **Forma:** `Prompt::Extensions(ExtensionsPanelState)` ocupa el mismo sitio que Stats. Repetir la acción o pulsar `Esc` la cierra; `Esc` con texto en el buscador lo borra primero.
- **Columna izquierda:** buscador con el foco al abrir y las extensiones en el orden de `ExtensionId::ALL`. Cada fila lleva icono, nombre, resumen e interruptor. El buscador filtra por nombre, resumen y descripción, sin distinguir mayúsculas. Sin resultados: «No extensions match “…”».
- **Detalle:** nombre, estado (`On`, `Off`, `Turning off`), interruptor, descripción, «What it adds», «Works with», «Right now» (consumo) y **Open settings**, que solo aparece activada y si tiene página o campos.
- **Detalle de Language Servers y Linters:** añade la lista de instaladores de hoy, con **Install**, **Uninstall**, **Repair** y **Refresh**. Los seis servidores van en la primera y Biome en la segunda. Con la extensión desactivada se ven sin botones. Desinstalar no depende de esta spec: conserva su comportamiento.
- **Teclado:** `↑`/`↓` cambian de extensión, `Tab` recorre los controles, y `Espacio` o `Enter` pulsan el que tiene el foco.
- La vista no queda debajo del WebView: usa el mismo mecanismo que Stats.

### Consumo en vivo

`src/extensions/usage.rs` (nuevo) devuelve por extensión:

```rust
pub struct ExtensionUsage {
    pub threads: u32,
    pub processes: Vec<ProcessUsage>, // name, pid, rss_bytes: Option<u64>
    pub connections: u32,
    pub data_bytes: u64,
}
```

- **Hilos:** `extensions::threads::spawn(id, name, f)` cuenta los vivos con un atómico por extensión. Sustituye a los contadores de `api::live_threads` y `sql::live_threads`, y lo usan todos los hilos propios de las nueve. `port-probe` se cuenta aparte, como compartido.
- **Procesos:** servidores, linters, `ssh` y WebView, con sus descendientes. La memoria se lee con `K32GetProcessMemoryInfo` en Windows, `/proc/<pid>/statm` en Linux y `proc_pidinfo` en macOS. En macOS los procesos de WebKit no descienden de xlr8: se muestra «Page open», sin cifra.
- **Conexiones:** bases de datos, dispositivos de Remote y pestañas SSH conectadas.
- **Datos:** resultados de SQL (`memory_bytes()`) y respuestas de API abiertas.
- Se mide cada 2 s en un hilo de vida corta, y solo con la vista abierta y visible. Cerrada, no hay temporizador.
- Todo a cero se muestra como «Idle». Desactivada, «Off: uses nothing». No se muestran estimaciones ni porcentajes de CPU por extensión.

### Detección de puertos

`ports_enabled = browser.detect_ports && (Browser || API Client)`. Al quedar en `false` se borran los puertos detectados. `port_prober` se pone en `None` cuando `ports_enabled` es `false` y no hay comprobaciones de redirecciones SSH pendientes; al soltar su canal, el hilo termina.

### Descubrir

- **Bienvenida:** línea bajo los atajos: «APIs, SQL, SSH, a browser and more are in Extensions.», con el botón **Open Extensions**.
- **Código sin servidores:** la franja de `src/lsp/strip.rs` gana `StripAction::TurnOn`: «Types and imports for .ts need Language Servers.», con **Turn on** y **Dismiss**. Solo sale en lenguajes con servidor. **Dismiss** la quita para siempre y para todos los lenguajes (`lsp_hint_dismissed` en `state.json`).
- **SQLite y SSH:** descritos arriba.

## Datos

`config.json`, sección nueva. Todo es opcional y vale `false` por defecto:

```json
"extensions": {
  "api": true,
  "sql": false,
  "browser": true,
  "remote": false,
  "ssh": false,
  "language_servers": true,
  "linters": true,
  "ai_commit": false,
  "utilities": true
}
```

`state.json`, dos claves nuevas: `extensions_migrated: bool` y `lsp_hint_dismissed: bool`, ambas `false` por defecto.

`session.json` no cambia de formato.

### Primera vez con la v1.16.0

Se decide en el arranque, antes de lanzar `config-init`:

| Situación | Resultado |
| --- | --- |
| No existen `config.json` ni `state.json` | Instalación nueva: nueve desactivadas. Se marca `extensions_migrated` |
| Existe alguno, sin marca y sin sección `extensions` | Actualización: se aplica la tabla siguiente, se escribe el resultado y se marca |
| Hay sección `extensions` | Se respeta y se marca |
| `config.json` tiene un error de sintaxis | Las nueve activas solo en memoria. No se escribe ni se marca. Se migra en la primera recarga válida |

| Extensión | Queda activa si hay algún rastro |
| --- | --- |
| API Client | `<data_dir>/api` con algún archivo, o sección `api` en `config.json` |
| SQL Client | `sql/connections.json`, ventanas SQL en `session.json`, o sección `sql` en `config.json` |
| Remote | `remote.enabled: true` o `<data_dir>/remote/devices.json` |
| SSH | Un perfil con `ssh`, una pestaña guardada con `remote_cwd`, o `~/.ssh/config` |
| AI Commit Messages | Sección `source_control.ai`, `openrouter_models.json`, `OPENROUTER_API_KEY` o clave en el llavero |
| Language Servers | `code_editor.lsp.enabled` no es `false` y hay un servidor instalado por xlr8 o en `PATH`, o una sección `code_editor.lsp` |
| Browser, Linters & Formatters, Text Utilities | Siempre: no dejan rastro fiable |

El llavero y el `PATH` se consultan en un hilo `ext-migrate` tras el primer fotograma, para no retrasar el arranque. Las dos extensiones que dependen de ellos se activan al llegar la respuesta. La marca se escribe al final: si el programa se cierra antes, se repite.

Tras actualizar, un único aviso: «Choose what xlr8 loads in Extensions», con **Open**.

### Restablecer, exportar e importar

- «Reset all settings» conserva la sección `extensions`.
- Exportar la incluye.
- Importar un archivo sin esa sección, como los de versiones anteriores, conserva la actual.

## Plan de implementación

Todos los pasos se comprueban además con `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` y `cargo test`.

- [x] **Paso 1: Catálogo y contador de hilos**
  - Archivos: `src/extensions/mod.rs` (nuevo), `src/extensions/threads.rs` (nuevo), `src/main.rs`, `src/api/`, `src/sql/`, `src/remote/`, `src/ssh/`, `src/lsp/`, `src/lint/worker.rs`, `src/ai/worker.rs`, `src/ports.rs`
  - Hacer: `ExtensionId`, `ExtensionSpec`, `ExtensionSet` y los textos de las nueve. Crear los hilos propios con `extensions::threads::spawn`. Quitar los dos `live_threads` y adaptar sus usos en tests y benches.
  - Comprobar: `cargo test extensions`
  - Cubre: AC-1
  - Commit: `feat(extensions): add the catalog and count the threads of each one`

- [x] **Paso 2: Configuración y migración**
  - Archivos: `src/config/mod.rs`, `src/config/patch.rs`, `src/config/transfer.rs`, `schemas/config.schema.json`, `src/ui/settings/fields.rs`, `src/app_state.rs`, `src/extensions/migrate.rs` (nuevo), `src/main.rs`, `src/app.rs`
  - Hacer: sección `extensions`, claves de `state.json`, detección de instalación nueva, rastros, hilo `ext-migrate`, y el trato en restablecer, exportar e importar. Las nueve claves van en `FIELDS` como `Composite` para cumplir el test del esquema, sin control en Settings. `App.extensions` se rellena, pero aún no filtra nada.
  - Comprobar: `cargo test migrate` y `cargo test schemas_up_to_date`
  - Cubre: AC-2, AC-3, AC-4
  - Commit: `feat(extensions): store which ones are on and keep what was in use`

- [ ] **Paso 3: Ocultar lo desactivado**
  - Archivos: `src/bindings.rs`, `src/app/actions.rs`, `src/app/palette_ui.rs`, `src/ui/sidebar.rs`, `src/app/tools_ui.rs`, `src/app/frame_chrome_ui.rs`, `src/app/app_menu.rs`, `src/ui/settings/` (`mod.rs`, `fields.rs`, `pages.rs`, `search.rs`, `keybindings.rs`), `src/app/files_ui.rs`, `src/app/viewer_ui.rs`, `src/ui/scm/view.rs`, `src/app/scm_ui.rs`
  - Hacer: todos los filtros de «Dónde deja de aparecer», y `set_extension(id, on)`, que cambia el bit, guarda y reconstruye las listas. Si se guardó Browser, API o SQL como pestaña abierta y está desactivada, se abre Files.
  - Comprobar: `cargo test hidden_when_off`
  - Cubre: AC-5, AC-6
  - Commit: `feat(extensions): hide everything that belongs to one that is off`

- [ ] **Paso 4: Vista Extensions**
  - Archivos: `src/ui/extensions/mod.rs` (nuevo), `src/app/extensions_ui.rs` (nuevo), `src/app.rs`, `src/bindings.rs`, `src/ui/topbar.rs`, `src/ui/icons.rs`, `assets/icons/lucide-subset.ttf`, `src/app/app_menu.rs`, `src/ui/state.rs`, `src/app/pointer_ui.rs`, `src/app/keys_ui.rs`, `src/app/frame_chrome_ui.rs`, `src/app/frame_panes_ui.rs`, `src/app/browser_ui.rs`
  - Hacer: la vista descrita, sin consumo todavía. Regenerar la fuente con `scripts/icons.py`. El interruptor llama a `set_extension`.
  - Comprobar: `cargo test extensions_view` y abrirla en claro y oscuro a escala 1 y 1,5
  - Cubre: AC-7, AC-8
  - Commit: `feat(extensions): add the Extensions view`

- [ ] **Paso 5: Desactivar con aviso; IA y utilidades**
  - Archivos: `src/app/extensions_ui.rs`, `src/app/ai_ui.rs`, `src/app/utility_ui.rs`, `src/app/settings_ui.rs`, `src/app/user_events.rs`
  - Hacer: `extension_work`, `extension_release`, `Prompt::ExtensionConfirm`, `TurningOff` y el cambio desde fuera. Liberación de AI Commit Messages y Text Utilities.
  - Comprobar: `cargo test turning_off` y `cargo test ai_release`
  - Cubre: AC-9, AC-10, AC-11
  - Commit: `feat(extensions): warn before turning off one with work open`

- [ ] **Paso 6: Linters & Formatters**
  - Archivos: `src/lint/worker.rs`, `src/app/viewer_ui.rs`, `src/app/extensions_ui.rs`
  - Hacer: no enviar `RunCli` ni `Format` desactivada, cancelar los que haya, limpiar `cli_diagnostics` y completar `format_then_save` sin formatear.
  - Comprobar: `cargo test linters_off`
  - Cubre: AC-11, AC-12
  - Commit: `feat(extensions): make linters and formatters optional`

- [ ] **Paso 7: Language Servers e instaladores**
  - Archivos: `src/app/lsp_ui.rs`, `src/lsp/strip.rs`, `src/lsp/extensions.rs`, `src/ui/extensions/tools.rs` (nuevo), `src/ui/settings/` (`fields.rs`, `pages.rs`, `mod.rs`, `interact.rs`), `src/app/settings_ui.rs`, `src/app/user_events.rs`
  - Hacer: `LspManager` solo activada, liberación y reapertura de documentos, franja con **Turn on**, y mover los instaladores al detalle. Borrar `SettingsPage::Extensions`; `StripAction::Settings` abre la vista en Language Servers.
  - Comprobar: `cargo test lsp`
  - Cubre: AC-11, AC-13, AC-14
  - Commit: `feat(extensions): make language servers optional and move their installers`

- [ ] **Paso 8: API Client y detección de puertos**
  - Archivos: `src/app/api_ui.rs`, `src/api/mod.rs`, `src/app/ports_ui.rs`, `src/app/project_ports.rs`, `src/app/extensions_ui.rs`
  - Hacer: trabajo abierto y liberación de API, con el fallo de escritura. `ports_enabled` y `port_prober` según «Detección de puertos».
  - Comprobar: `cargo test api_off` y `cargo test port_detection`
  - Cubre: AC-11, AC-15, AC-16
  - Commit: `feat(extensions): make the API client optional and scan ports only when needed`

- [ ] **Paso 9: Browser**
  - Archivos: `src/app/browser_ui.rs`, `src/app/extensions_ui.rs`, `src/app/files_ui.rs`, `src/app/viewer_ui.rs`, `src/app/ssh_ui.rs`, `src/app/project_ui.rs`
  - Hacer: `browser_embedded()` exige la extensión, así que los enlaces caen al navegador del sistema. Liberación del WebView y de Live Preview, también con el panel en ventana propia.
  - Comprobar: `cargo test browser_off` y, en Windows, que no quedan procesos `msedgewebview2` hijos de xlr8
  - Cubre: AC-11, AC-17
  - Commit: `feat(extensions): make the browser optional`

- [ ] **Paso 10: SQL Client**
  - Archivos: `src/app/sql_ui.rs`, `src/app/session_ui.rs`, `src/app/viewer_ui.rs`, `src/ui/viewer/mod.rs`, `src/app/extensions_ui.rs`
  - Hacer: trabajo abierto, liberación, conservación de ventanas y la tarjeta de archivos SQLite.
  - Comprobar: `cargo test sql_off`
  - Cubre: AC-11, AC-18, AC-19
  - Commit: `feat(extensions): make the SQL client optional and keep its windows`

- [ ] **Paso 11: Remote**
  - Archivos: `src/app/remote_ui.rs`, `src/ui/topbar.rs`, `src/app/extensions_ui.rs`
  - Hacer: `remote_sync` exige la extensión. Desactivar apaga `remote.enabled`; activar no lo enciende. Si la configuración trae `remote.enabled: true` con la extensión desactivada, no se escucha.
  - Comprobar: `cargo test remote_off`
  - Cubre: AC-11, AC-20
  - Commit: `feat(extensions): make Remote optional`

- [ ] **Paso 12: SSH**
  - Archivos: `src/app/ssh_ui.rs`, `src/ssh/session.rs`, `src/app.rs`, `src/shell/profiles.rs`, `src/app/session_ui.rs`, `src/app/palette_ui.rs`, `src/app/extensions_ui.rs`
  - Hacer: todo lo de «SSH desactivada» y la parada de pestañas con los plazos de `src/shutdown.rs`.
  - Comprobar: `cargo test ssh_off`
  - Cubre: AC-11, AC-21, AC-22
  - Commit: `feat(extensions): make SSH optional and keep the output of its tabs`

- [ ] **Paso 13: Consumo en vivo**
  - Archivos: `src/extensions/usage.rs` (nuevo), `src/usage.rs`, `src/project/ports.rs`, `src/ui/extensions/mod.rs`, `src/app/extensions_ui.rs`, `src/event.rs`
  - Hacer: `ExtensionUsage`, memoria por proceso en los tres sistemas y la sección «Right now».
  - Comprobar: `cargo test extension_usage`
  - Cubre: AC-23
  - Commit: `feat(extensions): show what each one is using`

- [ ] **Paso 14: Bienvenida y aviso de actualización**
  - Archivos: `src/ui/welcome.rs`, `src/app.rs`, `src/app/extensions_ui.rs`
  - Hacer: la línea y el botón de la bienvenida, y el aviso único tras migrar.
  - Comprobar: `cargo test welcome`
  - Cubre: AC-24
  - Commit: `feat(extensions): point to Extensions from the welcome screen`

- [ ] **Paso 15: Bench y mediciones**
  - Archivos: `src/bench.rs`, `src/bench_extensions.rs` (nuevo), `src/app/bench_extensions_ui.rs` (nuevo), `src/main.rs`, `scripts/bench-extensions.ps1` (nuevo), `docs/PERFORMANCE.md`
  - Hacer:
    - Opción `--extensions all|none|<key,…>`, válida solo con `--bench`. Los benches ignoran la sección `extensions`, no migran ni la escriben, y usan `all` si no se indica.
    - `--bench extensions`: por cada extensión mide desactivada, activada sin usar, en uso y desactivada otra vez, y repite diez ciclos. Anota RSS, hilos totales y propios, procesos, CPU y redibujados.
    - Uso de cada una: API y SQL como en sus benches; Browser con una página local; Remote con su servidor local; SSH con el `ssh` falso de `bench_ssh_ui.rs`; Language Servers y Linters con `rust-analyzer` y Biome instalados; AI con `KeyStatus`, sin red; utilidades abriendo cada una. Si falta un programa, escribe `null` y su nombre.
    - El script lanza `--bench perf --extensions` once veces por ronda (`none`, `all` y cada una), en cinco rondas alternadas, y da medianas de primer fotograma, RSS, hilos y CPU.
    - Publicar la tabla completa y la comparación con la v1.15.3.
  - Comprobar: `cargo run --release -- --bench extensions` y `./scripts/bench-extensions.ps1`
  - Cubre: AC-25, AC-26, AC-27, AC-28, AC-29
  - Commit: `perf(extensions): measure each one on and off`

- [ ] **Paso 16: Documentación**
  - Archivos: `docs/extensions.md` (nuevo), `docs/configuration.md`, `docs/shortcuts.md`, `docs/editor.md`, `docs/api-client.md`, `docs/sql-client.md`, `docs/ssh.md`, `docs/remote.md`, `docs/utilities.md`, `docs/sessions.md`, `docs/manual-tests.md`, `website/src/content/docs/docs/daily-use/explorer-viewer-and-diff.mdx` y su versión en `es/`
  - Hacer: guía de la vista con las tablas de esta spec y las cifras medidas. Cambiar cada mención de Settings › Extensions, salvo en las notas de versiones pasadas. Pruebas manuales para Linux y macOS.
  - Comprobar: `grep -rn "Settings › Extensions" docs website/src/content/docs` no da resultados
  - Cubre: AC-30, AC-31
  - Commit: `docs: explain the extensions`

## Criterios de aceptación

**Estado y migración**

- [ ] **AC-1** (test): `ExtensionId::ALL` tiene nueve entradas con claves únicas, ocho sin la feature `sql` y ocho sin `browser`.
- [ ] **AC-2** (test): sin `config.json` ni `state.json`, las nueve quedan desactivadas.
- [ ] **AC-3** (test): con una configuración de la v1.15.3, cada rastro de la tabla activa su extensión y su ausencia la deja desactivada. Browser, Linters y Text Utilities quedan activas. Un segundo arranque no cambia nada.
- [ ] **AC-4** (test): restablecer los ajustes e importar un archivo sin `extensions` conservan la sección. Un `config.json` con error de sintaxis no se modifica.

**Ocultar y mostrar**

- [ ] **AC-5** (test): por cada extensión desactivada, la paleta, el menú `xlr8`, las pestañas de herramientas, las páginas y campos de Settings, su buscador y Keybindings no contienen nada suyo. Al activarla, vuelve en su posición original.
- [ ] **AC-6** (test): con API Client desactivada, la combinación de `toggle_api_panel` llega al programa de la terminal. Al reactivarla recupera la personalizada por el usuario.
- [ ] **AC-7** (manual): el icono, el menú y la paleta abren la vista. Se puede buscar, elegir y activar una extensión solo con el teclado.
- [ ] **AC-8** (manual): activar SQL Client muestra su pestaña en el sidebar sin reiniciar, y desactivarla la quita.

**Desactivar**

- [ ] **AC-9** (test): con trabajo abierto en API, SQL, Browser, Remote o SSH, el interruptor abre el diálogo que lo enumera. **Cancel** no cambia nada.
- [ ] **AC-10** (test): poner `false` en `config.json` con una consulta abierta no la cierra. La extensión pasa a `TurningOff` y se apaga al cerrar esa ventana.
- [ ] **AC-11** (test): tras `extension_release` de cada extensión, su contador de hilos llega a 0 en menos de 5 s, no queda ningún proceso suyo y `about_to_wait` no recibe ningún plazo suyo.
- [ ] **AC-12** (test): desactivar Linters durante un formateo al guardar deja el archivo guardado con el texto escrito.
- [ ] **AC-13** (test): Settings no tiene página Extensions. Los seis servidores están en el detalle de Language Servers y Biome en el de Linters.
- [ ] **AC-14** (test): abrir un `.ts` con Language Servers desactivada muestra la franja con **Turn on**. Tras **Dismiss** no vuelve a salir, tampoco después de reiniciar.
- [ ] **AC-15** (test): un cambio de API sin escribir está en disco tras desactivarla. Si la escritura falla, la extensión sigue activa y sale un aviso.
- [ ] **AC-16** (test): con Browser y API desactivadas, `ports_enabled` es `false` y no existe `port-probe`. Con una de las dos activa, se detecta una URL local impresa.
- [ ] **AC-17** (test): con Browser desactivada, un enlace de Markdown y un puerto de Project se abren en el navegador del sistema, y el menú de un `.html` no ofrece «Live Preview».
- [ ] **AC-18** (test): desactivar SQL con dos ventanas, guardar la sesión, reiniciar y reactivar devuelve las dos con su texto y conexión, sin ejecutar nada. Una transacción abierta queda revertida.
- [ ] **AC-19** (test): abrir un `.db` con SQL desactivada muestra la tarjeta. **Turn on** abre el archivo en el cliente.
- [ ] **AC-20** (test): desactivar Remote en marcha libera el puerto y pone `remote.enabled` en `false`. Reactivarla no abre ningún puerto, y `devices.json` no cambia.
- [ ] **AC-21** (test): desactivar SSH con una pestaña conectada termina su proceso `ssh`, conserva la salida y muestra «SSH is off». **Turn on** seguido de **Reconnect** vuelve a conectar.
- [ ] **AC-22** (test): con SSH desactivada no se lee `~/.ssh/config`, y un `default_profile` SSH abre el perfil de la plataforma con aviso.

**Consumo**

- [ ] **AC-23** (test): con la vista cerrada no hay plazo de medición. Con una consulta SQL abierta, el detalle muestra al menos 1 hilo, 1 conexión y el tamaño del resultado.
- [ ] **AC-24** (manual): una instalación nueva muestra la línea en la bienvenida. Tras actualizar, el aviso sale una sola vez.
- [ ] **AC-25** (bench): `docs/PERFORMANCE.md` tiene, por cada extensión, RSS, hilos, CPU y primer fotograma activada y desactivada, sin valores `null`.
- [ ] **AC-26** (bench): desactivada tras usarse, cada extensión tiene 0 hilos, 0 procesos y 0 redibujados propios, y el RSS queda como máximo 10 MB por encima del medido antes de activarla.
- [ ] **AC-27** (bench): entre el segundo y el décimo ciclo de activar, usar y desactivar, el RSS crece como máximo 1 MB en cada extensión.
- [ ] **AC-28** (bench): en medianas de cinco rondas, `none` no supera a `all` en hilos, ni en más de un 2 % en RSS o primer fotograma.
- [ ] **AC-29** (bench): con `--extensions all`, `--bench perf`, `--bench typing` y `--bench files` no empeoran más de un 5 % frente a la v1.15.3, en medianas de seis ejecuciones alternadas.

**Cierre**

- [ ] **AC-30** (comando): `grep -rn "Settings › Extensions" docs website/src/content/docs` no da resultados.
- [ ] **AC-31** (comando): `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test --no-default-features` y `cargo build --release` terminan sin errores, y CI pasa en Windows, Ubuntu y macOS.

## Casos límite y errores

| Caso | Resultado esperado |
| --- | --- |
| No se puede escribir `config.json` | El cambio vale en esta ejecución y un aviso dice que no se guardó |
| Dos ventanas de xlr8 abiertas | La otra recibe el cambio al recargar `config.json`; si tiene trabajo abierto, pasa a `TurningOff` |
| Se pulsa el interruptor varias veces seguidas | Cada pulsación se aplica en orden. Durante una parada de SSH, el interruptor está deshabilitado |
| Un proceso `ssh` o un servidor no termina | Se mata al cumplirse el plazo de `src/shutdown.rs` |
| Llega la respuesta de un hilo de una extensión ya desactivada | Se descarta: no recrea su estado |
| La pestaña de API o SQL está en una ventana propia | Se cierra como las demás |
| Settings está abierta en la página de una extensión que se desactiva desde fuera | Pasa a Appearance |
| Se cierra xlr8 con el diálogo abierto | No se desactiva nada |
| Clave desconocida en `extensions` | Aviso de configuración, como en el resto de secciones |
| Un archivo de sesión trae Browser como panel abierto y está desactivada | Se abre Files y no se crea el WebView |
| Todas desactivadas | La vista y su icono siguen disponibles |

## Seguridad y privacidad

- Activar Remote nunca abre el acceso: hay que encenderlo aparte. Desactivarla corta las conexiones y quita la ruta de Tailscale.
- `remote.enabled: true` en un `config.json` importado no escucha si la extensión está desactivada.
- Las contraseñas y claves siguen en el llavero al desactivar. La vista no las muestra.
- Con AI Commit Messages desactivada no se consulta el llavero ni se envía nada a OpenRouter.
- Con SSH desactivada no se lee `~/.ssh/config`. La migración solo comprueba si existe.

## Decisiones

**Elegidas por el usuario**

- **Elegido:** «cero actividad propia» como significado de desactivada. **Descartado:** prometer bajar los 250 MB de base, que es de la SPEC 43.
- **Elegido:** nueve extensiones. **Descartado:** hacer opcionales también Markdown, imágenes, PDF, búsqueda, Stats, historial y notificaciones.
- **Elegido:** un icono en la barra superior y absorber Settings › Extensions. **Descartado:** dos sitios llamados Extensions.
- **Elegido:** al actualizar, desactivar solo lo que no tiene rastro de uso. **Descartado:** dejar todo activo o preguntar.
- **Elegido:** detectar puertos solo con Browser o API Client. **Descartado:** detectarlos siempre para Project, que mantiene el coste en cada byte de salida.
- **Elegido:** guardar y reabrir las consultas SQL. **Descartado:** cerrarlas y perder su texto.
- **Elegido:** mostrar solo consumo medible. **Descartado:** estimar memoria o CPU por extensión, porque comparten un proceso.
- **Elegido:** **Turn on** donde hace falta la función. **Descartado:** que solo se descubra en la vista.
- **Elegido:** desconectar las pestañas SSH y conservar su salida. **Descartado:** cerrarlas, o dejarlas conectadas con la extensión apagada.
- **Elegido:** Remote queda parado al reactivarla. **Descartado:** volver a escuchar solo.
- **Elegido:** hasta +10 MB tras usarla y +1 MB entre ciclos. **Descartado:** +3 MB, que ya falló en las SPEC 36 y 37, y no poner límite.

**Propuestas, se confirman al aprobar la spec**

- **Elegido:** el estado vive en `config.json`. Así se exporta, se edita a mano y se aplica en caliente. **Descartado:** `state.json`, que es local y no se exporta.
- **Elegido:** ninguna dependencia obligatoria. **Descartado:** activar unas a partir de otras, que haría difícil saber qué está activo.
- **Elegido:** no cerrar trabajo cuando el cambio llega de fuera. **Descartado:** abrir un diálogo que el usuario no pidió.
- **Elegido:** que `~/.ssh/config` cuente como rastro de SSH. Puede dejarla activa a quien no la usa, pero evita que desaparezcan hosts.
- **Elegido:** incluir Text Utilities aunque no ahorre recursos, y decirlo en su detalle.
- **Elegido:** conservar `extensions` al restablecer los ajustes, para no cerrar trabajo.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Queda un acceso o un hilo de una extensión desactivada | `Action::extension()`, `SettingsPage::extension()` y `ToolsTab::extension()` usan `match` exhaustivo, y AC-5 y AC-11 recorren las nueve |
| Quien actualiza pierde de vista algo que usaba | Los rastros son amplios, los datos no se tocan y un aviso señala la vista |
| Se pierde trabajo al desactivar | Diálogo con la lista, escritura antes de liberar y tests AC-12, AC-15 y AC-18 |
| El asignador retiene más de 10 MB | Medir en el paso 15 por extensión. Si una lo supera, se busca qué retiene; si es el asignador, se para y se pregunta |
| El ruido de la medición tapa la diferencia en reposo | Rondas alternadas y medianas. Se publica la cifra aunque la diferencia sea nula |
| Los procesos del WebView tardan en terminar | Margen de 5 s antes de contar |
| Linux y macOS sin máquina de prueba | CI en los tres sistemas y casos nuevos en `docs/manual-tests.md` |
| La spec es grande | Cada extensión va en su propio paso y commit; se puede parar entre pasos con el programa funcionando |

## Reglas de commits

- Un commit por paso, solo cuando pasan sus comprobaciones. El siguiente no empieza antes.
- Conventional Commits, en inglés, directamente en `main`.
- Mensajes limpios sobre el cambio. Sin coautores, sin «Generated with» y sin nombres de herramientas o modelos de IA.

## Historial

- 2026-12-25: creada.
- 2026-12-25: aprobada.
