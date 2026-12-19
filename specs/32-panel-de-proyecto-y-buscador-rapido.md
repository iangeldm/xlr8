# SPEC 32 — Panel de proyecto y buscador rápido

> **Estado:** Implementado
> **Depende de:** SPEC 05 (integración de shells), SPEC 07 (atajos y paleta), SPEC 09 (historial), SPEC 13 (índice de archivos), SPEC 14 (puertos y navegador), SPEC 16 (panel de herramientas), SPEC 18 (crear archivos), SPEC 20 (`--bench perf`), SPEC 28 (`{{variables}}`)
> **Fecha:** 2026-12-19
> **Versión:** v1.8.0
> **Objetivo:** Encontrar, abrir, crear y ejecutar cualquier cosa del proyecto de la terminal enfocada, desde un buscador modal (`Ctrl+P` y `Ctrl+Shift+P`) y desde una pestaña **Project** del panel de herramientas.

---

## Por qué existe esta spec

Lanzar `pnpm dev`, saber qué proceso ocupa el puerto 3000 o comprobar si falta una clave en `.env` exige hoy recordar comandos distintos en cada sistema operativo.

La paleta de `Ctrl+Shift+P` ya existe (`src/ui/palette.rs`), pero solo lista acciones, terminales, perfiles y temas. No busca archivos, no recuerda lo reciente, no crea archivos con una ruta y no ejecuta comandos. Esta spec la amplía; no crea una segunda paleta.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Nada se crea al arrancar. `App.project` vale `None` hasta abrir la pestaña **Project** y vuelve a `None` al cerrarla. El índice de archivos del buscador existe solo con el buscador abierto.
- El hilo de UI no lee disco, no enumera procesos y no espera a nadie.
- No hay hilos en reposo. Todo corre en un hilo `project-io` que termina tras 5 s sin trabajo, más el `fs-worker` que ya existe.
- El único temporizador es el de **Ports**. Corre solo con esa sección visible.
- Un escaneo que no cambia nada no produce un redibujado.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app.

#### A. Buscador rápido: el modal

1. **Un solo modal**, centrado y con fondo atenuado, estilo Spotlight. Tiene un campo de texto grande, una fila de botones directos y la lista de resultados. Reemplaza la vista actual de `render_palette` y conserva todas sus entradas.
2. **Cuatro modos**, con una etiqueta a la izquierda del campo:

   | Modo | Se abre con | Qué busca |
   | --- | --- | --- |
   | **Files** | `Ctrl+P` (`Cmd+P` en macOS) | Archivos del proyecto |
   | **Actions** | `Ctrl+Shift+P` (`Cmd+Shift+P`), o `>` con el campo vacío | Acciones, terminales, perfiles, temas, páginas de Settings, comandos guardados y tareas |
   | **Run** | Botón **Run Command**, o `!` con el campo vacío | Comandos del historial y el texto escrito |
   | **Create** | Botones **New File** y **New Folder** | Nada: se escribe una ruta |

3. **Botones directos:** **New File**, **New Folder**, **Run Command**, **New Terminal** y **Settings**. `Tab` y `Shift+Tab` pasan del campo a los botones y de vuelta. `←` y `→` se mueven entre ellos.
4. **Teclado:** `↑` y `↓` mueven la selección, `Enter` ejecuta y `Esc` cierra. `Retroceso` con el campo vacío vuelve al modo con el que se abrió. Repetir el atajo del modo actual cierra el modal; el atajo del otro modo cambia de modo.
5. **Campo vacío: recientes**, agrupados con un título y hasta 5 filas por grupo:
   - Modo Files: **Recent Files**, **Recent Commands**, **Terminals** y **Recent Actions**, en ese orden.
   - Modo Actions: **Recent Actions**, **Recent Files**, **Recent Commands** y **Terminals**. Debajo va la lista completa de acciones, igual que hoy.
   - Modo Run: **Recent Commands**.
   - Un grupo vacío no se muestra.
6. Elegir un comando reciente lo ejecuta con las reglas de la sección C.

#### B. Buscar y crear archivos

7. **Raíz del proyecto:** la raíz git de la carpeta de la terminal enfocada. Si no hay repo, esa misma carpeta. Con una ventana de archivo enfocada se usa la raíz de la última terminal enfocada. Las secciones D a G usan la misma raíz.
8. **Índice:** usa `FsRequest::BuildIndex` de `fs-worker`, con el mismo recorrido y las mismas exclusiones que el filtro de Files (`.gitignore` incluido) y el tope de 50 000 rutas. Los resultados aparecen mientras el índice se construye. Al llegar al tope se ve «Index truncated».
9. **Orden:** `FuzzyQuery` existente. Una coincidencia en el nombre del archivo puntúa más que una en la carpeta. A igual puntuación gana el archivo reciente y después la ruta más corta.
10. **`Enter`** abre el archivo con `App::open_file`, es decir, en la ventana de archivos del mosaico. Si ya está abierto, lo enfoca. Las imágenes, los PDF y Markdown abren en su visor, como desde Files.
11. **Modo Create:** muestra la raíz del proyecto como texto fijo y pide una ruta relativa, por ejemplo `src/ui/nuevo.rs`.
    - Crea las carpetas intermedias que falten.
    - Una ruta acabada en `/` crea una carpeta, también desde **New File**.
    - Un archivo nuevo se abre al crearse. Una carpeta nueva se muestra en el árbol si Files está abierto.
    - Si el archivo ya existe se abre y no se toca su contenido.
    - Las rutas absolutas y las que salen de la raíz con `..` se rechazan con un mensaje bajo el campo.
    - La creación corre en `fs-worker`, con las funciones de `src/files/ops.rs`.
12. En modo Files, si nada coincide, la única fila es **Create file «lo escrito»**.
13. Las acciones actuales `files_new_file` y `files_new_folder` no cambian: siguen usando el campo del árbol.

#### C. Ejecutar comandos desde el buscador

14. **`Enter`** ejecuta en la terminal enfocada si tiene integración de shell y está en el prompt. Si está ocupada, usa la pantalla alternativa o no tiene integración, abre una terminal nueva en la raíz del proyecto.
15. **`Ctrl+Enter`** (`Cmd+Enter`) abre siempre una terminal nueva.
16. La primera fila es el texto escrito («Run `pnpm dev`»). Debajo van las coincidencias del historial, ordenadas por frecency del proyecto.
17. El pie del modal dice dónde se va a ejecutar: «Runs in Terminal 2» o «Runs in a new terminal».
18. El borrador del editor de entrada de la terminal no se pierde.

#### D. Pestaña Project y comandos guardados

19. **Pestaña nueva** `ToolsTab::Project` en el panel de herramientas, con cuatro secciones plegables: **Commands**, **Tasks**, **Ports** y **Environment**. Sigue a la terminal enfocada. El plegado se recuerda en la sesión.
20. Como API y Browser, la pestaña no está disponible en el panel de herramientas separado en su propia ventana.
21. **Comando guardado:** nombre, descripción opcional, comando y valores por defecto opcionales para sus variables.
22. **Dos ámbitos:** **Global** y **This project**. Se pueden crear, editar, duplicar, borrar (con confirmación) y reordenar arrastrando.
23. **Dónde se guardan los de proyecto:** en el directorio de datos por defecto. **Move to repository** los pasa a `<repo>/.xlr8/commands.json` y **Copy to local** hace lo contrario. Si existen los dos archivos se muestran ambas listas y los del repo llevan una etiqueta «repo».
24. **Variables:** `{{nombre}}` con `src/api/vars.rs`. `\{{` escribe `{{`. `{{$port}}`, `{{$timestamp}}` y `{{$uuid}}` funcionan igual que en el cliente de APIs.
25. **Al ejecutar** un comando con variables se abre un formulario en el modal con un campo por variable, relleno con su último valor de esta sesión de xlr8 o con su valor por defecto. Debajo se ve el comando final. `Enter` lo ejecuta.
    - Los valores se insertan tal cual, sin comillas añadidas. La vista previa muestra el resultado exacto.
    - Un valor con saltos de línea se rechaza.
26. El destino es el de la sección C: terminal enfocada o nueva, y `Ctrl+Enter` para forzar una nueva.
27. Un comando que viene del repo muestra su texto completo y pide confirmación la primera vez que se ejecuta en ese equipo, y otra vez si su texto cambia.
28. **Desde la paleta:** los comandos guardados y las tareas aparecen en modo Actions con las categorías «Command» y «Task». Se leen en `project-io` al abrir el modal. La lista no espera por ellos.

#### E. Tareas

29. **Dónde se buscan:** en la carpeta de la terminal enfocada y sus carpetas superiores, hasta la raíz del proyecto. Nunca se baja a subcarpetas, salvo a los miembros del workspace de Cargo. Con más de una carpeta, las tareas se agrupan por carpeta.
30. **Fuentes**, todas leídas como texto, sin ejecutar ninguna herramienta:

   | Fuente | Tareas | Se ejecuta como |
   | --- | --- | --- |
   | `package.json` | Claves de `scripts` | `pnpm run X`, `yarn run X`, `bun run X` o `npm run X`, según `packageManager` o el archivo de bloqueo; sin ninguno, `npm` |
   | `Cargo.toml` | `build`, `check`, `test`, `clippy`, `run`, los binarios, los ejemplos y los alias de `.cargo/config.toml` | `cargo …`, con `-p`, `--bin` o `--example` si hacen falta |
   | `Makefile`, `makefile`, `GNUmakefile` | Targets de `parse_make_targets` | `make X` |
   | `justfile`, `.justfile`, `Justfile` | Recetas públicas. Las que tienen parámetros obligatorios los piden como variables | `just X` |

31. **Topes:** 1 MB por archivo, 300 tareas por fuente y 100 miembros de workspace. Al superar uno se muestra «List truncated».
32. **Un clic ejecuta.** Cada tarea tiene su propia terminal, abierta en la carpeta de su archivo, con el nombre de la tarea como título. Volver a ejecutarla reutiliza esa terminal.
33. **Run in focused terminal**, en el menú de la fila, la lanza en la terminal enfocada. Está desactivado si la terminal no está en el prompt.
34. **Estado** en la fila: en marcha, terminada, fallida con su código de salida o detenida. Sale de los registros de comandos que ya crea la integración de shell.
35. **Botones de una tarea en marcha:** **Stop**, **Restart** e **Show terminal**.
    - **Stop** usa la secuencia de `src/shutdown.rs` (`Ctrl+C` y un segundo `Ctrl+C` si sigue viva). Si no para a tiempo, la fila ofrece **Close terminal**, con confirmación.
    - **Restart** detiene, espera al prompt y vuelve a enviar el comando en la misma terminal.
    - Cerrar la terminal quita el estado de la tarea.
36. **Sin integración de shell** (por ejemplo `cmd.exe`) el estado es «Started» y **Restart** cierra la terminal y abre otra en el mismo sitio.
37. Cerrar el panel no detiene ninguna tarea. Al volver a abrirlo se ve su estado.

#### F. Puertos y procesos

38. **Lista:** puertos TCP en escucha (IPv4 e IPv6, unidos si son del mismo proceso), con dirección, nombre del proceso, PID y terminal de xlr8 que lo lanzó.
39. **Por defecto** solo los de procesos descendientes del shell de una terminal de xlr8, más los puertos que `src/ports.rs` ya detecta en la salida. **Show all** lista todos los del equipo. No se recuerda al cerrar.
40. **Refresco:** al mostrar la sección, cada 3 s mientras esté visible, al terminar un comando y con el botón **Refresh**. Se detiene con la sección plegada, otra pestaña activa, el panel cerrado o la ventana oculta o minimizada. Nunca hay dos escaneos a la vez.
41. **Cómo se obtiene:**
    - **Windows:** `GetExtendedTcpTable` y Toolhelp, con `windows-sys` (ya presente).
    - **Linux:** `/proc/net/tcp`, `/proc/net/tcp6` y `/proc/<pid>/{fd,stat}`.
    - **macOS:** `/usr/sbin/lsof` y `/bin/ps`, con un tiempo límite de 2 s.
42. Un puerto cuyo proceso no se puede leer por permisos se muestra con «Unknown process», sin botón de matar.
43. **Open in browser** abre `http://localhost:<puerto>` en el navegador integrado, o en el del sistema si no está disponible. Si la salida de la terminal dio una URL para ese puerto se usa esa.
44. **Show terminal** enfoca la terminal dueña.
45. **Kill process** pide confirmación con nombre, PID, puerto y terminal.
    - Antes de matar se comprueba en `project-io` que el PID tiene la misma hora de inicio que al listarlo. Si cambió, no se hace nada y se avisa.
    - Windows usa `TerminateProcess`. Linux y macOS envían `SIGTERM`; si a los 3 s sigue vivo, la fila ofrece **Force kill**, que envía `SIGKILL` tras otra confirmación.
    - Solo se mata ese proceso, no su árbol.
    - Está desactivado para xlr8, los PID 0, 1 y 4 y `wslrelay.exe`.
    - Un fallo por permisos se muestra en la fila. xlr8 no pide elevación.

#### G. Entorno

46. **Archivos:** `.env` y `.env.*` de la carpeta de la terminal enfocada y de la raíz del proyecto, con un selector. Por defecto `.env` de la carpeta más cercana. La elección se recuerda por proyecto.
47. **Plantilla:** el primero que exista en la misma carpeta entre `.env.example`, `.env.sample` y `.env.template`.
48. **Valores ocultos:** cada clave se ve como `••••`. Un botón muestra el valor de esa clave y otro lo copia. Los valores se vuelven a ocultar al cambiar de archivo, plegar la sección, cambiar de pestaña o cerrar el panel.
49. El hilo de UI recibe solo las claves. Un valor se pide a `project-io` al mostrarlo, copiarlo o usarlo, y se borra de la memoria de la interfaz al ocultarlo.
50. **Comparación:** las claves de la plantilla que no están en el archivo salen arriba como **Missing**, con su número en la cabecera. Las que están sin valor se marcan **Empty**. Las que no están en la plantilla, **Not in example**.
51. **Solo lectura.** **Open file** lo abre en el editor, sin revelar nada en el panel.
52. **Formato:** `CLAVE=valor`, `export CLAVE=valor`, comentarios, comillas simples y dobles, y valores de varias líneas entre comillas dobles. `${OTRA}` no se expande: se marca como «Not expanded». Tope de 1 MB.
53. **Uso como variables:** `{{env.NOMBRE}}`, que se lee del archivo elegido en ese momento. Siempre se trata como secreto.
54. **En comandos guardados y en el modo Run** el valor nunca se escribe en la terminal:
    - El comando se lanza en una terminal nueva cuyo entorno incluye solo las claves usadas.
    - `{{env.X}}` se sustituye por la referencia del shell: `$env:X` en PowerShell, `%X%` en `cmd.exe` y `$X` en los demás, con las comillas que necesite.
    - Dentro de comillas simples los shells no expanden variables. Ese caso se marca como error y no se ejecuta.
    - En WSL las claves se añaden a `WSLENV`.
55. **En endpoints** funciona en los mismos campos que las demás variables. Aparece en el autocompletado al escribir `{{env.`, con el valor oculto. El archivo se lee en el hilo `api-req-N` al enviar. El historial y **Copy as cURL** guardan `{{env.NOMBRE}}`, no el valor.
56. Para un proyecto de API del repo, el `.env` es el elegido para ese repo. Para un proyecto local, el de la terminal enfocada.
57. Un `{{env.X}}` que no existe se marca como variable sin resolver. En un comando impide ejecutarlo. En un endpoint avisa, como hoy.

#### H. Atajos, paleta y recientes

58. **Acciones nuevas** en `src/bindings.rs`, reasignables en Keybindings:
    - `quick_open`: `ctrl+p`, `cmd+p` en macOS.
    - `toggle_project_panel`: sin atajo por defecto.
59. **`Ctrl+P` gana siempre**, también en bash, en vim y en otras apps de pantalla completa, que dejan de recibir esa tecla. Con `"quick_open": null` vuelve a llegarles. La flecha arriba sigue dando el comando anterior.
60. **Settings en la paleta:** una entrada por página (`Settings: Keybindings`…), no solo la galería de temas.
61. **Recientes:** 20 archivos por proyecto, 50 proyectos y 20 acciones en `<data_dir>/xlr8/quick-open.json`. Los archivos abiertos desde cualquier sitio cuentan. Los comandos recientes salen del historial, sin guardar una copia.
62. La acción **Clear Recent Items** borra ese archivo. Un archivo reciente que ya no existe se quita de la lista al intentar abrirlo.
63. `open_palette` deja de leer `themes/` en el hilo de UI. La lista llega desde `project-io`. Cierra ese fix pendiente de `docs/ROADMAP.md`.

#### I. Medición y release v1.8.0

64. Línea base de la última versión publicada antes de tocar código, en `docs/PERFORMANCE.md`.
65. Escenario nuevo `xlr8 --bench project`.
66. `Cargo.toml` a `1.8.0`, `CHANGELOG.md`, `README.md`, `docs/ROADMAP.md`, `docs/ROADMAP-SPECS.md`, `docs/shortcuts.md`, `docs/configuration.md`, `docs/api-client.md` y `docs/project-panel.md` nuevo.
67. `schemas/config.schema.json` regenerado y `schemas/commands.schema.json` nuevo.
68. Website: `release.ts`, blog `v1-8-0.md` y docs `daily-use/project-panel.mdx`, en inglés y español, más los atajos en `configuration/keybindings.mdx`.

### Fuera de alcance

- Docker y contenedores.
- Variables del sistema operativo.
- Ejecución programada de tareas.
- Buscar texto dentro de los archivos (SPEC 33) y símbolos del código.
- `archivo:línea` en `Ctrl+P`.
- Editar, crear o añadir claves a un `.env` desde el panel, y expandir `${OTRA}`.
- Elegir varios `.env` a la vez o fusionarlos.
- Otros gestores de tareas (Gradle, Composer, Taskfile, `deno.json`…) y los `import` de `just`.
- Puertos UDP, uso de CPU o memoria por proceso y matar el árbol de procesos.
- Procesos dentro de WSL o de una sesión SSH. Sus puertos solo se ven si su URL sale en la terminal.
- Comandos guardados en la web app de Remote, y sincronizarlos o incluirlos en exportar ajustes.
- Relanzar tareas al restaurar la sesión.

---

## Modelo de datos

### Comandos guardados (`src/project/commands.rs`)

Archivos: `<data_dir>/xlr8/commands/global.json`, `<data_dir>/xlr8/commands/projects/<id>.json` y `<repo>/.xlr8/commands.json`. `<id>` es un hash estable de la ruta de la raíz.

```rust
#[derive(Serialize, Deserialize)]
pub struct CommandsFile {
    pub format: u32,                        // COMMANDS_FORMAT = 1
    /// Project root, only in local project files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    pub commands: Vec<SavedCommand>,        // ordered
}

pub struct SavedCommand {
    pub id: String,                         // "c_" + 16 hex, stable
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub command: String,                    // one line, with {{variables}}
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defaults: BTreeMap<String, String>, // variable -> default value
}
```

### Estado local (`<data_dir>/xlr8/quick-open.json`)

```rust
pub struct QuickOpenFile {
    pub format: u32,                     // 1
    pub actions: Vec<String>,            // action names, newest first, ≤ 20
    pub projects: Vec<ProjectLocal>,     // newest first, ≤ 50
}

pub struct ProjectLocal {
    pub root: PathBuf,
    pub files: Vec<String>,              // relative, `/` separators, ≤ 20
    pub env_file: Option<String>,        // chosen `.env`, relative
    pub approved: BTreeMap<String, u64>, // repo command id -> hash of its text
}
```

Reglas comunes a los dos:

- Escritura atómica con `src/api/store.rs::write_atomic`, en `project-io`.
- Un archivo inválido no se sobrescribe: se avisa y la lista se muestra vacía.
- Un `format` mayor que el conocido se abre en solo lectura.

### Estado en memoria (`src/project/mod.rs`)

```rust
/// Exists only while the Project tab is open.
pub struct ProjectState {
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub generation: u64,                 // answers of an old folder are dropped
    pub commands: Vec<ScopedCommand>,
    pub tasks: Vec<TaskGroup>,
    pub ports: PortsState,
    pub env: Option<EnvView>,            // keys and states, never values
    pub revealed: Option<(String, String)>, // one key at a time
}

pub struct Task {
    pub key: TaskKey,                    // source, folder and name
    pub command: String,
    pub params: Vec<String>,             // required `just` parameters
}

pub struct ListeningPort {
    pub port: u16,
    pub address: IpAddr,
    pub pid: Option<u32>,
    pub started: Option<u64>,            // guards against PID reuse
    pub process: String,
    pub tab: Option<TabId>,
}

pub struct EnvEntry { pub key: String, pub state: EnvKeyState }
pub enum EnvKeyState { Set, Empty, Missing, NotInExample, NotExpanded }
```

- `App` gana `project: Option<Box<ProjectState>>` y `project_io: IoHandle`, que reutiliza el tipo de `src/api/io.rs` con otro nombre de hilo.
- `Tab` gana `task: Option<Box<TaskRun>>` (`key`, `command`, `started`). Así el estado de una tarea sobrevive al panel y se libera con su terminal.
- `ToolsTab` gana `Project`. `SettingsPage` no cambia.
- `PaletteState` gana `mode`, `index`, `recents` y `form`. `PaletteKind` gana `File`, `Command`, `Task`, `Run` y `Create`.
- `Resolver` gana un constructor sin `ApiProject` y el ámbito `Scope::EnvFile`.
- `config.json` solo gana las dos acciones de `keybindings`. `CONFIG_VERSION` no cambia.

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/project/mod.rs` | `ProjectState`, creación, liberación y generaciones |
| `src/project/commands.rs` | Comandos guardados: carga, guardado, mover y copiar |
| `src/project/tasks.rs` | Lectura de las cuatro fuentes |
| `src/project/ports.rs` | Puertos, procesos y matar, con `cfg` por sistema |
| `src/project/env.rs` | Lectura, comparación y referencias por shell |
| `src/project/recent.rs` | `quick-open.json` |
| `src/ui/project/` | Las cuatro secciones |
| `src/app/project_ui.rs`, `src/app/palette_ui.rs` | Integración con `App`; `palette_ui.rs` recibe el código de la paleta que hoy está en `src/app.rs` |
| `src/app/bench_project_ui.rs` | Escenario `--bench project` |

**Dependencias nuevas: ninguna.** `windows-sys` activa las features `Win32_NetworkManagement_IpHelper` y `Win32_Networking_WinSock`.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features`.

1. **Línea base.** Compilar la última versión publicada en release. Medir `--bench perf` (6 veces), `--bench` (3), `--bench typing` (3), `--bench files` (3) y el tamaño del binario. Registrar en `docs/PERFORMANCE.md`.
2. **Mover la paleta** de `src/app.rs` a `src/app/palette_ui.rs`, sin cambios de comportamiento.
3. **Hilo `project-io`** y lista de temas fuera del hilo de UI.
4. **Modal nuevo** con modos, botones directos y navegación con teclado. El modo Actions conserva todas las entradas actuales y añade las páginas de Settings.
5. **Modo Files** y acción `quick_open`, con un índice propio que se cancela y se libera al cerrar. Test: usar a la vez el filtro de Files y el buscador.
6. **Recientes:** `src/project/recent.rs`, grupos con el campo vacío y **Clear Recent Items**.
7. **Modo Create**, con las rutas intermedias y la fila de crear cuando nada coincide. Tests de `..`, rutas absolutas, archivo existente y separadores de Windows.
8. **Modo Run**, con destino enfocado o nuevo, historial y `Ctrl+Enter`.
9. **Pestaña Project vacía** con sus cuatro secciones y su ciclo de vida. Test: con la pestaña cerrada `App.project` es `None`.
10. **Comandos guardados:** almacenamiento, edición, ámbitos y mover al repo.
11. **Variables en comandos:** formulario, vista previa, confirmación de los comandos del repo y entradas en la paleta.
12. **Lectura de tareas** con fixtures en `tests/fixtures/project/` para las cuatro fuentes.
13. **Ejecutar tareas:** terminal por tarea, estado, **Stop**, **Restart** y el caso sin integración.
14. **Puertos en Windows**, con terminal dueña, refresco cada 3 s y sus condiciones de parada.
15. **Puertos en Linux y macOS.** Tests de los lectores con texto de ejemplo y uno en vivo con un `TcpListener` propio en cada sistema.
16. **Matar procesos**, con confirmación, comprobación de PID y lista de protegidos.
17. **Sección Environment:** lectura, comparación, mostrar, copiar y selector.
18. **`{{env.X}}` en comandos**, con la referencia de cada shell y `WSLENV`. Tests por shell con espacios, `$`, comillas y `%` en el valor.
19. **`{{env.X}}` en endpoints**, con autocompletado y ocultación en historial y cURL.
20. **`--bench project`**, medición final con los binarios alternados, documentación y release v1.8.0.

---

## Criterios de aceptación

### Rendimiento

Máquina de referencia, Windows, binario release. Medianas de ejecuciones alternadas frente a la línea base del paso 1.

- [ ] El binario crece ≤ 700 KB (716 800 B) y `Cargo.lock` no tiene crates nuevos. _No cumple: +798 720 B (41 783 296 → 42 582 016). `Cargo.lock` sin crates nuevos._
- [x] `first_frame_ms` ≤ +5 % (6 ejecuciones alternadas). _−2,5 %._
- [x] `idle_rss_bytes` e `idle_private_bytes` ±2 %. _+0,1 % y −0,4 %._
- [x] `idle_threads` igual que antes. _29 = 29._
- [ ] `idle_redraws` = 0 con la configuración por defecto. _Sin medir con la configuración por defecto. Con la del usuario (medidores activos): 2, antes 3._
- [x] `idle_cpu_pct` ≤ +0,1 puntos. _2,03 → 1,56._
- [x] `key_to_present_editor_ms_p99` y `key_to_present_classic_ms_p99` ≤ +5 %. _Editor −7 %, classic +3,4 %._
- [ ] `mb_per_s` ≥ −2 % e `index_50k_ms` ≤ +5 %. _`mb_per_s` +1,4 % (6 alternadas). `index_50k_ms` +5,4 % en 4 alternadas, dos de ellas con la máquina cargada: sin confirmar._

`--bench project`, con un proyecto de 50 000 archivos:

- [x] De `Ctrl+P` al modal en pantalla: ≤ 16 ms. _8,6 ms._
- [x] Primeros resultados del índice: ≤ 100 ms. _32,7 ms._
- [x] Escribir en modo Files con el índice completo: p99 del fotograma < 8 ms. _1,6 ms._
- [x] Cerrar el buscador libera el índice y no deja un recorrido en marcha. _Verificado por código: soltar el estado cancela el recorrido._
- [x] Abrir la pestaña Project: fotograma más largo ≤ 8 ms. _4,5 ms._
- [x] Pestaña abierta y sin cambios durante 10 s, con Ports visible: 0 redibujados.
- [ ] Un escaneo de puertos por defecto consume ≤ 20 ms de CPU en Windows y Linux. _Windows: 17,2 ms y 20,3 ms en dos ejecuciones. Linux sin medir._
- [x] Con Ports plegado o la ventana minimizada: 0 escaneos en 10 s.
- [ ] 10 s después de cerrar la pestaña no existe el hilo `project-io` y el RSS está a ≤ +5 MB del reposo. _Sin hilo `project-io`; RSS +4,1 MB y +6,1 MB en dos ejecuciones._
- [x] Entre el segundo y el décimo ciclo de abrir y cerrar, el RSS crece ≤ 1 MB. _0,85 MB y 0,23 MB._

### Buscador

- [ ] `Ctrl+P` abre el modo Files desde el prompt de bash, desde vim y desde el editor de archivos. El shell y vim no reciben la tecla. _Sin probar a mano._
- [ ] Con `"quick_open": null`, `Ctrl+P` en bash vuelve a dar el comando anterior. _Sin probar a mano._
- [ ] Escribir parte de un nombre y pulsar `Enter` abre ese archivo. Repetirlo enfoca la ventana y no la duplica. _Sin probar a mano._
- [ ] Todas las entradas que tenía `Ctrl+Shift+P` siguen ahí y funcionan. _Sin probar a mano._
- [ ] Con el campo vacío se ven los recientes en el orden de A.5, y sobreviven a un reinicio. _Tests del orden y de la persistencia; la pantalla sin probar._
- [ ] Todo el modal se puede usar sin ratón, incluidos los cinco botones. _Test de los botones con teclado; el resto sin probar a mano._
- [ ] **New File** con `a/b/c.txt` crea las dos carpetas y abre el archivo. Con `../x.txt` no crea nada y muestra el motivo. _Test del rechazo de rutas fuera del proyecto; la pantalla sin probar._
- [ ] **New File** con un archivo existente lo abre y su contenido no cambia. _Test de que el contenido no cambia; la apertura sin probar._
- [ ] `!echo hola` y `Enter` lo ejecuta en la terminal enfocada. Con esa terminal ocupada abre una nueva. _Sin probar a mano._
- [ ] Un texto a medio escribir en el editor de entrada sigue ahí después de ejecutar un comando desde el buscador. _Sin probar a mano._

### Panel

- [ ] Cambiar el foco a una terminal de otro proyecto actualiza las cuatro secciones. _Sin probar a mano._
- [ ] Un comando guardado con dos variables las pide, muestra el comando final y lo ejecuta, desde el panel y desde la paleta. _Tests del formulario; el flujo sin probar._
- [ ] **Move to repository** crea `.xlr8/commands.json`. Otro equipo con el repo ve el comando y tiene que confirmarlo la primera vez. _Test del movimiento; la confirmación en otro equipo sin probar._
- [x] Las cuatro fuentes de tareas aparecen en un proyecto de prueba, y con `pnpm-lock.yaml` el script se lanza con `pnpm`. _Tests con el proyecto de prueba._
- [ ] Ejecutar, parar y reiniciar un servidor de desarrollo funciona con un clic en cada acción y deja el puerto libre al parar, en PowerShell, bash y zsh. _Sin probar a mano._
- [ ] Una tarea que sale con código 1 muestra ese código. _Sin probar a mano._
- [ ] El puerto de un servidor lanzado en xlr8 aparece en ≤ 4 s con su proceso y su terminal, en Windows, Linux y macOS. _Test en vivo solo en Windows._
- [ ] **Kill process** no hace nada sin confirmar, libera el puerto al confirmar y no actúa si el PID ya es de otro proceso. _Test de procesos protegidos y PID reutilizado; el flujo sin probar._
- [ ] Ninguna clave de `.env` muestra su valor al abrir el panel. Mostrar una no muestra las demás. _Sin probar a mano._
- [x] Quitar una clave que está en `.env.example` la muestra como **Missing**. _Test de la comparación._
- [ ] Un comando con `{{env.TOKEN}}` recibe el valor correcto, y este no aparece en la pantalla, en el historial de xlr8, en `session.json` ni en el log. _Test del valor por shell; pantalla, historial, `session.json` y log sin revisar._
- [x] Un endpoint con `{{env.TOKEN}}` envía el valor, y el historial de respuestas y **Copy as cURL** guardan `{{env.TOKEN}}`. _Test._
- [ ] A su ancho mínimo, el panel muestra las cinco pestañas sin cortar ninguna. _Mínimo subido a 280 px; sin revisar en pantalla._
- [ ] CI pasa en Windows, Ubuntu y macOS, y el test en vivo de puertos corre en los tres. _Sin push todavía._

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** una sola spec para el panel y el buscador. Se recomendó dividirla en dos. El plan deja el buscador listo en el paso 8, antes del panel.
- **Sí:** `Ctrl+P` gana siempre a bash y a las apps de pantalla completa. Se puede desactivar.
- **Sí:** modal estilo Spotlight con botones directos y con archivos, acciones, comandos y terminales recientes.
- **Sí:** crear archivos escribiendo la ruta en el modal.
- **Sí:** ejecutar en la terminal enfocada y, si está ocupada, en una nueva.
- **Sí:** comandos de proyecto en local, con opción de repo.
- **Sí:** una terminal por tarea.
- **Sí:** puertos de xlr8 por defecto y **Show all** para el resto.
- **Sí:** `{{env.NOMBRE}}` con prefijo. No choca con las variables del cliente de APIs.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** liberar el índice de archivos al cerrar el buscador. **No:** dejarlo en memoria para la siguiente vez. Se reconstruye por lotes y los primeros resultados llegan enseguida.
- **Sí:** ampliar la paleta actual. **No:** una segunda paleta, que duplicaría código y peso.
- **Sí:** el modo Actions no busca archivos. Construir el índice en cada `Ctrl+Shift+P` gastaría CPU sin pedirlo.
- **Sí:** leer los archivos de tareas como texto. **No:** `cargo metadata`, `just --list` ni `make -p`, que lanzan procesos y pueden ejecutar código del proyecto.
- **Sí:** volver a leer tareas y `.env` al abrir la sección, cambiar de carpeta o terminar un comando. **No:** un vigilante de archivos.
- **Sí:** `lsof` y `ps` en macOS. **No:** `libproc` con estructuras propias, que es más código `unsafe` para el mismo dato.
- **No:** el crate `sysinfo`. Las API que faltan ya están en `windows-sys` y en `/proc`.
- **Sí:** pasar los valores de `.env` por el entorno de una terminal nueva. **No:** escribirlos en el comando, porque quedarían en la pantalla, en el historial del shell y en la sesión guardada.
- **Sí:** insertar las variables normales sin comillas añadidas, con vista previa. Entrecomillar por adivinación rompe comandos válidos.
- **Sí:** confirmar los comandos que vienen de un repo. Un repo clonado no es de confianza.
- **Sí:** matar solo el proceso elegido. Matar el árbol puede cerrar más de lo que se ve.
- **No:** página nueva en Settings. No hay nada que configurar aparte de los atajos.

---

## Desviaciones aprobadas y estado del cierre

- El índice del buscador usa su propia instancia de `fs-worker`, que se libera al cerrarlo, en lugar de compartir la del explorador.
- Los archivos recientes solo cuentan los del proyecto de la terminal enfocada.
- **Run in focused terminal** entra en la carpeta de la tarea con `pushd` o un subshell cuando hace falta.
- Borrar un comando y cerrar una terminal se confirman con un segundo clic.
- En el modelo de datos, las respuestas del panel se descartan por generación y las del buscador por raíz.
- El ancho mínimo del panel de herramientas sube a 280 px para que quepan las cinco pestañas.
- `website/src/config/release.ts` sigue en 1.7.1 hasta publicar el tag, para no enlazar descargas que aún no existen.
- Sale como v1.8.0 y la SPEC 30 pasa a v1.9.0: se intercambiaron porque esta se implementó antes (ver Riesgos).
- El binario crece 798 720 B, por encima del límite de 716 800 B.
- Los criterios sin marcar quedan pendientes de verificación manual, de CI o de repetir la medición.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Una sola release grande, con mediciones mezcladas. | Cada paso compila y funciona solo. `--bench perf` se repite al terminar los pasos 8, 13 y 17. |
| `Ctrl+P` deja de llegar a vim, Emacs y otras TUIs. | Se puede reasignar o desactivar. Se anota en `CHANGELOG.md`, en `docs/shortcuts.md` y en el blog. |
| Filtrar 50 000 rutas por tecla supera los 8 ms. | Se filtra sobre el resultado anterior cuando la consulta se alarga. Si no basta, el filtrado pasa a `fs-worker`. |
| `fs-worker` solo mantiene un índice a la vez y lo comparten Files y el buscador. | Cada uno tiene su propia generación. El paso 5 lo cubre con un test. |
| Un proceso intermedio muere y se pierde la relación entre el puerto y su terminal. | Los puertos vistos en la salida siguen unidos a su terminal. El resto aparece con **Show all**. |
| `npm.cmd` en Windows pregunta «Terminate batch job (Y/N)?» al parar. | La secuencia de `src/shutdown.rs` ya envía un segundo `Ctrl+C`. El paso 13 lo prueba con `npm` y `pnpm`. |
| El programa lanzado imprime su propio secreto. | xlr8 no puede evitarlo. Se documenta en `docs/project-panel.md`. |
| Cerrar el panel no devuelve toda la memoria, como pasó en las SPEC 28 y 29. | El límite es ≤ +5 MB y un criterio aparte comprueba que no crece con cada ciclo. |
| La SPEC 30 aún no está implementada. | Esta no depende de ella. Si se adelanta, se intercambian las versiones y la línea base es la última publicada. |

---

## Qué **no** entra en esta spec

- Docker, variables del sistema operativo y tareas programadas.
- Búsqueda de texto en el proyecto, símbolos y `archivo:línea`.
- Editar `.env` desde el panel o expandir `${OTRA}`.
- Más gestores de tareas.
- Puertos UDP, consumo por proceso y procesos dentro de WSL o SSH.
- Comandos guardados en Remote o en exportar ajustes.

Cada una, si llega, va en su propia spec.
