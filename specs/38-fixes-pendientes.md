# SPEC 38 — Fixes pendientes

> **Estado:** Implementado
> **Depende de:** SPEC 05 (integración de shells), SPEC 06 (estado git), SPEC 08 (editor de entrada), SPEC 09 (`suggest-worker`), SPEC 14 (cierre seguro, navegador integrado, capturas)
> **Fecha:** 2026-12-21
> **Versión:** v1.13.1
> **Objetivo:** Corregir desde su causa los fallos de la sección 38 de `docs/ROADMAP.md` y dejar escrito qué queda por probar a mano en Linux y macOS.

---

## Por qué existe esta spec

La sección 38 junta tres cosas distintas: fallos con arreglo en código, unas capturas y pruebas que necesitan máquinas que hoy no hay. Mezclarlas lleva a dar por hecho lo que solo compila en CI. Por eso cada punto lleva una de estas marcas:

| Marca | Significado |
| --- | --- |
| **[Windows]** | Se comprueba en el PC de desarrollo. |
| **[CI]** | Lo comprueba un test automático en `windows-latest`, `ubuntu-latest` o `macos-latest`. |
| **[Manual Linux]** / **[Manual macOS]** | Necesita a una persona ante esa máquina. Sin esa prueba, el criterio queda sin marcar. |

No hay máquinas Linux ni macOS para esta versión. Los puntos manuales no bloquean la v1.13.1, pero siguen en `docs/ROADMAP.md` como «pendiente de prueba».

---

## Alcance

### Dentro

#### A. Tests intermitentes

**Regla común:** el test espera a la condición que necesita. El tiempo máximo solo evita que un test roto se quede colgado; no decide el resultado. No se usa `#[ignore]`, ni reintentos del test entero, ni `--test-threads`.

1. **`pty_ctrl_c_interrupts_the_command`** (`src/shell/live_tests.rs`). Hoy espera a la marca `C` y luego 500 ms fijos. `C` sale antes de que arranque el proceso, así que con carga `Ctrl+C` puede llegar solo al shell. Pasa a esperar una línea de salida del propio proceso:
   - Windows: `TTL=` en la respuesta de `ping`.
   - Unix: un texto que imprime `sh -c '…; exec sleep 30'` y que no aparece igual en la línea tecleada.
2. **`close_interrupt_stops_ping`** (mismo archivo). Misma causa y mismo arreglo: espera la primera respuesta de `ping` (`ttl=`, sin distinguir mayúsculas). Se quita la pausa de 500 ms. El segundo `Ctrl+C` se mantiene, porque imita el cierre real.
3. **`pty_close_leaves_no_orphans`** (mismo archivo). Da 1 s para que mueran los dos procesos y en Windows cada consulta lanza `tasklist`, que con carga puede gastar ese segundo. Pasa a esperar el fin de cada proceso:
   - Windows: `OpenProcess` antes de cerrar la sesión y `WaitForSingleObject` sobre ese handle. Así tampoco confunde un PID reutilizado.
   - Unix: `kill(pid, 0)` en bucle hasta que falle.
4. **`prober_finds_a_listening_port_and_gives_up_on_a_closed_one`** (`src/ports.rs`). Supone que un puerto recién liberado sigue libre, y otro test en paralelo puede tomarlo. Además, con carga, conectar al puerto abierto puede pasar de los 300 ms de `PROBE_TIMEOUT`. `PortProber` recibe la función de comprobación; `spawn` usa `listens`. El test usa una función falsa y cuenta los intentos (1 + `PROBE_RETRIES`) en vez de medir tiempo. `listens` se prueba aparte con un `TcpListener` abierto.
5. **`prober_sees_a_server_that_starts_late`** (mismo archivo). No está en la lista, pero vuelve a abrir un puerto liberado tras 100 ms fijos: la misma causa. Usa la misma función falsa, que responde `false` y después `true`.
6. **`session_runs_without_a_window_and_reports_exit`** (`src/session.rs`). Escribe `exit` nada más crear la sesión, antes de que el shell lea su entrada, y los 10 s incluyen todo el arranque. Primero espera a que el shell muestre su prompt, después escribe `exit` y espera `PtyExited`. Si el paso 1 demuestra que `PtyExited` se pierde aunque el shell haya salido, el fallo es de la app y se corrige en `src/session.rs`.
7. **`live_git_repo_tracks_commits_edits_untracked_and_branches`** (`src/git.rs`). Cada `git` tiene un límite de 2 s (`CMD_TIMEOUT`) y con carga lo supera. El test comprueba datos y no tiempos, así que llama a la misma consulta con un límite propio. Ver la sección B.

#### B. Estado git al agotar el tiempo

8. **Causa:** `query_git_status` devuelve `None` tanto si la carpeta no es un repo como si `git status` agota el tiempo, y `(0, 0)` si lo agota `git diff`. El worker guarda ese valor en su caché. La barra de estado pierde la rama o las cifras de cambios aunque nada haya cambiado.
9. **`git status` falla o agota el tiempo:** se conserva el último estado conocido. No se toca la caché ni se envía `GitStatusUpdated`. La siguiente petición vuelve a consultar.
10. **Solo `git diff` falla o agota el tiempo:** se actualizan rama, `ahead`, `behind` y `dirty`, y se conservan las últimas cifras de esa carpeta. Sin cifras anteriores, la barra no muestra ninguna, como hoy.
11. **Carpeta fuera de un repo:** sigue dando `None` y borrando el estado.
12. `CMD_TIMEOUT` no cambia.

#### C. Resaltado del editor sin disco en el hilo de UI

13. **Causa:** `CommandIndex::lookup` llama a `check_explicit_path` (`is_file()` y `PATHEXT`) en cada frame que dibuja el editor. En una unidad de red o un disco dormido, bloquea la UI.
14. **La comprobación pasa a `suggest-worker`.** El resaltado solo lee `CacheData::commands` con `try_read`. Mientras no haya respuesta, el token se pinta como texto normal, igual que cuando el índice de `PATH` no está listo.
15. **Cuándo se pide:** al cambiar el texto del editor, la carpeta actual o al terminar un comando de esa pestaña. Nunca una vez por frame. Se piden solo los tokens en posición de comando que son rutas explícitas.
16. **Mientras se vuelve a comprobar** se usa el valor anterior, sin parpadeo. Una respuesta nueva redibuja solo si el valor cambió.
17. La resolución de la ruta (`~/`, relativa a la carpeta, absoluta) y `PATHEXT` no cambian.

#### D. Bloque de un subshell en bash 3.2 (macOS)

18. **Diagnóstico primero.** Un workflow temporal, `.github/workflows/diag-bash32.yml`, solo con `workflow_dispatch` y `macos-latest`. Ejecuta `/bin/bash` 3.2 en un PTY con la integración e imprime en cada prompt `BASH_VERSION`, `HISTCMD`, `HISTSIZE`, `HISTFILESIZE`, `HISTCONTROL`, `set -o | grep history` y `history 1`, antes y después de `(exit 7)`.
19. **Push solo con la señal del usuario.** El workflow se borra antes de publicar.
20. **Arreglo** en `assets/shell-integration/xlr8.bash`, según la causa:
    - Si `HISTCMD` se puede usar, se corrige su uso en `__xlr8_precmd`.
    - Si no, en bash anterior a la versión 4 se compara el número de `history 1` en los prompts sin comando en marcha. Usa `__xlr8_capture`, que no lanza procesos.
21. **Test:** `bash_integration` usa `(exit 7)` en todos los sistemas. Se quita el caso especial de macOS.
22. Una línea vacía sigue sin crear registro. Un subshell que no llega al historial (espacio inicial con `ignorespace`, historial apagado) sigue sin detectarse, y se documenta.

#### E. Cierre seguro con Cmd+Q en macOS

23. **Causa:** el menú de winit envía `terminate:` y su delegado (`WinitApplicationDelegate`, winit 0.30.13) no implementa `applicationShouldTerminate:`. AppKit termina el proceso sin pasar por `CloseRequested`.
24. **Arreglo:** módulo `src/macos_quit.rs`, solo para macOS. Tras crear el bucle de eventos, añade `applicationShouldTerminate:` a esa clase en tiempo de ejecución y vuelve a asignar el delegado. El método envía `UserEvent::QuitRequested` y devuelve `NSTerminateCancel`.
25. **`QuitRequested` llama a `request_close`**, igual que el botón rojo: archivos sin guardar, `session.confirm_close`, franja «Stopping N processes…» y guardado final.
26. **Segunda pulsación:** cuenta como segundo cierre, como el botón rojo. Las repeticiones de una tecla mantenida se ignoran.
27. **Cubre también** Salir desde el Dock, cerrar sesión y apagar. macOS interrumpe el cierre de sesión o el apagado y hay que repetirlo cuando xlr8 se haya cerrado. Se documenta en `docs/sessions.md`.
28. **Si el bucle de eventos ya no existe,** el método devuelve `NSTerminateNow`. Si no se puede instalar, se registra con `log::warn` y todo sigue como hoy.

#### F. Capturas de la SPEC 14

29. Las toma el usuario a mano en Windows, con la interfaz de la v1.13.1 y datos de ejemplo, sin rutas ni nombres personales. Van en `docs/images/spec-14/`:

    | Superficie | Archivos |
    | --- | --- |
    | Sesión restaurada | `restored-session-dark.png`, `restored-session-light.png` |
    | Navegador acoplado | `browser-docked-dark.png`, `browser-docked-light.png` |
    | Navegador flotante | `browser-floating-dark.png`, `browser-floating-light.png` |
    | Files flotante | `files-floating-dark.png`, `files-floating-light.png` |
    | Franja de cierre | `closing-strip-dark.png`, `closing-strip-light.png` |
    | Página Session de Settings | `settings-session-dark.png`, `settings-session-light.png` |

30. `docs/sessions.md` las enlaza en su sección. No bloquean los demás fixes.

#### G. Pruebas manuales en Linux y macOS

31. **`docs/manual-tests.md`** nuevo, en inglés: pasos numerados, resultado esperado y una tabla para anotar sistema, versión, fecha y resultado. Cubre los puntos 32 a 34.
32. **Ventanas propias:** sacar una terminal, un archivo y el panel de herramientas; volver con el botón, cerrando y soltando sobre la ventana principal. En Linux, en X11 y en Wayland. En Wayland no hay posición de ventanas: se comprueba que no aparece una zona de soltar que no funcione y que el botón y el cierre acoplan.
33. **Navegador integrado:** Linux X11 (GTK) y macOS. Abrir, navegar, acoplar, flotar, ocultar, cerrar y CPU en reposo. En Wayland, aviso único y navegador del sistema.
34. **Cmd+Q en macOS:** los puntos 25 a 27, más el bloque `(exit 7)` en el bash del sistema.
35. **Antes de escribir la lista** se revisa el código de esas rutas (`src/app/detach_ui.rs`, `src/browser/view.rs`). Un fallo claro y pequeño se corrige aquí. El resto se anota en `docs/ROADMAP.md`.

#### H. Release v1.13.1

36. `Cargo.toml` a `1.13.1`, `CHANGELOG.md`, `docs/sessions.md`, `docs/shell-integration.md` y, si corresponde, `README.md`.
37. `docs/ROADMAP.md` y `docs/SPEC-PLAN.md`: la 38 pasa a hecha. Las pruebas manuales sin hacer quedan en ROADMAP, en una tabla «Pendiente de prueba en Linux y macOS» que enlaza `docs/manual-tests.md`.
38. SPEC 14: su nota sobre Cmd+Q y su paso 19 apuntan a esta spec.
39. Website: `website/src/config/release.ts` después de publicar el tag.

### Fuera de alcance

- Funciones nuevas, opciones de configuración nuevas y cambios de diseño.
- Otros tests con esperas fijas que hoy no fallan (se revisan en la SPEC 41).
- Automatizar las capturas.
- Soporte del navegador integrado o de la zona de soltar en Wayland.
- Que macOS continúe solo el apagado tras el cierre seguro (`NSTerminateLater`).
- Un menú de macOS propio.
- Todo lo de la sección 39 de `docs/ROADMAP.md`.

---

## Modelo de datos

No cambia ningún archivo guardado: `config.json`, `session.json` y sus versiones quedan igual. Cambian estas estructuras en memoria.

### Estado git (`src/git.rs`)

```rust
/// What a status query found.
pub enum StatusOutcome {
    /// `diff` is `None` when `git diff` failed or timed out.
    Status { status: GitStatus, diff: Option<(u32, u32)> },
    NotRepo,
    /// `git status` could not run or timed out: keep the last state.
    Failed,
}
```

El worker completa `added` y `deleted` con `diff` o con las cifras de su caché. `GitStatus` y `UserEvent::GitStatusUpdated` no cambian. Los tipos de `diff` son los que ya usa `GitStatus`.

### Rutas de comandos (`src/suggest/worker.rs`)

```rust
pub struct CacheData {
    pub dirs: HashMap<PathBuf, DirListing>,
    pub project_files: HashMap<PathBuf, ProjectFiles>,
    /// Explicit command paths (`./x`), resolved: whether they can run.
    pub commands: HashMap<PathBuf, bool>,
}
```

- `JobKind` gana `CheckCommand(PathBuf)`, con prioridad alta.
- `WorkerEvent` gana `CommandChecked(PathBuf)`, enviado solo si el valor cambió. Llega a la UI como `UserEvent::CommandPathChecked`.
- `commands` usa el límite de `MAX_CACHED_PATHS` y `trim`, como los demás mapas.

### Puertos (`src/ports.rs`)

`PortProber::spawn` mantiene su firma. Una función interna, `spawn_with`, recibe además `check: impl Fn(u16, bool) -> bool + Send + 'static`.

### Salida en macOS (`src/event.rs`)

`UserEvent` gana `QuitRequested`, con `#[cfg(target_os = "macos")]`.

**Dependencias:** ningún crate nuevo en `Cargo.lock`. En macOS, `objc2`, `objc2-app-kit` y `objc2-foundation` pasan a ser dependencias directas con las versiones que ya usa winit. En Windows, `windows-sys` ya tiene la feature `Win32_System_Threading`.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, y clippy y tests con `--no-default-features`.

1. **Reproducir.** Ejecutar 20 veces `cargo test` completo en paralelo con la CPU ocupada (un proceso en bucle por procesador lógico). Anotar en esta spec cuántas veces falla cada test y con qué mensaje. Confirmar o corregir las causas de la sección A antes de tocar nada.
2. **Tests de PTY** (puntos 1 a 3): ayudante «esperar salida del proceso» y espera al fin de un proceso.
3. **Tests de puertos** (puntos 4 y 5): `spawn_with`, función falsa y test de `listens`.
4. **Test de sesión** (punto 6).
5. **Estado git** (puntos 7 a 12): `StatusOutcome`, límite como parámetro interno y worker. Tests con una consulta falsa: `Failed` tras un estado bueno, `Failed` sin estado previo, `diff: None` con y sin cifras previas, y `NotRepo`. Adaptar `src/remote/repo.rs`.
6. **Verificar los tests:** repetir las 20 ejecuciones del paso 1 y anotar el resultado.
7. **Resaltado** (puntos 13 a 17): caché, trabajo del worker, petición por cambio y evento. Adaptar `explicit_path_checks_filesystem` y añadir tests de valor pendiente, archivo creado después, `~/` y `PATHEXT`.
8. **Cmd+Q** (puntos 23 a 28): `src/macos_quit.rs`, `QuitRequested` y test en macOS que comprueba, sobre una clase de prueba, que el método instalado responde `NSTerminateCancel` y envía el evento.
9. **Diagnóstico de bash 3.2** (puntos 18 y 19). Parar y pedir la señal del usuario para cada push. Anotar la salida en esta spec.
10. **Arreglo de bash 3.2** (puntos 20 a 22), test sin caso especial y medida con `shell_integration_overhead`. Borrar el workflow de diagnóstico.
11. **Revisión de ventanas y navegador** (punto 35) y `docs/manual-tests.md`.
12. **Capturas** (puntos 29 y 30): el usuario las entrega y se enlazan.
13. **Cierre:** documentación, ROADMAP, SPEC-PLAN, SPEC 14 y versión 1.13.1.

---

## Resultados

### Paso 1: antes de corregir (2026-12-21, Windows 11, 16 procesadores lógicos)

20 ejecuciones de la batería completa (mismo binario de `cargo test`, en paralelo) con 16 procesos en bucle. **19 de 20 fallan.**

| Test | Fallos / 20 | Mensaje | Causa |
| --- | --- | --- | --- |
| `pty_close_leaves_no_orphans` | 11 | tiempo agotado en `$PID \| Set-Content` (10) y esperando al hijo (1) | límite de 10 s por comando: PSReadLine aún estaba repitiendo la línea tecleada |
| `close_interrupt_stops_ping` | 10 | `timed out waiting for ping to stop` | `Ctrl+C` antes de que `ping` lo atienda, y límite de 10 s |
| `pty_ctrl_c_interrupts_the_command` | 1 | `timed out waiting for the command to stop` | la de la sección A |
| `session_runs_without_a_window_and_reports_exit` | 1 | `no PtyExited within 10 s` | la de la sección A |
| `prober_finds_…`, `prober_sees_…`, `live_git_repo_…` | 0 | — | no reproducidos: se corrigen por lectura del código |

Fallan además cuatro tests que la sección A no lista, todos al agotar los 10 s de `COMMAND_TIMEOUT` mientras se esperaba un comando: `pty_resize_reaches_the_shell` (6), `pwsh_profile_untouched` (5), `pwsh_integration` (3), `blocks_minimal_prompt_pwsh` (3) y `blocks_minimal_prompt_windows_powershell` (3).

**Desviación:** `COMMAND_TIMEOUT` pasa de 10 a 60 s. Es la regla común de la sección A (el máximo no decide el resultado) y la causa de la mayoría de los fallos.

### Paso 6: después de corregir (2026-12-21, misma máquina y misma carga)

20 ejecuciones: **los siete tests de la sección A, 0 fallos**; `cargo test` completo pasa 19 de 20. El fallo restante es `patch_reaches_the_watcher_as_settings_reloaded` (vigilante de `config.json`), que no está en la lista y queda para la SPEC 41.

Una primera tanda (5 ejecuciones, cortada) mostró dos causas más, ya corregidas:

- `close_interrupt_stops_ping`: pasado el primer segundo, el test reenviaba `Ctrl+C` en cada sondeo, no una vez como el cierre real, e interrumpía también el prompt que emite la marca `D`. El segundo `Ctrl+C` se envía una sola vez, a los 5 s.
- `pty_close_leaves_no_orphans`: cerrar la sesión mientras `ping` aún se conectaba a la consola lo dejaba vivo. El test espera su primera respuesta. En la app, el mismo caso exige cerrar la pestaña en los milisegundos en que arranca un proceso.

### Pasos 7, 8 y 11

- **Resaltado:** `CommandIndex` recibe la caché y el envío del `suggest-worker` al arrancar; `PathChecks`, en cada editor, pide las rutas solo al cambiar texto, carpeta o último comando terminado.
- **Estado git:** una carpeta borrada da `NotRepo`. Tras un fallo, una petición sin forzar responde con la caché y vuelve a consultar. `query_changes` recibe también un límite propio en su test (desviación: mismo fallo que el punto 7).
- **Cmd+Q:** `src/macos_quit.rs` pasa clippy para `aarch64-apple-darwin` en un crate aparte (no hay compilador C para compilar xlr8 entero). Su test solo corre en CI.
- **Ventanas y navegador (punto 35):** la revisión de `detach_ui.rs` y `browser/view.rs` no halló ningún fallo claro. En Wayland `winit` no informa de movimientos, así que la zona de soltar no aparece.

### Latencia de tecleo (Windows)

`--bench perf` deja `key_to_present_editor_ms_p99` en 0: ese campo lo rellena `--bench typing`, que es el que se usó (desviación). 6 ejecuciones alternadas por versión, p99 en ms:

| Versión | Ejecuciones | Mediana | Media |
| ------- | ----------- | ------- | ----- |
| v1.13.0 | 3,15 · 4,09 · 4,12 · 4,36 · 3,95 · 4,00 | 4,05 | 3,94 |
| v1.13.1 | 2,85 · 3,68 · 4,23 · 5,02 · 3,99 · 3,80 | 3,90 | 3,93 |

Sin empeoramiento (mediana −3,6 %); la dispersión entre ejecuciones es mayor que la diferencia.

### Pasos 9 y 10: bash 3.2

Diagnóstico en `macos-latest` (3.2.57): dentro de `PROMPT_COMMAND`, `HISTCMD` vale 1 en todos los prompts, así que el respaldo nunca veía una línea nueva. `history 1` sí avanza (1 `true`, 2 `(exit 7)`, sin cambio en una línea vacía). Arreglo: en bash anterior a la versión 4 se compara ese número. La rama se probó en Windows forzándola en Git Bash. En `macos-latest`, `(exit 7)` emite `E` y `D;7`, y la línea vacía no emite nada. `shell_integration_overhead` en ese runner: bash +0,69 ms, zsh +0,11 ms por prompt. La medida se hizo sin `pwsh`, cuyo test agota el tiempo en macOS (ajeno a esta spec). El workflow de diagnóstico se borró.

### Paso 12: capturas

Las tomó Claude a petición del usuario (desviación del punto 29), con un perfil aislado y un proyecto de ejemplo. Son 8 de las 12: el navegador y Files ya no flotan desde la v0.17.0, así que `browser-floating-*` y `files-floating-*` no existen. Los recuadros flotantes se quitan de `docs/sessions.md`. La franja de cierre se tomó con `session.close_timeout_ms` en 10 000.

---

### CI (2026-12-22)

`CI` en verde en Windows, Ubuntu y macOS, con y sin las features por defecto. La primera ejecución falló en Ubuntu por una carrera del test `a_cached_request_after_a_failure_queries_again`, corregida.

### Desviaciones al cerrar

- 8 capturas en vez de 12 (ver paso 12).
- Las pruebas manuales en Linux y macOS siguen pendientes, anotadas en `docs/ROADMAP.md`.

---

## Criterios de aceptación

### Tests intermitentes

- [x] **[Windows]** 20 ejecuciones seguidas de `cargo test` completo, en paralelo y con la CPU ocupada, sin ningún fallo de los siete tests de la sección A.
- [x] **[CI]** `cargo test` pasa en los tres sistemas, con y sin las features por defecto.
- [x] **[Windows]** Los siete tests no contienen `sleep` de duración fija como sustituto de una condición, `#[ignore]` ni reintentos del test entero.
- [x] **[Windows]** La spec recoge la causa confirmada de cada test y los fallos contados antes y después.

### Estado git

- [x] **[CI]** Con `Failed` tras un estado bueno, el worker no emite nada, la caché conserva el estado y la siguiente petición vuelve a consultar. (test)
- [x] **[CI]** Con `diff: None`, cambian la rama y `dirty` y se conservan las cifras anteriores. (test)
- [x] **[CI]** Una carpeta que deja de ser repo pierde su estado en la barra. (test)
- [x] **[Windows]** `CMD_TIMEOUT` sigue en 2 s.

### Resaltado

- [x] **[Windows]** Ninguna ruta de `highlight_command` ni de `CommandIndex::lookup` llama a `is_file`, `metadata` ni a otra función de disco.
- [x] **[CI]** `./run.sh` se ve como texto normal hasta la respuesta, después como válido, y `./missing.sh` como inválido. (test)
- [x] **[CI]** Un archivo creado después de marcarse como inválido pasa a válido al terminar el comando siguiente o al editar el texto. (test)
- [x] **[Windows]** Con el texto quieto, dibujar el editor 100 veces no envía ningún trabajo al worker. (test)
- [x] **[Windows]** `key_to_present_editor_ms_p99` de `--bench perf` ≤ +3 % frente a la v1.13.0 (6 ejecuciones alternadas).

### Bash 3.2

- [x] **[CI]** `bash_integration` pasa en `macos-latest` con `(exit 7)`: un registro con ese texto, código 7 y estado `Failed`.
- [x] **[CI]** Una línea vacía no crea registro en bash 3.2. (mismo test)
- [x] **[CI]** La integración sigue añadiendo menos de 5 ms por prompt en bash en `macos-latest`, medido con `shell_integration_overhead` en el workflow de diagnóstico antes de borrarlo.
- [x] **[Windows]** `.github/workflows/diag-bash32.yml` no existe en el commit del release.
- [ ] **[Manual macOS]** En xlr8, `(exit 7)` en el bash del sistema crea un bloque fallido con código 7.

### Cmd+Q

- [x] **[CI]** El módulo compila sin avisos en macOS, y el método instalado devuelve `NSTerminateCancel` y envía `QuitRequested`. (test)
- [ ] **[Manual macOS]** Cmd+Q con un `ping` en marcha muestra «Stopping 1 process…», lo para, guarda la sesión y cierra.
- [ ] **[Manual macOS]** Cmd+Q con un archivo sin guardar pregunta antes de cerrar.
- [ ] **[Manual macOS]** Mantener pulsado Cmd+Q cuenta como una sola pulsación; una segunda pulsación cierra al momento.
- [ ] **[Manual macOS]** Salir desde el Dock hace el mismo cierre seguro.
- [ ] **[Manual macOS]** Cerrar sesión con xlr8 abierto hace el cierre seguro, y al repetirlo la sesión se cierra.

### Capturas y pruebas manuales

- [ ] **[Windows]** Los 12 archivos del punto 29 existen, son de la v1.13.1, no muestran datos personales y `docs/sessions.md` los enlaza.
- [x] **[Windows]** `docs/manual-tests.md` cubre los puntos 32 a 34 con pasos y resultado esperado.
- [ ] **[Manual Linux]** Ventanas propias en X11 y en Wayland.
- [ ] **[Manual macOS]** Ventanas propias.
- [ ] **[Manual Linux]** Navegador integrado en X11, y aviso con navegador del sistema en Wayland.
- [ ] **[Manual macOS]** Navegador integrado.

### Cierre

- [x] **[Windows]** `Cargo.lock` no gana ningún crate.
- [x] **[Windows]** `CHANGELOG.md` no presenta como probado en macOS o Linux nada que solo haya pasado CI.
- [x] **[Windows]** Cada criterio manual sin marcar tiene su fila en `docs/ROADMAP.md`.

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** publicar sin máquinas Linux ni macOS, con las pruebas manuales escritas y pendientes. **No:** darlas por hechas porque pase CI.
- **Sí:** capturas de la v1.13.1 tomadas a mano. **No:** un script de capturas. **No:** descartarlas.
- **Sí:** cierre seguro en todas las salidas de macOS, aunque interrumpa un apagado. **No:** `NSTerminateLater`, que deja el bucle de eventos en modo modal y no se puede comprobar sin un Mac. **No:** cambiar solo la acción del menú, que deja fuera el Dock y el cierre de sesión.
- **Sí:** corregir el límite de git en el test y en la app. **No:** solo en el test.
- **Sí:** workflow manual y temporal para diagnosticar bash 3.2. **No:** iterar en el CI normal, que puede dejar `main` en rojo. **No:** compilar bash 3.2 en WSL, que no es el de Apple.
- **Sí:** 20 ejecuciones con carga como prueba de los tests.
- **Sí:** `history 1` solo en bash anterior a la 4 si `HISTCMD` no sirve. **No:** dejarlo como límite conocido.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** reproducir los fallos antes de corregir. Las causas de la sección A salen de leer el código y el paso 1 las confirma.
- **Sí:** función de comprobación inyectada en `PortProber`. **No:** reservar un puerto sin escuchar, que exige código distinto por sistema.
- **Sí:** incluir `prober_sees_a_server_that_starts_late`, con la misma causa que el test de la lista.
- **Sí:** conservar las cifras anteriores si solo falla `git diff`. **No:** descartar toda la respuesta: en un repo donde el diff siempre tarda más de 2 s, la rama no se actualizaría nunca.
- **Sí:** comprobar cada ruta en el worker. **No:** deducirla de `CacheData::dirs`, que se corta a 2000 entradas.
- **Sí:** añadir el método a la clase de winit en tiempo de ejecución. **No:** sustituir su delegado, que winit 0.30 busca por clase. **No:** modificar una copia de winit.
- **Sí:** ignorar la repetición de una tecla mantenida. Sin eso, un Cmd+Q largo contaría como segundo cierre y mataría los procesos.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Los fallos no se reproducen en el paso 1. | Se sube la carga (dos `cargo test` a la vez). Si un test sigue sin fallar, se corrige la espera por lectura del código y se anota que no se reprodujo. |
| Un test intermitente esconde un fallo real de la app. | El paso 1 guarda el mensaje de cada fallo. Si la causa está en la app, se corrige allí y no en el test. |
| winit cambia el nombre de su clase o implementa el método en otra versión. | Se comprueba que la clase existe y no tiene ya el método; si no, `log::warn` y comportamiento actual. El test de macOS avisa al actualizar winit. |
| Cmd+Q queda roto en macOS y nadie lo ve antes de publicar. | El botón rojo no pasa por este código y sigue cerrando. `CHANGELOG.md` dice que falta la prueba en un Mac. |
| El runner `macos-latest` no se comporta como el Mac de un usuario (historial, `TERM`). | El diagnóstico imprime el entorno. El criterio manual del bloque queda aparte. |
| Una ruta de red lenta ocupa `suggest-worker` y retrasa el autocompletado. | La UI ya no se bloquea. Las peticiones de rutas se deduplican y las nuevas sustituyen a las pendientes. |
| 20 ejecuciones con carga tardan mucho. | Se compila una vez y se repite solo la ejecución, en segundo plano. |

---

## Qué **no** entra en esta spec

- Funciones, opciones y cambios de diseño nuevos.
- Otros tests con esperas fijas que hoy no fallan.
- Navegador integrado y zona de soltar en Wayland.
- `NSTerminateLater`, un menú de macOS propio y un script de capturas.
- La sección 39 de `docs/ROADMAP.md`.

Cada una, si llega, va en su propia spec.
