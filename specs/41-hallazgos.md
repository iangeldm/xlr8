# SPEC 41 — Registro de hallazgos

> Acompaña a [`41-revision-de-codigo.md`](41-revision-de-codigo.md). Cada hallazgo lleva número, archivo, tipo, descripción, resultado y commit.

## Punto de partida (v1.15.0, `05d59d1`)

Recuentos de un script que quita comentarios y cadenas, busca los patrones y descarta lo que está bajo `#[cfg(test)]`.

| Dato | Valor |
| --- | --- |
| Archivos `.rs` en `src/` · líneas | 392 · 242.321 |
| Tests | 1.864 |
| Funciones de 200 líneas o más | 58 |
| Funciones de más de 300 líneas en `src/app.rs` y `src/app/` | 8 |
| Marcas `dead_code` fuera de tests | 169 |
| `unwrap()`, `expect()` y `unreachable!` fuera de tests | 5 (más otros 5 en `src/scm/testutil.rs`, que solo se compila en los tests) |
| `src/app.rs` | 12.036 líneas |
| Binario (Windows) | 46.048.768 bytes |

## Cobertura

La spec pedía leer cada módulo. Con 244.334 líneas no se pudo leer todo: **leído entero, el 22 %; por partes, otro 29 %; el 49 % restante solo se barrió**. «Leído entero» es todo el código del archivo que no es test. «Por partes» son archivos de los que se leyeron unas funciones y no otras; cuenta el archivo completo, así que lo leído de verdad es menos. Barrer es buscar patrones (panics, disco en el hilo de UI, hilos, código sin uso, copias repetidas, funciones largas), pasar clippy y, donde se leen datos de fuera, probar con entradas aleatorias. Lo leído es lo que toca datos del usuario, procesos, red y secretos. Lo barrido es sobre todo dibujo de interfaz.

Las líneas son las del final de la revisión e incluyen los tests del propio archivo.

| Módulo | Líneas | Revisado | Hallazgos |
| --- | --- | --- | --- |
| `src/ai/` | 1.489 | 2026-12-24 (paso 13): leído entero | 19, 43, 44, 58, 67 |
| `src/api/` | 6.697 | 2026-12-24 (paso 13): leído entero | 19, 36, 37, 38, 39, 51, 58, 59, 65, 78 |
| `src/app.rs` | 2.432 | 2026-12-24 (paso 14): por partes el 100 % | 8 |
| `src/app/` | 46.670 | 2026-12-24 (paso 7): leído entero el 1 %, por partes el 60 %, solo barrido el 39 % | 3, 8, 9, 11, 12, 13, 60, 61, 62, 64 |
| `src/app_state.rs` | 119 | 2026-12-24 (paso 14): leído entero | — |
| `src/bench.rs` | 1.193 | 2026-12-24 (paso 14): por partes el 100 % | 80 |
| `src/bench_api.rs` | 143 | 2026-12-24 (paso 14): por partes el 100 % | — |
| `src/bench_project.rs` | 111 | 2026-12-24 (paso 14): por partes el 100 % | — |
| `src/bench_remote.rs` | 327 | 2026-12-24 (paso 14): barrido por patrones, sin lectura completa | — |
| `src/bench_session.rs` | 323 | 2026-12-24 (paso 14): barrido por patrones, sin lectura completa | — |
| `src/bench_sql.rs` | 149 | 2026-12-24 (paso 14): por partes el 100 % | — |
| `src/bindings.rs` | 1.804 | 2026-12-24 (paso 14): leído entero | 52 |
| `src/blocks/` | 1.893 | 2026-12-24 (paso 11): por partes el 61 %, solo barrido el 39 % | 25, 29, 79 |
| `src/browser/` | 1.614 | 2026-12-24 (paso 13): leído entero | 45, 57, 74 |
| `src/clipboard.rs` | 318 | 2026-12-24 (paso 14): leído entero | — |
| `src/compat_tests.rs` | 71 | 2026-12-24 (paso 14): leído entero | 24 |
| `src/config/` | 10.339 | 2026-12-24 (paso 10): leído entero el 13 %, por partes el 66 %, solo barrido el 20 % | 4, 62, 65, 68 |
| `src/editor/` | 4.389 | 2026-12-24 (paso 9): barrido por patrones, sin lectura completa | — |
| `src/encoding.rs` | 83 | 2026-12-24 (paso 14): leído entero | 57 |
| `src/event.rs` | 405 | 2026-12-24 (paso 14): leído entero | 53 |
| `src/files/` | 16.626 | 2026-12-24 (paso 9): leído entero el 15 %, por partes el 24 %, solo barrido el 61 % | 1, 3, 10, 14, 15, 16, 17, 21, 36, 57, 62, 66, 69 |
| `src/git.rs` | 1.878 | 2026-12-24 (paso 12): leído entero | 33 |
| `src/history/` | 3.430 | 2026-12-24 (paso 10): leído entero el 19 %, solo barrido el 81 % | 22, 23 |
| `src/input/` | 2.971 | 2026-12-24 (paso 11): por partes el 100 % | — |
| `src/key_select.rs` | 383 | 2026-12-24 (paso 14): leído entero | — |
| `src/links.rs` | 274 | 2026-12-24 (paso 14): leído entero | — |
| `src/lint/` | 3.337 | 2026-12-24 (paso 9): por partes el 77 %, solo barrido el 23 % | 18, 20, 62 |
| `src/localtime.rs` | 241 | 2026-12-24 (paso 14): leído entero | — |
| `src/lsp/` | 6.861 | 2026-12-24 (paso 9): por partes el 36 %, solo barrido el 64 % | 9, 10, 57, 60 |
| `src/macos_quit.rs` | 144 | 2026-12-24 (paso 14): leído entero | — |
| `src/main.rs` | 745 | 2026-12-24 (paso 14): leído entero | 54 |
| `src/markdown/` | 3.848 | 2026-12-24 (paso 9): por partes el 46 %, solo barrido el 54 % | 18, 57 |
| `src/media/` | 2.047 | 2026-12-24 (paso 12): leído entero el 75 %, por partes el 25 % | 54 |
| `src/notifications.rs` | 160 | 2026-12-24 (paso 14): leído entero | — |
| `src/packed.rs` | 19 | 2026-12-24 (paso 14): leído entero | — |
| `src/persist.rs` | 276 | 2026-12-24 (paso 14): leído entero | 19 |
| `src/pointer.rs` | 250 | 2026-12-24 (paso 14): leído entero | 52 |
| `src/ports.rs` | 799 | 2026-12-24 (paso 14): leído entero | — |
| `src/project/` | 3.435 | 2026-12-24 (paso 12): leído entero el 44 %, por partes el 48 %, solo barrido el 8 % | 2, 48 |
| `src/project_search/` | 1.836 | 2026-12-24 (paso 12): leído entero el 53 %, por partes el 21 %, solo barrido el 26 % | — |
| `src/pty_writer.rs` | 175 | 2026-12-24 (paso 14): leído entero | 49 |
| `src/remote/` | 5.703 | 2026-12-24 (paso 13): leído entero el 85 %, por partes el 8 %, solo barrido el 6 % | 2, 46, 47, 75 |
| `src/renderer/` | 8.545 | 2026-12-24 (paso 11): por partes el 43 %, solo barrido el 57 % | 6, 25, 28, 82 |
| `src/restore/` | 3.408 | 2026-12-24 (paso 10): leído entero el 3 %, por partes el 37 %, solo barrido el 60 % | — |
| `src/scm/` | 4.827 | 2026-12-24 (paso 12): leído entero | 30, 31, 32, 33, 34, 35, 70, 71 |
| `src/scroll.rs` | 253 | 2026-12-24 (paso 14): leído entero | — |
| `src/search.rs` | 325 | 2026-12-24 (paso 14): leído entero | — |
| `src/session.rs` | 2.080 | 2026-12-24 (paso 14): leído entero | 49, 52, 76 |
| `src/shell/` | 5.483 | 2026-12-24 (paso 11): leído entero el 53 %, solo barrido el 47 % | 26, 57, 77 |
| `src/shutdown.rs` | 352 | 2026-12-24 (paso 14): leído entero | — |
| `src/smooth.rs` | 385 | 2026-12-24 (paso 14): leído entero | — |
| `src/sql/` | 4.480 | 2026-12-24 (paso 13): leído entero | 36, 40, 41, 42, 57, 58, 59, 72, 73 |
| `src/ssh/` | 2.101 | 2026-12-24 (paso 13): leído entero | 46, 49, 58 |
| `src/suggest/` | 2.243 | 2026-12-24 (paso 11): leído entero el 33 %, por partes el 40 %, solo barrido el 26 % | 27 |
| `src/tabs.rs` | 759 | 2026-12-24 (paso 14): leído entero | 52 |
| `src/ui/` | 18.989 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | 5, 6, 9, 20, 63, 66 |
| `src/ui/api/` | 4.519 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | 61 |
| `src/ui/chrome/` | 387 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | — |
| `src/ui/files/` | 3.348 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | — |
| `src/ui/project/` | 460 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | — |
| `src/ui/scm/` | 4.770 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | — |
| `src/ui/settings/` | 16.782 | 2026-12-24 (paso 8): por partes el 24 %, solo barrido el 76 % | 62 |
| `src/ui/sql/` | 2.366 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | 61 |
| `src/ui/stats/` | 2.001 | 2026-12-24 (paso 8): barrido por patrones, sin lectura completa | — |
| `src/ui/viewer/` | 17.591 | 2026-12-24 (paso 8): por partes el 24 %, solo barrido el 76 % | 7, 61 |
| `src/update.rs` | 388 | 2026-12-24 (paso 14): leído entero | 50 |
| `src/usage.rs` | 704 | 2026-12-24 (paso 14): leído entero | — |
| `src/utilities/` | 825 | 2026-12-24 (paso 13): leído entero | 57 |
| `src/vault.rs` | 31 | 2026-12-24 (paso 14): leído entero | 58 |
| `src/yaml.rs` | 79 | 2026-12-24 (paso 14): leído entero | 18 |
| `build.rs` | 128 | 2026-12-24 (paso 14): leído entero | 56 |
| `Cargo.toml` | 171 | 2026-12-24 (paso 14): leído entero | 55 |

## Hallazgos

«Test» indica que hay un test que falla sin el arreglo. En la columna de commit, «—» es que no se tocó el código.

| N.º | Archivo | Tipo | Descripción | Resultado | Commit |
| --- | --- | --- | --- | --- | --- |
| 1 | `files/highlight.rs` | error | Un `.jsx` se resaltaba con la gramática de JavaScript, sin etiquetas | Corregido. Test | a74a45f |
| 2 | `remote/repo.rs`, `project/env.rs` | error | El diff de un `.env` llegaba al teléfono con sus valores, también en la cabecera de los trozos y en renombrados | Corregido en el servidor. Test | 0860b19 |
| 3 | `files/snippets.rs`, `app/settings_ui.rs` | error | Importar snippets con un `config.json` ilegible lo dejaba vacío | Corregido: avisa y no lo toca. Test | 08e4255 |
| 4 | `config/watcher.rs` | error | Un cambio de ajustes guardado durante el arranque se perdía | Corregido. Test: el del vigilante, que ya no espera 100 ms fijos | d3cd098 |
| 5 | `ui/icons.rs`, `ui/widgets.rs` | error | Los iconos se escalaban dos veces y crecían de más al 125, 150 y 200 % | Corregido. Test. **Cambia lo que se ve** | 185f8db |
| 6 | `ui/text.rs`, `renderer/mod.rs` | error | Los emojis de la interfaz salían como siluetas | Corregido, en color. Test y capturas. **Cambia lo que se ve**. Las banderas salen con letras y `⚠ ✓` siguen del color del texto, por la fuente de Windows | 7c8604e |
| 7 | `ui/viewer/mod.rs` | error | En una ventana muy estrecha los botones de la cabecera pisaban el icono y el nombre del archivo | Corregido: no se dibujan los que no caben. Capturas. **Cambia lo que se ve** | 40d3db1 |
| 8 | `app.rs`, `src/app/` | simplificación | `src/app.rs` tenía 12.036 líneas y ocho funciones de más de 300 | Dividido en ocho módulos: 2.432 líneas y ninguna función de más de 300 en `src/app/`. Antes se fijó con tests el orden de los manejadores | 2358654 a 4169170 |
| 9 | `src/app/`, `src/ui/`, `src/lsp/` | código muerto | 169 marcas `dead_code`. Tapaban código sin uso y código que solo usaban los tests | Quitado. Quedan las que dependen del sistema o de una feature, dos esquemas y un hilo que se guarda por su `Drop`, con el motivo escrito | 3e4c90b |
| 10 | `src/lsp/`, `files/watch.rs` | código muerto | Partes de funciones que nunca se conectaron: el tope `SPEC26_MAX_LSP_FILE_BYTES`, la detección de rutas externas de solo lectura y los caracteres que abren el autocompletado según el servidor | Quitado lo que no se usaba. Conectarlas sería una función nueva: al ROADMAP | 3e4c90b |
| 11 | `src/app/` | simplificación | La escala de la interfaz y los hilos cortos se calculaban o creaban en muchos sitios | Unificado | 5574d2b |
| 12 | `app/lsp_ui.rs` | error | Si el hilo que instala un servidor de lenguaje no arrancaba, quedaba «instalando» para siempre | Corregido. Sin test: hace falta que el sistema niegue un hilo | 5574d2b |
| 13 | `app/settings_ui.rs` | error | Importar snippets mezclaba con una copia anterior al diálogo y deshacía lo guardado mientras tanto | Corregido. Test | 745123c |
| 14 | `files/snippets.rs`, `files/code_buffer.rs` | error | Al escribir en un snippet, `Tab` saltaba a donde estaba antes la parada siguiente | Corregido: las paradas se mueven con el texto. Test | 5187e82 |
| 15 | `files/document.rs`, `files/ops.rs` | error | Guardar a través de un enlace simbólico lo sustituía por una copia | Corregido. Test | 7dae151 |
| 16 | `files/document.rs` | error | Un archivo UTF-16 se guardaba como UTF-8 | Corregido. Test | 7dae151 |
| 17 | `files/ops.rs` | error | Mover una carpeta a otro volumen borraba los enlaces que no había copiado | Corregido: el original se queda. Test | 7dae151 |
| 18 | `yaml.rs`, `markdown/parse.rs`, `lint/local.rs` | error | Un YAML o Markdown con miles de niveles agotaba la pila y cerraba xlr8. Un alias de YAML repetido agotaba la memoria | Corregido. Test, hallado con entradas aleatorias | 6cc598e |
| 19 | `persist.rs`, `src/api/`, `src/ai/` | simplificación | Varias copias de la escritura atómica, algunas dejaban temporales al fallar | Una sola | d51d6ef |
| 20 | `src/ui/`, `lint/cli.rs` | simplificación | `unwrap()` y `expect()` sin explicar | Quitados o comentados | d51d6ef |
| 21 | `files/code_buffer.rs` | simplificación | Aplicar, deshacer y rehacer repetían el mismo cambio de líneas | Unificado | 64794ac |
| 22 | `history/store.rs` | error | Con el disco lleno, el hilo del historial reintentaba sin pausa y ocupaba un núcleo entero | Corregido. Test | 5421c38 |
| 23 | `history/store.rs` | error | Un historial bloqueado por otro programa al arrancar se tomaba por vacío y el siguiente comando lo sobrescribía | Corregido. Test | 5421c38 |
| 24 | `compat_tests.rs` | simplificación | No había test que leyera los archivos de una versión anterior | Test con archivos de la v1.15.0: configuración, sesión, historial y estadísticas | 00c78cb |
| 25 | `renderer/mod.rs`, `renderer/fonts.rs`, `src/blocks/` | simplificación | El dibujo de iconos por capas y la máscara de las fuentes estaban repetidos | Unificado | 6d635a5 |
| 26 | `shell/tracker.rs` | error | Tras `CSI ? 3 h` el contador de líneas guardaba la región de desplazamiento anterior y los bloques se descolocaban | Corregido. Test | a749d98 |
| 27 | `suggest/worker.rs` | error | Una carpeta en la que se hacía `git init` no se reconocía como proyecto | Corregido. Test | a749d98 |
| 28 | `renderer/atlas.rs` | error | Al vaciarse el atlas de glifos lleno, lo dibujado antes en ese fotograma salía mal | Corregido: se redibuja. Sin test: hace falta una GPU con el atlas lleno | a749d98 |
| 29 | `src/blocks/` | error | Los datos de los bloques descartados no se liberaban | Corregido. Test | a749d98 |
| 30 | `src/scm/` | error | Preparar un trozo de un archivo que no es UTF-8 metía otros bytes en el índice | Corregido. Test | ea3dfdd |
| 31 | `src/scm/` | error | Con `diff.noprefix` fallaban todos los trozos | Corregido. Test | ea3dfdd |
| 32 | `scm/exec.rs` | error | Un hook que dejaba un proceso en marcha bloqueaba Source Control | Corregido. Test | ea3dfdd |
| 33 | `src/scm/`, `git.rs` | error | Los mensajes de git se leían en el idioma del sistema y no se reconocían | Corregido: se piden en inglés. Sin test: depende de los idiomas con que se instaló git | ea3dfdd |
| 34 | `src/scm/` | error | `[` y `*` en un nombre actuaban como comodín al resolver un conflicto; un enlace sin seguimiento no se podía descartar; `.gitignore` se escribía sin atomicidad | Corregido. Test de los dos primeros; el del enlace solo corre en Linux y macOS. `.gitignore` usa la escritura atómica común, que tiene los suyos | ea3dfdd |
| 35 | `src/scm/` | error | Publish Branch no se podía cancelar ni ofrecía la terminal cuando faltaban credenciales | Corregido. Test | ea3dfdd |
| 36 | `api/http.rs`, `sql/export.rs`, `files/ops.rs` | error | Una descarga o exportación fallida o cancelada destruía el archivo que iba a reemplazar | Corregido. Test | c8f3c1f |
| 37 | `api/request.rs` | error | `{{env.X}}` no funcionaba en la autenticación ni en el proxy | Corregido. Test | c8f3c1f |
| 38 | `api/history.rs` | error | El historial del cliente de APIs podía guardar parte de un secreto que contiene a otro, o uno codificado con `%` | Corregido. Test | c8f3c1f |
| 39 | `api/curl.rs` | error | El importador de cURL no separaba opciones juntas, no leía `--json` ni `--form-string` y podía tomar el valor de una opción por la URL | Corregido. Test. El aviso «Ignored» nombra ahora las opciones sueltas (`-s`, `-S` y no `-sS`) | c8f3c1f |
| 40 | `sql/split.rs` | error | Un array de PostgreSQL con `;` o comillas se tragaba la sentencia siguiente | Corregido. Test | c8f3c1f |
| 41 | `sql/store.rs` | error | Un `connections.json` ilegible se podía sobrescribir | Corregido. Test. Las conexiones que no se entienden se copian a `.bad` | c8f3c1f |
| 42 | `src/sql/` | error | Un error de acceso que no es UTF-8 no se mostraba; cerrar la ventana al conectar no paraba la exportación | Corregido. Test del primero. El segundo depende de un instante de la conexión que un test no puede fijar | c8f3c1f |
| 43 | `src/ai/` | error | Un `.env` renombrado o un archivo de claves con comillas en el nombre se enviaba al modelo | Corregido. Test | c8f3c1f |
| 44 | `ai/worker.rs` | error | Cancelar una generación anulaba también las siguientes | Corregido. Test | c8f3c1f |
| 45 | `browser/live_preview.rs` | error | La vista previa no servía páginas que no son UTF-8 | Corregido. Test | c8f3c1f |
| 46 | `src/ssh/`, `remote/tailscale.rs` | error | Un proceso que un comando dejaba en marcha bloqueaba a quien leía su salida | Corregido con el lector de `scm/exec.rs`, que tiene su test | c8f3c1f |
| 47 | `remote/tap.rs` | error | Si el teléfono se iba durante una captura, la escucha de la terminal quedaba encendida | Corregido. Test | c8f3c1f |
| 48 | `project/env.rs` | error | Escribir un `.env` usaba siempre el mismo `.env.tmp` | Corregido con la escritura atómica común, que tiene los suyos | c8f3c1f |
| 49 | `pty_writer.rs`, `session.rs`, `ssh/session.rs` | error | En Linux y macOS, pegar mucho texto en un programa que no lee congelaba la ventana con la siguiente tecla | Corregido sin hilos nuevos. Test | ea76abe |
| 50 | `update.rs` | error | Una descarga de actualización que se quedaba parada no terminaba nunca | Corregido: 20 s sin datos como límite de lectura. Sin test: haría falta un servidor que calle | ea76abe |
| 51 | `api/import/openapi.rs` | error | Importar un OpenAPI con un esquema que se incluye a sí mismo cerraba xlr8. Uno ancho y recursivo crecía sin límite | Corregido. Test | 911e815 |
| 52 | `session.rs`, `pointer.rs`, `bindings.rs`, `tabs.rs` | simplificación | Dos buscadores de peticiones del programa, dos conversiones de píxel a columna, dos formas de escribir un atajo y un parámetro que nadie leía | Unificado y quitado. El aviso de un atajo repetido nombra las teclas como en `config.json` | 34654ea |
| 53 | `event.rs` | código muerto | 400 líneas para imprimir los eventos, que solo usaba un test | Una línea: qué evento es, nunca su contenido | 34654ea |
| 54 | `main.rs`, `src/media/` | simplificación | Cada banco de pruebas repetía su línea de argumentos y había comentarios caducados | Simplificado | 43a2ab9 |
| 55 | `Cargo.toml` | simplificación | Se comprobó cada dependencia y cada feature de `windows-sys` | Todas se usan. `Cargo.lock` no cambia | — |
| 56 | `build.rs` | simplificación | Leído entero | Sin hallazgos | — |
| 57 | `encoding.rs`, `src/sql/`, `src/lsp/`, `src/markdown/`, `src/utilities/`, `src/browser/`, `shell/marks.rs`, `files/reveal.rs` | simplificación | Varias copias de hexadecimal y de codificar y decodificar `%XX` | Una sola, en `src/encoding.rs` | 0f3a285 |
| 58 | `vault.rs`, `ai/secret.rs`, `api/secrets.rs`, `sql/secret.rs`, `ssh/secret.rs` | simplificación | Cuatro copias del acceso al llavero | Una sola, en `src/vault.rs` | 0f3a285 |
| 59 | `api/http.rs`, `sql/pg/tls.rs` | simplificación | Dos copias de la configuración TLS y del verificador que acepta cualquier certificado | Una sola | 0f3a285 |
| 60 | `lsp/manager.rs`, `app/lsp_ui.rs` | simplificación | Siete peticiones al servidor de lenguaje con el mismo cuerpo | Una función común | 0f3a285 |
| 61 | `ui/api/window.rs`, `ui/sql/window.rs`, `ui/viewer/mod.rs`, `app/api_ui.rs`, `app/sql_ui.rs` | simplificación | El editor incrustado y el arranque de su resaltado, copiados en APIs y SQL | Una sola copia | 0f3a285 |
| 62 | `config/mod.rs`, `src/lint/`, `files/code_buffer.rs`, `files/highlight.rs`, `ui/settings/themes.rs`, `app/keys_ui.rs`, `app/files_ui.rs`, `app/frame_chrome_ui.rs` | simplificación | Pares de funciones con el mismo cuerpo | Unificadas | 0f3a285 |
| 63 | `src/ui/` | simplificación | Quedan bloques de 9 a 17 líneas repetidos: llamadas a `draw_row`, `Painter::new` y diálogos | No se aplica: son listas de argumentos. Juntarlas pide una estructura nueva en código de dibujo con pocos tests | — |
| 64 | `app/mosaic_ui.rs`, `app/frame_panes_ui.rs`, `app/detach_ui.rs` | simplificación | Los márgenes y los parámetros del visor se calculan en varios sitios del mismo fotograma | No se aplica: el orden importa y no hay medida que lo pida. Ligado al redibujado completo (SPEC 43) | — |
| 65 | `api/store.rs`, `config/transfer.rs` | simplificación | Dos `slug` casi iguales | No se aplica: cada uno nombra archivos ya guardados | — |
| 66 | `src/files/`, `ui/statusbar.rs` | error | Un archivo Latin-1 o Windows-1252 se abre con `�`, y al editarlo y guardarlo esos caracteres se pierden. Además, el pie pone «UTF-8» en uno UTF-16 | **Pendiente de decidir**: abrirlo en solo lectura o conservar su codificación. Las dos cambian lo que se ve | — |
| 67 | `src/ai/` | error | El mensaje de commit con IA solo oculta los nombres de la SPEC 17, no `prod.env` ni `.dev.vars` | **Pendiente de decidir**: ampliar la lista cambia lo acordado en la SPEC 17 | — |
| 68 | `config/init.rs` | error | Un `config.json` que es un enlace simbólico se sustituye por un archivo al guardar | No se aplica: cambia dónde queda la configuración. Al ROADMAP | — |
| 69 | `files/document.rs` | error | Los finales de línea mezclados se igualan al guardar | No se aplica: cambia lo que se guarda. Al ROADMAP | — |
| 70 | `src/scm/` | error | En Linux, una ruta que no es UTF-8 no se puede preparar | No se aplica: habría que llevar bytes por todo el módulo. Al ROADMAP | — |
| 71 | `scm/output.rs` | error | Git Output puede enseñar valores de un `.env` y guardar hasta 64 MB | No se aplica: es local y es lo que imprimió git. Al ROADMAP el tope | — |
| 72 | `sql/split.rs` | error | `$` dentro de un identificador y los cuerpos `BEGIN ATOMIC` parten mal la sentencia | No se aplica: poco común y pide un analizador completo. Al ROADMAP | — |
| 73 | `src/sql/` | error | Una cancelación que llega tarde puede parar la consulta siguiente | No se aplica: el protocolo de PostgreSQL no lo evita | — |
| 74 | `browser/live_preview.rs` | error | El servidor de la vista previa no comprueba la cabecera `Host` | No se aplica aquí: solo escucha en `localhost`. Al ROADMAP | — |
| 75 | `remote/files.rs` | error | «Read file» manda un `.env` entero al teléfono | No se aplica: es lo documentado en `docs/remote.md` | — |
| 76 | `session.rs` | error | En Linux y macOS, un pegado de hasta 64 KB a un programa que no lee aún puede bloquear | No se aplica: cabe en el búfer salvo que ya esté lleno. Al ROADMAP | — |
| 77 | `shell/quote.rs` | error | `%` en un nombre no se puede escapar en `cmd` | No se aplica: `cmd` no lo permite en su línea interactiva | — |
| 78 | `api/format.rs` | error | Con 20.000 corchetes anidados el sangrado ocupa muchísimo | No se aplica: respuesta irreal, y hay tope de tamaño | — |
| 79 | `src/blocks/` | error | Con la ventana muy estrecha al 200 %, la hora de un bloque pisa su carpeta | No se aplica: ya pasaba en la v1.15.0 y cambia lo que se ve. Al ROADMAP | — |
| 80 | `bench.rs` | error | `--bench typing` deja carpetas `xlr8-bench-typing-*` en la carpeta temporal | No se aplica: solo afecta a quien mide. Al ROADMAP | — |
| 81 | `yaml.rs`, `Cargo.toml` | dependencia | El analizador de YAML estaba dos veces en el binario, que crecía 130 KB frente a la v1.15.0 | Corregido: una sola copia, y `usvg` se compila para ocupar menos. El binario queda por debajo de la v1.15.0 | c472ea8 |
| 82 | `renderer/mod.rs`, `renderer/image.rs` | rendimiento | Cada emoji en color (hallazgo 6) tenía su textura y su dibujo: una pantalla llena de ellos se desplazaba un 13 % más lento que en la v1.15.0 | Corregido: comparten una textura y se dibujan juntos. Test y capturas | 208a3c0 |
| 83 | `ui/viewer/` | error | En una línea con resaltado, el texto que sigue a un emoji puede pisar al de al lado | No se aplicó en esta spec: ya pasaba en la v1.15.0 y cambia lo que se ve. Corregido después, en el [registro](registro-sin-spec.md) | 951ceb2 |
| 84 | `files/watch.rs` | test | En macOS, el test del vigilante de carpetas fallaba a veces: tomaba el aviso tardío de la propia carpeta por el del archivo nuevo | Corregido: espera al aviso que trae archivos. Visto en CI | 7b0dbbb |
| 85 | `remote/server/tests.rs` | test | `stopping_closes_the_port` falló una vez en Ubuntu: el puerto seguía ocupado justo después de cerrar el servidor, con otros tests en marcha | Corregido: lo reintenta hasta 5 s. Visto en CI; no se ha reproducido en local | a9e2dfa |

## Disco en el hilo de la interfaz

Quedan estos accesos. Cada uno es una consulta de existencia por acción del usuario o al arrancar, sin leer contenido:

| Dónde | Qué | Por qué se queda |
| --- | --- | --- |
| `src/app/tabs_ui.rs`, al abrir o reabrir una pestaña | Si la carpeta existe | Decide dónde arranca el shell, que tarda mucho más |
| `src/app/session_ui.rs`, al restaurar | Si existen las carpetas y archivos de la sesión | Una vez, al arrancar; solo por lo que estaba abierto |
| `src/app/viewer_ui.rs`, clic en un enlace de Markdown | Si el destino existe | Una consulta por clic |
| `src/ui/settings/transfer.rs`, solo Linux | Si está el portal de escritorio | Al abrir un diálogo de archivo |
| `src/main.rs` | Lee configuración, estado de la app y sesión | Antes de crear la ventana: sin ellas no se puede dibujar |

El resto de lecturas y escrituras que aparecen en `src/app/` van en un hilo aparte. En una carpeta de red caída, las consultas de la tabla pueden tardar.

## Tests borrados

- `px_scales_logical_pixels`: probaba una función que solo usaba ese test.
- Las comprobaciones sobre código quitado en `3e4c90b` dentro de otros tests, que siguen.

Total: 1.895 pasan y 11 se ignoran, frente a 1.864 con ignorados en la v1.15.0.
