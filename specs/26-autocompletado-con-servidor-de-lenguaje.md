# SPEC 26 — Inteligencia de código (LSP multilenguaje, Astro, integración con linters) y Snippets por lenguaje

> **Estado:** Implementado
> **Depende de:** SPEC 18 (editor multipestaña), SPEC 19 (diagnósticos, linters y autocompletado local), SPEC 20 (rendimiento), SPEC 22 (editor fluido, gramáticas Astro/MDX/Prisma)
> **Fecha:** 2026-12-14
> **Versión:** v1.4.0
> **Objetivo:** Convertir el editor integrado de xlr8 en un entorno ligero pero completo para escribir código con tipado real (miembros, imports, tipos propios, errores en vivo, hover, definición y firma de funciones) en TypeScript/JavaScript, Astro y otros lenguajes mediante un cliente LSP propio de mínimo consumo, integrado con los linters de SPEC 19 y acompañado de un motor ultrarrápido de snippets por lenguaje (exportables y con `!` para HTML5 de serie), sin degradar el rendimiento de la terminal ni del editor.

---

## Por qué existe esta spec

El autocompletado de SPEC 19 solo sugiere palabras ya presentes en el archivo abierto, y los linters CLI solo corren al guardar. Para escribir código real sin saltar a VS Code hacen falta cuatro piezas que encajen juntas:

1. **Conocimiento real de tipos y proyecto:** ver propiedades y métodos de una variable, recordar `type`/`interface`/`class` definidos en el archivo o en otros módulos, completar rutas e imports y añadir el `import` automáticamente al aceptar un símbolo.
2. **Soporte multilenguaje real, incluido Astro:** la arquitectura LSP no debe estar atada a TypeScript; debe cubrir de serie TypeScript/JavaScript, Astro (con su mezcla de frontmatter TS, template y estilos), Rust, Python, Go y HTML/CSS/JSON, y permitir añadir cualquier otro servidor LSP por configuración.
3. **Diagnósticos unificados en vivo (LSP + Linter):** ver errores de tipos y avisos mientras se escribe sin duplicar trabajo con los linters CLI de SPEC 19 (como `tsc` o `cargo check`), manteniendo los linters de reglas/estilo (`biome`, `eslint`, `ruff`) como complemento.
4. **Snippets por lenguaje configurables y exportables:** expandir estructuras frecuentes desde el propio popup de autocompletado (empezando por `!` en HTML para generar la plantilla HTML5) y guardarlos en la configuración para llevarlos entre máquinas con `--export-settings` / `--import-settings`.

**Regla innegociable de xlr8:** la terminal y el arranque no se enteran. Sin archivos de código compatibles abiertos no existe ningún proceso LSP, ningún hilo extra ni consumo adicional de RAM o CPU. Con el servidor activo, la latencia de tecla a `present` y los `frame p99 < 2 ms` se mantienen intactos.

---

## Principios de rendimiento (invariantes)

Cada decisión de diseño de esta spec se subordina a estas reglas:

- **Cero costo en reposo:** `lsp-manager` y sus hilos se crean de forma perezosa al abrir el primer archivo con un servidor disponible y configurado. Si el usuario solo usa la terminal o abre texto plano, el consumo es idéntico al de v1.3.0.
- **Hilo de UI 100 % libre de bloqueo:** nunca se lanza un proceso, nunca se lee `PATH`/`node_modules`, nunca se serializa/deserializa JSON-RPC ni se espera IPC en el hilo de UI. Todo corre en `lsp-manager` y en los hilos `reader`/`writer` de cada servidor.
- **Sincronización incremental (`TextDocumentSyncKind::Incremental`):** `CodeBuffer` emite el delta exacto (`range` + `text`) de cada edición. Nunca se reenvía el archivo entero por cada tecla (solo se recurre a `Full` si un servidor no soporta incremental).
- **Coalescing + cancelación agresiva:**
  - Las ediciones rápidas se agrupan con un debounce corto (`didChange` a ~45 ms), pero se envían de inmediato (*flush*) antes de disparar `completion`, `hover`, `definition` o `signatureHelp` para garantizar coherencia exacta.
  - Cualquier petición en vuelo obsoleta se cancela inmediatamente con `$/cancelRequest`. Toda respuesta asociada a una `doc_version` anterior a la actual se descarta antes de llegar a la UI.
- **Filtrado y ranking local sin ida y vuelta:** si el servidor responde `isIncomplete: false`, el cliente conserva la lista en memoria para esa sesión de popup y filtra/rankea localmente (< 0.2 ms) mientras el usuario sigue tecleando, evitando nuevas rondas JSON-RPC hasta un *trigger character* (`.`, `/`, `"`, `'`, `<`, `:`, `@`, etc.) o borrado del prefijo.
- **Resolución perezosa (`completionItem/resolve`):** nunca se pide documentación ni `additionalTextEdits` pesados para cientos de ítems; solo se resuelve el ítem seleccionado actualmente (con caché de popup) o justo al aceptarlo.
- **Presupuestos y límites estrictos:**
  - **Tamaño máximo de documento para LSP:** archivos > 1 MiB o > 20 000 líneas no se sincronizan con el LSP (siguen con validación local y completado de palabras de SPEC 19).
  - **Tope de servidores activos simultáneos:** LRU de hasta `max_servers` (defecto `4`). Al superar el límite se apaga limpiamente el servidor menos usado sin pestañas activas (o el más antiguo inactivo).
  - **Apagado por inactividad:** 60 s (`idle_timeout_secs`, configurable) tras cerrar la última pestaña de ese `(lenguaje, raíz)`.
  - **Tope de ítems y diagnósticos en UI:** máximo 50 ítems rankeados en el popup (8 visibles con scroll) y máximo 200 diagnósticos por documento en el renderer/Problems tray.
- **Conversión UTF-16 ↔ UTF-8 con *fast path* ASCII:** si `line.is_ascii()`, la columna UTF-16 es igual al offset en bytes (`O(1)` sin iterar). Solo las líneas con caracteres no-ASCII recorren UTF-16 en un único módulo centralizado y testeado con emojis y CJK.
- **Snippets en < 0.05 ms:** índice en memoria por `LanguageId` reconstruido únicamente al cargar/recargar `config.json`. Cero asignaciones por tecla cuando no hay prefijo candidato; expansión instantánea sin esperar al LSP.
- **Sin dependencias pesadas ni runtime async:** cliente LSP en Rust puro con `std::thread`, `serde` y `serde_json` (ya presentes en `Cargo.toml`). Sin `tokio` ni `async-std`.

---

## Alcance

### Dentro

1. **Cliente LSP propio, mínimo y agnóstico al lenguaje (`src/lsp/`):**
   - Transporte JSON-RPC 2.0 sobre `stdin`/`stdout` con encuadre `Content-Length`, un hilo `reader` y un hilo `writer` por proceso, coordinados por un `lsp-manager` perezoso.
   - Ciclo de vida completo: `initialize`, `initialized`, `textDocument/didOpen`, `didChange` (incremental), `didSave`, `didClose`, `workspace/didChangeWatchedFiles` (conectado al watcher de archivos existente para que los tipos creados/modificados en otros archivos se reflejen al instante), `$/cancelRequest`, `shutdown` y `exit`.
   - Limpieza garantizada de árboles de procesos: *Job Object* con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` en Windows (evitando procesos `node.exe` huérfanos lanzados vía `.cmd`) y grupos de procesos (`setsid`/`killpg`) en Unix.

2. **Soporte multilenguaje de serie + Astro + extensibilidad:**
   - xlr8 **no incluye ni descarga** ningún servidor ni runtime (Node, Python, etc.). Busca ejecutables primero en el proyecto (`node_modules/.bin`, `.venv/bin`, `.venv/Scripts`) y luego en `PATH`, igual que los linters de SPEC 19.
   - Si falta un servidor al abrir un archivo de un lenguaje soportado, muestra un aviso discreto **una sola vez por sesión y lenguaje** (no intrusivo, con el comando de instalación) y el editor sigue funcionando con snippets, validación local y palabras de SPEC 19.
   - **Perfiles integrados:**

     | Lenguaje | Extensiones | Binario(s) detectados (en orden) | Raíz de proyecto (`root_markers`) | Notas específicas |
     | --- | --- | --- | --- | --- |
     | TypeScript / JS | `.ts`, `.tsx`, `.js`, `.jsx`, `.mts`, `.cts`, `.mjs`, `.cjs` | `typescript-language-server --stdio` (alternativa configurable: `vtsls --stdio`) | `tsconfig.json`, `jsconfig.json`, `package.json` | Comparte instancia por raíz entre TS y JS. |
     | **Astro** | `.astro` | `astro-ls --stdio` (`@astrojs/language-server`) | `astro.config.*`, `tsconfig.json`, `package.json` | Detecta y pasa automáticamente `initializationOptions.typescript.tsdk` (`node_modules/typescript/lib`). |
     | Rust | `.rs` | `rust-analyzer` | `Cargo.toml` | Respeta `Cargo.toml` de workspace. |
     | Python | `.py`, `.pyi` | `basedpyright-langserver --stdio`, `pyright-langserver --stdio`, `pylsp` | `pyproject.toml`, `pyrightconfig.json`, `setup.py`, `.git` | Busca primero en `.venv` / `venv` del proyecto. |
     | Go | `.go` | `gopls` | `go.mod`, `go.work` | Un servidor por módulo/workspace. |
     | HTML | `.html`, `.htm` | `vscode-html-language-server --stdio` | `package.json`, `.git` (o carpeta del archivo) | Complementa los snippets HTML (como `!`). |
     | CSS / SCSS / Less | `.css`, `.scss`, `.less`, `.pcss` | `vscode-css-language-server --stdio` | `package.json`, `.git` (o carpeta del archivo) | Validación y propiedades CSS. |
     | JSON / JSONC | `.json`, `.jsonc` | `vscode-json-language-server --stdio` | `package.json`, `.git` (o carpeta del archivo) | Complementa el validador local instantáneo. |

   - **Soporte dedicado para Astro (`.astro`):**
     - Resolución automática de `tsdk`: busca `node_modules/typescript/lib` subiendo desde el archivo hasta la raíz del proyecto (y como respaldo, en instalaciones globales comunes o la ruta indicada en `code_editor.lsp.servers.astro.initialization_options.typescript.tsdk`).
     - Envía `initializationOptions: { "typescript": { "tsdk": "<ruta>" } }` en `initialize` para habilitar tipado completo en el frontmatter (`--- ... ---`), `Astro.props`, `interface Props`, imports de componentes `.astro`/`.tsx`/`.ts`, expresiones `{...}` en el template y errores de tipos en vivo.
     - Sincroniza `didSave` y cambios en disco (`didChangeWatchedFiles`) de archivos `.ts`/`.tsx`/`.d.ts`/`.astro` de la misma raíz para que `astro-ls` actualice tipos e interfaces recién creados en otros archivos sin reiniciar.
   - **Extensible por usuario (`code_editor.lsp.servers`):** permite añadir cualquier servidor LSP (Vue `vue-language-server`, Svelte `svelteserver`, Tailwind, `clangd`, `zls`, `lua-language-server`, etc.), desactivar un servidor integrado o sobreescribir `command`, `args` y `initialization_options`.

3. **Funciones de ayuda de código en el editor:**
   - **Popup de autocompletado unificado (SPEC 19 evolucionado):**
     - Combina en una sola lista coherente y rankeada: **Snippets del lenguaje** + **Resultados semánticos del LSP** + **Palabras locales** (estas últimas como respaldo instantáneo mientras el LSP arranca o si no hay LSP, deduplicadas cuando llegan resultados semánticos).
     - Muestra icono/insignia de tipo (`Fn`, `Var`, `Prop`, `Type`, `Iface`, `Class`, `Mod`, `Kw`, `Snip`), etiqueta, detalle de tipo a la derecha (p. ej. `(id: string) => Promise<User>`) y panel lateral/inferior compacto con la documentación corta del ítem seleccionado (resuelta perezosamente).
     - Disparadores automáticos: al escribir ≥ 2 caracteres de identificador, tras *trigger characters* del servidor (`.`, `/`, `"`, `'`, `<`, `:`, `@`, etc.), al escribir el prefijo exacto de un snippet de 1 carácter (como `!` en HTML), o manualmente con `Ctrl+Space`.
     - **Auto-import:** al aceptar un ítem con `additionalTextEdits` (p. ej. un símbolo exportado de otro módulo o paquete), aplica la inserción del símbolo y el `import` en **una sola operación atómica de Undo** (`Ctrl+Z` revierte ambos juntos).
     - **Completado de rutas e imports:** dentro de `import ... from "..."` o `import("...")` completa rutas relativas y paquetes de `node_modules`.
     - **Memoria de tipos creados:** al definir `type`, `interface`, `class`, `struct`, `enum` o funciones con tipo de retorno en el buffer (sin guardar) o en otros archivos del proyecto, el servidor los sugiere y valida de inmediato gracias a `didChange` incremental + `didChangeWatchedFiles`.
   - **Diagnósticos en vivo y cooperación con linters (SPEC 19):**
     - `textDocument/publishDiagnostics` actualiza en tiempo real los subrayados ondulados (`ui.error`, `ui.warning`, `ui.accent`), los marcadores del gutter, los tooltips al pasar el ratón y la bandeja **Problems** (`Ctrl+Shift+M` / `F8` / `Shift+F8`), sin necesidad de guardar.
     - Nuevo `DiagnosticSource::Lsp(String)` en `crate::lint::Diagnostic` (etiquetado por servidor: `ts`, `astro`, `rust-analyzer`, `pyright`, `gopls`, etc.).
     - **Deduplicación inteligente con linters CLI (SPEC 19):**
       - Cuando el LSP de un lenguaje está en estado `Ready`, xlr8 omite automáticamente los linters CLI redundantes de tipo/compilación (`tsc` cuando `typescript-language-server`/`vtsls` está `Ready`; `cargo check` cuando `rust-analyzer` está `Ready`; configurable con `code_editor.lsp.suppress_redundant_cli_linters`, defecto `true`).
       - Los linters de reglas/estilo (`biome`, `eslint`, `ruff` y linters personalizados) **siguen funcionando** junto al LSP para aportar errores de lint, formato y buenas prácticas.
       - Si ambos producen un diagnóstico en la misma línea/columna con el mismo código o mensaje equivalente, se deduplica priorizando el más específico.
       - Se extiende la detección de linters CLI de SPEC 19 para reconocer también `.astro` en Biome/ESLint cuando el proyecto los configura.
   - **Hover (`textDocument/hover`):** al detener el puntero ~300 ms sobre un símbolo (o con atajo `Ctrl+K Ctrl+I` / paleta), muestra un tooltip ligero con su tipo, firma y documentación en Markdown básico (resaltado inline), sin bloquear el scroll.
   - **Ir a la definición (`textDocument/definition`):** `F12` o `Ctrl+clic` (`Cmd+clic` en macOS) salta a la definición del símbolo, abriendo el archivo destino en una pestaña del editor (incluso dentro de `node_modules` o stdlib en modo lectura) y centrando la línea/columna exacta. `Alt+←` vuelve a la posición anterior (pila de navegación de saltos en memoria).
   - **Ayuda de firma (`textDocument/signatureHelp`):** al escribir `(` o `,` en una llamada a función, muestra una franja compacta encima del cursor con la firma y el parámetro activo resaltado; `Esc` la oculta. Cancelable y desactivable.
   - **Acciones rápidas básicas (`textDocument/codeAction` bajo demanda):** con `Ctrl+.` (`Cmd+.` en macOS) sobre una línea con diagnóstico o símbolo sin importar, consulta `codeAction` (solo bajo demanda, nunca en cada tecla) y ofrece aplicar *quick fixes* simples (`WorkspaceEdit` en el archivo actual, p. ej. «Add import…» o corrección del servidor/linter) como un solo paso de Undo.

4. **Sistema de Snippets por lenguaje (`src/files/snippets.rs`):**
   - **Creación y gestión por lenguaje:**
     - Cada snippet se asocia a uno o más identificadores de lenguaje (`html`, `typescript`, `typescriptreact`, `javascript`, `javascriptreact`, `astro`, `rust`, `python`, `go`, `css`, `json`, `markdown`, o `*` para todos).
     - Definido por `prefix` (texto disparador, soporta 1 o más caracteres incluyendo símbolos como `!`), `body` (lista de líneas o cadena) y `description` opcional.
     - Soporte de **tabstops** estilo VS Code: `$1`, `$2`, …, `${1:valor por defecto}` y `$0` (posición final del cursor). Al aceptar el snippet:
       - Se expande respetando la indentación actual de la línea y el estilo del buffer (`Spaces: N` o `Tabs`).
       - Se registra como **un único paso de Undo**.
       - Si tiene tabstops, selecciona el primero (`$1`), `Tab` salta al siguiente, `Shift+Tab` retrocede, y llegar a `$0` o pulsar `Esc` cierra la sesión de tabstops.
   - **Snippet por defecto para HTML (`!`):**
     - Incluido de serie para lenguaje `html` (`.html`, `.htm`). Al escribir `!` aparece en el popup de autocompletado (`!  HTML5 boilerplate  [Snip]`); al pulsar `Tab` o `Enter` se expande exactamente a:

       ```html
       <!DOCTYPE html>
       <html lang="en">
       <head>
         <meta charset="UTF-8">
         <meta name="viewport" content="width=device-width, initial-scale=1.0">
         <title>Document</title>
       </head>
       <body>
         
       </body>
       </html>
       ```

       Internamente usa `${1:Document}` en `<title>` y `$0` en la línea indentada dentro de `<body>`, de modo que el usuario puede cambiar el título o pulsar `Tab` para caer directo dentro de `<body>` listo para escribir.
     - El usuario puede sobrescribir cualquier snippet integrado (definiendo otro con el mismo `language` + `prefix`) o desactivarlo (`"disabled": true`).
   - **Persistencia en configuración, UI y exportación/importación:**
     - Guardados en `config.json` bajo `code_editor.snippets` (con JSON Schema completo y hot-reload en caliente).
     - **UI en Settings › Files › Code Editor › Snippets:** lista filtrable por lenguaje, crear/editar/duplicar/eliminar snippets con editor multilínea para `body`, restaurar snippets por defecto, y botones **Export snippets…** / **Import snippets…** (acepta el formato de xlr8 y también archivos de snippets de VS Code `{ "Nombre": { "prefix": ..., "body": ..., "description": ... } }`).
     - **Exportación global automática:** al formar parte de `config.json`, `xlr8 --export-settings` / `--import-settings` y **Settings › Advanced › Export/Import settings** incluyen y restauran todos los snippets automáticamente sin cambiar el formato `SettingsBundle` v2.

5. **Estado, controles en el editor y apartado Settings › Extensions:**
   - El pie del editor muestra un indicador compacto del servidor activo del tab actual: `LSP: ts (starting…)`, `LSP: astro`, `LSP: rust-analyzer`, o un aviso discreto si el binario falta.
   - Interruptores y ajustes en **Settings › Files › Code Editor** (y **Language Servers (LSP)**): activar/desactivar LSP globalmente, timeout de inactividad, máximo de servidores simultáneos, suprimir linters CLI redundantes, hover/signature help, gestión de servidores personalizados y gestión de snippets.
   - **Apartado Settings › Extensions (`src/lsp/extensions.rs`, `SettingsPage::Extensions`):**
     - Explica explícitamente que xlr8 no empaqueta runtimes ni servidores externos para mantener el binario ligero y el consumo en reposo en cero.
     - Permite **instalar y desinstalar manualmente con un botón** (en segundo plano, sin bloquear la UI) los servidores LSP y linters opcionales dentro de la carpeta gestionada `<data_dir>/extensions/`: **TypeScript & JavaScript (LSP)**, **Astro (LSP, incluye `tsdk`)**, **HTML, CSS & JSON (LSP)**, **Biome (Linter & Formatter)**, **Rust (`rust-analyzer`)**, **Python (`pyright`)** y **Go (`gopls`)**.
     - El registro LSP (`src/lsp/registry.rs`), la resolución `tsdk` de Astro (`src/lsp/astro.rs`) y los linters/formateadores CLI (`src/lint/cli.rs`) descubren automáticamente los binarios instalados en `<data_dir>/extensions/` sin modificar el `PATH` global del usuario.
   - Paleta de comandos: **Editor: Restart Language Server**, **Editor: Stop All Language Servers**, **Editor: Go to Definition**, **Editor: Quick Fix**, **Editor: Manage Snippets**.
   - Si un servidor muere inesperadamente, se reintenta una vez con backoff corto; si vuelve a fallar en menos de 30 s, pasa a `Failed` (con opción manual de reiniciar) para evitar bucles de reinicio que consuman CPU.

### Fuera de alcance (para specs futuras)

- Renombrar símbolos en múltiples archivos (`textDocument/rename`), buscar todas las referencias en todo el proyecto (`textDocument/references`), jerarquía de llamadas (`callHierarchy`) y *inlay hints* inline.
- Coloreado semántico por LSP (`textDocument/semanticTokens`): syntect en `highlight-worker` ya ofrece resaltado instantáneo con costo mínimo.
- Formateo por LSP: SPEC 19 ya cubre formateo rápido por `stdin`/`stdout` (`biome`, `prettier`, `rustfmt`, `ruff`, `gofmt`).
- Descargar, instalar o actualizar automáticamente binarios LSP o Node.js desde xlr8.
- Refactorings complejos multi-archivo o emmet completo (más allá de snippets configurables como `!`).

---

## Arquitectura y flujo de datos

```
┌─────────────────────────────────────────────────────────────────────────┐
│ Hilo de UI (0 bloqueo, < 2 ms/frame)                                    │
│  CodeBuffer ──► delta incremental (range, text, version)                │
│  SnippetIndex (en memoria, < 0.05 ms) ──► candidatos de snippet         │
│  CompletionPopup ◄── mezcla Snippets + LSP (filtrado local) + Palabras  │
│  Problems Tray & Underlines ◄── Diagnósticos (Local + CLI + LSP)        │
└───────────────────┬─────────────────────────────────▲───────────────────┘
                    │ mpsc::Sender<LspCommand>        │ UserEvent::Lsp(...)
┌───────────────────▼─────────────────────────────────┴───────────────────┐
│ lsp-manager (hilo único, creado perezosamente al 1er archivo LSP)       │
│  - Mapa LRU de servidores activos: HashMap<ServerKey, ServerHandle>     │
│  - Detección de binarios (proyecto -> PATH) + caché de resolución       │
│  - Coalescing de didChange (~45 ms) + cancelación $/cancelRequest       │
│  - Reenvío de eventos del watcher (didChangeWatchedFiles)               │
│  - Temporizador de inactividad (idle_timeout_secs = 60 s)               │
└───────────────────┬─────────────────────────────────▲───────────────────┘
                    │                                 │
        ┌───────────▼───────────┐         ┌───────────▼───────────┐
        │ ServerHandle (ts)     │         │ ServerHandle (astro)  │
        │  - writer thread      │         │  - writer thread      │
        │  - reader thread      │         │  - reader thread      │
        │  - JobObject / pgid   │         │  - tsdk auto-detect   │
        │  - proceso externo    │         │  - proceso externo    │
        └───────────────────────┘         └───────────────────────┘
```

### Detalles clave de implementación para máximo rendimiento

1. **Tipos LSP propios y mínimos (`src/lsp/protocol.rs`):**
   - En el Paso 1 se evalúa `lsp-types` vs structs propios. Preferencia fuerte por **structs propios mínimos** con `serde` (`#[serde(default)]`, `#[serde(rename_all = "camelCase")]`): solo modelan los ~18 mensajes que xlr8 usa realmente, evitando ~40 000 líneas de tipos generados, decenas de dependencias transitivas y aumento del tamaño del binario release.
2. **Buffer reutilizable en el hilo `reader`:**
   - El hilo `reader` lee encabezados `Content-Length` con `BufReader` y reutiliza un `Vec<u8>` de lectura (encogiéndolo si supera 2 MiB tras un mensaje puntual grande) para evitar fragmentación de memoria.
3. **Deduplicación y caché de detección de binarios:**
   - La búsqueda de ejecutables (`node_modules/.bin`, `.venv`, `PATH`) y de `tsdk` para Astro corre en `lsp-manager` y se cachea por `(lenguaje, raíz)` durante la sesión (invalidada al pulsar *Restart Language Server*).
4. **Coexistencia de Astro y TypeScript en el mismo proyecto:**
   - En un proyecto Astro con archivos `.astro` y `.ts`:
     - Si solo se abren `.astro`, únicamente arranca `astro-ls` (nunca `typescript-language-server`).
     - Si además se abren `.ts`/`.tsx`, arranca `typescript-language-server` para los `.ts` y ambos comparten las notificaciones `didChangeWatchedFiles` para mantenerse sincronizados al guardar.
5. **Conversión UTF-16 ↔ byte offset (`src/lsp/utf16.rs`):**
   - `byte_col_to_utf16(line: &str, byte_col: usize) -> u32`: si `line.is_ascii()` retorna `byte_col.min(line.len()) as u32` en `O(1)`.
   - `utf16_to_byte_col(line: &str, utf16_col: u32) -> usize`: si `line.is_ascii()` retorna `(utf16_col as usize).min(line.len())` en `O(1)`.
   - Fallback Unicode exacto que siempre cae en un `char_boundary` válido (nunca pánico por índices mal formados de un servidor externo).
6. **Aplicación segura de `TextEdit` múltiples:**
   - Al aplicar ediciones de auto-import o quick-fix (`additionalTextEdits`), se ordenan de abajo hacia arriba (línea/columna descendente) y se validan solapamientos antes de mutar `CodeBuffer` en un único paso de Undo, ajustando la posición del cursor automáticamente.
7. **Presentación visual de autocompletado y popover de hover:**
   - **Superficie consistente (`Elevation::Floating`):** todos los popups del editor (autocompletado, hover, ayuda de firma y Quick Fixes) usan exactamente la misma superficie, borde y sombra (`Elevation::Floating`) que el resto de menús desplegables de xlr8 (`completion_popup`, `context_menu`, `profile_menu`, Settings).
   - **Lista limpia y agrupada por categoría:** cada fila del popup de autocompletado muestra únicamente el **nombre del símbolo** a la izquierda y su **insignia de tipo coloreada según el tema de código** (`Var`/`Prop`/`Field`, `Fn`, `Iface`/`Type`/`Class`, `Kw`, `[Snip]`, `File`, `abc`) a la derecha — sin texto de detalle invasivo al seleccionar. Los ítems del LSP se agrupan en orden predecible (**Variables/Propiedades → Funciones/Métodos → Tipos/Interfaces/Clases → Snippets/Archivos → Keywords**) y el foco inicial al abrirse comienza siempre en la primera opción (índice `0`).
   - **Popover de hover con resaltado de sintaxis:** pasar el puntero ~300 ms sobre un símbolo (o `Ctrl+Shift+I`) abre un popover amplio en fuente monoespaciada (`MONO`, hasta 20 líneas, centrado y con padding generoso) que muestra la firma y estructura completa de tipos (`const`, `interface`, `type`, `function`, `(alias)`, objetos anidados) coloreada con los tokens `syntax` del tema de código activo, más documentación JSDoc separada por un divisor sutil.
   - **Resolución de alias `paths` de `tsconfig.json` y `tsserver.path`:** el completado de rutas resuelve tanto `./`/`../` como alias `compilerOptions.paths` (`@/*`) definidos en `tsconfig.json`/`jsconfig.json` (con caché en memoria validada por `mtime` para cero I/O repetido al escribir), y `typescript-language-server` recibe automáticamente `initializationOptions.tsserver.path` apuntando a un `tsserver.js` de TypeScript 6 (local o de `<data_dir>/extensions/`).
8. **Apertura instantánea sin destello blanco y menor presión de memoria:**
   - `HighlightRequest::Open` en `src/files/highlight.rs` pre-resalta de inmediato la primera pantalla visible (líneas `0..120`) y emite `UserEvent::Highlighted` en el mismo paso, eliminando el ida y vuelta extra que dejaba el código sin color durante los primeros milisegundos al abrir o reabrir un archivo.
   - Al cargar un archivo en `src/app/viewer_ui.rs`, un único `Arc<str>` se reutiliza entre resaltado de sintaxis, detección de indentación, validación local, vista previa Markdown y `didOpen` del LSP, evitando 3–4 copias completas del buffer en el hilo de UI.

---

## Modelo de datos

### LSP (`src/lsp/`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LspLanguage {
    TypeScript, // .ts, .tsx, .js, .jsx, .mts, .cts, .mjs, .cjs
    Astro,      // .astro
    Rust,       // .rs
    Python,     // .py, .pyi
    Go,         // .go
    Html,       // .html, .htm
    Css,        // .css, .scss, .less, .pcss
    Json,       // .json, .jsonc
    Custom(u16), // índice interno a servidor definido por el usuario
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServerKey {
    pub language: LspLanguage,
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
    Starting,
    Ready,
    Unavailable { install_hint: String },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Snippet,
    Function,
    Method,
    Variable,
    Field,
    Property,
    Class,
    Interface,
    TypeParameter,
    Module,
    Keyword,
    File,
    Text,
}

#[derive(Debug, Clone)]
pub struct CompletionEntry {
    pub label: String,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub kind: CompletionKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub insert_text: String,
    pub is_snippet: bool,
    /// Ediciones extra (por ejemplo, añadir un `import` en la parte superior).
    pub additional_edits: Vec<LspTextEdit>,
    /// Identificador opaco para `completionItem/resolve` perezoso (si falta doc/edits).
    pub resolve_payload: Option<serde_json::Value>,
}
```

### Diagnósticos (`src/lint/mod.rs`)

Se añade una variante a `DiagnosticSource` sin romper el sistema actual de SPEC 19:

```rust
pub enum DiagnosticSource {
    LocalSyntax(&'static str),
    Cli(String),
    /// Diagnóstico en vivo desde un servidor LSP (p. ej. `"ts"`, `"astro"`, `"rust-analyzer"`).
    Lsp(String),
}
```

### Snippets (`src/files/snippets.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
pub struct UserSnippet {
    /// Texto disparador en el editor (p. ej. "!", "clg", "afc").
    pub prefix: String,
    /// Líneas de expansión; admite tabstops `$1`, `${1:default}` y `$0`.
    pub body: SnippetBody, // String o Vec<String>
    #[serde(default)]
    pub description: Option<String>,
    /// Permite desactivar un snippet integrado (p. ej. `!` en `html`).
    #[serde(default)]
    pub disabled: bool,
}

/// Sesión activa de tabstops en el editor tras expandir un snippet.
#[derive(Debug, Clone)]
pub struct ActiveSnippetSession {
    /// Rango total del snippet insertado (salir de aquí cancela la sesión).
    pub start: CursorPos,
    pub end: CursorPos,
    /// Tabstops ordenados (`$1`, `$2`, ..., `$0`), actualizados al editar.
    pub stops: Vec<SnippetTabstop>,
    pub current: usize,
}
```

### Configuración en `config.json`

Se amplía `code_editor` (manteniendo compatibilidad total hacia atrás; todas las claves son opcionales y tolerantes):

```json
{
  "code_editor": {
    "lsp": {
      "enabled": true,
      "idle_timeout_secs": 60,
      "max_servers": 4,
      "max_file_size_kb": 1024,
      "hover": true,
      "signature_help": true,
      "suppress_redundant_cli_linters": true,
      "servers": {
        "typescript": { "disabled": false },
        "astro": {
          "initialization_options": {
            "typescript": { "tsdk": null }
          }
        },
        "vue": {
          "command": "vue-language-server",
          "args": ["--stdio"],
          "extensions": ["vue"],
          "root_markers": ["package.json", "tsconfig.json"]
        }
      }
    },
    "snippets": {
      "enabled": true,
      "by_language": {
        "html": [
          {
            "prefix": "!",
            "description": "HTML5 boilerplate",
            "body": [
              "<!DOCTYPE html>",
              "<html lang=\"en\">",
              "<head>",
              "  <meta charset=\"UTF-8\">",
              "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\">",
              "  <title>${1:Document}</title>",
              "</head>",
              "<body>",
              "  $0",
              "</body>",
              "</html>"
            ]
          }
        ],
        "typescript": [
          {
            "prefix": "clg",
            "description": "console.log",
            "body": ["console.log($1);$0"]
          }
        ]
      }
    }
  }
}
```

> **Nota sobre defaults:** `code_editor.snippets.by_language` solo guarda en `config.json` los snippets creados, editados o desactivados por el usuario. El snippet `!` de `html` vive como integrado en el binario y está disponible inmediatamente sin escribir nada en `config.json`; si el usuario lo edita o añade más, se guardan en `config.json` y se exportan automáticamente con el resto de la configuración.

---

## Plan de implementación

> **Regla obligatoria en cada paso:** antes de cerrar cada paso, ejecutar `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features` (para validar también la compilación sin `browser` ni `avif`).

1. **Línea base, prueba técnica y presupuesto de rendimiento (`docs/PERFORMANCE.md`, `src/bench.rs`):**
   - Comparar structs LSP propios mínimos vs `lsp-types` (MSRV 1.92, tamaño binario y tiempo de compilación) y confirmar structs propios.
   - Registrar la línea base de `v1.3.0` (`--bench perf`, `--bench typing`, `--bench files`) y medir `typescript-language-server` y `astro-ls` en un proyecto pequeño y en uno grande: tiempo hasta `Ready`, latencia de completado, RAM del proceso externo e impacto en tecla→`present`.
2. **Motor de Snippets y Tabstops en memoria (`src/files/snippets.rs`, `src/files/code_buffer.rs`):**
   - Implementar el índice en memoria por `LanguageId` (< 0.05 ms), parser de tabstops (`$1`, `${1:default}`, `$0`), expansión respetando `EditOptions` (`Spaces`/`Tabs` e indentación de la línea actual) en un único paso de Undo, y sesión interactiva de tabstops (`Tab`/`Shift+Tab`/`Esc`).
   - Incluir el snippet integrado `!` para HTML5 con la estructura exacta (`${1:Document}` y `$0` dentro de `<body>`).
   - Añadir tests unitarios de parser, indentación, tabstops, undo atómico y tiempo de evaluación (< 0.1 ms).
3. **Configuración, UI de Snippets, exportación/importación e integración en el popup (`src/config/`, `src/files/complete.rs`, `src/ui/settings/`, `src/app/`):**
   - Añadir `code_editor.snippets` en `Config`, regenerar `schemas/config.schema.json` y conectar hot-reload (reconstruyendo el índice solo cuando cambia la config).
   - Integrar los snippets en el popup de autocompletado con insignia `[Snip]` y soporte de triggers de 1 carácter (como `!`) únicamente en lenguajes donde exista ese prefijo exacto.
   - Construir la sección **Settings › Files › Code Editor › Snippets** (crear, editar con campo multilínea, duplicar, desactivar/eliminar, restaurar defecto, y botones **Export/Import snippets JSON** compatibles también con formato VS Code) + comando `Editor: Manage Snippets` en la paleta.
   - Verificar transferencia íntegra en `xlr8 --export-settings` / `--import-settings` y `cargo test schemas_up_to_date`.
4. **Transporte LSP, protocolo mínimo y conversión UTF-16 (`src/lsp/{mod,protocol,transport,utf16}.rs`):**
   - Definir structs JSON-RPC 2.0 y los mensajes LSP mínimos con `serde`/`serde_json` (sin `tokio` ni runtime async).
   - Implementar transporte `stdin`/`stdout` con encuadre `Content-Length`, buffer reutilizable en `reader`, hilos `reader`/`writer`, cancelación `$/cancelRequest`, *Job Object* (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) en Windows y grupos de procesos (`setsid`/`killpg`) en Unix.
   - Implementar `utf16.rs` con *fast path* ASCII `O(1)` y fallback Unicode seguro a `char_boundary`. Añadir tests unitarios (emojis, CJK, CRLF) y tests de integración con un servidor LSP falso (mock) en Rust.
5. **Registro multilenguaje, soporte dedicado de Astro y configuración LSP (`src/lsp/{registry,astro}.rs`, `src/config/`, `src/ui/settings/`):**
   - Implementar la tabla de perfiles integrados (TypeScript/JS, Astro, Rust, Python, Go, HTML, CSS, JSON), detección de raíz (`root_markers`) y resolución de binarios proyecto (`node_modules/.bin`, `.venv`) → `PATH` con caché por `(lenguaje, raíz)`.
   - Implementar `astro.rs` con detección automática de `initializationOptions.typescript.tsdk` (`node_modules/typescript/lib` + fallback global + override manual).
   - Añadir `code_editor.lsp` (`enabled`, `idle_timeout_secs`, `max_servers`, `max_file_size_kb`, `hover`, `signature_help`, `suppress_redundant_cli_linters`, `servers`) en `Config`, regenerar `schemas/config.schema.json` y añadir sus controles en **Settings › Files › Code Editor**.
6. **Gestor de ciclo de vida `lsp-manager` y estado en UI (`src/lsp/manager.rs`, `src/event.rs`, `src/app/`, `src/ui/viewer/`):**
   - Implementar el hilo único `lsp-manager` creado perezosamente al abrir el primer archivo compatible (0 costo si no se abre ninguno).
   - Gestionar instancias por `(lenguaje, raíz)`, tope LRU `max_servers` (4), apagado por inactividad (`idle_timeout_secs = 60 s`), reintento único con backoff (pasando a `Failed` si falla de nuevo en < 30 s), aviso discreto único por lenguaje si falta el binario, indicador en el pie del editor y comandos en paleta (`Editor: Restart Language Server`, `Editor: Stop All Language Servers`).
   - Añadir tests de ciclo de vida, expulsión LRU, apagado por inactividad y 0 procesos huérfanos.
7. **Sincronización incremental de documentos y watcher de archivos (`src/files/code_buffer.rs`, `src/lsp/sync.rs`, `src/files/watch.rs`, `src/app/`):**
   - Emitir deltas incrementales (`range`, `text`, `doc_version`) desde las mutaciones de `CodeBuffer` (con fallback a `Full` si el servidor no declara incremental) y aplicar el límite estricto de tamaño (`1 MiB` / `20 000` líneas).
   - Implementar coalescing de `didChange` (~45 ms) con *flush* inmediato antes de peticiones interactivas, `didOpen`, `didSave`, `didClose` y conexión del `DirWatcher` a `workspace/didChangeWatchedFiles` para que tipos/interfaces creados en otros archivos (TS y Astro) se reflejen en vivo.
8. **Diagnósticos LSP en vivo e integración/deduplicación con linters de SPEC 19 (`src/lint/`, `src/lsp/diagnostics.rs`, `src/app/`):**
   - Añadir `DiagnosticSource::Lsp(String)` y procesar `textDocument/publishDiagnostics` (tope 200 por documento) actualizando subrayados, gutter, tooltips y bandeja **Problems** sin guardar.
   - Implementar `suppress_redundant_cli_linters` (omitir `tsc` y `cargo check` cuando su LSP esté `Ready`), mantener `biome`, `eslint` y `ruff` en paralelo con deduplicación por posición/código, y añadir `.astro` a la detección de linters CLI de SPEC 19.
9. **Completado semántico unificado, filtrado local, resolución perezosa y auto-import (`src/lsp/completion.rs`, `src/files/complete.rs`, `src/ui/viewer/`, `src/app/`):**
   - Mezclar **Snippets + LSP + palabras locales** en el popup con insignias de `CompletionKind`, detalle de tipo a la derecha y panel compacto de documentación.
   - Implementar filtrado y ranking local (< 0.2 ms) cuando `isIncomplete: false`, cancelación de peticiones obsoletas, `completionItem/resolve` perezoso solo para el ítem enfocado/aceptado, completado de rutas/paquetes dentro de `import` y aplicación ordenada y atómica de `additionalTextEdits` (auto-import en un solo paso de Undo).
10. **Hover, Ir a la definición (`F12`/`Ctrl+clic`) y pila de navegación (`src/lsp/nav.rs`, `src/ui/viewer/`, `src/app/`):**
    - Implementar Hover con retardo de ~300 ms y caché por posición (más atajo `Ctrl+K Ctrl+I`) renderizando tipo/firma y Markdown básico sin bloquear el scroll.
    - Implementar `textDocument/definition` con `F12` y `Ctrl+clic` (`Cmd+clic` en macOS), abriendo el archivo destino en una pestaña (en modo solo lectura si pertenece a `node_modules`/stdlib) y manteniendo una pila de saltos con `Alt+←` para regresar.
11. **Ayuda de firma (`signatureHelp`) y Acciones rápidas bajo demanda (`codeAction`) (`src/lsp/actions.rs`, `src/ui/viewer/`, `src/app/`):**
    - Implementar `textDocument/signatureHelp` al escribir `(` y `,` mostrando una franja compacta con la firma y el parámetro activo resaltado (cancelable y descartable con `Esc`).
    - Implementar `textDocument/codeAction` estrictamente bajo demanda con `Ctrl+.` (`Cmd+.` en macOS) para aplicar quick-fixes simples sobre el archivo actual en un único paso de Undo.
12. **Benchmarks, documentación, actualización del website y cierre de `v1.4.0`:**
    - **Benchmarks:** compilar en `release`, ejecutar `--bench perf`, `--bench`, `--bench typing` y `--bench files` (con y sin LSP activo), verificar todas las invariantes de rendimiento y registrar los números en `docs/PERFORMANCE.md`.
    - **Documentación y versión del repo:** actualizar `docs/editor.md`, `docs/configuration.md`, `docs/shortcuts.md`, `docs/ROADMAP.md`, `README.md`, `CHANGELOG.md`, `THIRD_PARTY_LICENSES.md` (si aplica), `schemas/config.schema.json` y subir `Cargo.toml` a `1.4.0`.
    - **Actualización del website (`website/`):**
      - Actualizar la versión `v1.4.0`, enlaces de descarga/release, badges y bloques de funcionalidades en la landing (`website/src/`).
      - Publicar la nueva entrada del blog de lanzamiento `v1.4.0` en inglés y español (`website/src/content/blog/`) respetando el esquema de `website/src/content.config.ts`.
      - Actualizar la documentación de Starlight en inglés y español (`website/src/content/docs/`): editor de código (LSP multilenguaje, Astro, integración con linters, snippets), configuración (`code_editor.lsp`, `code_editor.snippets`), atajos de teclado y rendimiento.
      - Verificar el sitio ejecutando `pnpm check`, `pnpm eslint`, `pnpm prettier:check` y `pnpm build` dentro de `website/`.
    - **Cierre:** validar todos los checks de CI (`cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo check --no-default-features`, `cargo build --release`) y marcar SPEC 26 como `Implementado`.

---

## Criterios de aceptación

### Inteligencia de código (LSP) y Astro

- [ ] En un archivo `.ts`/`.tsx`/`.js`, escribir `.` tras una variable tipada lista sus propiedades y métodos con sus tipos exactos.
- [ ] Crear un `type`, `interface` o `class` nuevo en el mismo archivo o en otro módulo del proyecto se refleja inmediatamente en el autocompletado y en la validación de tipos sin reiniciar el servidor.
- [ ] Aceptar un símbolo exportado por otro archivo o paquete inserta el símbolo y añade su `import` en un solo paso de Undo (`Ctrl+Z` revierte ambos).
- [ ] Dentro de las comillas de un `import` se completan rutas relativas y paquetes instalados.
- [ ] En un archivo `.astro`, el servidor `astro-ls` recibe automáticamente `tsdk`, autocompleta propiedades y tipos en el frontmatter (`--- ... ---`), `Astro.props`, componentes importados y expresiones `{...}`, y reporta errores de tipos en vivo.
- [ ] Otros lenguajes configurados de serie (`rust-analyzer`, `pyright`/`basedpyright`, `gopls`, HTML/CSS/JSON) arrancan automáticamente cuando el binario está instalado y el usuario abre uno de sus archivos; además se puede añadir un servidor LSP personalizado desde `config.json`.
- [ ] Hover muestra tipo y documentación; `F12` o `Ctrl+clic` abre la definición (en la misma pestaña o abriendo el archivo destino) y `Alt+←` regresa; `signatureHelp` muestra parámetros al escribir `(` / `,`; `Ctrl+.` aplica quick-fixes simples en un solo Undo.

### Integración con linters y diagnósticos

- [ ] Los errores y avisos de tipos del LSP aparecen subrayados y en **Problems** mientras se escribe (sin guardar) y desaparecen al corregirlos.
- [ ] Con `typescript-language-server` o `rust-analyzer` en estado `Ready`, no se ejecutan `tsc` ni `cargo check` redundantes al guardar, mientras `biome`, `eslint` y `ruff` siguen reportando sus reglas sin duplicados.
- [x] Sin servidor LSP instalado, el editor funciona igual que en v1.3.0, muestra un único aviso discreto por lenguaje/sesión con cómo instalarlo, y mantiene snippets, validación local y linters CLI.
- [x] El apartado **Settings › Extensions** explica por qué los servidores no vienen empaquetados y permite instalar y desinstalar manualmente con un botón los servidores LSP (TypeScript/JS, Astro, HTML/CSS/JSON, Rust, Python, Go) y linters/formateadores (Biome) en `<data_dir>/extensions/`, detectados automáticamente sin tocar el `PATH` global.

### Snippets por lenguaje

- [x] En un archivo `.html`/`.htm`, escribir `!` muestra el snippet `HTML5 boilerplate` en el popup y aceptar con `Tab`/`Enter` inserta la estructura HTML5 exacta con cursor en `Document` (`$1`) y salto con `Tab` al interior de `<body>` (`$0`), todo reversible con un solo `Ctrl+Z`.
- [x] El usuario puede crear, editar, desactivar y eliminar snippets por lenguaje desde **Settings › Files › Code Editor › Snippets** o en `config.json` con hot-reload inmediato.
- [x] Los snippets se guardan en la configuración y se transfieren íntegros con `xlr8 --export-settings` / `--import-settings` y desde la UI de Settings (además de exportar/importar JSON de snippets).

### Rendimiento y estabilidad

- [x] Sin abrir archivos con LSP compatible, no se lanza ningún proceso ni hilo LSP; el tiempo de arranque y la RAM en reposo no varían más de un 5 %.
- [ ] La latencia de tecla a `present`, en terminal y en editor, no sube más de un 5 % con uno o más servidores LSP activos, y `frame p99` se mantiene por debajo de 2 ms.
- [x] Evaluar candidatos de snippets tarda < 0.1 ms y filtrar resultados locales de LSP tarda < 0.2 ms.
- [x] Archivos > 1 MiB o > 20 000 líneas no se envían al LSP y siguen siendo fluidos al desplazarse y editar.
- [x] Cerrar el último archivo de un servidor lo termina a los `idle_timeout_secs` (60 s); cerrar xlr8 no deja procesos huérfanos en Windows, Linux ni macOS.
- [x] `cargo fmt --check`, `cargo clippy`, `cargo test` (incluyendo `schemas_up_to_date`), `cargo check --no-default-features` y `cargo build --release` pasan en Windows, Linux y macOS.
- [x] El website (`website/`) está actualizado a `v1.4.0` (landing, enlaces de descarga, entrada del blog EN/ES y docs de Starlight EN/ES) y pasa `pnpm check`, `pnpm eslint`, `pnpm prettier:check` y `pnpm build`.

---

## Decisiones

- **Sí:** LSP propio y mínimo sobre JSON-RPC en procesos aparte en vez de intentar replicar un comprobador de tipos en Rust. Es la única forma fiable de entender tipos reales en TS, Astro, Rust, Python y Go.
- **Sí:** activar LSP por defecto (`code_editor.lsp.enabled: true`), perezoso y totalmente desactivable. Cero costo si no se abren archivos compatibles y experiencia completa al instante si el usuario tiene el servidor instalado.
- **Sí:** incluir Hover, Ir a la definición (`F12`), Ayuda de firma y Quick Fix bajo demanda en `v1.4.0`: sobre el transporte LSP ya construido aportan gran parte de la experiencia de IDE sin añadir costo en reposo.
- **Sí:** arquitectura multilenguaje desde el primer día con soporte de primera clase para Astro (incluida la detección automática de `tsdk`), evitando refactorizaciones futuras.
- **Sí:** snippets nativos en memoria guardados en `config.json` para que hot-reload, JSON Schema y `--export-settings`/`--import-settings` funcionen sin formato paralelo ni archivos huérfanos.
- **No:** empaquetar Node.js ni servidores LSP dentro de xlr8. Inflaría el binario en decenas/cientos de MB y obligaría a mantener actualizaciones de terceros.
- **No:** ejecutar `codeAction` ni `completionItem/resolve` de forma masiva al escribir; siempre bajo demanda o solo para el ítem enfocado.

---

## Riesgos y mitigaciones

| Riesgo | Mitigación |
| --- | --- |
| Servidores LSP (`tsserver`, `astro-ls`, `rust-analyzer`) consumen mucha RAM en proyectos grandes | Arranque perezoso, tope LRU `max_servers` (4), apagado por inactividad (60 s), límite de tamaño de archivo (1 MiB) e interruptor global/por servidor. |
| `astro-ls` falla o no resuelve tipos TS si falta `tsdk` | Resolución automática subiendo por `node_modules/typescript/lib` + fallback global + mensaje claro en el pie si falta `typescript` en el proyecto + override en config. |
| Ejecutar binarios locales de `node_modules/.bin` o `.venv` ejecuta código del proyecto | Mismo criterio que los linters de SPEC 19; en el Paso 4 se evalúa añadir confirmación de confianza por carpeta si se detecta binario local no confiable. |
| Posiciones UTF-16 mal convertidas provocan corrupciones en `TextEdit` / auto-import | Módulo único `src/lsp/utf16.rs` con fast-path ASCII, clamping seguro a `char_boundary` y batería de tests con emojis, CJK y CRLF. |
| Procesos huérfanos en Windows al lanzar wrappers `.cmd` (`typescript-language-server.cmd`, `astro-ls.cmd`) | Lanzar cada servidor dentro de un *Job Object* con `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (y `killpg` en Unix) y verificarlo en tests en vivo. |
| Diagnósticos duplicados entre LSP y linters CLI de SPEC 19 | Supresión automática de `tsc`/`cargo check` cuando su LSP está `Ready` y deduplicación por posición/código para linters complementarios (`biome`, `eslint`, `ruff`). |
| Trigger de 1 carácter (`!`) en snippets molesta al escribir código normal (p. ej. `!flag` en JS/TS) | Los triggers de 1 carácter solo se activan en los lenguajes donde existe un snippet con ese prefijo exacto (p. ej. `!` solo en `html`) y nunca auto-expanden sin confirmación explícita (`Tab`/`Enter`). |
