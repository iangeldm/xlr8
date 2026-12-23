# SPEC 39 — Mejoras de interfaz y de funciones

> **Estado:** Implementado
> **Depende de:** SPEC 08 (editor de entrada y bloques), SPEC 09 (Stats y sugerencias), SPEC 12 (desplazamiento suave), SPEC 13 (Files y editores externos), SPEC 14 (navegador integrado y `session.json`), SPEC 17 (Source Control y OpenRouter), SPEC 20 (`--bench perf`), SPEC 25 (Live Preview), SPEC 34 (menús y tamaños), SPEC 35 (búsqueda en el proyecto), SPEC 37 (panel SQL)
> **Fecha:** 2026-12-22
> **Versión:** v1.14.0
> **Objetivo:** Corregir los fallos y pulir las superficies de la sección 39 de `docs/ROADMAP.md`, sin perder funciones ni empeorar el rendimiento.

---

## Por qué existe esta spec

La sección 39 junta fallos molestos de la terminal (la vista que vuelve sola abajo, el texto que se sale del input) con superficies que quedaron a medias: Stats, el panel SQL, el menú de Files y los iconos de los editores. Van en una sola spec por decisión del usuario.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Sin hilos, temporizadores ni sondeos nuevos. Con la app quieta no se redibuja nada.
- Los logos y los anillos de Stats se rasterizan solo al dibujarse y quedan en el atlas existente. Sin pipelines ni shaders nuevos.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Causas halladas

Salen de leer el código. El paso 1 del plan las confirma con un test que falla antes de corregir nada.

| Fallo | Causa |
| --- | --- |
| La vista de bloques vuelve abajo | En `src/app.rs`, la rueda con `ui.smooth_scroll` (activo de serie) llama a `smooth_blocks_scroll`, que mueve `scroll_y` y no cambia `pinned_to_bottom`. Al acabar la animación, `BlockViewport::rebuild` llama a `clamp_scroll`, que lleva la vista al final porque sigue «anclada». Con touchpad o teclado no pasa, porque usan `scroll_by`. |
| La vista clásica se mueve con output | La animación guarda un `display_offset` absoluto. `alacritty_terminal` lo aumenta con cada línea nueva para mantener el contenido quieto, y la animación lo pisa con el valor viejo. |
| La vista de bloques se desliza con el historial lleno | `scroll_y` se mide desde arriba. Al descartarse líneas antiguas, el contenido sube bajo la vista. |
| El texto del input se sale del borde | `render_editor` (`src/editor/render.rs`) dibuja siempre desde `text_rect.x` y no tiene desplazamiento horizontal. El modo documento del mismo archivo sí lo tiene. |
| La rueda no desplaza un input largo | `render_editor` llama a `ensure_cursor_visible` en cada frame y deshace el desplazamiento de la rueda. |
| Falta un editor en el menú de la carpeta | La carpeta sí abre en el gestor. El fallo es que Antigravity IDE no se detecta: `src/files/editors.rs` busca `Programs\Antigravity\bin\antigravity.cmd`. |
| Estados vacíos altos | `panel_empty` (`src/ui/widgets.rs`) los coloca al 30 % del alto del panel (`PANEL_EMPTY_TOP`). |
| Una ventana independiente se atasca al cambiar de monitor | Con monitores de distinta escala, Windows pide el tamaño nuevo a mitad del arrastre (`WM_DPICHANGED`). La ventana principal lo aplaza hasta soltar (`src/ui/chrome/win.rs`); las independientes no tenían esa corrección y saltaban entre dos tamaños. Además, 350 ms quieta sobre la ventana principal bastaban para acoplarla a mitad del arrastre. |
| `F2` no renombra el archivo elegido con el ratón | Un clic abre el archivo y el teclado pasa a su ventana. `F2` solo lo atendía el árbol con el foco, así que llegaba a `rename_tab` y renombraba la pestaña. |
| Los diffs no enseñan las imágenes | `diff::load` (`src/files/diff.rs`) devolvía `OpenError::Binary` con cualquier binario y el visor pintaba «Binary file changed». El visor de imágenes solo sabía abrir archivos del disco, no las versiones que guarda git. |
| GRAPH dice «No commits yet» con commits | `RepoInfoUpdated` llega antes que `ChangesUpdated`: `scm_graph_request` aún no tenía repositorio (`self.changes`), descartaba la petición y nada la repetía hasta pulsar **Refresh**. |
| Modelos con error 404 | `parse_models` (`src/ai/models.rs`) no filtra. El 2026-12-22, 91 de los 487 modelos que devuelve OpenRouter son `:batch`. |

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app.

#### A. OpenRouter

1. **Filtro:** `is_chat_model(id)` en `src/ai/models.rs` devuelve `false` si la variante del id (lo que sigue a `:`) es `batch`. `:free`, `:tee` y las demás siguen.
2. **Se aplica dos veces:** en `parse_models` y al leer la caché en `read_cache`. Una caché ya guardada queda limpia sin volver a descargar. `CACHE_VERSION` no cambia.
3. **Selector:** un id `:batch` escrito a mano no se ofrece como fila. En su lugar se ve el aviso del punto 4.
4. **Modelo configurado incompatible:** `config.json` no se toca. Settings › AI muestra bajo el campo: «`X:batch` only works with OpenRouter's batch API. Use `X` instead.», con el botón **Use X**, que guarda el id sin el sufijo.
5. **Generar y Test** con un modelo así no envían nada. Muestran ese mismo mensaje. El botón de generar sigue visible, para que el aviso se pueda leer.

#### B. Desplazamiento de la terminal

6. **Bloques:** la rueda con desplazamiento suave actualiza `pinned_to_bottom` igual que `scroll_by`: subir desancla y llegar al final vuelve a anclar.
7. **Clásica:** si llegan líneas durante una animación, su valor y su destino se desplazan lo mismo que el `display_offset`.
8. **Historial lleno:** la vista de bloques conserva la línea que tenía arriba (bloque y `AbsLine`), también durante una animación. Si esa línea ya se descartó, muestra la más antigua disponible.
9. **Se mantiene:** enviar un comando, pegar en la terminal clásica y el atajo de ir al final vuelven abajo. La pantalla alternativa (`vim`, `less`) no cambia.
10. **Botón «Scroll to bottom»:** redondo, con flecha abajo, en la esquina inferior derecha de la terminal enfocada, sobre el input y sin tapar la barra de desplazamiento.
    - Se ve solo con la vista subida, en bloques y en clásica. Nunca en la pantalla alternativa.
    - Un clic baja al final y ancla. Usa la animación existente si `ui.smooth_scroll` está activo.
    - Su texto de ayuda incluye el atajo de `scroll_bottom`. No parpadea ni cuenta líneas.

#### C. Input: texto y cursor siempre visibles

11. **Desplazamiento horizontal** en `InputEditor`, común a todas sus líneas. Las líneas no se parten.
12. **Sigue al cursor** al escribir, pegar, borrar, mover el cursor, deshacer, navegar por el historial y aceptar una sugerencia. Deja 4 celdas de margen por el lado hacia el que se avanza.
13. **Se ajusta al cambiar el ancho** (redimensionar, abrir un panel, zoom). Si la línea más larga cabe, vuelve a 0.
14. **Todo usa el mismo desplazamiento:** texto, selección, texto fantasma, cursor, popup de autocompletado, clic y arrastre. Arrastrar más allá del borde desplaza la vista.
15. **La vista sigue al cursor solo cuando cambian** el texto, el cursor o el tamaño. Así la rueda desplaza un input con más líneas que `editor.max_height_lines` sin que vuelva sola.

#### D. Input: autocierre de comillas

16. **Opción nueva** `editor.auto_close_quotes` (`true`), con interruptor en Settings junto a `editor.submit_on_enter`. Se aplica en caliente. Apagada, el input se comporta como en la v1.13.1.
17. **Autocierre:** escribir `"` o `'` inserta el par y deja el cursor en medio, si se cumple todo esto:
    - No hay selección.
    - El cursor no está dentro de una cadena abierta en esa línea.
    - El carácter anterior no es una letra, un número, `_` ni `\`. En PowerShell, tampoco `` ` ``.
    - El siguiente es el fin de línea, un espacio o uno de `)`, `]`, `}`, `,`, `;`, `|`, `&`, `>`.
18. **Saltar:** escribir la misma comilla justo antes de la de cierre mueve el cursor sin insertar. Tras un escape se inserta.
19. **Envolver:** con texto seleccionado, `"` o `'` lo rodea y el texto sigue seleccionado.
20. **Borrar un par vacío:** quita las dos comillas en los cuatro casos: `Backspace` y `Delete` en medio, `Delete` antes de la primera y `Backspace` tras la última. Solo cuenta un par que sea de verdad una cadena vacía: en `"a""b"`, las dos comillas del centro no lo son.
21. **Con texto dentro** se borra solo la comilla elegida.
22. **Cada acción es un paso de deshacer.**
23. **Pegar** nunca cierra comillas. Tampoco lo hacen el cuadro de commit ni el editor de `config.json`, que comparten `InputEditor`.
24. **Las sugerencias siguen funcionando.** Hoy el texto fantasma exige el cursor al final del texto. Si tras el cursor solo queda la comilla de cierre, se calcula con el texto anterior y, al aceptarlo, la sustituye.

#### E. Source Control: mensaje de commit

25. `metrics` en `src/ui/scm/message.rs` usa el tamaño y el alto de línea de `CAPTION`, como el texto de ayuda. Ajuste de línea, selección, cursor y clics salen de la misma medida.
26. El cuadro sigue creciendo de `MIN_LINES` (3) a `MAX_LINES` (10).

#### F. Estados vacíos centrados

27. **`panel_empty`** centra en vertical el conjunto (icono, título, texto y botones) dentro del área que recibe, que empieza bajo la cabecera y los controles. Se quita `PANEL_EMPTY_TOP`. Si no cabe, empieza arriba.
28. **Superficies:**

    | Pestaña | Estados |
    | --- | --- |
    | Files | Sin carpeta, carpeta vacía, error de lectura, filtro sin resultados |
    | Search | Sin resultados y, nuevo, antes de la primera búsqueda: «Search in this project» |
    | Source Control | Sin repositorio, árbol limpio, filtro sin resultados |
    | SQL | Sin conexiones |
    | API | Sin proyectos |
    | Project | Nuevo: sin carpeta de proyecto, «No project folder» |
    | Navegador | Página de inicio, con la lista de servidores dentro del conjunto centrado |

29. Los estados de Files y Search que hoy usan `empty_state` pasan a `panel_empty`, que parte en líneas los textos largos.
30. En Source Control el centro se calcula sobre la lista, sin contar el grafo.

#### G. Navegador: cerrar la página

31. **Botón «Close page»:** icono de apagado, el último de la barra. Activo solo con una página abierta. También en la paleta: `Browser: Close Page`.
32. **Qué hace:** para Live Preview (servidor y vigilancia de su carpeta), destruye el WebView, vacía URL, título, consola, errores y estado de carga, y muestra la página de inicio. El panel sigue abierto.
33. **Se conservan** el tamaño de pantalla simulado, el zoom, las cookies y los datos del sitio. **Clear data** no cambia.
34. **Los avisos tardíos** del WebView destruido se ignoran. Cada WebView lleva un número de generación en sus eventos.
35. **`session.json`** guarda la URL vacía: al reiniciar, el panel sigue en reposo.
36. **Una URL nueva** crea otro WebView, como la primera vez. Ocultar el panel sigue sin cerrar la página, como hoy.

#### H. Files: Tree y Search

37. **Se quita la fila** con los dos botones.
38. **En el árbol,** la cabecera gana un botón de búsqueda junto a **Refresh** y **Collapse All**, con el icono `FolderSearch` y el texto «Search in project (Ctrl+Alt+F)». No usa la lupa simple, que ya marca el campo «Filter files».
39. **En la búsqueda,** la cabecera muestra una flecha «Back to files», el título «Search» y las acciones de la búsqueda.
40. **`Esc`:** en la búsqueda vuelve al árbol y le da el foco. Hoy solo suelta el teclado.
41. **Volver al árbol y regresar** conserva texto, opciones, resultados y posición. El árbol conserva su filtro, selección y posición.
42. **`Ctrl+Alt+F`** y su acción no cambian.

El renombrado se añadió durante la revisión (puntos 90 a 93, en la sección Q).

Las imágenes en los diffs se añadieron durante la revisión (puntos 94 a 101, en la sección R).

#### I. Stats

43. **Tres secciones:** **Overview**, **Commands** y **AI**.
44. **Estilo «panel de instrumentos»:** mosaico de módulos de distinto tamaño, con una cifra principal grande, anillos, medidores y minigráficos. Cada módulo tiene título, cifra, nota y su texto de ayuda al pasar por encima.
45. **Rejilla:** 12 columnas. Con menos de 720 px lógicos, una columna. Usa los colores del tema y los de las marcas; ningún color fijo nuevo.
46. **Overview:**

    | Módulo | Contenido |
    | --- | --- |
    | Commands run (grande) | Total, días activos y minigráfico de 14 días |
    | Success rate (anillo) | Porcentaje, correctos, fallidos e interrumpidos |
    | Focused time (medidor) | Total, media diaria y 14 días |
    | Average duration | Media y total |
    | Activity (ancho completo) | Mapa de calor de un año |

47. **Commands:** programas más usados, carpetas más usadas y comandos más lentos.
48. **AI:** arriba, un resumen fijo con tokens, coste estimado, tiempo activo y tareas. Debajo, tres pestañas:

    | Pestaña | Contenido |
    | --- | --- |
    | **Usage** | Mapa de calor de tokens, por agente, por hora del día y tokens de 14 días |
    | **Models** | Número de modelos, anillo de lectura de caché, salida, y tokens y coste por modelo |
    | **Tasks** | Tareas de hoy y de la semana; tokens, coste y tiempo por tarea; mapa de calor de tareas; por agente; tareas de 14 días |

49. **Sin perder datos:** todo valor, nota y texto de ayuda de las cinco páginas de la v1.13.1 sigue visible o en un texto de ayuda. Las cifras repetidas entre páginas aparecen una vez.
50. **Teclado:** `Tab` y `Shift+Tab` cambian de sección, `←` y `→` cambian de pestaña en AI. El resto no cambia.
51. **Los datos no cambian:** `src/history/stats.rs`, `src/history/ai_usage.rs` y sus archivos quedan igual.
52. **El código** pasa a `src/ui/stats/` (`mod.rs`, `modules.rs`, `overview.rs`, `commands.rs`, `ai.rs`) y se borra `src/ui/stats_panel.rs`.

#### J. Barra de estado: carpeta actual

53. **Un solo botón:** la carpeta y la flecha abren el mismo menú, con el texto «Open folder… — ruta».
54. **Menú:** **Open in file manager** (seleccionado al abrir, así `Enter` lo abre), **Copy path** y un elemento por editor instalado que abre carpetas, con su logo.
55. **Detección sin terminar:** el menú muestra «Detecting editors…» desactivado y se completa al llegar la respuesta.
56. **Sin carpeta conocida** se mantiene el aviso actual.

#### K. Antigravity IDE

57. **Nombre del ejecutable:** `antigravity-ide` antes que `antigravity`, en `PATH` y en las rutas habituales.
58. **Rutas:** en Windows, `%LOCALAPPDATA%\Programs\Antigravity IDE\bin\antigravity-ide.cmd`, y después la actual. En macOS, `/Applications/Antigravity IDE.app/Contents/Resources/app/bin/antigravity-ide`, y después la actual.
59. **Un solo editor** con el id `antigravity`, que sigue valiendo en `external_editor.preferred`. Se llama «Antigravity IDE» si se encontró por el nombre nuevo.
60. **Espacios en la ruta:** abrir una carpeta, un archivo y un archivo en una línea funciona con esa ruta.

#### L. Logos de los editores

61. **Logo oficial** para VS Code, Cursor, Zed, Sublime Text, IntelliJ IDEA, RustRover, WebStorm, PyCharm, GoLand, CLion, Windsurf, Antigravity, Notepad++, Kate, gedit, Neovim, Vim y Helix.
62. **Icono genérico** para Notepad, los editores propios (`custom`) y cualquier logo cuya fuente oficial no aparezca o cuya licencia no permita usarlo. Cada caso se anota en esta spec.
63. **Proceso existente:** SVG sin modificar en `assets/brands/svg/`, `scripts/brands.py` y un `.bin` de 128 px. `assets/brands/LICENSE.md` anota el origen de cada uno.
64. **Peso visual:** `scripts/brands.py` recorta el margen transparente de los logos de editores y los escala a una misma caja óptica. Los logos que ya existen no cambian, salvo Cursor y Antigravity si lo necesitan.
65. **Temas claros y oscuros:** un logo que no se lea sobre uno de los dos fondos lleva su variante oficial para ese fondo.
66. **Dónde:** menú de la carpeta, menú contextual de Files, demás menús con «Open with» y la lista de editores de Settings › Files.

#### M. Menú contextual de Files

67. **Move to Trash:** icono y texto en rojo, sin fondo. Al seleccionarlo usa el fondo de selección normal.
68. **Delete Permanently:** como hoy, fondo rojo con icono y texto blancos.
69. **Orden, atajos (`Del`, `Shift+Del`) y confirmaciones** no cambian. Los demás menús tampoco.

#### N. Panel SQL

70. **Icono de la pestaña:** base de datos (`Icon::Database`) en lugar de `Icon::Server`, con el mismo peso visual que las otras pestañas. SSH conserva `Icon::Server`.
71. **Filas como en Files:** texto `LABEL`, iconos `ICON_FILE`, flechas `ICON_SM`, y la misma sangría, separación, alto, guías de árbol y fondo de selección.
72. **Icono por tipo:** esquema, tabla, vista, columna y clave primaria. Las columnas `NOT NULL` cambian el icono de alerta por el texto apagado `not null` junto al tipo.
73. **Logo del motor:** SQLite o PostgreSQL en cada conexión, por el mismo proceso de la sección L.
74. **Estado:** un punto junto al logo, con texto de ayuda. Refleja el árbol y las ventanas de esa conexión:

    | Estado | Color |
    | --- | --- |
    | Connected | `success` |
    | Connecting… | `warning` |
    | Error | `error` |
    | Not connected | `text_muted` |

75. **El botón «+»** pasa a ser un botón de icono como los de las cabeceras de Files. La insignia **PROD**, el menú, **Retry** y los tipos no cambian.

#### O. Medición y release v1.14.0

76. Línea base de la v1.13.1 antes de tocar código, en `docs/PERFORMANCE.md`: `--bench perf` (6), `--bench typing` (6) y tamaño del binario.
77. `Cargo.toml` a `1.14.0`, `CHANGELOG.md` y `README.md`. Se actualizan `docs/configuration.md`, `docs/shortcuts.md`, `docs/search.md`, `docs/sql-client.md`, `docs/source-control.md`, `docs/sessions.md` y `docs/design.md`.
78. `schemas/config.schema.json` regenerado.
79. `docs/ROADMAP.md` y `docs/SPEC-PLAN.md`: la 39 pasa a hecha.
80. Website: `website/src/config/release.ts` después de publicar el tag.

#### P. Ventanas independientes

Añadido a petición del usuario durante la revisión.

81. **Cambio de monitor:** la ventana conserva su tamaño mientras se arrastra y toma el del monitor nuevo al soltarla, como la principal.
82. **Acoplar solo al soltar** sobre «Drop here to dock» (Windows). Quedarse quieta encima, cambiar su tamaño o moverla con un atajo no la acopla. En Linux y macOS, que no avisan del final del arrastre, sigue bastando con parar un momento.
83. **Barra de título de xlr8** en lugar de la gris del sistema: icono y título, volver a la ventana principal, minimizar, maximizar y cerrar. En macOS se usan los botones del sistema dentro de la barra.
84. **Sin bordes:** el contenido llega a los lados. Solo quedan la línea bajo el título y la que separa el contenido del input.
85. **Una sola cabecera:** la del panel desaparece y sus acciones pasan a la barra.
86. **Misma barra** para terminales, archivos, diffs, SQL, API y el panel de herramientas.
87. **Cerrar** la devuelve a la ventana principal; no se pierde nada.
88. **Clic derecho** en la barra abre el menú de la sesión y doble clic la maximiza.
89. **`window.decorations: "native"`** conserva la barra del sistema.

#### Q. Files: renombrar con `F2`

Añadido a petición del usuario durante la revisión.

90. **`F2` renombra el archivo elegido con el ratón:** el que está bajo el puntero o, si no hay ninguno, el elegido en el árbol cuando es el que se está viendo. En cualquier otro caso `F2` sigue renombrando la pestaña.
91. **Campo de texto completo** al renombrar y al crear archivos o carpetas: cursor y selección con el ratón, doble clic elige la palabra y triple clic todo, `Shift` amplía, `Ctrl+←/→` va por palabras y `Ctrl+Backspace`/`Ctrl+Delete` las borran.
92. **Copiar, cortar, pegar, elegir todo, deshacer y rehacer** con sus atajos. Lo pegado se queda en una línea.
93. **Clic derecho**, `Shift+F10` o la tecla Menú abren Cut, Copy, Paste y Select all sin perder la selección.

#### R. Source Control: imágenes en los diffs y GRAPH

Añadido a petición del usuario durante la revisión.

94. **El diff de una imagen, un SVG o un PDF enseña sus versiones**, con los mismos formatos que Files: «Before» y «After» si cambió, solo «Added» o «Deleted» si se añadió o se borró, y «Renamed, same content» si solo cambió de nombre.
95. **En todos los diffs:** All, Unstaged, Staged, commits y stashes. Cada lado sale de la versión que compara el diff, no del archivo actual.
96. **Lado a lado o una encima de otra**, según la disposición del diff (`Alt+V`).
97. **Zoom, arrastre, páginas y animaciones a la vez en los dos lados**, con las teclas y la rueda de Files. Bajo cada imagen, sus medidas, su peso y el zoom.
98. **SVG:** abre con las imágenes; `Ctrl+Shift+V` o el botón de la cabecera cambian a sus líneas.
99. **Clic derecho:** Copy image copia el lado bajo el puntero, y Copy path. Reveal y Open with system viewer solo aparecen en el lado que es el archivo del disco.
100. **Límites:** 64 MB por versión. Si Git LFS guarda el archivo, lo dice en vez de enseñar un error de lectura. Los demás binarios siguen con «Binary file changed».
101. **GRAPH carga sus commits al abrir la app y al cambiar de repositorio**, sin pulsar **Refresh**.

### Fuera de alcance

- Autocierre de paréntesis, corchetes, llaves o comillas invertidas en el input.
- Partir en varias filas las líneas largas del input.
- Desplazamiento horizontal en la terminal clásica, donde edita el propio shell.
- Contador de líneas nuevas en el botón de bajar.
- Usar la API por lotes de OpenRouter.
- Descargar la página al ocultar el panel del navegador o tras un tiempo sin uso.
- Datos, periodos, filtros o exportaciones nuevos en Stats.
- Cambios en la ventana de consultas SQL, sus resultados o Settings › SQL.
- Rediseñar los demás menús con acciones destructivas.
- Recordar la última forma de abrir la carpeta.
- Editores nuevos en la lista.

---

## Modelo de datos

Un solo cambio en archivos guardados: la clave `editor.auto_close_quotes`. `session.json`, `state.json`, `openrouter_models.json` y los datos de Stats conservan su formato.

### Configuración (`src/config/mod.rs`)

```rust
pub struct EditorConfig {
    pub submit_on_enter: bool,
    pub max_height_lines: usize,
    /// `"` and `'` close themselves in the input editor.
    pub auto_close_quotes: bool, // true
}
```

### Editor de entrada (`src/editor/mod.rs`)

```rust
pub struct InputEditor {
    // …
    /// Horizontal scroll in physical pixels, shared by every line.
    scroll_x: f32,
    /// The view moves to the cursor on the next frame.
    follow: bool,
}

/// How the input editor treats quotes.
pub struct QuoteOptions {
    pub enabled: bool,
    pub shell: ShellKind,
}
```

- Métodos nuevos: `type_text`, `backspace_with` y `delete_forward_with`, que reciben `QuoteOptions`. `insert_str`, `backspace` y `delete_forward` no cambian para los demás usos.
- `EditorLayout` gana `scroll_x`, que usa `hit_test_line_col`.

### Desplazamiento

```rust
/// What stays at the top of an unpinned view (src/blocks/mod.rs).
struct ViewAnchor {
    block: BlockId,
    line: Option<AbsLine>,
    /// Pixels from the top of that line, or of the block.
    offset: f32,
}
```

`AnimationMap` gana `shift(key, delta)`, que mueve el valor y el destino de una animación en curso.

### Menús (`src/ui/context_menu.rs`)

```rust
pub enum MenuIcon {
    Glyph(Icon),
    Brand(Brand),
}

pub enum MenuTone {
    Normal,
    /// Red icon and text, no fill.
    Caution,
    /// White on a red strip.
    Danger,
}
```

`MenuItem::icon` pasa a `Option<MenuIcon>` y `MenuItem::danger` a `tone: MenuTone`. El método `danger()` se mantiene, así que los menús actuales no cambian de aspecto.

### Otros

- `StatsPage`: `Overview`, `Commands`, `Ai`. Nuevo `AiTab`: `Usage`, `Models`, `Tasks`. Solo en memoria.
- `RowKind::Connection` gana `status: ConnectionStatus` (`Idle`, `Connecting`, `Connected`, `Error`).
- `BrowserPart::ClosePage`, `BrowserCommand::ClosePage` y `WidgetId::ScrollToBottom`.
- `Icon` gana `Power`, `Database`, `Table`, `Columns`, `Key` y `Schema`, añadidos con `scripts/icons.py`.
- `Brand` gana los logos de la sección L que falten, `Sqlite` y `Postgres`.

**Dependencias:** ningún crate nuevo en `Cargo.lock`.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, y clippy y tests con `--no-default-features`.

1. **Reproducir y medir.** Línea base (punto 76). Tests que fallan para las causas de «Causas halladas»: rueda en bloques, output durante una animación en clásica, historial lleno, cursor fuera del borde y rueda en un input largo. Anotar en esta spec lo confirmado y lo que haya que corregir de la tabla.
2. **Desplazamiento** (puntos 6 a 9): anclaje, `AnimationMap::shift` y `ViewAnchor`.
3. **Botón de bajar** (punto 10).
4. **Input visible** (puntos 11 a 15).
5. **Comillas** (puntos 16 a 23): opción, `QuoteOptions`, Settings y esquema.
6. **Sugerencias dentro de comillas** (punto 24).
7. **OpenRouter** (puntos 1 a 5).
8. **Mensaje de commit** (puntos 25 y 26).
9. **Estados vacíos** (puntos 27 a 30).
10. **Cerrar la página** (puntos 31 a 36).
11. **Tree y Search** (puntos 37 a 42).
12. **Menús** (puntos 67 a 69): `MenuIcon` y `MenuTone`.
13. **Antigravity IDE** (puntos 57 a 60).
14. **Logos** (puntos 61 a 66): fuentes, licencias, `scripts/brands.py` y menús.
15. **Barra de estado** (puntos 53 a 56).
16. **Panel SQL** (puntos 70 a 75).
17. **Stats, estructura** (puntos 43, 50 a 52): módulo nuevo, tres secciones y pestañas con el contenido actual.
18. **Stats, diseño** (puntos 44 a 49): rejilla, anillo, medidor y minigráfico; después cada sección.
19. **Medición final** y, si algo empeora, corregirlo antes de seguir.
20. **Cierre** (puntos 77 a 80).
21. **Ventanas independientes** (puntos 81 a 89).
22. **Renombrar en Files** (puntos 90 a 93): `InlineEdit` pasa a usar `InputEditor`.
23. **Imágenes en los diffs** (puntos 94 a 100): los decodificadores leen también de memoria y `DiffView` lleva un `MediaView` por lado.
24. **GRAPH vacío** (punto 101): se recarga al llegar los cambios de otro repositorio.

---

## Criterios de aceptación

### OpenRouter

- [x] `parse_models` y `read_cache` no devuelven ningún id `:batch` y conservan los `:free` y `:tee`. (test)
- [x] Con una caché reciente que contiene modelos `:batch`, el selector no los muestra y no hay descarga. (test)
- [x] Con `anthropic/claude-haiku-5.5:batch` configurado, Settings muestra el aviso y **Use anthropic/claude-haiku-5.5** lo corrige.
- [x] Con ese modelo, Generar y Test muestran el aviso sin enviar ninguna petición. (test)

### Desplazamiento

- [x] En bloques, tras girar la rueda hacia arriba con `ui.smooth_scroll`, la vista sigue en el mismo sitio al acabar la animación y tras 1 000 líneas nuevas. (test)
- [x] En clásica, 100 líneas que llegan durante la animación no cambian la línea superior que esta debía alcanzar. (test)
- [x] En bloques, con el historial lleno y output continuo, la línea superior no cambia mientras siga disponible. (test)
- [x] Bajar con la rueda hasta el final vuelve a anclar la vista. (test)
- [x] El botón aparece con la vista subida, desaparece abajo y en la pantalla alternativa, y un clic lleva al final.

### Input

- [x] Con una línea más ancha que el panel, el cursor queda dentro de `text_rect` tras escribir, pegar, borrar, `Home`, `End`, flechas, deshacer e historial. (test)
- [x] Un clic en el texto desplazado coloca el cursor en el carácter pulsado. (test)
- [x] Al acortar el texto o ensanchar el panel hasta que cabe, el desplazamiento vuelve a 0. (test)
- [x] El popup de autocompletado sale junto al cursor con el texto desplazado.
- [x] En un input de 20 líneas, la rueda desplaza el texto y la vista no vuelve sola. (test)

### Comillas

- [x] `"` y `'` en un input vacío dejan `"|"` y `'|'`; repetir la comilla deja el cursor detrás sin añadir otra. (test)
- [x] `don't`, `\"` y, en PowerShell, `` `" `` insertan una sola comilla. (test)
- [x] Cerrar a mano `echo "hello ` inserta una sola comilla. (test)
- [x] Con texto seleccionado, la comilla lo envuelve y la selección se mantiene. (test)
- [x] Los cuatro casos del punto 20 dejan el texto sin comillas, y con texto dentro solo se borra una. (test)
- [x] `Ctrl+Z` tras autocerrar, envolver o borrar un par deshace la acción entera. (test)
- [x] Pegar `"` inserta un solo carácter. (test)
- [x] Con `git commit -m "fix"` en el historial, `git commit -m "|"` muestra la sugerencia y aceptarla deja `git commit -m "fix"`. (test)
- [x] Con `editor.auto_close_quotes: false` no se inserta ni se borra ninguna comilla extra. (test)

### Paneles

- [x] El texto escrito en el cuadro de commit mide lo mismo que su texto de ayuda. El cuadro mide 3 líneas vacío y no pasa de 10. (test)
- [x] `panel_empty` deja el mismo espacio arriba y abajo, con 1 px de tolerancia, cuando cabe; si no cabe, empieza arriba. (test)
- [x] Todos los estados del punto 28 salen centrados bajo su cabecera, en tema claro y oscuro.
- [x] **Move to Trash** se ve en rojo sin fondo y **Delete Permanently** en blanco sobre rojo. El borrado permanente sigue pidiendo confirmación.
- [x] Files no tiene la fila Tree / Search. El botón, la flecha, `Esc` y `Ctrl+Alt+F` cambian de vista y conservan el estado de las dos.

### Navegador

- [x] **Close page** deja la página de inicio con el panel abierto y, en Windows, no queda ningún proceso `msedgewebview2.exe` hijo de xlr8 pasados 5 s.
- [x] Con Live Preview activo, su puerto deja de responder tras **Close page**.
- [x] Un evento de un WebView ya cerrado no cambia la URL ni el título. (test)
- [x] Tras cerrar la página y reiniciar xlr8, el panel sigue en reposo.
- [x] Escribir otra URL vuelve a cargar una página.

### Stats

- [x] La navegación tiene tres secciones y AI tiene tres pestañas.
- [x] Una lista en esta spec recorre cada valor, nota y texto de ayuda de las cinco páginas de la v1.13.1 y dice dónde está ahora. No falta ninguno.
- [x] Con anchos de 480, 720 y 1 600 px lógicos ningún módulo se sale ni se solapa. (test de la rejilla)
- [x] Sin datos, leyendo los registros y con datos se ven bien en tema claro y oscuro.
- [x] Con Stats abierta y quieta no hay redibujados.

### Editores y barra de estado

- [x] Con un entorno de prueba que solo tiene `Programs\Antigravity IDE\bin\antigravity-ide.cmd`, `detect_with` devuelve el id `antigravity` con el nombre «Antigravity IDE». (test en Windows)
- [ ] En el PC de desarrollo, el menú de la carpeta lista Antigravity IDE y abre la carpeta actual en él. **Pendiente:** sale en el menú con su logo; abrir la carpeta en él no se ha probado a mano.
- [x] Un clic en la carpeta o en la flecha abre el menú, y `Enter` abre el gestor de archivos.
- [x] Cada editor de la lista de la sección L muestra su logo, o esta spec dice por qué usa el genérico.
- [x] Los logos de editores ocupan la misma caja óptica, con un 5 % de tolerancia en su lado mayor. (comprobación en `scripts/brands.py`)
- [x] Los logos se ven nítidos y legibles a 100, 150 y 200 % en tema claro y oscuro.

### Ventanas independientes

- [x] Al cruzar tres veces entre un monitor al 100 % y otro al 125 %, la ventana no cambia de tamaño hasta el final. Antes cambiaba en cada cruce.
- [x] Quieta 1,2 s sobre la zona de acople no se acopla; al soltarla ahí, sí.
- [x] La barra es la de xlr8 y sus partes no se pisan. (test) Minimizar, maximizar, restaurar, cerrar y volver funcionan.
- [x] No hay más líneas que la de debajo del título y la de encima del input, en tema claro y oscuro.
- [ ] Arrastre con un ratón real entre monitores. **Pendiente:** se comprobó moviendo la ventana por programa, no a mano.
- [ ] Linux y macOS. **Pendiente:** prueba a mano en `docs/manual-tests.md`.

### Renombrar en Files

- [x] Tras un clic en un archivo, `F2` abre su campo con el nombre elegido sin la extensión, aunque el puntero ya no esté encima.
- [x] El campo copia, corta, pega en una línea, deshace y elige todo. (test)
- [x] El ratón coloca el cursor, selecciona al arrastrar y elige con doble y triple clic. (test)
- [x] El menú del clic derecho conserva la selección y sus acciones funcionan.

### Imágenes en los diffs y GRAPH

- [x] Una imagen cambiada, añadida, borrada o renombrada se ve en su diff.
- [x] Staged, commits y renombrados usan la versión que toca. (test)
- [x] Un SVG cambia entre sus imágenes y sus líneas; un PDF enseña sus páginas.
- [x] Guardar la imagen actualiza el diff; una versión que no cambió no se vuelve a leer. (test)
- [x] El menú del lado antiguo no ofrece abrir el archivo del disco.
- [ ] El zoom con `Ctrl+rueda` mueve los dos lados. **Pendiente:** prueba a mano en `docs/manual-tests.md`.
- [x] GRAPH enseña los commits al abrir la app y al pasar a otro repositorio.

### SQL

- [x] El icono de la pestaña es una base de datos y su alto dibujado no pasa del mayor de las otras pestañas.
- [x] Las filas usan el mismo texto, alto y sangría que el árbol de Files.
- [x] Cada conexión muestra el logo de su motor y un punto que pasa por los cuatro estados del punto 74. (test del cálculo del estado)
- [x] Todas las acciones del panel de la SPEC 37 siguen funcionando.

### Rendimiento y cierre

Seis ejecuciones alternadas frente a la v1.13.1, en la misma máquina y por medianas:

- [x] `--bench typing`: `key_to_present_editor_ms_p99` y el de modo clásico ≤ +3 %.
- [ ] `--bench perf`: `first_frame_ms` ≤ +3 %, `idle_rss_bytes` ≤ +1 %, `context_menu_open_ms` ≤ +5 %. **No concluyente:** `first_frame_ms` e `idle_rss_bytes` cumplen. `context_menu_open_ms` sube un 16,5 % en las seis ejecuciones y un 0,3 % en otras veinte. Detalle en `docs/PERFORMANCE.md`.
- [x] `--bench perf`: `idle_redraws` e `idle_threads` no suben.
- [x] El binario crece como mucho 512 KiB.
- [x] `Cargo.lock` no gana ningún crate.
- [ ] CI pasa en Windows, Ubuntu y macOS, con y sin las features por defecto. **Pendiente:** necesita el push. En Windows pasan fmt, clippy y tests con y sin las features por defecto.
- [x] `CHANGELOG.md` no presenta como probado en Linux o macOS nada que solo haya pasado CI.

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** una sola spec para toda la lista. **No:** dividirla.
- **Sí:** clic en la carpeta = menú. **No:** abrir el gestor directamente ni recordar la última elección.
- **Sí:** la carpeta ya abría bien; el fallo era Antigravity IDE. Corrige lo que decía el ROADMAP.
- **Sí:** botón en la cabecera para buscar en el proyecto. **No:** selector segmentado ni pestañas.
- **Sí:** Stats como panel de instrumentos. **No:** informe de terminal ni resumen editorial.
- **Sí:** pestañas dentro de AI. **No:** página larga ni selector de métricas.
- **Sí:** borrar el par vacío entero con `Backspace` o `Delete`. **No:** una comilla por pulsación.
- **Sí:** `editor.auto_close_quotes`, activado de serie. **No:** sin opción.
- **Sí:** Move to Trash en rojo sin fondo y Delete Permanently como está. **No:** quitar el fondo a los dos ni juntarlos en una entrada.
- **Sí:** botón flotante para bajar al final.
- **Sí:** icono de apagado para cerrar la página. **No:** una X, que ya detiene la carga.
- **Sí:** en SQL, filas como Files, iconos por tipo, estado visible y logos de los motores.

- **Sí:** ventanas independientes sin marco y con la barra de xlr8.
- **Sí:** `F2` renombra el archivo elegido con el ratón.

**Tomadas al añadir las secciones P y Q:**

- **Sí:** reutilizar `InputEditor` en el campo de Files. **No:** ampliar su editor propio, que repetía parte de lo mismo.
- **Sí:** que el archivo bajo el puntero gane a `rename_tab`. **No:** mirar solo el elegido en el árbol: con el foco en una terminal, `F2` cambiaría un archivo que no se está mirando.

**Tomadas al añadir la sección R:**

- **Sí:** guardar en la vista los bytes comprimidos de cada versión mientras el diff está abierto: volver a pintarla o copiarla no depende de git ni del archivo actual. **No:** pedirlos otra vez.
- **Sí:** los dos lados se mueven juntos, para comparar el mismo punto.
- **No:** panel de detalles ni búsqueda en PDF dentro del diff: están en Files, a un clic con «Show file».
- **Sí:** `git show --no-textconv`: un conversor configurado para imágenes daría texto en vez de la imagen.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** confirmar cada causa con un test que falla antes de corregir.
- **Sí:** corregir también la rueda en un input largo. Es el mismo efecto «imán» y el mismo código.
- **Sí:** desplazar el input en horizontal. **No:** partir las líneas: cambia el alto del input y mueve la terminal al escribir.
- **Sí:** no autocerrar dentro de una cadena abierta, ni siquiera la otra comilla. Se pierde algún caso útil y se evitan comillas sobrantes.
- **Sí:** reglas calculadas sobre el texto. **No:** recordar qué comillas insertó xlr8: ese estado se desajusta al deshacer o pegar.
- **Sí:** mantener las sugerencias con el cursor antes de la comilla de cierre. Sin eso, el autocierre las quitaría.
- **Sí:** filtrar solo `:batch`. **No:** una lista de variantes permitidas, que ocultaría las nuevas que sí funcionan.
- **Sí:** avisar del modelo incompatible. **No:** cambiar `config.json` sin permiso.
- **Sí:** un solo id `antigravity` para los dos nombres. Conserva la configuración actual.
- **Sí:** icono genérico para Notepad. **No:** el logo de Windows, que no es el del editor.
- **Sí:** anillos rasterizados en el atlas. **No:** un shader nuevo.
- **Sí:** `FolderSearch` para la búsqueda en el proyecto. **No:** la lupa, que ya es el filtro de nombres.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Una causa de la tabla no se confirma. | El paso 1 va antes de corregir. Se busca la real y se corrige la tabla. |
| Conservar la línea superior encarece `rebuild` con miles de bloques. | Búsqueda binaria y solo con la vista desanclada. `--bench perf` y `--bench typing` lo miden. |
| El autocierre molesta en algún shell o idioma. | Reglas conservadoras, tests por shell y opción para apagarlo. |
| No hay logo oficial en SVG de algún editor, o su licencia no lo permite. | Icono genérico y una nota en esta spec. |
| Los logos nuevos engordan el binario. | Límite de 512 KiB. Los 26 actuales ocupan 158 KB. |
| El sistema tarda en cerrar los procesos del WebView, o crear otro falla. | El criterio da 5 s. Si falla la creación, se usa el navegador del sistema, como hoy. |
| El rediseño de Stats pierde un dato. | La lista de valores se escribe antes de borrar las páginas viejas. |
| Quien usa el clic en la carpeta para abrir el gestor necesita una pulsación más. | El gestor es el primer elemento y está seleccionado. Se anota en `CHANGELOG.md`. |
| La ruta de Antigravity IDE en macOS no se ha comprobado. | Es una candidata más: si no existe, se busca en `PATH`. No se anuncia como probada. |
| Linux y macOS solo pasan CI. | Close page y el menú de la carpeta se añaden a `docs/manual-tests.md`. |

---

## Qué **no** entra en esta spec

- Autocierre de otros caracteres y líneas partidas en el input.
- La API por lotes de OpenRouter.
- Descargar páginas del navegador de forma automática.
- Datos o filtros nuevos en Stats.
- Cambios en la ventana de consultas SQL o en Settings › SQL.
- Edición en los diffs y ayudas de código (SPEC 40).

Cada una, si llega, va en su propia spec.

---

## Registro de la implementación

### Causas

Las cinco causas con test fallan en el commit del paso 1, con el código de la v1.13.1, y pasan después de sus correcciones:

| Test | Sin corregir |
| --- | --- |
| `smooth::tests::wheel_up_stays_after_the_animation_and_new_output` | la vista vuelve a la línea 182 en lugar de quedarse en la 173 |
| `smooth::tests::blocks_keep_the_top_line_with_a_full_history` | la línea superior pasa de la 1731 a la 1732 |
| `smooth::tests::output_during_the_animation_keeps_its_destination` | se ve la línea 279 en lugar de la 179 |
| `editor::render::tests::the_caret_stays_inside_a_long_line` | el cursor queda fuera del borde |
| `editor::tests::the_wheel_scrolls_a_long_input` | la rueda se deshace en el frame siguiente |

**Corrección a la tabla de causas:** en la vista clásica hay una causa más. Al llegar output, `PtyOutput` también descartaba la animación en curso, así que la rueda se quedaba a medio camino. En bloques, la vista volvía abajo de golpe por lo mismo.

### Logos con icono genérico

- **Notepad++, Kate y gedit (GNOME Text Editor):** su dibujo está bajo GPL o LGPL, que no encaja dentro del binario MIT de xlr8.
- **Notepad y los editores propios (`custom`):** no hay logo oficial, como prevé el punto 62.

El logo de SQLite es la pluma sin el nombre, tomada de devicon: el logo de svgl lleva el texto y no se lee a 16 px. El origen de cada archivo está en `assets/brands/LICENSE.md`.

### Stats: dónde está cada dato de la v1.13.1

**Overview**

| Antes | Ahora |
| --- | --- |
| Commands run: total | Overview › Commands run, cifra |
| Commands run: días activos | Overview › Commands run, nota |
| Commands run: ayuda «N succeeded · N failed · N interrupted» | Overview › Commands run, ayuda; y visible en Success rate |
| Success rate: porcentaje | Overview › Success rate, centro del anillo |
| Success rate: «N failed» | Overview › Success rate, leyenda |
| Success rate: ayuda | Overview › Success rate, ayuda |
| Average duration: media | Overview › Average duration, cifra |
| Average duration: «… in total» | Overview › Average duration, nota |
| Average duration: ayuda | Overview › Average duration, ayuda |
| Focused time: total | Overview › Focused time, cifra |
| Focused time: «… a day» | Overview › Focused time, nota |
| Focused time: ayuda | Overview › Focused time, ayuda |
| Activity: total y días, mapa de un año, ayuda de cada día, leyenda | Overview › Activity, igual |
| Focused time, last 14 days: total | Overview › Focused time, texto sobre las barras |
| Focused time, last 14 days: barra y ayuda de cada día (tiempo y comandos) | Overview › Focused time, barras |

**Commands**

| Antes | Ahora |
| --- | --- |
| Most used programs: logo, nombre, veces, barra y ayuda (veces, éxito, media y total) | Commands › Most used programs, igual |
| Most used directories: carpeta, veces, barra y ayuda | Commands › Most used directories, igual |
| Slowest commands: comando, duración, carpeta, fecha, logo y ayuda | Commands › Slowest commands, igual |

**AI usage**

| Antes | Ahora |
| --- | --- |
| Tokens: total y ayuda con el desglose | AI › resumen, Tokens |
| Tokens: «N output» | AI › Models, Output; y en la ayuda de Tokens |
| Estimated cost: total, «at list prices» y ayuda | AI › resumen, Estimated cost |
| Active time: total, mensajes y ayuda | AI › resumen, Active time |
| Tasks: total y ayuda | AI › resumen, Tasks |
| Tasks: «… per task» | AI › Tasks, Cost per task |
| Activity: mapa de calor de tokens | AI › Usage, Activity |
| By agent: tokens, coste, tiempo y tareas, con su ayuda | AI › Usage, By agent |
| By hour of the day: barras y ayuda | AI › Usage, By hour of the day |
| Tokens, last 14 days: barras y ayuda (tokens, coste y tareas) | AI › Usage, Tokens, last 14 days |

**Models**

| Antes | Ahora |
| --- | --- |
| Models: número y ayuda | AI › Models, Models |
| Cache read: tokens, «N% of tokens» y ayuda | AI › Models, Cache read: el porcentaje en el anillo y los tokens al lado |
| Output: tokens y ayuda | AI › Models, Output |
| By model: logo, nombre, tokens, coste, barra y ayuda | AI › Models, By model |

**Tasks**

| Antes | Ahora |
| --- | --- |
| Tasks: total y ayuda «Prompts sent to the agents, all time.» | AI › resumen, Tasks |
| Tasks: «N today · N this week» | AI › Tasks, Tasks this week: la semana en la cifra y hoy en la nota |
| Tokens per task y ayuda | AI › Tasks, Tokens per task |
| Cost per task, «estimated» y ayuda | AI › Tasks, Cost per task |
| Time per task y ayuda | AI › Tasks, Time per task |
| Tasks per day: mapa de calor y ayuda | AI › Tasks, Tasks per day |
| By agent: tareas, tokens y coste por tarea, con su ayuda | AI › Tasks, By agent |
| Tasks, last 14 days: barras, «hover a day for its cost» y ayuda | AI › Tasks, Tasks, last 14 days |

**Descripciones de las páginas:** las de Overview, Commands y AI usage siguen bajo el título de su sección. Las de Models y Tasks están bajo las pestañas de AI.

### Desviaciones

- **Línea base (paso 1):** el binario de la v1.13.1 se compiló antes de tocar código, pero se midió al final, alternado con el nuevo en la misma sesión.
- **Comillas en teclas muertas:** en teclados como el inglés internacional, la comilla y la letra siguiente llegan juntas (`"h`) y no se cerraba. Se corrigió al revisar los criterios, en un commit propio y con su test.
- **`Icon::Database`** se usa también en el estado vacío, las filas de ventanas, la paleta y **Open in SQL**, no solo en la pestaña.
- **Cifra principal de Stats:** si no cabe en su módulo, usa el tamaño de las demás en lugar de cortarse.
- **`website/src/config/release.ts`** (punto 80) sigue en 1.13.1 hasta que se publique el tag.

- **Secciones P y Q:** se añadieron con la spec ya en `Implementado`, durante la revisión y antes de publicar la v1.14.0.

### Comprobación de los criterios

Los marcados «(test)» pasan en la suite. Los visuales se miraron en Windows con un perfil aparte, al 100 %, en los temas xlr8 Dark y xlr8 Light:

- **Close page:** de 6 procesos `msedgewebview2.exe` a 0 pasados 5 s; escribir la dirección otra vez carga la página. El puerto de Live Preview deja de responder y, tras reiniciar, el panel sigue en reposo.
- **Stats en reposo:** 16 ms de CPU en 10 s, menos que la terminal en reposo (78 ms). Se midió la CPU, no el número de redibujados.
- **Icono de SQL:** alto 0,896 em; el mayor de las otras pestañas es 0,900.
- **Logos:** revisados a 16, 24 y 32 px sobre fondo oscuro y claro.
- **Acciones del panel SQL:** cubiertas por los tests de la SPEC 37 y, a mano, abrir una conexión SQLite. No se probó con un servidor PostgreSQL.
- **Ventanas independientes:** en tres cruces, 0 cambios de tamaño frente a 3 antes, y el paso más lento baja de 24 a 5 ms. Al soltar pasa de 615×867 a 769×1084. Vistas la terminal, un archivo y el panel de herramientas; SQL y API no se miraron en su propia ventana.
- **Renombrar en Files:** visto con clic, `F2`, selección con el ratón, cortar, pegar y elegir todo desde el menú, guardar y crear un archivo. Con el foco en una terminal, `F2` renombra la pestaña. Los atajos de teclado del campo los cubre el test. `F2` con el puntero sobre otro archivo no se vio en la app: la prueba no mueve el ratón real.
- **Imágenes en los diffs:** vistos un PNG cambiado, añadido, borrado y renombrado, un GIF animado, un SVG y un PDF, en tema oscuro y claro, lado a lado y uno encima de otro. Commits y Staged los cubre el test con un repositorio real. No se vieron en la app el zoom con `Ctrl+rueda`, Copy image ni un archivo de Git LFS.
