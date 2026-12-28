# SPEC 43 — Optimización de consumo y Source Control instantáneo

> **Estado:** Implementado  
> **Tipo:** Rendimiento  
> **Tamaño:** Grande  
> **Versión actual:** v1.16.0  
> **Versión objetivo:** v1.16.1  
> **Depende de:** SPEC 17 (control de versiones), SPEC 40 (hunks en diffs editables), SPEC 42 (extensiones y su medición)  
> **Dependencias nuevas:** —  
> **Rama:** —  
> **Creada:** 2026-12-26  
> **Aprobada:** 2026-12-26  
> **Implementada:** 2026-12-27  
> **Plan:** [SPEC-PLAN](../docs/SPEC-PLAN.md)  
> **Objetivo:** Cada interacción gasta un trabajo de GPU y CPU acotado y medido, y las acciones de Source Control se ven al instante y se confirman por detrás.

---

## Por qué

**Consumo.** Al hacer clic o usar algunas funciones, la GPU llega al 20 % y el procesador al 10 %. Hoy ningún bench mide la GPU ni el gasto por interacción, así que no se sabe qué acción lo provoca.

**Source Control.** Stage, discard, commit y el refresco se sienten lentos frente a VS Code. La causa está en el código. Tras un stage de un archivo, con una sola carpeta abierta, se ejecuta en serie:

| Paso | Procesos `git` | Tiempo medido suelto en este repo |
| --- | --- | --- |
| `git add` | 1 | sin medir |
| Espera fija de `git-worker` (`DEBOUNCE`) | 0 | 150 ms |
| `query_status` de cada carpeta abierta | 2 por carpeta | 101 + 96 ms |
| `query_changes` | 4 | 77 + 99 + 88 + 101 ms |
| `query_repo_info` | 7 (incluye otro `status` y otro `rev-parse`) | de 73 a 101 ms cada uno |

Son 14 procesos y más de 1 s (suma de medidas sueltas; el recorrido completo lo mide el paso 2). Además:

- En Windows, `git` del PATH es el lanzador `cmd\git.exe`. `git --version` tarda 74 ms con él y 36 ms con `mingw64\bin\git.exe`.
- El comentario de `refresh_all_git_statuses` dice que el panel se refresca primero. `worker_loop` hace lo contrario: antes atiende el estado de todas las pestañas.
- Las páginas del grafo, los push y los stage comparten la cola de `scm-worker`. Un stage hecho durante un push espera a que termine.
- `GitCmd::execute` comprueba si el proceso terminó cada 10 ms, y en Windows esa espera puede durar más.

---

## Alcance

**Dentro**

- `--bench interact`: gasto de GPU y CPU de cada interacción. `--bench scm`: latencia y número de procesos de cada acción de Source Control.
- Corrección, por orden de impacto medido, de lo que supere los límites de esta spec.
- Source Control optimista: stage, unstage, discard, hunks y commit se ven en el siguiente fotograma, con reconciliación y vuelta atrás.
- Menos procesos `git` por acción, en paralelo donde se pueda, y refresco solo de lo que cambió.
- Push y fetch en una cola propia.
- Lo pendiente de la sección 43 de `docs/ROADMAP.md`: memoria en reposo, redibujado parcial, memoria al cerrar SQL, SSH y navegador, tamaño del binario y mediciones sin hacer.
- Resultados en `docs/PERFORMANCE.md`, con las extensiones activadas y desactivadas.

**Fuera**

- Cambiar de Vulkan a DirectX 12.
- Quitar funciones, formatos, gramáticas o FTS5 de SQLite.
- Sustituir el `git` de línea de comandos por una biblioteca.
- Mostrar en el grafo un commit que git aún no ha confirmado: no tiene hash.
- Push, pull, sync, checkout, merge, rebase y stash optimistas. Dependen de la red o de conflictos; siguen con su indicador de progreso.
- Opciones nuevas en `config.json`.
- Rediseñar la web o sus benchmarks: SPEC 44.

---

## Contexto del proyecto

- **Ejecutar git:** `GitCmd` en `src/scm/exec.rs`. Operaciones en `src/scm/ops.rs`, `patch.rs` y `remote.rs`. Cola en `src/scm/mod.rs`.
- **Lecturas:** `src/git.rs` (`worker_loop`, `query_status`, `query_changes`, `query_repo_info`). `src/remote/repo.rs` también usa `query_changes` y `query_status`: sus firmas se conservan.
- **Interfaz:** `src/app/scm_ui.rs` (`scm_send`, `on_scm_done`, `on_repo_info_updated`), `src/app/files_ui.rs` (`on_changes_updated`), `src/app/diff_ui.rs` (`refresh_diffs`, `stage_edited_hunk`) y `src/ui/scm/`.
- **Fotograma:** `src/app/frame_ui.rs` (`schedule_redraw`, `redraw`), `about_to_wait` en `src/app.rs`, `Renderer::render` en `src/renderer/mod.rs` y `UiDrawList` en `src/ui/primitives.rs`. `mark` y `snapshot` ya copian un tramo dibujado.
- **Medir:** `src/bench*.rs`, `src/app/bench_*.rs` y `scripts/bench-release.ps1`. `src/usage.rs` ya lee el % de GPU en Windows.
- **Tests:** `TempRepo` en `src/scm/testutil.rs` y la app sin ventana de `src/app/test_app.rs`.
- **Devolver memoria:** `give_back_after` en `src/extensions/memory.rs`.
- Nada bloqueante en el hilo de la interfaz. Sin `unwrap()` en rutas que pueden fallar. Código, textos y commits en inglés. Las ventanas de prueba van en el monitor izquierdo.

---

## Límites

Valores en la máquina de referencia, a 165 Hz, con la build de release y sin otros programas pesados.

### Consumo por interacción

La ventana de medida es 1 s desde la acción. «CPU» es tiempo de procesador de todo el proceso y «GPU» es tiempo de la GPU medido con marcas de tiempo.

| Grupo | Acciones de `--bench interact` | CPU | GPU |
| --- | --- | --- | --- |
| Clic y hover | pasar por 10 filas de Files, seleccionar un archivo, cambiar de pestaña, plegar una sección | ≤ 60 ms | ≤ 30 ms |
| Abrir una vista | paleta, Settings, Stats, Extensions, menú contextual, diff y archivo ya abiertos una vez, mostrar y ocultar el sidebar | ≤ 150 ms | ≤ 60 ms |
| Continuo, por fotograma | scroll del visor, scroll del terminal, arrastrar un divisor | ≤ 2 ms | ≤ 1 ms |
| Espera con spinner | 1 s con una operación en curso | ≤ 40 ms | ≤ 15 ms |
| Reposo | 30 s sin tocar nada | ≤ 0,5 % de un núcleo | 0 fotogramas |

- El % de GPU y CPU de Windows se publica con un techo orientativo: GPU ≤ 8 %, CPU ≤ 2 % del equipo. No suspende por sí solo, porque depende de la frecuencia de la GPU.
- La primera apertura de una vista o de un lenguaje se mide aparte y se publica sin límite.

### Source Control

Repositorio sintético: 2.000 archivos, 200 cambiados, 500 commits y un remoto local.

| Acción | Se ve (p95) | Confirmado por git (p95) | Procesos `git` |
| --- | --- | --- | --- |
| Stage o unstage de 1 archivo | ≤ 16 ms | ≤ 350 ms | ≤ 5 |
| Stage o unstage de 200 archivos | ≤ 16 ms | ≤ 500 ms | ≤ 5 |
| Stage, unstage o discard de un hunk | ≤ 16 ms | ≤ 450 ms | ≤ 6 |
| Discard de 1 archivo | ≤ 16 ms | ≤ 450 ms | ≤ 6 |
| Commit y amend, sin hooks | ≤ 16 ms | ≤ 700 ms | ≤ 7, y uno más si antes prepara todo |
| Refresh completo | — | ≤ 500 ms | ≤ 8 |
| Primera página del grafo | — | ≤ 250 ms | 1 |
| Push, pull y sync al remoto local | indicador ≤ 16 ms | se publica, sin límite | se publica |

### Memoria y binario

| Medida | v1.16.0 | Límite |
| --- | --- | --- |
| `idle_rss_bytes` | 250,7 MB | ≤ 200 MB |
| RSS 10 s después de cerrar las ventanas de SQL | +8,0 MB | ≤ +11 MB |
| RSS 10 s después de cerrar cuatro pestañas SSH | +9,5 MB | ≤ +11 MB |
| Procesos del navegador con su panel cerrado | sin medir | al menos un 15 % menos que con el panel abierto |
| `binary_bytes` | 46.602.752 B | ≤ 46.602.752 B |

### Si un límite no se cumple

La implementación se detiene antes de cerrar la spec y enseña la cifra, la causa y las opciones. El propietario decide. No se cambia un límite sin su respuesta.

---

## Solución técnica

### 1. Medir

**`--bench interact`** (`src/app/bench_interact.rs`, `src/bench_interact.rs`). Reproduce las acciones de la tabla con los mismos métodos que usan el ratón y el teclado. Cada acción se repite 5 veces y deja:

- `frames`, `cpu_ms`, `gpu_ms`, `gpu_pct` y `cpu_pct`;
- `rebuilt_glyphs` y `uploaded_bytes`, que distinguen reconstruir texto de subir datos;
- `threads`: los tres hilos con más CPU, por su nombre;
- `wakeups`: pasadas de `about_to_wait`.

El medidor de xlr8 reparte el % entre los 16 hilos del equipo. Un 10 % son 1,6 núcleos, más de lo que puede gastar el hilo de la interfaz solo. Por eso la medida va por hilo.

La GPU se mide con `wgpu::Features::TIMESTAMP_QUERY`. Se pide solo en `--bench interact` y si el adaptador la ofrece. Sin ella, `gpu_ms` es `null` y el informe lo dice.

**`--bench scm`** (`src/app/bench_scm.rs`, `src/bench_scm.rs`). Crea el repositorio sintético en la carpeta temporal y lo borra al terminar. Por cada acción mide:

- `visible_ms`: de la acción al `present()` que la muestra;
- `settled_ms`: hasta el `present()` con el estado que devolvió git;
- `git_processes`: los que registró Git Output.

En este bench, `request_git_for`, `refresh_all_git_statuses` y `request_changes` sí trabajan. En los demás siguen desactivados.

**`--bench perf`**: la ventana de reposo pasa de 5 a 30 s. Con 5 s, un tic del reloj ya son 0,3 puntos.

**`scripts/bench-release.ps1`** admite `interact`, `scm` y `throughput`. En `mb_per_s`, peor es menos. El parámetro nuevo `-SaveAs X.Y.Z` da nombre al archivo y a la comparación: la versión de `Cargo.toml` no cambia hasta cerrar la spec, y sin él la medida final pisaría la de v1.16.0.

### 2. Corregir el consumo por orden de impacto

Tras medir, `docs/PERFORMANCE.md` recibe una tabla con cada acción por encima del límite, su causa y la prueba. Las correcciones se aplican de mayor a menor gasto. Cada una se mide antes y después, y se retira si no mejora su cifra.

| Causa medida | Corrección |
| --- | --- |
| Fotogramas de más en fundidos | Los fundidos (`MotionKind::Fade`) avanzan como máximo a 60 fps. Los movimientos (`MotionKind::Move`) siguen a la frecuencia del monitor |
| Fotogramas sin cambio visible | `schedule_redraw` solo se llama si cambió algo que se dibuja: hover, selección, texto o tamaño |
| Un panel entero por un cambio pequeño | Reutilización de paneles (punto 3) |
| Texto que se vuelve a componer | Ampliar la vida de la entrada en `TextCache`, o guardar el texto ya compuesto en el estado del panel |
| Subidas repetidas a la GPU | No subir un búfer cuyo contenido no cambió |
| Un hilo que despierta sin trabajo | Esperar un mensaje en vez de sondear |
| Trabajo repetido en un hilo auxiliar | Descartar las peticiones viejas de la misma vista y agrupar las seguidas |
| Listas calculadas en `begin_frame` | Calcularlas al cambiar su origen, no en cada fotograma |

Si una causa no está en la tabla, la implementación se detiene y pregunta.

**Medidor de la barra de estado** (`ui.show_app_usage`). En reposo, `UsageMonitor` envía un dato nuevo si cambia al menos 1 punto de CPU o de GPU, o 5 MB de memoria, y como máximo cada 5 s. Reposo es que no se haya dibujado ningún fotograma ajeno al medidor desde la última muestra. Si se dibuja por otro motivo, el medidor sigue a 1,5 s.

### 3. Redibujado parcial

**Fase A, siempre: reutilizar lo dibujado.**

```rust
/// The parts of the window that can be drawn again on their own.
pub enum Surface { Pane, TopBar, LeftPanels, RightPanels, StatusBar }

/// What the next frame has to draw again. `ALL` unless the caller knows better.
pub struct Dirty(u8);
```

- `schedule_redraw()` marca todo. Es el valor seguro: lo que no se adapte funciona como hoy.
- `schedule_redraw_of(Surface)` marca solo una parte. Lo usan la salida del terminal, la escritura, el parpadeo del cursor, el scroll, los spinners, el medidor y el hover.
- Cada superficie no marcada repite su `DrawSnapshot` y sus `HitRegion` del fotograma anterior. No vuelve a componer texto ni a recorrer listas.
- Se redibuja todo si cambia el tamaño, la escala, el tema, los márgenes o la fuente, si hay un menú, diálogo, tooltip, aviso o arrastre, si una animación mueve paneles, o si el atlas de glifos creció o se vació.
- Cada ventana separada tiene sus propias copias.

**Fase B, solo si tras la fase A alguna acción supera su límite de GPU.** Se dibuja en una textura propia que conserva el fotograma anterior, con recorte a las superficies marcadas, y se copia a la ventana. No se usa con la ventana translúcida. La textura se libera al minimizar. Si ninguna acción supera el límite de GPU, la fase B no se hace y se anota en el historial de la spec.

### 4. Ejecutar git más rápido

- **Sin lanzador en Windows.** Si `git` del PATH es `<raíz>\cmd\git.exe` o `<raíz>\bin\git.exe`, y existe `<raíz>\mingw64\bin\git.exe` (o `clangarm64`, o `mingw32`), se ejecuta ese. Se antepone al `PATH` del proceso `<raíz>\mingw64\bin` y `<raíz>\usr\bin`, para que hooks, filtros y `ssh` encuentren lo mismo. Se decide una vez por ejecución. Con otra instalación, o si no arranca, se usa `git` como hoy. Git Output sigue mostrando `git …`.
- **Sin esperas fijas.** `GitCmd::execute` espera el cierre de la salida del proceso en vez de dormir 10 ms. Si un hook deja la salida abierta, se sigue comprobando cada 10 ms.
- **Lecturas en paralelo.** Como máximo 4 procesos a la vez.
- **Raíz del repositorio guardada.** `rev-parse` se ejecuta una vez por carpeta. Se repite si cambia el `.git` más cercano, que se busca sin lanzar procesos.

### 5. Refrescar solo lo que cambió

```rust
pub enum RefreshScope {
    /// Stage, unstage, discard, hunks, .gitignore.
    Files,
    /// Commit, amend, undo.
    FilesAndHistory,
    /// Push, fetch, tags, remotes, branch rename or delete.
    Refs,
    /// Everything else, the Refresh button, focus and the end of a command.
    All,
}
```

| Lectura | `Files` | `FilesAndHistory` | `Refs` | `All` |
| --- | --- | --- | --- | --- |
| `status --porcelain=v2 --branch -z --untracked-files=all` | sí | sí | sí | sí |
| `diff --numstat -z --cached`, `diff --numstat -z` y `diff --numstat HEAD` | sí | sí | — | sí |
| `for-each-ref` de ramas, remotas y etiquetas, en una sola llamada | — | sí | sí | sí |
| `config --get-regexp` de remotos y `stash list` | — | — | solo `config` | sí |
| Primera página del grafo | — | si cambió | si cambió | si cambió |

- Un solo `status` da los cambios del panel, la cabecera del repositorio y el estado de cada pestaña del mismo repositorio. Ya no se lanza uno por carpeta.
- El panel visible va antes que las demás pestañas.
- Tras una acción propia se lee sin espera. Los avisos externos (disco, foco, fin de un comando) conservan los 150 ms.
- `RepoInfo` gana el hash de `HEAD` y el de cada rama. El grafo se recarga solo si cambian esos hashes, las etiquetas o el upstream.
- El grafo conserva sus filas, su scroll y los commits desplegados hasta que llega la página nueva. Pide tantas filas como tenía cargadas, con un máximo de 500.
- Tras una acción sobre archivos concretos, solo se recalculan los diffs abiertos de esos archivos.

### 6. Menos procesos por operación

| Operación | Hoy | Después |
| --- | --- | --- |
| Unstage | `rev-parse` y `restore` | `restore`. Solo si falla se comprueba si hay commits |
| Discard | 3 `ls-files` y `restore` | 1 `status` y `restore` |
| Hunk | `ls-files`, `diff` y `apply` | `diff` y `apply`. `ls-files` solo si el diff sale vacío |
| Stage de un hunk sin cambios por guardar | Recalcula el diff y luego hace lo anterior | Se envía directo: `apply_hunk` ya comprueba que el hunk coincide |
| Pull | `config`, `rev-parse` y `pull`, en serie | Las dos lecturas a la vez y después `pull` |
| Sync | `pull` y siempre `push` | `push` solo si queda algo por subir |

### 7. Colas

`ScmWorker` pasa a tener tres colas, cada una con su hilo, que se crea al usarla:

| Cola | Operaciones |
| --- | --- |
| `Index` | Todo lo que escribe en el repositorio local, y además pull y sync |
| `Network` | Push, fetch, publicar y push de etiquetas |
| `Read` | Páginas del grafo, archivos de un commit y de un stash |

- Pull y sync esperan a que la cola `Network` quede libre y la bloquean mientras duran.
- Commit & Push envía primero el commit. Si sale bien, envía el push como operación aparte. Si falla el push, el commit se conserva y el aviso habla solo del push. Commit & Sync hace lo mismo con sync.
- `cancel` actúa sobre la cola que ejecuta esa operación.
- **Si falla una operación de `Index`, las que ya esperaban detrás en ese repositorio no se ejecutan** y responden `ScmError::Skipped`. Sin esto, un commit pulsado justo después de un stage fallido guardaría un contenido distinto del que se veía.

### 8. Interfaz optimista

`src/scm/optimistic.rs` (nuevo), sin dependencias de la interfaz:

```rust
pub enum OptimisticOp {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard(Vec<String>),
    DiscardAll,
    Commit { stage_all: bool },
}

pub struct Optimistic {
    /// The last answer of git.
    confirmed: RepoChanges,
    /// Oldest first. `settles_at` is the generation of the refresh that
    /// followed its success.
    pending: Vec<PendingOp>,
}
```

- `App.changes` es siempre `confirmed` con las operaciones pendientes aplicadas encima. El resto del código lo lee igual que hoy.
- Aplicar una operación es una función pura y repetible: hacerlo sobre un estado que ya la incluye no cambia nada.
- **Éxito:** la operación sigue aplicada hasta que llega una lectura pedida después de que terminara. Entonces se retira y manda git.
- **Fallo:** se retira la operación, junto con las que respondieron `Skipped`. Lo que se ve vuelve a `confirmed` con las que queden, y se pide una lectura.
- Una lectura pedida antes de que la operación terminara actualiza `confirmed`, pero no la retira. Así ninguna fila parpadea.

**Reglas al aplicar**

| Operación | Efecto en la lista |
| --- | --- |
| Stage | Lo no preparado pasa a preparado. Sin seguimiento → `A`. Un añadido que se borra desaparece. Los conflictos no se tocan |
| Unstage | Lo contrario. `A` vuelve a sin seguimiento. Un renombrado se separa en borrado y archivo nuevo |
| Discard | Desaparece el lado no preparado. Los conflictos quedan |
| Commit | Desaparece lo preparado. Con `stage_all`, todo |

Los `+N −M` que se unen se suman hasta que git responde. La selección sigue al archivo a su nueva sección.

**Commit.** El mensaje y los archivos preparados desaparecen al pulsar, y el botón muestra «Committing…». Si falla:

- los archivos vuelven;
- el mensaje vuelve al cuadro si sigue vacío;
- si ya hay otro texto, se conserva y el aviso ofrece **Restore Message**, que cambia uno por otro.

Con filas en Merge Changes, el commit no es optimista.

**Hunks.** El hunk pulsado se atenúa y pierde sus botones en el siguiente fotograma. Los demás siguen activos:

- Los hunks pulsados seguidos se ponen en cola. `hunk_to_stage` pasa de guardar uno a guardar varios.
- Al enviar uno, su `HunkRange` se corrige con las líneas que movieron los anteriores del mismo archivo.
- Si falla, recupera su aspecto. Con `HunkMismatch` se mantiene el aviso «Hunk changed, refreshing».

**Avisos de fallo.** `<Verbo> failed: <motivo>`, con **Show Output**. Si arrastró a otras, se añade: `N actions after it were not run.` Solo sale un aviso.

Los diálogos de confirmación y el de guardar antes no cambian.

### 9. Memoria y binario

- **Desglose primero.** `--bench perf` añade el RSS tras crear la instancia de wgpu, el dispositivo, las fuentes, la ventana y el primer fotograma. La tabla va a `docs/PERFORMANCE.md`.
- **Reservas de la GPU.** Se prueba `wgpu::MemoryHints::MemoryUsage` en lugar de `Performance`. Se conserva si baja el RSS y no empeora la latencia de tecla ni el scroll.
- **Fuentes y cachés.** Según el desglose: cargar las fuentes del sistema una sola vez y compartirlas con `src/media/svg.rs`, y soltar los datos que solo se usan al arrancar.
- **Al cerrar.** `give_back` se llama también al cerrar la última ventana de SQL, de API o de SSH, un diff o un archivo de más de 1 MB, y Settings. Como máximo una vez cada 10 s y fuera del hilo de la interfaz.
- **Navegador en reposo.** Al ocultar su panel en Windows, la página pasa a `MemoryUsageLevel::Low`, que `wry` 0.57 ya ofrece. Al mostrarlo vuelve a `Normal`. La página no se recarga. En Linux y macOS no cambia nada.
- **Binario.** Se mide el tamaño por dependencia. `opt-level = "s"` se aplica solo a las que no intervienen en el dibujo, el terminal, el editor, el resaltado, la búsqueda ni SQL.

---

## Plan de implementación

Cada paso deja la aplicación funcionando y es un commit. En cada uno: `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` y `cargo test`.

- [x] **Paso 1: Bench de interacciones**
  - Archivos: `src/bench_interact.rs` (nuevo), `src/app/bench_interact.rs` (nuevo), `src/bench.rs`, `src/main.rs`, `src/app/bench_run.rs`, `src/app/bench_perf.rs`, `src/app.rs`, `src/renderer/mod.rs`, `src/usage.rs`.
  - Hacer: `--bench interact` con las acciones y campos del punto 1. Reposo de 30 s y desglose de RSS en `perf`. Antes de compilar, guardar la build de v1.16.0 fuera de `target/`, para el paso 16.
  - Comprobar: el informe trae todas las acciones, con `gpu_ms` numérico en la máquina de referencia.
  - Cubre: AC-1
  - Commit: `feat(bench): measure the GPU and CPU of each interaction`

- [x] **Paso 2: Bench de Source Control y línea base**
  - Archivos: `src/bench_scm.rs` (nuevo), `src/app/bench_scm.rs` (nuevo), `src/bench.rs`, `src/main.rs`, `src/app.rs`, `src/app/files_ui.rs`, `scripts/bench-release.ps1`, `docs/bench/v1.16.0.json`, `docs/PERFORMANCE.md`.
  - Hacer: `--bench scm`, los tipos nuevos y `-SaveAs` en el script. Medir `interact`, `scm` y `perf` con el código sin optimizar y guardarlo en `v1.16.0.json`. `interact`, además, con `--extensions none` y `all`. Escribir la tabla de causas del punto 2.
  - Comprobar: cada acción por encima de su límite tiene causa y prueba.
  - Cubre: AC-1, AC-2, AC-3
  - Commit: `feat(bench): measure Source Control and record the baseline`

- [x] **Paso 3: Ejecutar git sin lanzador ni esperas**
  - Archivos: `src/scm/exec.rs`.
  - Hacer: el punto 4, salvo la raíz guardada. Tests con un hook de `pre-commit`, un filtro `clean` y un hook que deja un proceso vivo.
  - Comprobar: `cargo test scm::exec`.
  - Cubre: AC-4
  - Commit: `perf(scm): run git without its launcher and without polling`

- [x] **Paso 4: Una sola lectura del repositorio**
  - Archivos: `src/git.rs`, `src/event.rs`, `src/app.rs`, `src/app/files_ui.rs`, `src/app/scm_ui.rs`, `src/app/user_events.rs`.
  - Hacer: `RefreshScope`, lecturas en paralelo, raíz guardada, panel visible primero y sin espera tras una acción propia. `query_changes` y `query_status` conservan su firma.
  - Comprobar: `cargo test git::`.
  - Cubre: AC-5, AC-6
  - Commit: `perf(git): read each repository once and only what changed`

- [x] **Paso 5: Grafo y diffs sin recargas completas**
  - Archivos: `src/git.rs`, `src/app/scm_ui.rs`, `src/app/diff_ui.rs`, `src/ui/scm/graph.rs`.
  - Hacer: hashes en `RepoInfo`, recarga del grafo sin vaciarlo y diffs solo de los archivos afectados.
  - Comprobar: `cargo test graph` y `cargo test diff_ui`.
  - Cubre: AC-7
  - Commit: `perf(scm): keep the graph and the diffs that did not change`

- [x] **Paso 6: Menos procesos por operación**
  - Archivos: `src/scm/ops.rs`, `src/scm/patch.rs`, `src/scm/remote.rs`, `src/app/diff_ui.rs`.
  - Hacer: la tabla del punto 6.
  - Comprobar: `cargo test scm::`, con los casos actuales de rama sin commits, enlaces, conflictos y archivos ignorados sin cambios.
  - Cubre: AC-5
  - Commit: `perf(scm): fewer git processes per operation`

- [x] **Paso 7: Tres colas**
  - Archivos: `src/scm/mod.rs`, `src/scm/ops.rs`, `src/app/scm_ui.rs`.
  - Hacer: el punto 7, con `ScmError::Skipped` y Commit & Push en dos operaciones.
  - Comprobar: `cargo test scm::tests`.
  - Cubre: AC-8, AC-9, AC-10
  - Commit: `perf(scm): push and fetch no longer hold the other actions`

- [x] **Paso 8: Modelo optimista**
  - Archivos: `src/scm/optimistic.rs` (nuevo), `src/scm/mod.rs`.
  - Hacer: `Optimistic` y sus reglas, con tests puros. Aún sin usar en la interfaz.
  - Comprobar: `cargo test optimistic`.
  - Cubre: AC-11, AC-12
  - Commit: `feat(scm): model of the changes git has not confirmed`

- [x] **Paso 9: Stage, unstage y discard optimistas**
  - Archivos: `src/app.rs`, `src/app/scm_ui.rs`, `src/app/files_ui.rs`, `src/ui/scm/view.rs`.
  - Hacer: `App.changes` sale de `Optimistic`. Avisos de fallo del punto 8. Las filas y secciones ya no muestran spinner en estas acciones.
  - Comprobar: tests con `test_app.rs`: éxito, fallo, varias seguidas y lectura vieja en medio.
  - Cubre: AC-13, AC-14, AC-15
  - Commit: `feat(scm): show stage, unstage and discard at once`

- [x] **Paso 10: Commit optimista**
  - Archivos: `src/app/scm_ui.rs`, `src/ui/scm/message.rs`, `src/ui/toast.rs`, `src/ui/scm/view.rs`.
  - Hacer: vaciar al pulsar, restaurar al fallar y **Restore Message**.
  - Comprobar: tests con un hook que rechaza el commit, con el cuadro vacío y con otro mensaje escrito.
  - Cubre: AC-16, AC-17
  - Commit: `feat(scm): show a commit at once and bring it back if it fails`

- [x] **Paso 11: Hunks optimistas**
  - Archivos: `src/scm/patch.rs`, `src/app/scm_ui.rs`, `src/app/diff_ui.rs`, `src/ui/viewer/diff.rs`.
  - Hacer: atenuar, cola de hunks y corrección de `HunkRange`.
  - Comprobar: test que prepara tres hunks seguidos del mismo archivo sin esperar, y otro que los quita.
  - Cubre: AC-18
  - Commit: `feat(scm): stage several hunks without waiting`

- [x] **Paso 12: Quitar fotogramas y trabajo de más**
  - Archivos: `src/ui/anim.rs`, `src/ui/state.rs`, `src/usage.rs` y los que señale la tabla de causas.
  - Hacer: fundidos a 60 fps, medidor en reposo y las correcciones del punto 2 que tengan una causa medida. Un commit por corrección si son varias, con su antes y después en el mensaje.
  - Comprobar: `--bench interact` de las acciones afectadas.
  - Cubre: AC-19, AC-20, AC-21
  - Commit: `perf(ui): draw fewer frames for the same motion`

- [x] **Paso 13: Reutilizar los paneles que no cambian**
  - Archivos: `src/app/frame_ui.rs`, `src/app/frame_chrome_ui.rs`, `src/app/frame_panes_ui.rs`, `src/app/detach_ui.rs`, `src/ui/primitives.rs`, `src/renderer/mod.rs`.
  - Hacer: la fase A del punto 3. Si después alguna acción supera su límite de GPU, la fase B en otro commit: `perf(renderer): draw only the part of the window that changed`.
  - Comprobar: test que compara un fotograma parcial con uno completo del mismo estado, por cada `Surface`.
  - Cubre: AC-19, AC-22
  - Commit: `perf(ui): reuse the panels that did not change`

- [x] **Paso 14: Memoria**
  - Archivos: `src/renderer/mod.rs`, `src/renderer/fonts.rs`, `src/media/svg.rs`, `src/extensions/memory.rs`, `src/app/sql_ui.rs`, `src/app/api_ui.rs`, `src/app/ssh_ui.rs`, `src/app/browser_ui.rs`, `src/app/viewer_ui.rs`, `src/app/settings_ui.rs`, `src/app/bench_extensions_ui.rs`.
  - Hacer: el punto 9, salvo el binario. `--bench extensions` mide también el navegador con el panel cerrado.
  - Comprobar: `--bench perf`, `sql`, `ssh` y `extensions`.
  - Cubre: AC-23, AC-24, AC-25
  - Commit: `perf(memory): reserve less and give back what closes`

- [x] **Paso 15: Binario**
  - Archivos: `Cargo.toml`, `docs/PERFORMANCE.md`.
  - Hacer: tamaño por dependencia y `opt-level = "s"` donde lo permite el punto 9.
  - Comprobar: `cargo build --release` y tamaño del ejecutable.
  - Cubre: AC-26
  - Commit: `perf(build): keep the binary under its size of v1.16.0`

- [x] **Paso 16: Medidas finales y documentación**
  - Archivos: `docs/bench/v1.16.1.json` (nuevo), `docs/PERFORMANCE.md`, `docs/source-control.md`, `docs/manual-tests.md`.
  - Hacer, con la máquina libre:
    - `.\scripts\bench-release.ps1 -SaveAs 1.16.1 -Kinds perf,files,typing,interact,scm`.
    - `throughput` tres veces por build, alternando con la de v1.16.0 guardada en el paso 1. `v1.16.0.json` no tiene esa cifra.
    - `interact` con `--extensions none` y `all`.
    - Lo pendiente del roadmap: `--bench files`, `context_menu_open_ms`, VRAM de imágenes, `idle_cpu_pct` y exportación de SQL.
    - Explicar en `source-control.md` las colas, lo que se ve antes de que git confirme y la vuelta atrás.
  - Cubre: AC-2, AC-3, AC-19 a AC-30
  - Commit: `docs(performance): results of SPEC 43`

---

## Criterios de aceptación

**Medición**

- [x] **AC-1** (bench): `--bench interact` y `--bench scm` escriben un informe con todas las acciones de «Límites», sin `null` en la máquina de referencia.
- [x] **AC-2** (manual): `docs/PERFORMANCE.md` tiene, por cada corrección de consumo, su causa y su cifra antes y después.
- [x] **AC-3** (bench): `docs/PERFORMANCE.md` tiene `interact` con las extensiones activadas y desactivadas.

**Source Control**

- [x] **AC-4** (test): sin el lanzador, un hook de `pre-commit`, un filtro `clean` y `ssh` se encuentran igual que con él. Si el ejecutable directo no existe, se usa `git`.
- [x] **AC-5** (test): cada acción lanza como máximo los procesos de su tabla, contados en Git Output.
- [x] **AC-6** (test): con tres pestañas en carpetas del mismo repositorio, un refresco lanza un solo `status` y las tres reciben su estado.
- [x] **AC-7** (test): un stage no recarga el grafo ni los diffs de otros archivos. Un amend sí recarga el grafo, sin dejarlo vacío mientras tanto.
- [x] **AC-8** (test): con un push en curso, un stage termina antes que el push.
- [x] **AC-9** (test): si falla un stage con un commit en cola detrás, el commit no se ejecuta y `HEAD` no cambia.
- [x] **AC-10** (test): en Commit & Push con un push que falla, el commit queda hecho, el mensaje no vuelve y el aviso nombra solo el push.
- [x] **AC-11** (test): cada `OptimisticOp`, aplicada a un repositorio de prueba, da las mismas filas y estados que git tras la operación real. Los `+N −M` y la detección de renombrados quedan fuera de esta comparación.
- [x] **AC-12** (test): aplicar dos veces la misma operación da el mismo resultado que aplicarla una.
- [x] **AC-13** (test): tras pulsar Stage, Unstage o Discard, `App.changes` ya muestra el cambio antes de que git responda.
- [x] **AC-14** (test): si git falla en stage, unstage o discard, la lista vuelve a la última respuesta de git y sale un solo aviso con **Show Output**.
- [x] **AC-15** (test): una lectura pedida antes de que termine la operación no devuelve la fila a su sitio anterior.
- [x] **AC-16** (test): un commit rechazado por un hook devuelve los archivos preparados y el mensaje.
- [x] **AC-17** (test): si ya se escribió otro mensaje, se conserva, y **Restore Message** recupera el del commit fallido.
- [x] **AC-18** (test): preparar tres hunks de un archivo sin esperar deja el índice igual que prepararlos de uno en uno.
- [x] **AC-19** (bench): se cumplen las tablas «Consumo por interacción» y «Source Control».
- [x] **AC-20** (test): con el medidor activo y sin actividad, un cambio menor de 1 punto y de 5 MB no pide fotograma, y uno mayor lo pide como mucho cada 5 s.

**Consumo**

- [x] **AC-21** (bench): `idle_redraws` es 0 en 30 s, con las extensiones activadas y desactivadas y el medidor apagado.
- [x] **AC-22** (test): un fotograma parcial produce los mismos rectángulos, glifos, imágenes y zonas de clic que uno completo del mismo estado.
- [x] **AC-23** (bench): `idle_rss_bytes` es como máximo 200 MB, y el desglose está en `docs/PERFORMANCE.md`.
- [x] **AC-24** (bench): tras cerrar las ventanas de SQL y las pestañas SSH, el RSS queda como máximo 11 MB por encima del de antes de abrirlas.
- [x] **AC-25** (bench): con el panel del navegador cerrado, sus procesos ocupan al menos un 15 % menos. Al reabrirlo, la página no se recarga.
- [x] **AC-26** (bench): el binario mide como máximo 46.602.752 B.
- [x] **AC-27** (bench): `bench-release.ps1` no deja nada por encima del límite en `perf`, `files` y `typing`, incluidas las latencias de tecla. `mb_per_s` no baja más de un 5 % frente a v1.16.0.

**Cierre**

- [x] **AC-28** (manual): en el mismo repositorio, el propietario prueba stage, unstage, discard, hunk y commit en xlr8 y en VS Code, y ninguna se siente más lenta en xlr8.
- [x] **AC-29** (manual): animaciones, transparencia, ventanas separadas y cambio de tema se ven como en v1.16.0.
- [x] **AC-30** (comando): `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo test --no-default-features` y `cargo build --release` terminan sin errores, y CI pasa en Windows, Ubuntu y macOS.

---

## Casos límite y errores

| Caso | Resultado esperado |
| --- | --- |
| Otro git tiene `index.lock` | Se reintenta una vez a los 500 ms, como hoy. Si sigue, la lista vuelve atrás y sale el aviso actual |
| Un discard falla a medias (archivo abierto en otro programa) | La lista vuelve atrás y la lectura siguiente quita los que sí se descartaron |
| Stage y unstage rápidos del mismo archivo | Se aplican en orden y manda el último |
| Se cambia de repositorio con operaciones pendientes | Terminan en el suyo. El panel nuevo no las muestra |
| El archivo cambia en disco durante el stage | La lectura siguiente muestra lo que queda sin preparar |
| Se edita el archivo entre dos hunks en cola | El segundo responde `HunkMismatch`, recupera sus botones y el diff se recalcula |
| Se cierra xlr8 con un commit en curso | Como hoy: git termina o falla por su cuenta |
| Un commit tarda por un hook | «Committing…» sigue visible. Se pueden preparar archivos, que esperan su turno |
| Rama sin commits | Unstage y discard funcionan como hoy |
| Carpeta en red o repositorio enorme que supera el tiempo límite | Se conserva el último estado conocido |
| La GPU no ofrece marcas de tiempo | `gpu_ms` es `null` y el bench lo avisa. La app no cambia |
| El atlas de glifos se vacía | Se redibuja todo: ninguna copia usa glifos viejos |
| Git portable, de scoop o de MSYS2 | Se usa el `git` del PATH, como hoy |

---

## Seguridad y privacidad

- El ejecutable directo de git solo se usa si está dentro de la misma instalación que el `git` del PATH. No se busca en el repositorio ni en la carpeta actual.
- Los hooks, la firma de commits y los gestores de credenciales se siguen ejecutando.
- Los benches usan repositorios y perfiles temporales. No leen los del usuario.

---

## Decisiones

**Elegidas por el usuario**

- **Elegido:** límites sobre fotogramas y milisegundos de GPU y CPU. **Descartado:** aprobar por el % de Windows, que cambia con la frecuencia de la GPU.
- **Elegido:** vaciar el commit al pulsar y restaurarlo si falla. **Descartado:** esperar a git, o ser optimista solo sin hooks.
- **Elegido:** redibujado parcial por fases. **Descartado:** la copia en GPU desde el principio, que gasta memoria y añade riesgo visual.
- **Elegido:** que el medidor no cuente su propio gasto. **Descartado:** congelarlo en reposo o dejarlo igual.
- **Elegido:** 200 MB en reposo sin dejar Vulkan. **Descartado:** DirectX 12, y no poner objetivo.
- **Elegido:** push y fetch en su cola. **Descartado:** una sola cola.
- **Elegido:** que el binario no crezca. **Descartado:** 42 MB, que obligaría a quitar funciones.
- **Elegido:** parar y preguntar si un límite no se cumple. **Descartado:** publicarlo como incumplido y cerrar.

**Propuestas, se confirman al aprobar la spec**

- **Elegido:** las cifras de «Límites». Salen de las medidas publicadas y de tiempos sueltos de git, no de una medida por interacción, que aún no existe.
- **Elegido:** fundidos a 60 fps en monitores más rápidos. A 165 Hz, uno de 150 ms pasa de unos 25 fotogramas a 9. **Descartado:** limitar también los movimientos, donde sí se notaría.
- **Elegido:** no ejecutar lo que esperaba detrás de una operación fallida. **Descartado:** seguir, que podría confirmar un contenido distinto del que se veía.
- **Elegido:** marcar qué redibujar y, por defecto, redibujarlo todo. **Descartado:** calcular una huella del estado de cada panel en cada fotograma, que cuesta y falla en silencio si olvida un dato.
- **Elegido:** una sola spec para las dos partes, por la regla de `CLAUDE.md`. Los pasos 3 a 11 y 12 a 15 son independientes.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| La lista muestra algo que git no hizo | La respuesta de git siempre manda. AC-11 compara el modelo con git de verdad |
| Un panel reutilizado enseña datos viejos | Por defecto se redibuja todo, y AC-22 compara el parcial con el completo |
| El driver de Vulkan impide llegar a 200 MB | El desglose se hace antes de optimizar. Si no llega, se para y se pregunta |
| Sin el lanzador, un hook o filtro no encuentra un programa | Mismas rutas en el `PATH`, AC-4 y vuelta a `git` |
| Las causas reales no son las previstas | La tabla del paso 2 manda sobre el orden. Una causa sin corrección prevista se consulta |
| El ruido oculta la mejora | Máquina libre, medianas y, si algo supera el límite, las dos builds alternadas |
| Linux y macOS sin máquina de prueba | CI en los tres sistemas y casos nuevos en `docs/manual-tests.md` |

---

## Reglas de commits

- Un commit por paso, solo cuando pasan sus comprobaciones. El siguiente no empieza antes. Los pasos 12 y 13 admiten más de uno.
- Conventional Commits, en inglés, directamente en `main`.
- Mensajes limpios sobre el cambio. Sin coautores, sin «Generated with» y sin nombres de herramientas o modelos de IA.

---

## Historial

- 2026-12-26: creada.
- 2026-12-26: aprobada.
- 2026-12-26: paso 1. El tiempo de CPU se lee con el contador de ciclos en Windows, porque su reloj de procesos avanza de 15,6 en 15,6 ms. El tiempo de la GPU va en `src/renderer/gpu_time.rs`. Stats lee registros de IA generados, no los del usuario.
- 2026-12-26: paso 2. La línea base se mide con el código de v1.16.0 más los benches; `binary_bytes` conserva el del binario publicado. Cada acción local de `scm` se repite 20 veces y las de red, 5. El descarte de un archivo se mide desde el clic que lo confirma. El script admite también `-Extensions` y espera hasta 30 minutos, porque `scm` tarda 20.
- 2026-12-26: paso 3. Sin el lanzador también se fijan `MSYSTEM` y `~/bin` en el `PATH`, como hace él: sin ellos, el orden de búsqueda cambiaba.
- 2026-12-26: paso 4. El hash de `HEAD` entra ya aquí: si cambia fuera de xlr8, una lectura parcial también lee las ramas. Las ramas del autocompletado salen de la misma lectura, sin un `for-each-ref` por pestaña. Sin commits no se lanza `diff HEAD`.
- 2026-12-26: paso 6. Con las lecturas de la tabla, un hunk pasaba de 6 procesos. Se añade `RefreshScope::Index` para Stage y Unstage de un hunk: no repite `diff HEAD`, porque el archivo no cambia. El diff abierto tampoco vuelve a leer con `git show` el lado que la acción no tocó.
- 2026-12-26: paso 7. Un push espera a los commits enviados antes en su repositorio, para llevárselos. Clone va en la cola `Network`: no escribe en ningún repositorio existente. Lo que se envía antes de que la ventana sepa de un fallo también responde `Skipped`. `CommitFollowUp` pasa a la interfaz, que envía el push o el sync.
- 2026-12-26: paso 9. Tampoco la barra de estado anuncia estas acciones: la lista ya las muestra, y su spinner pedía fotogramas.
- 2026-12-26: paso 10. Un aviso lleva un solo enlace: con otro mensaje ya escrito, **Restore Message** ocupa el de **Show Output**. Un commit que no llegó a ejecutarse por un fallo anterior también devuelve su mensaje.
- 2026-12-26: paso 11. Los hunks pulsados se guardan en cada diff (`DiffView::pressed`) en vez de uno solo en la aplicación (`hunk_to_stage`). Al llegar un diff nuevo se buscan por su contenido y su posición.
- 2026-12-26: paso 12. Con los fundidos a 60 fps solo quedan por encima del límite cruzar filas (85 y 69 ms), el spinner (34 ms de GPU) y lo continuo por fotograma: dependen de redibujar la ventana entera y pasan al paso 13. Medido con una build sin LTO, una ronda; las cifras finales son del paso 16.
- 2026-12-26: paso 13, fase A. Cada ventana guarda la lista del último fotograma (`Reuse`, en `src/ui/surface.rs`) y repite las zonas que no cambian. Desviaciones: se guarda la lista entera intercambiándola con la nueva, en vez de un `DrawSnapshot` por zona; arrastrar un divisor redibuja solo la zona de los paneles; y mientras hay fotogramas se dibuja todo al menos una vez por segundo. Build rápida, 1 ronda: cruzar filas 58 ms de CPU y 84 de GPU; spinner 26 y 41; por fotograma, 2,3 ms de CPU y 1,0-1,4 de GPU. La GPU sigue sobre su límite: hace falta la fase B.
- 2026-12-26: corrección del bench `interact`. El scroll del visor y del terminal y el arrastre del divisor no movían nada: la rueda caía sobre otra ventana y el divisor horizontal se arrastraba de lado. Sus cifras de base miden fotogramas iguales, sin contenido nuevo; se repiten en el paso 16 con el bench corregido. Ahora el bench avisa si nada se mueve.
- 2026-12-26: paso 13, fase B. El fotograma se guarda en una textura y solo se pintan y se envían las partes que difieren del anterior (`src/renderer/damage.rs`); si cambia más del 75 % de la ventana se pinta entera. La ventana con el foco es una zona aparte (`Surface::Windows` son las demás). Las cachés de letras y textos usan un hash rápido propio (`src/fast_hash.rs`). Build rápida, 1 ronda, CPU y GPU: filas 57 y 7 ms; spinner 28 y 2; por fotograma, visor 1,57 y 0,25, terminal 1,71 y 0,25, divisor 2,90 y 0,78. Solo la CPU del divisor sigue sobre su límite (2 ms).
- 2026-12-26: paso 13, arrastre de un divisor. Los terminales repiten sus letras mientras sus celdas no cambian; un texto cortado se guarda para todos los anchos en los que caben las mismas letras; las zonas vecinas se pintan de una vez. CPU por fotograma, compilación sin LTO: 2,90 -> 2,20 ms. Sigue sobre el límite de 2 ms.
- 2026-12-26: paso 13. Con la release real, `drag_divider` medía 1,93 y 2,05 ms de CPU por fotograma: en el filo de los 2 ms. Los textos cortados parten ahora de los cortes ya medidos, las líneas ASCII no se recorren carácter a carácter para saber sus columnas y los datos comunes de los shaders solo se suben cuando cambian.
- 2026-12-27: paso 14. Límites cambiados por el propietario con las cifras delante: al cerrar SQL y SSH, de +3 a +11 MB; navegador con su panel cerrado, del 30 al 15 % menos. Lo que queda al cerrar está sobre todo en el driver de vídeo y en páginas del ejecutable, no en datos retenidos.
- 2026-12-27: paso 14. `MemoryHints::MemoryUsage` baja el RSS, pero el p99 de tecla salió peor en 3 de 4 rondas alternadas. Se usan bloques de 16 MB (`MemoryHints::Manual`): 131 MB en reposo y sin pérdida de latencia. Cargar las fuentes solo suma 0,5 MB, así que no se comparten con `src/media/svg.rs`.
- 2026-12-27: paso 14. La vista de extensiones no contaba los procesos del navegador con su panel cerrado; ahora sí.
- 2026-12-27: paso 15. El ejecutable pasa de 47.213.056 a 46.521.856 bytes, 80.896 menos que v1.16.0, con `opt-level = "s"` en los lectores de PDF, `harfrust`, `rustls` y otras que esperan a la red, al disco o a un clic.
- 2026-12-27: revisión final, hecha antes del paso 16 para no medir dos veces. Corregido: la fila de búsqueda y la del aviso de pegado no se repintaban con el redibujado parcial (test `the_search_row_comes_and_goes_with_its_pixels`); Sync no subía los commits si el push va a otro remoto; un fallo de la cola de red borraba la marca de fallo de `Index`; la marca de copiado podía quedarse; dos comentarios estaban en otra función.
- 2026-12-27: paso 16. Con la release real, 8 acciones de Source Control pasaban su límite de confirmación (stage de un archivo 393 ms, hunks 483-533, discard 572). El propietario eligió optimizar: tras una acción propia solo se cuentan las líneas de los archivos tocados, y al preparar o quitar archivos enteros valen las ya conocidas si `status` confirma que solo cambiaron de lado. Si algo más cambió por fuera, se lee todo. Stage y Unstage pasan a `RefreshScope::Index`.
- 2026-12-27: paso 16. Medido con Discord abierto, por decisión del propietario. Las tres cifras de base que medían fotogramas quietos se rehicieron con el código de v1.16.0 y el bench corregido. En una ronda de tres, la GPU del divisor sin extensiones (1,01 ms) y la del spinner (17 ms) pasaron su límite; al repetir, cumplen: el reloj de la GPU oscila entre 255 y 2.055 MHz.
- 2026-12-27: criterios comprobados con los tests, los benches y los documentos. Quedan abiertos AC-19 (falta que el propietario acepte los 1,01 ms de GPU del divisor sin extensiones en una ronda), AC-28 y AC-29 (los prueba él) y AC-30 hasta que pase CI. El propietario pidió publicar la v1.16.1 al pasar CI.
- 2026-12-27: CI pasó en Windows, Ubuntu y macOS (AC-30) y se publicó la v1.16.1. La spec sigue en progreso hasta que el propietario resuelva AC-19, AC-28 y AC-29.
- 2026-12-27: el propietario acepta la cifra de 1,01 ms (AC-19) y da por buenos AC-28 y AC-29. Spec implementada.
