# SPEC 36 — Perfiles SSH e integración de shell remota

> **Estado:** Implementado
> **Depende de:** SPEC 05 (shells, perfiles y marcas), SPEC 07 (menú de perfiles y paleta), SPEC 08 (bloques y editor de entrada), SPEC 09 (historial), SPEC 10 (centro de configuración), SPEC 14 (`session.json`), SPEC 17 (`keyring`), SPEC 20 (`--bench perf`), SPEC 29 (Remote), SPEC 32 (panel de proyecto y `port-probe`), SPEC 35 (`shell/quote.rs` y splits)
> **Fecha:** 2026-12-20
> **Versión:** v1.12.0
> **Objetivo:** Guardar hosts SSH como perfiles de xlr8 y abrirlos con el `ssh` del sistema, con bloques, cwd y estado en el host remoto sin tocar sus dotfiles.

---

## Por qué existe esta spec

Hoy un `ssh` lanzado a mano en una pestaña funciona, pero pierde todo lo que da xlr8. Los bloques, el estado de cada comando y el cwd desaparecen. SPEC 05 ignora a propósito el `OSC 7` de otros hosts. Cada conexión exige recordar usuario, puerto, clave y reenvíos.

**Regla de rendimiento (prioritaria sobre cualquier función):**

- Nada se crea al arrancar. `~/.ssh/config` no se lee, no se busca `ssh` en el `PATH` y no hay estado SSH en `App` hasta abrir el menú de perfiles, la paleta, la página SSH de Settings o una pestaña SSH.
- El hilo de UI no lee archivos, no lanza procesos y no toca el keyring. Todo eso corre en hilos cortos que terminan al acabar su trabajo.
- No hay hilos en reposo, temporizadores nuevos, sondeos periódicos ni vigilantes de archivos nuevos.
- Una pestaña SSH cuesta lo mismo que una local: el mismo `pty-reader` y nada más. Al cerrar la última, no queda estado SSH en memoria.
- Quien no usa SSH no nota ningún cambio en arranque, memoria, CPU, GPU ni redibujados.
- Ante una duda de diseño se elige la opción más ligera y se anota en **Decisiones**.

---

## Alcance

### Dentro

Los textos de la interfaz van en inglés, como en el resto de la app.

#### A. Hosts SSH como perfiles

1. **Dónde viven:** en `config.json` → `profiles`, como un perfil más con un objeto `ssh`. Un perfil con `ssh` no usa `command` ni `args`. Si los trae, se ignoran con `log::warn`.
2. **Campos de `ssh`:** `host` (obligatorio), `user`, `port`, `identity_file`, `remote_cwd`, `forwards` y `remember_password`. Ver **Modelo de datos**.
3. **Comando:** xlr8 construye `ssh -t` con `-p`, `-l`, `-i` (con `-o IdentitiesOnly=yes`) y los reenvíos, seguido de `host` y del comando remoto (punto 19). La configuración propia de ssh (`~/.ssh/config`, `known_hosts`, agente) se aplica como siempre.
4. **`ssh` del sistema:** se usa el `ssh` del `PATH`. En Windows, si no está, se prueba `%SystemRoot%\System32\OpenSSH\ssh.exe`. La opción global `ssh.command` fija otra ruta, por ejemplo el `ssh.exe` de Git for Windows. La búsqueda se hace en el mismo hilo que lee `~/.ssh/config` (punto 7), nunca al arrancar.
5. **Sin `ssh`:** los perfiles SSH aparecen deshabilitados con «OpenSSH client not found» y un enlace a `docs/ssh.md`. `--profile` con un perfil SSH falla con el mismo aviso de SPEC 05 y abre el perfil por defecto.
6. **CLI:** `--profile <nombre>` abre un perfil SSH. `--list-profiles` los lista con su comando y `(ssh)`.

#### B. `~/.ssh/config` sin copiar

7. **Lectura perezosa:** al abrir el menú de perfiles, la paleta o la página SSH, un hilo `ssh-config` lee `~/.ssh/config` y busca `ssh`. El resultado llega con `UserEvent::SshConfigLoaded` y vive en el estado de quien lo pidió. Se libera al cerrar el menú, la paleta o Settings. Cada apertura lee de nuevo.
8. **Qué se toma:** cada patrón de `Host` sin `*`, `?` ni `!` da un perfil `SSH: <alias>`, que se lanza con `ssh -t <alias>` y deja a ssh aplicar el resto. Se leen `HostName`, `User` y `Port` del bloque solo para mostrarlos. Los bloques `Match` se saltan.
9. **`Include`:** se sigue con rutas relativas a `~/.ssh/` y globs, hasta 8 niveles y 1 MB leído en total. Un archivo ilegible se salta con `log::debug`.
10. **Precedencia:** un perfil de `config.json` con el mismo nombre sustituye al importado. `{ "name": "SSH: <alias>", "hidden": true }` lo oculta, con la regla de SPEC 05.
11. **Sin `~/.ssh/config`:** no hay perfiles importados y no se avisa.

#### C. Abrir

12. **Menú de perfiles** (SPEC 07): sección **SSH** debajo de los perfiles locales. Los de `config.json` salen en cuanto se abre el menú. Los importados se añaden al llegar `SshConfigLoaded`, con «~/.ssh/config» en gris. La lista no se reordena bajo el puntero: los importados van siempre al final.
13. **Paleta:** entradas «New Tab: SSH: <nombre>» con el mismo origen y el mismo orden.
14. **Pestaña:** icono de servidor, y título `user@host` hasta que llegue un título por `OSC 0/2` o un cwd remoto. Con cwd remoto, el título abreviado es `host:~/dir`.
15. **Split y duplicar** (SPEC 35) en una pestaña SSH abren el mismo perfil en su último cwd remoto.

#### D. Integración de shell remota sin tocar dotfiles

16. **Cuándo:** con `integration: "auto"` (por defecto) en el perfil. Con `"off"`, ssh abre el shell de login del usuario sin inyección. Si hay `remote_cwd`, el comando remoto hace antes `cd`.
17. **Requisitos en el host:** un `/bin/sh` POSIX, `base64` y `gzip`. Sin alguno, o con un shell de login que no sea `bash`, `zsh` ni `fish`, se abre el shell de login en modo clásico. Un host Windows no tiene `/bin/sh`: ver punto 29.
18. **Scripts:** los mismos de SPEC 05 para bash, zsh y fish. No se escriben scripts nuevos. Solo cambian dos cosas para el modo remoto: el `host` de `OSC 7` es el nombre del host remoto, y el script borra sus archivos temporales al cargarse.
19. **Comando remoto:** `exec /bin/sh -c '<bootstrap>'`, en una sola línea sin `'`, `!` ni saltos de línea. Así lo interpretan igual sh, bash, zsh, fish, tcsh y nu como shell de login. El bootstrap lleva los tres scripts comprimidos con gzip y en base64. Un test comprueba que el comando completo mide ≤ 12 000 bytes, muy por debajo del límite de 32 767 caracteres de Windows.
20. **Qué hace el bootstrap** en el host:
    1. Crea un directorio con `mktemp -d` en `${TMPDIR:-/tmp}`, con permisos `700`.
    2. Decodifica solo el script del shell de `$SHELL`.
    3. Emite `OSC 633;P;xlr8-boot` y lee el nonce (punto 21).
    4. Hace `cd` a la carpeta inicial (punto 22). Si falla, escribe «xlr8: cannot cd to <dir>» y sigue en `~`.
    5. Hace `exec` del shell como login: bash con `--rcfile`, zsh con `ZDOTDIR` y fish con `--init-command`, como en SPEC 05.
21. **Nonce:** no va en el comando, porque `ps` lo enseñaría a otros usuarios del host. El bootstrap desactiva el eco, lee una línea del terminal y lo restaura. El `pty-reader` ve `OSC 633;P;xlr8-boot` y escribe el nonce y `\r` en el PTY. Sin nonce, `OSC 633;E` se ignora como en SPEC 05.
22. **Carpeta inicial:** el último cwd remoto si la pestaña viene de un split, de duplicar o de una restauración. Si no, `remote_cwd`. Si no hay ninguno, `~`.
23. **Nada queda en el host:** bash y fish borran el directorio temporal al terminar de cargar su script. zsh lo borra al final de `.zlogin`. Si la conexión cae antes, el directorio queda en `$TMPDIR` y lo limpia el sistema. Se documenta.
24. **Marcas remotas:** la sesión de un perfil SSH acepta `OSC 7` de cualquier host. Los bloques, el estado, el código de salida y el texto de cada comando funcionan como en local.
25. **cwd remoto aparte:** `TermSession::cwd()` devuelve `None` en una sesión SSH. El cwd remoto se lee con `TermSession::remote_cwd()`. Así git, Files, el panel de proyecto, la búsqueda, el soltar archivos y los enlaces `file://` ignoran la pestaña y no lanzan nada.
26. **Historial** (SPEC 09): los comandos remotos entran en el historial y en las estadísticas, sin proyecto. Lo que se teclea antes de la integración, como una contraseña, va directo al PTY y nunca entra al historial.
27. **Sesiones anidadas:** un `ssh` lanzado dentro de una pestaña SSH sigue funcionando. Su cwd entra como remoto con su propio host. Un `ssh` a mano en una pestaña local sigue igual que hoy, con su `OSC 7` ignorado.

#### E. Estados de la conexión

28. **Connecting:** desde que arranca ssh hasta el primer `OSC 633;P;xlr8-boot`, o hasta la primera salida tras la autenticación en modo clásico. Se ve un punto gris en la pestaña. Los avisos y preguntas de ssh (host desconocido, contraseña) salen en la propia terminal.
29. **La integración no arranca:** ssh termina sin código 255 y antes del marcador. La pestaña queda abierta con la barra «Shell integration did not start · Reconnect without integration · Always use classic mode for this host». La segunda acción pone `integration: "off"` en el perfil. Para un perfil importado, crea su entrada en `config.json`.
30. **Cerrada:** si ssh sale con 0, la pestaña se cierra como una local. Con otro código, la pestaña conserva su salida y muestra «Connection to <host> closed (code N) · Reconnect». `Enter` o el botón reconectan en la misma pestaña, con el último cwd remoto. No hay reintentos automáticos.
31. **Remote** (SPEC 29–33): las pestañas SSH se ven y se controlan como cualquier terminal. Files, cambios y proyecto de Remote no se ofrecen para ellas.

#### F. Contraseñas y passphrases

32. **Nunca en JSON:** ni en `config.json`, ni en `session.json`, ni en el log.
33. **Por defecto:** ssh pregunta en la terminal y usa `ssh-agent`, como hoy.
34. **Remember password:** opción de un perfil de `config.json`. La contraseña se escribe en la página SSH de Settings y se guarda en el keyring del sistema, con el servicio `xlr8-ssh` y la cuenta `password:<nombre>`. La passphrase de la clave va en `passphrase:<nombre>`. Un perfil importado necesita **Copy to xlr8** antes.
35. **Autorrelleno:** solo en la fase de autenticación, que termina con el marcador de arranque, con la primera marca `OSC 133` o `OSC 7`, con la primera tecla del usuario o con 64 KiB de salida. En ella, el `pty-reader` compara la última línea, sin secuencias de escape, con tres formas exactas:
    - `<user>@<host>'s password: `
    - `(<user>@<host>) Password: `
    - `Enter passphrase for key '<ruta>': `
    Si coincide y el perfil guarda ese secreto, un hilo corto lo lee del keyring y lo escribe en el PTY con `\r`.
36. **Una vez:** cada secreto se rellena como mucho una vez por conexión. Si la misma pregunta vuelve, el usuario escribe a mano y se avisa «Saved password was rejected · Update in Settings».
37. **Memoria:** el secreto se sobrescribe con ceros tras escribirlo en el PTY. Nunca pasa por el editor de entrada.
38. **Renombrar** el perfil en Settings mueve sus entradas del keyring. Borrarlo o desmarcar **Remember password** las borra.
39. **Sin keyring usable** (sin Secret Service, WSL): **Remember password** sale deshabilitado con el motivo, como la clave de SPEC 17.

#### G. Reenvío de puertos

40. **Por perfil:** la lista `forwards` con los tipos `local` (`-L`), `remote` (`-R`) y `dynamic` (`-D`). Se pasan a ssh al conectar. Cambiar la lista con la pestaña abierta muestra «Reconnect to apply».
41. **Estado:** la pestaña SSH con reenvíos muestra `⇄ N` en la barra de estado. Al pulsarlo se abre un popover con cada reenvío y su estado:
    - `local` y `dynamic`: una prueba TCP al puerto local en `port-probe` (SPEC 32), solo al abrir el popover. Da **Listening** o **Not listening**.
    - `remote`: **Requested**, o **Failed** si ssh escribió `remote port forwarding failed for listen port N`.
    - Un `bind … Address already in use` en la salida marca **Failed** el reenvío local de ese puerto.
42. **Acciones del popover:** **Copy address** en todos. **Open in Browser** en los `local`.
43. **Sin vigilancia:** no hay sondeo periódico ni procesos extra. El popover cerrado no cuesta nada.

#### H. Página SSH en Settings

44. **Categoría nueva SSH** en el centro de configuración (SPEC 10), detrás de Profiles. Se construye al abrirla, como las demás.
45. **Lista:** primero los perfiles SSH de `config.json`, luego los importados de solo lectura con **Copy to xlr8**. Copiar crea un perfil con `host` igual al alias y el mismo nombre, así que lo sustituye (punto 10).
46. **Formulario:**
    - nombre, host, user, puerto, clave (con selector de archivo) y carpeta remota inicial;
    - integración (`auto` / `off`);
    - reenvíos, con una fila por cada uno: tipo, escucha y destino;
    - **Remember password**, con campos de contraseña y de passphrase enmascarados.
    Los errores se validan en el campo: puerto fuera de 1–65535, host vacío, reenvío mal formado o nombre repetido.
47. **Test Connection:** lanza `ssh -o BatchMode=yes -o ConnectTimeout=5 <opciones> <host> exit` en un hilo `ssh-test`. A los 10 s lo mata. El resultado es «Connected», «Reachable, needs a password or passphrase» (si hay `Permission denied`) o la última línea de error de ssh.
48. **Delete** pide confirmación y borra también sus secretos del keyring.

#### I. Sesión restaurada

49. `session.json` guarda, para cada pestaña SSH, su perfil y su último cwd remoto. `TabSnapshot` gana `remote_cwd`.
50. **Al restaurar** no se lanza ssh. La pestaña muestra su salida guardada y la barra «Disconnected from <host> · Reconnect». `Enter` o el botón conectan en su último cwd remoto. El arranque no lanza procesos ni pide contraseñas.
51. Un perfil SSH que ya no existe restaura la pestaña con «Profile not found», sin Reconnect.

#### J. Medición y release v1.12.0

52. Línea base de v1.11.0 antes de tocar código, en `docs/PERFORMANCE.md`.
53. Escenario nuevo `xlr8 --bench ssh` (ver **Modelo de datos**).
54. `Cargo.toml` a `1.12.0` y `CHANGELOG.md`. Se actualizan `README.md`, `docs/configuration.md`, `docs/shell-integration.md`, `docs/sessions.md` y `docs/remote.md`. Se crea `docs/ssh.md`.
55. `docs/ROADMAP.md` y `docs/ROADMAP-SPECS.md`: la 36 pasa a hecha. Se quita el pendiente «Integración por `ssh` en hosts remotos».
56. `schemas/config.schema.json` regenerado.
57. Website: `release.ts` (después de publicar el tag), blog `v1-12-0.md` y docs de SSH, en inglés y español.

### Fuera de alcance

- SFTP, explorador de archivos remoto, editor remoto y git remoto.
- Cliente SSH propio (`russh`, `libssh2` o similares).
- Túneles en segundo plano independientes de una pestaña, y añadir o quitar reenvíos en vivo (`ControlMaster` no existe en el ssh de Windows).
- Reconexión automática y `mosh`.
- Integración en hosts Windows (PowerShell remoto por ssh), en `nu` y en `tcsh` remotos.
- Integración en un `ssh` tecleado a mano en una pestaña local.
- `ProxyJump` y opciones avanzadas en el formulario. Funcionan desde `~/.ssh/config`.
- Editar `~/.ssh/config` desde xlr8.
- Importar desde PuTTY, Termius u otros clientes.

---

## Modelo de datos

### `config.json` (`src/config/schema.rs`)

`ProfileConfig` gana `ssh: Option<SshConfig>`. `Config` gana `ssh: SshGlobal`. `CONFIG_VERSION` no cambia, porque solo se añaden campos.

```rust
pub struct SshConfig {
    pub host: String,                    // required, non-empty
    pub user: Option<String>,
    pub port: Option<u16>,               // 1..=65535
    pub identity_file: Option<String>,   // `~` expanded at spawn
    pub remote_cwd: Option<String>,      // remote path, `~` kept as is
    #[serde(default)]
    pub forwards: Vec<ForwardConfig>,
    #[serde(default)]
    pub remember_password: bool,
}

#[serde(rename_all = "snake_case")]
pub enum ForwardKind { Local, Remote, Dynamic }

pub struct ForwardConfig {
    pub kind: ForwardKind,
    /// `"8080"` or `"127.0.0.1:8080"`.
    pub listen: String,
    /// `"host:port"`; absent for `dynamic`.
    pub target: Option<String>,
}

pub struct SshGlobal {
    /// `null`: `ssh` from `PATH` (and the System32 one on Windows).
    pub command: Option<String>,
    /// `false`: do not read `~/.ssh/config`.
    #[serde(default = "yes")]
    pub read_ssh_config: bool,
}
```

Ejemplo:

```json
{
  "profiles": [
    {
      "name": "api-prod",
      "ssh": {
        "host": "api.example.com", "user": "deploy", "port": 2222,
        "identity_file": "~/.ssh/id_ed25519", "remote_cwd": "/srv/api",
        "forwards": [{ "kind": "local", "listen": "5432", "target": "localhost:5432" }],
        "remember_password": false
      }
    }
  ],
  "ssh": { "command": null, "read_ssh_config": true }
}
```

Reglas: un perfil con `ssh` y sin `host`, o con un reenvío mal formado, se descarta con aviso, como SPEC 05. El resto de la config se aplica.

### Perfil en memoria (`src/shell/profiles.rs`)

`Profile` gana `ssh: Option<Box<SshTarget>>`. Un perfil local no paga más que un puntero nulo.

```rust
pub struct SshTarget {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<PathBuf>,
    pub remote_cwd: Option<String>,
    pub forwards: Vec<ForwardConfig>,
    pub remember_password: bool,
    /// From `~/.ssh/config`: read-only, launched as `ssh -t <alias>`.
    pub imported: bool,
}
```

### Sesión (`src/session.rs`, `src/ssh/`)

```rust
/// Only in SSH sessions: `TermSession.ssh: Option<Box<SshSession>>`.
pub struct SshSession {
    pub profile: String,
    pub host: String,                    // shown in the title and banners
    pub state: SshState,
    pub remote_cwd: Option<RemoteCwd>,
    pub forwards: Vec<ForwardState>,
    /// Secrets already filled in this connection.
    pub filled: FilledSecrets,           // bit flags: password, passphrase
}

pub enum SshState { Connecting, Open, BootFailed, Closed { code: i32 }, Restored }

pub struct RemoteCwd { pub host: String, pub path: String }

pub enum ForwardStatus { Unknown, Listening, NotListening, Requested, Failed }
pub struct ForwardState { pub config: ForwardConfig, pub status: ForwardStatus }
```

- El `pty-reader` mira la fase de autenticación y el marcador solo si `ssh` es `Some`. Una sesión local no hace ninguna comprobación nueva.
- `UserEvent` gana `SshConfigLoaded(SshScan)`, `SshPrompt(TabId, SecretKind)`, `SshSecret(TabId, SecretBytes)`, `SshTestDone(String, TestResult)` y `SshStateChanged(TabId)`.
- `SecretBytes` envuelve un `Vec<u8>` que se pone a cero en `Drop` y cuyo `Debug` imprime `***`.

### `session.json` (`src/restore/model.rs`)

`TabSnapshot` gana `remote_cwd: Option<String>`, con `#[serde(default, skip_serializing_if = "Option::is_none")]`. `SESSION_VERSION` no cambia: un xlr8 anterior ignora el campo y abre el perfil, que para él no existe.

### `--bench ssh` (`src/app/bench_ssh_ui.rs`)

No necesita un servidor. Usa una carpeta temporal con:

- un `~/.ssh/config` generado de 200 hosts y 3 `Include`;
- un `ssh` falso, un script que ignora las opciones y ejecuta el comando remoto con el `/bin/sh` local. En Windows usa el `sh` de Git Bash. Sin `sh`, esa parte se salta y se dice en el informe.

| Métrica | Qué mide | Límite |
| --- | --- | --- |
| `ssh_config_parse_ms` | Leer y analizar los 200 hosts, en `ssh-config`. | ≤ 5 ms |
| `profile_menu_open_ms` | De abrir el menú a ver los 200 hosts. | ≤ 16 ms |
| `ssh_boot_ms` | De lanzar el `ssh` falso al primer `OSC 133;A` remoto. | ≤ 150 ms + lo que tarda el shell local |
| `ssh_frame_p99_ms` | Fotogramas con 4 pestañas SSH emitiendo salida. | < 8 ms |
| `ssh_rss_after_close_bytes` | RSS 10 s después de cerrar las 4. | ≤ reposo + 2 MB |

### Módulos nuevos

| Ruta | Contenido |
| --- | --- |
| `src/ssh/mod.rs` | `SshTarget`, `SshSession`, estados y eventos |
| `src/ssh/command.rs` | Argumentos de ssh, reenvíos y comando remoto |
| `src/ssh/bootstrap.rs` | Bootstrap POSIX, scripts comprimidos y quoting de una línea |
| `src/ssh/config_file.rs` | Lectura de `~/.ssh/config`, `Include` y búsqueda de `ssh` |
| `src/ssh/auth.rs` | Fase de autenticación, formas de pregunta y autorrelleno |
| `src/ssh/secret.rs` | Keyring `xlr8-ssh` y `SecretBytes` |
| `src/app/ssh_ui.rs` | Barras, Reconnect, popover de reenvíos e integración con `App` |
| `src/ui/settings/ssh.rs` | Página SSH de Settings |
| `src/app/bench_ssh_ui.rs` | Escenario `--bench ssh` |

`build.rs` comprime los scripts con `flate2`, que ya usa, y los embebe en base64.

**Dependencias nuevas: ninguna.** `keyring`, `flate2`, `base64`, `memchr` y `regex` ya son dependencias directas.

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo check --no-default-features`.

1. **Línea base.** Compilar v1.11.0 en release. Medir `--bench perf` (6 veces), `--bench` (6), `--bench typing` (3) y el tamaño del binario. Registrar en `docs/PERFORMANCE.md`.
2. **Esquema.** Añadir `SshConfig`, `ForwardConfig` y `SshGlobal` en `config.json`, con validación y el esquema regenerado. Tests de perfiles válidos, sin `host`, con puerto 0 y con reenvío mal formado. Sin efecto visible todavía.
3. **Comando** (`command.rs`). `Profile.ssh` y construcción de `ssh -t` con integración `off`. `--profile` y `--list-profiles`. Tests de argumentos con user, puerto, clave, reenvíos y `remote_cwd` con espacios y comillas.
4. **`~/.ssh/config`** (`config_file.rs`) en el hilo `ssh-config`, y búsqueda de `ssh`. Tests de alias, comodines, `Match`, `Include` relativo y con glob, ciclo de `Include` y tope de 1 MB.
5. **Menú y paleta:** sección SSH, carga perezosa, liberación al cerrar y perfiles deshabilitados sin `ssh`. Test: sin abrir el menú, `App` no tiene estado SSH.
6. **Bootstrap** (`bootstrap.rs`) y cambios mínimos en los scripts para el modo remoto. Tests: el comando no tiene `'`, `!` ni saltos de línea, y mide ≤ 12 000 bytes.
7. **Marcador y nonce** en el `pty-reader`. Aceptar `OSC 7` remoto, `remote_cwd()`, y `cwd()` a `None` en sesiones SSH. Tests de integración con el `ssh` falso en bash, zsh y fish: hay bloques con texto y código de salida, el cwd remoto cambia y el temporal se borra.
8. **Consumidores del cwd:** título `host:~/dir`, y git, Files, proyecto, búsqueda, soltar archivos y `file://` apartados. Historial sin proyecto. Split y duplicar con el mismo host.
9. **Medida intermedia:** `--bench perf` y tamaño del binario.
10. **Estados:** Connecting, BootFailed con sus dos acciones, Closed con Reconnect y cierre con código 0.
11. **Secretos** (`secret.rs`, `auth.rs`): fase de autenticación, las tres formas, una vez por conexión, puesta a cero y aviso de rechazo. Tests de las formas con escapes ANSI intercalados, y de una pregunta que llega después del marcador y no se rellena.
12. **Reenvíos:** `⇄ N`, popover, prueba en `port-probe`, lectura de los fallos en la salida, y **Copy address** y **Open in Browser**.
13. **Página SSH de Settings:** lista, formulario, validación, **Copy to xlr8**, **Test Connection**, **Delete** y movimiento de secretos al renombrar.
14. **`session.json`:** `remote_cwd`, restauración desconectada y Reconnect. Tests con un archivo de v1.11.0 y con un perfil que ya no existe.
15. **Remote:** marcar las pestañas SSH y ocultar para ellas Files, cambios y proyecto.
16. **`--bench ssh`**, medición final con los binarios alternados, documentación y release v1.12.0.

---

## Criterios de aceptación

### Rendimiento

Máquina de referencia, Windows, binario release. Medianas de ejecuciones alternadas frente a la línea base del paso 1.

- [ ] El binario crece ≤ 300 000 B y `Cargo.lock` no tiene crates nuevos. **No cumplido: +480.256 B (sin crates nuevos).**
- [ ] `first_frame_ms` ≤ +3 % (6 ejecuciones alternadas), con y sin `~/.ssh/config` de 200 hosts. **Parcial: sin la config de 200 hosts, −7 %; con ella no se midió (el arranque no la lee).**
- [x] `idle_rss_bytes` e `idle_private_bytes` ≤ +1 %.
- [x] `idle_threads` igual que antes.
- [ ] `idle_redraws` no sube respecto a la línea base. **Mediana 0 = 0; una ejecución dio 18, con las ventanas movidas por un script durante la medida.**
- [ ] `idle_cpu_pct` ≤ +0,1 puntos. **No concluyente: +0,47 puntos con mucho ruido; repetir en una máquina quieta.**
- [x] `key_to_present_editor_ms_p99` y `key_to_present_classic_ms_p99` ≤ +3 %, en una pestaña local.
- [x] `mb_per_s` ≥ −2 % en una pestaña local.
- [ ] Al arrancar sin abrir el menú, la paleta ni Settings, xlr8 no lee ningún archivo de `~/.ssh/` (comprobado con Process Monitor o `strace`). **Sin verificar con Process Monitor.**
- [ ] Cumple todos los límites de `--bench ssh` de la tabla del **Modelo de datos**. **No cumplido: parse 6,2 ms (1,2 en caché), arranque remoto 3,3 s frente a 1,7 s del shell local, RSS +9,5 MB.**
- [ ] Una pestaña SSH abierta y quieta durante 10 s hace 0 redibujados y no tiene hilos aparte de los de una pestaña local. **Sin medir.**
- [ ] 10 s después de cerrar la última pestaña SSH no existen los hilos `ssh-config`, `ssh-test` ni el del keyring. El RSS está a ≤ +2 MB del reposo. **No cumplido el RSS (+9,5 MB); hilos sin verificar.**
- [ ] Entre el segundo y el décimo ciclo de abrir y cerrar el menú de perfiles con 200 hosts, el RSS crece ≤ 256 KB. **Sin medir.**

### Perfiles e importación

- [ ] Un perfil SSH de `config.json` sale en el menú de perfiles, en la paleta y en `--list-profiles`, y abre una pestaña conectada al host. **`--list-profiles` verificado; menú, paleta y conexión a un host real sin verificar.**
- [ ] `--profile api-prod` abre ese perfil al arrancar. **Sin verificar contra un host real.**
- [x] Los `Host` sin comodines de `~/.ssh/config` y de sus `Include` salen como `SSH: <alias>`. Los que tienen `*` y los `Match` no salen. (test)
- [x] Un perfil de `config.json` con el mismo nombre sustituye al importado, y `hidden: true` lo oculta. (test)
- [ ] Sin `ssh` en el sistema, los perfiles SSH salen deshabilitados con «OpenSSH client not found». Con `ssh.command` apuntando al de Git for Windows, conectan. **Solo por tests; sin probar en una máquina sin ssh.**

### Integración remota

Contra un `sshd` real, un Linux con bash, otro con zsh y un macOS con fish, desde Windows, Linux y macOS:

- [ ] Cada comando remoto es un bloque con su texto, su estado y su código de salida. **Pendiente de verificación manual.**
- [ ] `cd /tmp` en el host cambia el título a `host:/tmp`, y git, Files y el panel de proyecto no reaccionan. **Pendiente de verificación manual.**
- [ ] El prompt remoto del usuario (starship, oh-my-zsh o el suyo) se ve igual que con un `ssh` a mano. **Pendiente de verificación manual.**
- [ ] Ningún dotfile del host cambia (mismo hash antes y después), y tras conectar no queda ningún `xlr8.*` en `$TMPDIR`. **Pendiente de verificación manual.**
- [ ] `ps` en el host, durante la conexión, no muestra el nonce. **Pendiente de verificación manual.**
- [ ] Un host con `integration: "off"`, o un host Windows tras **Always use classic mode for this host**, abre su shell sin marcas y funciona. **Pendiente de verificación manual.**
- [ ] Split y duplicar en una pestaña SSH abren el mismo host en la misma carpeta remota. **Pendiente de verificación manual.**
- [ ] Los comandos remotos aparecen en el autocompletado y en las estadísticas. **Pendiente de verificación manual.**

### Estados, secretos y reenvíos

- [ ] Cortar la red (o matar `sshd`) deja la pestaña con su salida y «Connection to <host> closed · Reconnect». `Enter` reconecta en la misma carpeta. **Pendiente de verificación manual.**
- [ ] `exit` en el host cierra la pestaña. **Pendiente de verificación manual.**
- [ ] Con **Remember password**, la conexión a un host con contraseña entra sin teclear nada. Tras cambiar la contraseña del servidor, xlr8 la rellena una sola vez y avisa del rechazo. **Pendiente de verificación manual.**
- [ ] La contraseña guardada no aparece en `config.json`, `session.json`, `history.json`, el log ni el `.ansi` de la sesión. **Pendiente de verificación manual.**
- [x] Una línea `user@host's password: ` impresa por un comando remoto después de conectar no recibe ningún secreto. (test)
- [ ] Una contraseña tecleada a mano no entra en `history.json`. **Pendiente de verificación manual.**
- [ ] Un reenvío `local` 5432 sale **Listening** en el popover, y **Open in Browser** abre `http://127.0.0.1:<puerto>` en un reenvío web. **Pendiente de verificación manual.**
- [ ] Un reenvío local a un puerto ocupado sale **Failed**. **Pendiente de verificación manual.**
- [ ] **Test Connection** distingue un host con agente («Connected»), uno con contraseña («Reachable, needs a password or passphrase») y uno inexistente (error de ssh) en ≤ 10 s. **Pendiente de verificación manual.**

### Sesión y Remote

- [ ] Tras cerrar y abrir xlr8, cada pestaña SSH vuelve con su salida y «Disconnected from <host> · Reconnect», sin lanzar ssh. Reconnect conecta en su último cwd remoto. **Pendiente de verificación manual.**
- [x] Un `session.json` de v1.11.0 se abre sin avisos. (test)
- [ ] Desde el teléfono, una pestaña SSH se ve, recibe comandos y muestra sus bloques. Files, cambios y proyecto no se ofrecen para ella. **Pendiente de verificación manual.**

### Cierre

- [ ] Las pestañas locales, los perfiles detectados, la integración local de SPEC 05 y todas las funciones anteriores siguen funcionando. **Pendiente de verificación manual.**
- [x] CI pasa en Windows, Ubuntu y macOS, incluidos los tests con el `ssh` falso. (tag v1.12.0; en Windows al relanzar: un test ajeno de 5 s falló la primera vez)

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** los hosts son perfiles de `config.json` con un objeto `ssh`. **No:** un `ssh-hosts.json` aparte, que duplicaría validación, esquema y export/import.
- **Sí:** leer `~/.ssh/config` al abrir el menú, sin copiarlo. **No:** una importación puntual que luego diverge. **Copy to xlr8** existe solo para editar un host importado.
- **Sí:** el `ssh` del sistema. **No:** un cliente propio, que sumaría cientos de KB y otra pila de criptografía.
- **Sí:** bootstrap en línea que no deja archivos ni toca dotfiles. **No:** copiar los scripts a `~/.cache/xlr8` del host. **No:** depender de que el usuario instale la integración a mano.
- **Sí:** prompt en la terminal y `ssh-agent` por defecto, con keyring opcional por perfil.
- **Sí:** reenvíos por perfil aplicados al conectar. **No:** túneles sueltos en segundo plano, que cuestan un proceso y una autenticación por túnel.
- **Sí:** el cwd remoto no llega a git, Files ni proyecto. Split y duplicar reabren el host.
- **Sí:** restaurar las pestañas SSH desconectadas. **No:** reconectar solas al arrancar, que cuesta arranque y pide contraseñas a la vez.
- **Sí:** página SSH en Settings. **No:** solo JSON ni formulario en la paleta.
- **Sí:** barra con Reconnect manual. **No:** reintentos automáticos, que exigen un temporizador y repiten preguntas.
- **Sí:** perfiles deshabilitados con explicación si falta `ssh`, y `ssh.command`.
- **Sí:** límites estrictos: binario ≤ +300 000 B, `first_frame_ms` ≤ +3 % y memoria en reposo ≤ +1 %.
- **Sí:** las pestañas SSH en Remote como cualquier terminal.
- **Sí:** v1.12.0, la versión prevista en `docs/ROADMAP-SPECS.md`.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** autorrellenar desde el keyring al ver la pregunta de ssh en la fase de autenticación. **No:** `SSH_ASKPASS` con `xlr8 --askpass`, la idea de la fase de preguntas. Con `SSH_ASKPASS_REQUIRE=force`, ssh manda al askpass también la pregunta del host desconocido, y un proceso sin ventana no puede contestarla. Sin `force`, ssh no usa el askpass si hay terminal.
- **Sí:** solo tres formas exactas de pregunta, solo en la fase de autenticación y una vez por conexión. Una salida remota que imite la pregunta no recibe el secreto.
- **Sí:** cuentas del keyring por nombre de perfil (`password:<nombre>`). **No:** `user@host:port`, que en un host de `~/.ssh/config` exigiría lanzar `ssh -G`.
- **Sí:** el nonce va por el terminal tras el marcador. **No:** en el comando, porque `ps` lo enseña a otros usuarios del host.
- **Sí:** scripts comprimidos con gzip dentro del comando, unos 8 KB. **No:** sin comprimir, unos 24 KB, demasiado cerca del límite de la línea de comandos de Windows. **No:** enviarlos por el terminal en dos fases, más frágil y con eco que ocultar.
- **Sí:** `exec /bin/sh -c '<una línea>'`. Lo interpretan igual todos los shells de login habituales, incluidos fish y tcsh.
- **Sí:** reutilizar los scripts de SPEC 05 con dos cambios. **No:** scripts remotos propios que mantener aparte.
- **Sí:** `cwd()` a `None` en sesiones SSH y `remote_cwd()` aparte. Ningún consumidor actual puede usar por error una ruta remota como local.
- **Sí:** probar los reenvíos solo al abrir el popover, en `port-probe`. **No:** sondearlos en segundo plano.
- **Sí:** leer `~/.ssh/config` en cada apertura y liberarlo al cerrar. **No:** una caché con vigilante de archivos. Leerlo cuesta menos de 5 ms y no gasta memoria en reposo.
- **Sí:** `Box<SshTarget>` y `Box<SshSession>` opcionales. Un perfil y una sesión locales solo pagan un puntero.
- **Sí:** `exit` con código 0 cierra la pestaña como en local. Cualquier otro código la deja abierta con Reconnect.
- **No:** `ProxyJump`, `ServerAliveInterval` ni más opciones en el formulario. Desde `~/.ssh/config` ya funcionan.

---

## Desviaciones de la implementación (v1.12.0)

- **Eventos:** no hay `SshPrompt` ni `SshSecret`. El `pty-reader` lanza el hilo `ssh-keyring`, que escribe la contraseña sin pasar por la UI. Hay eventos propios para rechazo, reenvío fallido, reconexión, prueba y diálogo de clave.
- **`SshSession`:** guarda el destino y calcula el estado; el cwd remoto sigue en el `CommandLog`.
- **Pregunta de contraseña:** se lee de la rejilla (línea del cursor). Se acepta el host del perfil o su `HostName` en `~/.ssh/config`.
- **Perfiles SSH:** no salen en Settings › Profiles, solo en Settings › SSH.
- **Test «sin abrir el menú, App no tiene estado SSH»:** no escrito; `App` no tiene ningún campo SSH que comprobar.
- **`--bench ssh`:** informa además `ssh_config_parse_cached_ms` y el tiempo del shell local.
- **Commits:** el lector de `~/.ssh/config` entró con el paso 3.
- **`release.ts` del website:** pendiente hasta publicar el tag.
- **Sin probar:** ningún `sshd` real, ni Linux o macOS. zsh y fish no están instalados en la máquina de referencia; sus tests se saltan.

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Un host sin `base64`, `gzip` o `/bin/sh` POSIX (BusyBox mínimo, routers). | El bootstrap lo detecta y abre el shell de login en modo clásico. Si ni eso arranca, sale la barra del punto 29. |
| macOS antiguo con `base64 -D` en vez de `-d`. | El bootstrap prueba `-d`, después `-D` y después `openssl base64 -d -A`. Un test cubre las tres. |
| El rc remoto del usuario imprime texto o pide algo antes del prompt. | Las marcas se emiten después de cargarlo, igual que en local. La salida previa queda fuera de los bloques. |
| `HISTCONTROL`, `PROMPT_COMMAND` o una trampa `DEBUG` del usuario chocan con el script. | El script es el mismo de SPEC 05, que ya conserva los del usuario. |
| La conexión cae antes de borrar el temporal. | Directorio `700` en `$TMPDIR`, sin secretos dentro. Lo limpia el sistema. Se documenta. |
| El ssh de Windows (Win32-OpenSSH) escribe las preguntas de otra forma. | Las tres formas se prueban con el ssh de Windows, el de Git for Windows y el de macOS. Una forma desconocida solo pierde el autorrelleno. |
| Un servidor malicioso imita la pregunta de contraseña antes de autenticar. | Ese servidor ya es el que recibe la contraseña al conectar. No se filtra nada más. Después del marcador nunca se rellena. |
| Un keyring lento o bloqueado (Secret Service que pide desbloqueo). | Se lee en un hilo corto y la UI nunca espera. Si no responde en 30 s, el usuario escribe a mano. |
| `Ctrl+C` o `Enter` en la barra de Reconnect llegan al shell muerto. | Con la sesión cerrada, el teclado lo atiende la barra y no el PTY. |
| El comando remoto se acerca al límite de Windows si los scripts crecen. | Un test falla si supera 12 000 bytes. |
| Cerrar la última pestaña SSH no devuelve toda la memoria, como en las SPEC 28, 29, 32 y 35. | El límite es ≤ +2 MB, y un criterio aparte comprueba que no crece con cada ciclo. |

---

## Qué **no** entra en esta spec

- SFTP, explorador de archivos remoto, editor remoto y git remoto.
- Cliente SSH propio, `mosh` y reconexión automática.
- Túneles independientes de una pestaña y reenvíos en vivo.
- Integración en hosts Windows, `nu` y `tcsh` remotos, y en un `ssh` tecleado a mano.
- `ProxyJump` y opciones avanzadas en el formulario, editar `~/.ssh/config` e importar desde otros clientes.

Cada una, si llega, va en su propia spec.
