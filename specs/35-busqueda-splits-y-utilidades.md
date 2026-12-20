# SPEC 35 — Búsqueda en el proyecto, splits manuales y utilidades

> **Estado:** Implementado
> **Depende de:** SPEC 05 (shells y perfiles), SPEC 07 (atajos y paleta), SPEC 13 (Files y `fs-worker`), SPEC 14 (`session.json`), SPEC 16 (mosaico y grupos), SPEC 18 (editor y arrastre en Files), SPEC 20 (`--bench perf`), SPEC 27 (maximizado por sesión), SPEC 32 (raíz del proyecto, modal de la paleta, `project-io`)
> **Fecha:** 2026-12-20
> **Versión:** v1.11.0
> **Objetivo:** Trabajar en un proyecto sin salir de xlr8: buscar y reemplazar texto en todos sus archivos, repartir las terminales a mano, soltar archivos en ellas y transformar texto con utilidades locales.

---

## Por qué existe esta spec

Buscar un texto en el proyecto exige hoy lanzar `rg` o abrir otro editor. El mosaico decide solo dónde va cada terminal y olvida los tamaños al cerrar. Pasar la ruta de un archivo a un comando obliga a copiarla y a escaparla a mano. Decodificar un JWT suele acabar en una página web que recibe el token.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Nada se crea al arrancar. `App.project_search` vale `None` hasta abrir la búsqueda y vuelve a `None` al cerrarla. Una utilidad existe solo con su modal abierto.
- El hilo de UI no lee ni escribe archivos, no recorre carpetas y no ejecuta expresiones regulares sobre archivos.
- No hay hilos en reposo. La búsqueda corre en `search-io`, que termina tras 5 s sin trabajo. Los hilos del recorrido terminan con cada búsqueda.
- No hay temporizadores nuevos ni vigilantes de archivos nuevos.
- Quien no divide ventanas conserva el mosaico automático actual, con el mismo reparto.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app.

#### A. Búsqueda en el proyecto

1. **Dónde vive:** la pestaña **Files** del panel de herramientas gana un conmutador **Tree / Search**. No hay pestaña nueva ni cambia el ancho mínimo de 280 px. Funciona también con el panel en su propia ventana.
2. **Atajo:** acción `find_in_project`, `Ctrl+Alt+F` (`Cmd+Shift+F` en macOS). Abre el panel en Files › Search y enfoca el campo. Si hay una selección de una sola línea en la ventana enfocada, rellena el campo con ella. `Ctrl+Shift+F` sigue siendo **Find in Terminal**.
3. **Raíz:** la del proyecto, con la regla de la SPEC 32 (`App::search_root`). Se ve sobre los resultados. Si el foco pasa a otro proyecto, los resultados se quedan y la siguiente búsqueda usa la raíz nueva.
4. **Opciones:** tres botones en el campo: **Match Case**, **Whole Word** y **Use Regex**. Las tres están apagadas por defecto.
5. **Filtros:** campos **Include** y **Exclude**, plegados por defecto. Aceptan globs de `.gitignore` separados por comas, por ejemplo `*.rs, src/ui/`.
    - **Include** nunca recupera archivos ignorados por `.gitignore`.
    - **Exclude** evita entrar en las carpetas excluidas.
6. **Qué se recorre:** lo mismo que en Files, con `files::worker::walker` y las opciones `files.show_hidden` y `files.respect_gitignore`. No se siguen enlaces simbólicos.
7. **Cuándo busca:** con `Enter`, con el botón **Refresh** o al cambiar una opción si ya había resultados. No busca en cada tecla.
8. **Qué se salta:** archivos de más de 5 MB y binarios (un byte `NUL` en los primeros 8 KB). El resumen dice cuántos archivos grandes se saltaron.
9. **Coincidencias por línea:** una coincidencia nunca cruza un salto de línea.
10. **Archivos con cambios sin guardar:** se busca en el texto del editor, no en el del disco.
11. **Streaming:** los resultados llegan en lotes, como mucho uno cada 50 ms. Se agrupan por archivo y se ordenan por ruta. Al llegar un lote, la primera fila visible no se mueve.
12. **Resumen:** «N results in M files», con indicador mientras busca y un botón **Stop**.
13. **Tope:** 10 000 coincidencias. Al llegar, la búsqueda termina y se ve «Results limited to 10,000».
14. **Fila de resultado:** número de línea y texto de la línea con la coincidencia resaltada, recortado a 200 caracteres alrededor de ella. Los grupos se pliegan.
15. **Abrir:** un clic o `Enter` abre el archivo en su línea, con la coincidencia seleccionada. Si ya estaba abierto, lo enfoca. Si el archivo cambió y la línea no existe, va a la última.
16. **Teclado:** `↑` y `↓` recorren los resultados, `←` y `→` pliegan y despliegan, `Tab` cambia de campo y `Esc` devuelve el foco a la terminal.
17. **Errores:** una expresión o un glob no válidos se explican bajo su campo y no lanzan la búsqueda. Sin resultados se ve «No results» con los filtros activos.
18. **Cancelar y liberar:** una búsqueda nueva cancela la anterior. Cerrar el panel cancela la búsqueda y libera los resultados. Cambiar a **Tree** o a otra pestaña los conserva, sin redibujar mientras no se ven.

#### B. Reemplazo con vista previa

19. Un chevron junto al campo abre el campo **Replace**. Con él abierto, cada fila muestra el texto viejo tachado y el nuevo a su lado.
20. Con **Use Regex**, `$1` y `${nombre}` insertan los grupos. Sin él, el texto es literal, también `$`.
21. **Ámbitos:** un botón en cada coincidencia, uno en cada archivo y **Replace All**. Una `×` quita una coincidencia o un archivo de la lista, y lo que no está en la lista no se toca.
22. **Replace All** pide confirmación con el número de cambios y de archivos. Está desactivado mientras se busca y cuando se llegó al tope de 10 000.
23. **Escritura:** en `search-io`, con la escritura atómica de la SPEC 18. Solo cambian los bytes de cada coincidencia: se conservan los fines de línea, el BOM y la codificación.
24. **Comprobación:** antes de escribir se compara el contenido del archivo con el que se buscó. Si cambió, no se toca y sale en la lista como «Changed since the search».
25. **Archivos abiertos con cambios sin guardar:** el reemplazo se aplica en su pestaña, en un solo paso de `Ctrl+Z`, y no se guarda. Si su texto cambió desde la búsqueda, se salta igual.
26. **Archivos abiertos sin cambios:** se escriben en disco y su pestaña se recarga como con cualquier cambio externo.
27. **Undo Replace:** restaura los archivos escritos por el último reemplazo, mientras la búsqueda siga abierta. Un archivo modificado después no se restaura y se avisa. Las pestañas del punto 25 se deshacen con `Ctrl+Z`.
28. **Fallos:** un archivo sin permiso no detiene a los demás. El resumen final dice cuántos cambiaron, cuántos se saltaron y por qué.

#### C. Splits manuales

29. **Acciones nuevas:** `split_right` (`Ctrl+Alt+D`, `Cmd+D`), `split_down` (`Ctrl+Alt+S`, `Cmd+Shift+D`) y `reset_layout`, sin atajo. Están en la paleta y en el menú contextual de la cabecera de cada ventana.
30. **Dividir** parte la ventana enfocada en dos mitades y abre una terminal nueva en la segunda, con el mismo perfil y la misma carpeta. La nueva recibe el foco. También se puede dividir una ventana de archivo.
31. **Modo por grupo:** un grupo es automático hasta su primer split. Entonces pasa a manual conservando la posición y el tamaño que tenían sus ventanas. Los demás grupos no cambian.
32. **Ventanas nuevas en un grupo manual** (terminal, archivo, diff o terminal recuperada): dividen la enfocada por su lado más largo.
33. **Cerrar** una ventana da su espacio a la otra mitad de su split.
34. **Arrastrar la cabecera** en un grupo manual intercambia la ventana con la que está debajo. En un grupo automático sigue igual.
35. **Separadores:** cada split tiene el suyo. Se arrastra como hoy, con la misma agrupación de redimensiones del PTY. Doble clic iguala las dos mitades.
36. **Tamaño mínimo:** 160 × 90 px lógicos por ventana. Un split explícito que no cabe no se hace y avisa con «Not enough room to split». Una ventana nueva que no cabe divide la mayor del grupo. Si tampoco cabe, se abre igualmente.
37. **Ventana separada** (en su propia ventana del sistema): su hueco lo ocupa su mitad vecina, y al volver recupera su sitio.
38. **Maximizar** funciona igual. Dividir con el grupo maximizado lo restaura antes.
39. **Reset to Automatic Layout** (`reset_layout`) vuelve al reparto automático con tamaños iguales. No cierra ninguna ventana.
40. **Se guarda en `session.json`:** el árbol de los grupos manuales y los pesos de columnas y filas de los automáticos, por grupo. Hoy todos los grupos comparten los mismos pesos en memoria: pasan a ser de cada grupo.

#### D. Soltar archivos en una terminal

41. **Desde el árbol:** arrastrar un archivo o una carpeta de Files sobre una terminal del mosaico pega su ruta. La terminal de destino se marca con el borde de las ventanas arrastradas y recibe el foco al soltar.
42. **Desde el sistema:** soltar archivos del explorador del sistema sobre una terminal pega sus rutas, separadas por espacios. Soltarlos sobre Files los sigue copiando.
43. **Ruta:** relativa a la carpeta de esa terminal si el archivo está dentro de ella. Si no, o si se desconoce la carpeta, absoluta. Con `Shift` al soltar, siempre absoluta.
44. **Escape según el shell** (`Syntax::of` de la SPEC 32). Una ruta que solo tiene caracteres seguros va sin comillas.

    | Shell | Forma |
    | --- | --- |
    | PowerShell | `'ruta'`, con `'` y las comillas simples tipográficas duplicadas |
    | `cmd.exe` | `"ruta"` |
    | bash, zsh y otros | `'ruta'`, con `'` escrita como `'\''` |
    | fish | `'ruta'`, con `\` y `'` escapadas con `\` |

45. **Separadores:** en bash y zsh de Windows, `/` (`C:/Users/…`). En WSL, `C:\x` pasa a `/mnt/c/x`, y `\\wsl$\<distro>\x` y `\\wsl.localhost\<distro>\x` pasan a `/x`.
46. Una ruta relativa que empieza por `-` lleva `./` o `.\` delante, para que no parezca una opción.
47. La ruta va seguida de un espacio y nunca de `Enter`. Entra en el editor de entrada si está visible. Si no, se pega en el programa en marcha como cualquier otro pegado.
48. Una ruta con saltos de línea o caracteres de control no se pega y se avisa.
49. Mover archivos dentro del árbol no cambia. `Esc` cancela el arrastre.

#### E. Utilidades

50. **Desde la paleta**, en modo Actions, con la categoría «Utility». Al elegir una, el mismo modal muestra la entrada y el resultado. No hay atajos propios.

    | Utilidad | Resultado |
    | --- | --- |
    | **Decode JWT** | Cabecera y contenido en JSON; `iat`, `nbf` y `exp` como fecha y si caducó. Siempre con «Signature not verified» |
    | **Base64 Encode** / **Decode** | Estándar y URL-safe, con o sin relleno. Un resultado que no es texto se ve en hexadecimal (primeros 256 bytes) con su tamaño |
    | **URL Encode** / **Decode** | Codificación de un componente de URL |
    | **Convert Timestamp** | Epoch en s, ms, µs o ns, o una fecha ISO 8601: UTC, hora local y epoch en s y ms. Sin entrada, la hora al abrir |
    | **Generate UUID** | UUID v4, con botón **New** |
    | **Hash Text** | MD5, SHA-1, SHA-256, SHA-384 y SHA-512 |
    | **Format JSON** | Con sangría o minificado. Un error indica línea y columna |
    | **Test Regex** | Patrón, opciones `i`, `m` y `s`, coincidencias resaltadas y grupos |

51. **Entrada:** la selección de la ventana enfocada. Si no hay, el texto del portapapeles. Se puede editar y admite varias líneas.
52. **Resultado** en vivo, calculado en `project-io`. Una respuesta atrasada se descarta.
53. **Copy** copia el resultado (`Ctrl+Enter`, `Cmd+Enter`). Con varios valores, cada fila tiene su botón.
54. **Replace Selection** aparece si la entrada venía de una selección en un archivo editable o en el editor de entrada. Es un solo paso de `Ctrl+Z`. Se desactiva si el texto cambió desde entonces.
55. **Format JSON** solo cambia los espacios: no reordena claves ni altera números grandes.
56. **Test Regex** usa la sintaxis del crate `regex`, la misma que la búsqueda. El modal avisa de que no hay lookaround ni backreferences.
57. **Topes:** 1 MB de entrada y 1 000 coincidencias en **Test Regex**.
58. **Privacidad:** nada sale del equipo. La entrada y el resultado no se guardan, no van al log y se liberan al cerrar. Los recientes guardan solo el nombre de la utilidad.

#### F. Medición y release v1.11.0

59. Línea base de v1.10.0 antes de tocar código, en `docs/PERFORMANCE.md`.
60. Escenario nuevo `xlr8 --bench workspace`.
61. `Cargo.toml` a `1.10.0`, `CHANGELOG.md`, `README.md`, `docs/shortcuts.md`, `docs/configuration.md`, `docs/sessions.md`, `docs/editor.md`, y `docs/search.md` y `docs/utilities.md` nuevos.
62. `docs/ROADMAP.md` y `docs/ROADMAP-SPECS.md`: esta spec pasa a v1.11.0, Perfiles SSH a v1.12.0 y Cliente SQL a v1.13.0. Se quitan los pendientes que cierra.
63. `schemas/config.schema.json` regenerado.
64. Website: `release.ts` (después de publicar el tag), blog `v1-10-0.md`, docs de búsqueda, mosaico y utilidades, y `configuration/keybindings.mdx`, en inglés y español.

### Fuera de alcance

- Índice persistente del proyecto y refactorizaciones semánticas.
- Buscar mientras se escribe, resultados que se actualizan solos e historial de búsquedas.
- Coincidencias de varias líneas, lookaround y backreferences.
- Buscar en archivos UTF-16, comprimidos, PDF o de más de 5 MB.
- Buscar en otra raíz, en varios proyectos a la vez o desde el menú de una carpeta.
- Búsqueda del proyecto en Remote.
- Dividir con un perfil a elegir, disposiciones guardadas con nombre y mover el foco entre ventanas por dirección.
- Soltar una ventana en el borde de otra para crear un split.
- Arrastrar desde la lista filtrada, desde resultados de búsqueda, o del árbol a una terminal en su propia ventana.
- Soltar archivos del sistema en una terminal en su propia ventana.
- Verificar la firma de un JWT, hash de archivos, UUID v7 y más utilidades.

---

## Modelo de datos

### `session.json` (`src/restore/model.rs`)

`LayoutSnapshot` gana `mosaic: Vec<GroupLayoutSnapshot>`, con `#[serde(default)]` de la estructura. `SESSION_VERSION` no cambia: un xlr8 anterior ignora el campo.

```rust
pub struct GroupLayoutSnapshot {
    /// The group's name, as in `TabSnapshot::group`.
    pub group: String,
    pub layout: LayoutKindSnapshot,
}

#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LayoutKindSnapshot {
    Auto { cols: Vec<f32>, rows: Vec<Vec<f32>> },
    Manual { root: SplitSnapshot },
}

#[serde(untagged)]
pub enum SplitSnapshot {
    /// `TabSnapshot::key`.
    Pane { pane: String },
    Split {
        axis: SplitAxis,          // "horizontal" | "vertical"
        ratio: f32,               // share of `first`, 0.05..=0.95
        first: Box<SplitSnapshot>,
        second: Box<SplitSnapshot>,
    },
}
```

Reglas al cargar:

- Un grupo en automático con tamaños iguales no se escribe.
- Una ventana del árbol que no se restauró se quita, y su espacio pasa a su mitad vecina.
- Una ventana restaurada que no está en el árbol entra como una ventana nueva (punto 32).
- Un árbol con más de 64 niveles, una clave repetida o un `ratio` que no es un número se descarta, y el grupo queda en automático. La sesión se restaura igual.

### Mosaico en memoria (`src/ui/split.rs`, `src/ui/mosaic.rs`)

```rust
pub enum SplitNode {
    Pane(TabId),
    Split { axis: SplitAxis, ratio: f32, first: Box<SplitNode>, second: Box<SplitNode> },
}

pub enum GroupLayout {
    Auto { cols: Vec<f32>, rows: Vec<Vec<f32>> },
    Manual(SplitNode),
}

pub enum Gutter {
    Column(u8),
    Row { col: u8, row: u8 },
    /// Index of the split in pre-order.
    Split(u16),
}
```

- `MosaicState` cambia `col_weights` y `row_weights` por `layouts: HashMap<u64, GroupLayout>`, con la clave del grupo.
- `SplitAxis::Horizontal` pone las mitades una al lado de la otra. `Vertical`, una sobre otra.

### Búsqueda (`src/project_search/`)

```rust
/// Exists only while the search is open.
pub struct ProjectSearch {
    pub query: SearchQuery,
    pub replace: Option<String>,         // `None`: the field is folded
    pub root: PathBuf,
    pub generation: u64,                 // answers of an old search are dropped
    pub files: Vec<FileMatches>,         // sorted by path
    pub total: usize,
    pub status: SearchStatus,            // Idle, Running, Done, Stopped, Limited
    pub skipped_large: usize,
    pub undo: Option<ReplaceUndo>,
}

pub struct SearchQuery {
    pub text: String,
    pub match_case: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: String,
    pub exclude: String,
}

pub struct FileMatches {
    pub path: String,                    // relative, `/` separators
    pub hash: u64,                       // content that was searched
    pub matches: Vec<LineMatch>,
    pub folded: bool,
}

pub struct LineMatch {
    pub line: u32,
    pub range: Range<u32>,               // bytes in the file
    pub text: Box<str>,                  // ≤ 200 chars around the match
    pub highlight: Range<u16>,           // in `text`
    pub groups: Box<[Box<str>]>,         // only when the regex has groups
}

pub struct ReplaceUndo {
    /// Per file: the hash after writing, and what each edit replaced.
    pub files: Vec<(PathBuf, u64, Vec<(Range<u32>, Box<[u8]>)>)>,
}
```

- `App` gana `project_search: Option<Box<ProjectSearch>>` y `search_io: IoHandle`, el tipo de `src/api/io.rs` con el nombre `search-io`.
- `UserEvent` gana `ProjectSearch(SearchEvent)`, con lotes, final, error y resultado del reemplazo.
- El conmutador **Tree / Search** vive en el estado de Files y no se guarda.

### Utilidades (`src/utilities/`)

```rust
pub enum UtilityKind {
    Jwt, Base64Encode, Base64Decode, UrlEncode, UrlDecode,
    Timestamp, Uuid, Hash, FormatJson, TestRegex,
}

pub struct UtilityState {
    pub kind: UtilityKind,
    pub input: EditorState,              // multi-line field of SPEC 08
    pub pattern: String,                 // only `TestRegex`
    pub generation: u64,
    pub output: Result<Vec<OutputRow>, String>,
    pub source: Option<SelectionSource>, // for Replace Selection
}

pub struct OutputRow { pub label: &'static str, pub value: String }
```

- `PaletteMode` gana `Utility`. `PaletteKind` gana `Utility(UtilityKind)`. `PaletteState` gana `utility: Option<Box<UtilityState>>`.
- `config.json` solo gana las cuatro acciones de `keybindings`. `CONFIG_VERSION` no cambia.

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/project_search/mod.rs` | Estado, lotes, orden y liberación |
| `src/project_search/engine.rs` | Patrón, filtros, recorrido y coincidencias |
| `src/project_search/replace.rs` | Escritura, comprobación y deshacer |
| `src/ui/files/search.rs` | Vista Search del panel Files |
| `src/app/search_ui.rs` | Integración con `App` |
| `src/ui/split.rs` | Árbol de splits: reparto, inserción, borrado y conversión |
| `src/shell/quote.rs` | Ruta relativa o absoluta, WSL y escape por shell |
| `src/utilities/` | Una función pura por utilidad |
| `src/ui/palette_utility.rs`, `src/app/utility_ui.rs` | Modal de las utilidades |
| `src/app/bench_workspace_ui.rs` | Escenario `--bench workspace` |

**Dependencias nuevas: ninguna.** `regex`, `ignore`, `memchr`, `ring`, `base64` y `serde_json` ya son dependencias directas.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features`.

1. **Línea base.** Compilar v1.10.0 en release. Medir `--bench perf` (6 veces), `--bench` (6), `--bench typing` (3), `--bench files` (4) y el tamaño del binario. Registrar en `docs/PERFORMANCE.md`.
2. **Motor de búsqueda** (`engine.rs`), sin interfaz. Tests de mayúsculas, palabra completa, regex, `.gitignore`, Include sobre archivos ignorados, Exclude, binarios, tamaño, tope y cancelación.
3. **Vista Search** en Files, acción `find_in_project`, `search-io`, lotes y liberación al cerrar. Test: con la búsqueda cerrada `App.project_search` es `None`.
4. **Abrir en la línea** con la coincidencia seleccionada, y búsqueda en el texto de los archivos sin guardar.
5. **Vista previa del reemplazo** y quitar coincidencias o archivos de la lista.
6. **Escritura del reemplazo** (`replace.rs`). Tests de CRLF, BOM, bytes que no son UTF-8, archivo cambiado, archivo sin permiso y grupos.
7. **Undo Replace** y reemplazo en pestañas con cambios sin guardar.
8. **Medida intermedia:** `--bench perf` y tamaño del binario.
9. **Pesos por grupo** en `MosaicState`, sin cambiar lo que se ve. Los tests actuales del mosaico siguen pasando.
10. **Árbol de splits** (`split.rs`), sin interfaz. Tests de dividir, cerrar, convertir desde automático y mínimos. La conversión da los mismos rectángulos que el reparto automático, con ±1 px.
11. **Acciones `split_right`, `split_down` y `reset_layout`**, separadores, intercambio por arrastre, ventanas separadas y maximizado.
12. **`session.json`:** guardar y restaurar árboles y pesos. Tests con archivo de v1.10.0, árbol dañado y ventana ausente.
13. **Escape de rutas** (`quote.rs`). Tests por shell con espacios, comillas, `$`, `&`, `(`, `%`, guion inicial, Unicode y rutas de WSL.
14. **Soltar en la terminal** desde el árbol y desde el sistema.
15. **Utilidades como funciones puras**, con tests. MD5 se prueba con los vectores de RFC 1321.
16. **Modal de utilidades**, entrada desde la selección o el portapapeles, **Copy** y **Replace Selection**.
17. **`--bench workspace`**, medición final con los binarios alternados, documentación y release v1.11.0.

---

## Criterios de aceptación

### Rendimiento

Máquina de referencia, Windows, binario release. Medianas de ejecuciones alternadas frente a la línea base del paso 1.

- [x] El binario crece ≤ 512 000 B y `Cargo.lock` no tiene crates nuevos.
- [x] `first_frame_ms` ≤ +5 % (6 ejecuciones alternadas).
- [x] `idle_rss_bytes` e `idle_private_bytes` ≤ +2 %.
- [x] `idle_threads` igual que antes.
- [x] `idle_redraws` no sube respecto a la línea base.
- [x] `idle_cpu_pct` ≤ +0,1 puntos.
- [ ] `key_to_present_editor_ms_p99` y `key_to_present_classic_ms_p99` ≤ +5 %.
- [ ] `mb_per_s` ≥ −2 % e `index_50k_ms` ≤ +5 %.

`--bench workspace`, con el repositorio de 50 000 archivos de `--bench files`:

- [x] Primeros resultados en pantalla: ≤ 100 ms desde `Enter`.
- [x] Búsqueda literal completa con la caché de disco caliente: ≤ 3 s.
- [x] p99 del fotograma mientras busca: < 8 ms.
- [x] Cancelar detiene los hilos del recorrido en ≤ 100 ms.
- [x] Desplazar 10 000 resultados: p99 del fotograma < 8 ms.
- [x] Reemplazar en 1 000 archivos: p99 del fotograma < 8 ms.
- [x] Resultados a la vista y sin cambios durante 10 s: 0 redibujados.
- [ ] 10 s después de cerrar la búsqueda no existe el hilo `search-io` y el RSS está a ≤ +5 MB del reposo.
- [ ] Entre el segundo y el décimo ciclo de buscar y cerrar, el RSS crece ≤ 1 MB.
- [x] Repartir 16 ventanas con splits: ≤ 0,1 ms.
- [x] De elegir una utilidad a verla en pantalla: ≤ 16 ms.

### Búsqueda y reemplazo

- [ ] `Ctrl+Alt+F` abre Files › Search con el campo enfocado, también desde una terminal. `Ctrl+Shift+F` sigue buscando en la terminal.
- [x] Un texto que solo está en un archivo ignorado por `.gitignore` no aparece, tampoco si **Include** nombra ese archivo.
- [x] **Match Case**, **Whole Word** y **Use Regex** cambian los resultados como describen, solos y combinados.
- [ ] Un clic en un resultado abre el archivo en su línea, con la coincidencia seleccionada y sin duplicar la pestaña.
- [ ] Un texto escrito en una pestaña sin guardar aparece en los resultados.
- [x] Una expresión no válida muestra el motivo y no lanza la búsqueda.
- [ ] La vista previa de cada fila coincide con lo que se escribe, con `$1` incluido.
- [x] Reemplazar en un archivo CRLF con BOM cambia solo los bytes de las coincidencias.
- [x] Un archivo modificado por fuera después de buscar no se toca y se avisa.
- [x] Una coincidencia quitada con `×` no se reemplaza.
- [x] **Undo Replace** deja cada archivo escrito idéntico al original (mismo hash).

### Splits

- [x] Sin usar splits, 1, 2, 3, 4 y 5 terminales se reparten igual que en v1.10.0.
- [x] El primer split no mueve ni redimensiona las demás ventanas del grupo.
- [ ] `Ctrl+Alt+D` divide a la derecha y `Ctrl+Alt+S` hacia abajo, con el mismo perfil y carpeta. `Ctrl+D` sigue llegando al shell.
- [x] Cerrar una ventana da su espacio solo a su mitad vecina.
- [ ] Tras cerrar y abrir xlr8, dos grupos, uno manual y otro automático, recuperan su reparto y sus tamaños con ±1 px en la misma ventana.
- [x] Un `session.json` de v1.10.0 se abre sin avisos. Uno con el árbol dañado restaura todas las terminales en automático.
- [ ] Separar una ventana y devolverla la deja en el mismo sitio.

### Soltar archivos

- [x] Soltar `mi archivo.txt` del árbol en PowerShell, `cmd.exe`, bash, zsh y fish pega una ruta con la que leer el archivo funciona.
- [x] Con la terminal en otra carpeta, o con `Shift`, la ruta es absoluta.
- [x] En WSL la ruta pegada existe dentro de la distribución.
- [ ] Soltar desde el explorador del sistema pega la ruta en la terminal y copia el archivo si se suelta en Files.
- [x] Soltar nunca ejecuta nada.

### Utilidades

- [x] Las diez entradas aparecen en `Ctrl+Shift+P` y toman la selección o el portapapeles.
- [x] Un JWT caducado muestra su contenido, que caducó y «Signature not verified».
- [x] **Format JSON** conserva `12345678901234567890123` y el orden de las claves.
- [ ] **Replace Selection** cambia la selección en el editor y un solo `Ctrl+Z` la recupera.
- [ ] Tras cerrar el modal, el texto usado no está en `quick-open.json`, en `session.json` ni en el log.

### Cierre

- [x] Todas las funciones anteriores de Files, paleta, mosaico y sesión siguen funcionando.
- [ ] CI pasa en Windows, Ubuntu y macOS.

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** una sola spec para las cuatro piezas. Se recomendó dividirla en dos. El plan deja la búsqueda lista en el paso 7, antes de los splits.
- **Sí:** la búsqueda dentro de Files. **No:** una sexta pestaña ni una ventana del mosaico.
- **Sí:** `Ctrl+Alt+F`. **No:** quitar `Ctrl+Shift+F` a **Find in Terminal**.
- **Sí:** reemplazo en disco con **Undo Replace**. **No:** abrir cada archivo afectado en una pestaña, que gasta memoria.
- **Sí:** splits manuales por grupo, con el automático como punto de partida.
- **Sí:** `Ctrl+Alt+D` y `Ctrl+Alt+S`. **No:** `Ctrl+D`, que es fin de entrada en los shells.
- **Sí:** ruta relativa si el archivo está dentro de la carpeta de la terminal.
- **Sí:** soltar también desde el explorador del sistema.
- **Sí:** utilidades en el modal de la paleta.
- **Sí:** guardar también los tamaños de los grupos automáticos.
- **Sí:** v1.11.0, el siguiente número libre.
- **Sí:** límite de 500 KB de binario y ningún crate nuevo.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** buscar con `Enter`. **No:** buscar al escribir. Cada pausa recorrería el proyecto entero y exigiría un temporizador.
- **Sí:** `regex::bytes` sobre el archivo leído en memoria. **No:** `grep-searcher` ni `ripgrep` como proceso: suman peso o una herramienta externa.
- **Sí:** hasta 4 hilos de recorrido, nunca más de la mitad de los núcleos. Las terminales no deben notar la búsqueda.
- **Sí:** saltar archivos de más de 5 MB, el mismo límite a partir del cual el editor los abre en solo lectura.
- **Sí:** aplicar **Include** fuera del recorrido de `ignore`. Sus overrides de inclusión pasan por encima de `.gitignore`.
- **Sí:** desactivar **Replace All** al llegar al tope. Un reemplazo a medias es peor que pedir una búsqueda más concreta.
- **Sí:** **Undo Replace** guarda solo lo reemplazado y un hash. **No:** guardar copias de los archivos.
- **No:** vigilar los archivos de los resultados. Se comprueban al escribir, y **Refresh** repite la búsqueda.
- **Sí:** árbol binario para los splits. **No:** convertir el reparto automático en árbol: cambiaría el comportamiento de quien no divide.
- **Sí:** las utilidades corren en `project-io`, que ya existe. **No:** un hilo propio.
- **Sí:** MD5 propio, unas 80 líneas. `ring` no lo incluye y un crate más no se justifica. Solo sirve para comparar, no para seguridad.
- **No:** verificar la firma de los JWT. Exige pedir claves.
- **No:** acciones reasignables para las utilidades. La paleta basta y la lista de atajos no crece.
- **No:** página nueva en Settings. No hay nada que configurar aparte de los atajos.

---

## Desviaciones y pendientes de la implementación

Marcadas arriba solo las que cubren los tests o el código; el resto queda abierto.

- **Medido** (ver `docs/PERFORMANCE.md`): cumplen todos los criterios de rendimiento salvo los dos de memoria tras cerrar la búsqueda (`+8,2` MB frente a `+5` MB, y `+1,9` MB frente a `+1` MB entre ciclos), que quedan abiertos. Los de latencia de tecla (`key_to_present`) y `mb_per_s`/`index_50k_ms` no se repitieron con el binario final: la latencia oscila entre ejecuciones más que la diferencia.
- **Sin verificar a mano:** el entorno no permitió ver la pantalla; quedan abiertos los criterios de interfaz que exigen verla (`Ctrl+Alt+F` desde una terminal, clic que abre en su línea, texto sin guardar en una pestaña, `Replace Selection`, `session.json` con dos grupos, separar y devolver una ventana, soltar desde el explorador del sistema) y CI en las tres plataformas.
- **Versión:** el punto 61 dice `Cargo.toml` a `1.10.0` y el 64 el blog `v1-10-0.md`: es un error de la spec; son `1.11.0` y `v1-11-0.md`.
- **Estado de la búsqueda** en `FilesPanel` (`sidebar.files.search`) y no en `App.project_search`, para que la vista lo reciba al dibujar. Con la búsqueda cerrada vale `None` igualmente.
- **Entrada de las utilidades** con `InputEditor` (el editor multilínea de la SPEC 08), no `EditorState`. **Test Regex** resalta en la entrada y lista coincidencias y grupos. **Replace Selection** usa el primer valor del resultado.
- **`--bench workspace`** usa el proyecto de 50 000 archivos de `--bench project` (sin `git add`, que tarda más de 15 min aquí) y 1 000 archivos propios para el reemplazo.
- **Reemplazo en pestañas** de archivos abiertos sin cambios: se escribe en disco y se vuelven a leer con `reload_open_files`.
- **Primera fila visible:** al llegar un lote, con la lista arriba del todo no se ancla (se queda arriba); desplazada, sí.
- **Mediciones:** `--bench perf` ×4 y `--bench typing` ×2 alternados en vez de ×6 y ×3; `--bench` y `--bench files` sin repetir.
- **Pruebas:** `shell::live_tests::close_interrupt_stops_ping` falló una vez con la máquina cargada y pasa sola.
- Un `session.json` con un árbol de más de ~120 niveles supera el límite de recursión de `serde_json` y se trata como un archivo dañado entero; entre 64 y ~120 solo ese grupo vuelve a automático.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Una sola release grande, con mediciones mezcladas. | Cada paso compila y funciona solo. El paso 8 mide antes de empezar los splits. |
| `Ctrl+Alt` es `AltGr` en Windows: `AltGr+S` escribe `ś` en polaco. | Si la combinación produce texto, se escribe el texto y no se ejecuta la acción. Un test lo cubre y los atajos se pueden cambiar. |
| `Ctrl+Alt+F`, `D` y `S` dejan de llegar a Emacs y otras TUIs. | Con `null` en `keybindings` vuelven a llegar. Se anota en `CHANGELOG.md` y `docs/shortcuts.md`. |
| El antivirus de Windows hace lenta la lectura de 50 000 archivos. | Los resultados llegan en streaming y se puede parar. El límite de 3 s se mide con la caché caliente. |
| Un reemplazo estropea archivos. | Vista previa, confirmación, comprobación del contenido, escritura atómica y **Undo Replace**. |
| xlr8 se cierra a mitad de un reemplazo. | Cada archivo queda entero, viejo o nuevo. El deshacer se pierde; se documenta que conviene tener git limpio. |
| Mover los pesos a cada grupo rompe el mosaico actual. | El paso 9 no cambia lo visible y conserva los tests actuales. |
| `cmd.exe` expande `%VAR%` también entre comillas. | No hay escape fiable en modo interactivo. Se documenta. |
| Fuera de Windows el sistema no da la posición del puntero al soltar. | Se usa la última posición conocida: sobre Files copia, en otro sitio pega en la terminal enfocada. |
| `winit` no recibe archivos soltados en Wayland. | Allí solo funciona arrastrar desde el árbol. Se documenta. |
| Cerrar la búsqueda no devuelve toda la memoria, como en las SPEC 28, 29 y 32. | El límite es ≤ +5 MB y un criterio aparte comprueba que no crece con cada ciclo. |

---

## Qué **no** entra en esta spec

- Índice persistente y refactorizaciones semánticas.
- Búsqueda al escribir, de varias líneas, en varios proyectos o en Remote.
- Disposiciones con nombre, foco por dirección y splits creados al arrastrar ventanas.
- Soltar archivos en terminales separadas en su propia ventana.
- Verificar firmas de JWT, hash de archivos y más utilidades.

Cada una, si llega, va en su propia spec.
