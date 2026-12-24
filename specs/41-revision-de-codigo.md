# SPEC 41 — Revisión de código

> **Estado:** Implementado
> **Depende de:** SPEC 04 (recarga de la configuración), SPEC 12 (iconos y sistema de diseño), SPEC 20 (`--bench perf`), SPEC 22 (resaltado y gramáticas), SPEC 32 (valores de `.env`), SPEC 33 (cambios en Remote), SPEC 38 (tests con carga), SPEC 40 (emojis en color de Markdown)
> **Fecha:** 2026-12-23
> **Versión:** v1.15.1
> **Objetivo:** Revisar todo `src/` para simplificarlo, quitar código muerto o duplicado y corregir errores, sin cambiar funciones, diseño ni experiencia de uso.

---

## Por qué existe esta spec

Tras 40 specs, `src/` tiene 392 archivos y unas 242.000 líneas. La SPEC 42 tocará casi todos los módulos para poder desactivarlos, y la 43 medirá su consumo. Conviene llegar a ambas con el código limpio y con tests donde hoy faltan.

**Reglas:**

- Mover código y cambiar su comportamiento van siempre en commits distintos.
- Antes de refactorizar algo sin tests, se añaden los que fijan lo que hace hoy.
- Lo que el usuario ve no cambia, salvo las dos excepciones de la sección B.

---

## Situación de partida

Medida en la v1.15.0. Los recuentos salen de un script que busca patrones de texto, así que son aproximados. El paso 1 los repite y los fija.

| Dato | Valor |
| --- | --- |
| `src/app.rs` | 12.036 líneas y 7 tests |
| `handle_window_event` (`src/app.rs`) | unas 2.800 líneas |
| `mouse_input` · `user_event` · `perform` · `pointer_moved` | unas 1.240 · 780 · 510 · 440 líneas |
| Funciones de 200 líneas o más en `src/` | 58 |
| Tests en `src/` | 1.864 |
| Marcas `dead_code` fuera de tests | unas 169, algunas condicionadas a un sistema o una feature |
| `unwrap()`, `expect()` y `unreachable!` fuera de tests | 5 |
| Dependencias de `Cargo.toml` sin ninguna referencia en el código | 0 |

Las marcas `dead_code` silencian el aviso del compilador. Mientras existan, `clippy` no puede decir qué sobra.

### Errores conocidos

| Error | Causa | Origen |
| --- | --- | --- |
| Un `.jsx` se abre sin resaltado | Ninguna gramática incluye la extensión, y `alias()` (`src/files/highlight.rs`) tampoco. | Anotado en el ROADMAP y leído |
| Remote envía al teléfono los valores de un `.env` en un diff | `diff` y `untracked` (`src/remote/repo.rs`) envían el texto de git sin pasar por `project::env`. | Leído |
| Los emojis de la interfaz salen como siluetas | `alpha_mask` (`src/renderer/fonts.rs`) se queda solo con el canal alfa, porque el atlas de glifos es `R8Unorm`. | Leído |
| Los iconos crecen más que el texto | `Painter::icon` (`src/ui/widgets.rs`) recibe el tamaño en píxeles físicos y llama a `Painter::text`, que lo multiplica otra vez por la escala. | Leído |
| `patch_reaches_the_watcher_as_settings_reloaded` falla a veces con carga | El test espera 100 ms fijos a que arranque el vigilante. Con carga, el cambio puede llegar antes de que esté escuchando. | Leído, por confirmar |
| Importar snippets puede vaciar `config.json` | `import_snippets_dialog` (`src/app.rs`) sustituye por un archivo casi vacío cualquier error al leerlo, no solo «no existe», y luego lo escribe encima. | Leído |

Cada causa marcada como leída se confirma con un test que falle antes del arreglo. Si no se confirma, se busca la real y se corrige esta tabla.

---

## Alcance

### Dentro

#### A. Revisión y registro

1. **Se lee entero cada archivo `.rs` de `src/`,** además de `build.rs` y `Cargo.toml`.
2. **Registro en `specs/41-hallazgos.md`.** Cada hallazgo lleva número, archivo, tipo (**simplificación**, **código muerto** o **error**), descripción, qué se hizo y commit.
3. **Tabla de cobertura** en ese mismo archivo: cada módulo con su fecha de revisión y su número de hallazgos, también si es cero.
4. **Qué se busca:**
   - código sin uso, ramas imposibles y parámetros que siempre valen lo mismo;
   - lógica repetida en dos o más sitios;
   - copias y reservas de memoria evitables en rutas frecuentes;
   - errores ignorados sin registro, pérdida de datos y carreras;
   - `unwrap()`, índices y cortes de texto que puedan fallar en ejecución;
   - disco, procesos, red o esperas en el hilo de UI.
5. **Un hallazgo que no se aplica** queda en el registro con su motivo.

#### B. Errores

6. **`.jsx`** usa la gramática de `.tsx`, que ya entiende JSX.
7. **`.env` en Remote:** el servidor oculta los valores antes de enviar el diff, tanto en cambios como en commits y archivos sin seguimiento.
   - Sigue a `project.hide_env_values`, como el diff del escritorio.
   - Mira el nombre nuevo y el anterior, por si el archivo se renombró.
   - Los valores se ocultan sobre el texto completo de cada lado, no línea a línea del diff, para no mostrar trozos de un valor de varias líneas.
   - Si no se puede obtener ese texto, se rechaza la petición. Nunca se envía sin ocultar.
   - El visor de archivos de Remote no cambia: sigue como lo describe `docs/remote.md`.
8. **Emojis de la interfaz en color** (excepción visual 1): pestañas, paneles, menús, avisos y editor de código. Usan `color_glyph` y la capa de imágenes de la SPEC 40.
   - El avance del texto no cambia, así que nada se mueve de sitio.
   - Si la fuente no tiene color, se dibuja como hoy.
   - La rejilla de la terminal queda fuera.
9. **Tamaño de los iconos** (excepción visual 2): se escalan una sola vez. A cualquier escala guardan con el texto la misma proporción que a escala 1.
   - A escala 1 no cambia ni un píxel.
   - Con la pantalla al 125 % o 150 %, o en Retina, se verán más pequeños que en la v1.15.0. Se explica en `CHANGELOG.md`.
   - Se revisan todas las llamadas a `Painter::icon` y a `UiFont::Icon`, por si alguna compensaba el fallo.
10. **Test del vigilante:** espera a que el vigilante esté escuchando, con una señal y sin tiempos fijos. Si el paso 3 demuestra que la app también pierde un cambio hecho durante el arranque, se corrige en `src/config/watcher.rs`.
11. **Importar snippets:** solo se parte de un archivo nuevo si `config.json` no existe. Con cualquier otro error se avisa y no se escribe nada. La escritura usa el mismo camino atómico que Settings.
12. **Errores nuevos:** los claros se corrigen con un test. Si el arreglo cambia algo visible o el formato de un archivo, **se para y se pregunta al usuario**.

#### C. División de `src/app.rs`

13. **`App` sigue siendo un solo struct.** Sus métodos se reparten en módulos de `src/app/`, como los que ya existen.
14. **Módulos nuevos.** Los nombres pueden ajustarse al implementar:

    | Módulo | Contenido |
    | --- | --- |
    | `frame_ui.rs` | Dibujo de un frame, hoy dentro de `handle_window_event` |
    | `window_ui.rs` | Resto de eventos de ventana, bordes y barra de título propia |
    | `pointer_ui.rs` | `pointer_moved`, `mouse_input`, `handle_wheel` y selección |
    | `keys_ui.rs` | `handle_key`, teclas del editor de entrada, avisos y búsqueda |
    | `actions.rs` | `perform` |
    | `user_events.rs` | `user_event` |
    | `settings_ui.rs` | Ventana Settings, `apply_settings` y `SettingsDiff` |
    | `bench_run.rs` | `BenchRun` y su cierre |

15. **Límites:**
    - `src/app.rs`: 3.000 líneas como máximo.
    - Ninguna función de más de 300 líneas en `src/app.rs` ni en `src/app/`.
    - Ningún módulo nuevo de más de 3.000 líneas.
16. **En el resto de `src/`** una función larga solo se parte si la revisión da un motivo, que se anota.
17. **El orden de los manejadores no cambia.** En ratón y teclado, el primero que acepta un evento gana, así que el orden es comportamiento. Los tests previos lo fijan.

#### D. Código muerto y dependencias

18. **Se quitan todas las marcas `allow(dead_code)`** y se borra lo que el compilador señale. Solo quedan las condicionadas a un sistema o una feature, y las que lleven escrito su motivo.
19. **Antes de borrar** se comprueba el uso en los tres sistemas, en los tests, en `--bench` y con `--no-default-features`.
20. **Dependencias:** se revisan una a una junto con sus features. Se quita lo que no haga falta y se anota en el registro. No se sube ninguna versión.
21. **Duplicados:** se unifican cuando las copias hacen lo mismo. Si difieren en algo, primero se decide si esa diferencia es un error.

#### E. Fallos en ejecución e hilo de UI

22. **Los 5 casos de `unwrap()`, `expect()` y `unreachable!`** se quitan o se justifican con un comentario: `src/files/snippets.rs`, `src/lint/cli.rs`, `src/lint/local.rs` (dos) y `src/ui/text.rs`.
23. **Accesos a disco en el hilo de UI.** Candidatos vistos:

    | Lugar | Acceso |
    | --- | --- |
    | `src/app/tabs_ui.rs` | `is_dir` al reabrir una pestaña |
    | `src/app/session_ui.rs` | `is_dir`, `is_file` y búsqueda de `.git` al restaurar la sesión |
    | `src/app/viewer_ui.rs` | `exists` al abrir un enlace relativo |
    | `src/ui/viewer/md_layout.rs` | búsqueda de `.git` al maquetar Markdown |

    La revisión completa la lista. Cada caso se mueve a un worker existente o se justifica en el registro, por ejemplo si solo ocurre una vez al arrancar.
24. **Sin hilos permanentes nuevos.**

#### F. Rendimiento

25. **Una mejora de velocidad entra** si no cambia el comportamiento y se mide antes y después. Las cifras van en el registro.
26. **Lo que pida investigar consumo o picos** se anota para la SPEC 43 y no se toca.

### Fuera de alcance

- Funciones, opciones y rediseños nuevos.
- Cambios de formato en `config.json`, temas, sesión, historial, estadísticas o cualquier otro archivo del usuario.
- Emojis en color en la rejilla de la terminal.
- Separar el estado de `App` en varios structs o dividir el proyecto en varios crates.
- Subir versiones de dependencias.
- Investigación de consumo (SPEC 43) y auditoría de seguridad (SPEC 45 de `docs/SPEC-PLAN.md`).
- `website/` y los scripts de `scripts/`.

---

## Modelo de datos

**No hay estructuras persistentes nuevas ni cambia ningún archivo del usuario.** Los tipos que hoy viven en `src/app.rs` se mueven sin cambiar sus campos, salvo los que la revisión demuestre sin uso.

El registro, `specs/41-hallazgos.md`, tiene esta forma:

```markdown
## Cobertura

| Módulo | Líneas | Revisado | Hallazgos |
| --- | --- | --- | --- |
| `src/app.rs` | 12.036 | 2026-12-27 | 14 |

## Hallazgos

| N.º | Archivo | Tipo | Descripción | Resultado | Commit |
| --- | --- | --- | --- | --- | --- |
| 1 | `src/files/highlight.rs` | Error | `.jsx` sin gramática | Corregido, con test | `abc1234` |
```

---

## Plan de implementación

> En cada paso: `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, y clippy y tests con `--no-default-features`. Un paso puede llevar varios commits, y cada uno compila y pasa los tests.

1. **Línea base.** Compilar y guardar el binario de la v1.15.0. Tomar con él las capturas de referencia, `--bench perf`, `--bench typing` y `--bench files`. Crear `specs/41-hallazgos.md` y fijar los recuentos de partida.
2. **Errores sin efecto visual:** `.jsx`, `.env` en Remote e importar snippets (puntos 6, 7 y 11). Primero el test que falla y después el arreglo.
3. **Test del vigilante** (punto 10): reproducirlo con carga, como en la SPEC 38, y corregirlo.
4. **Tests previos de `src/app.rs`:** fijar el orden de los manejadores de ratón, rueda y teclado, y las decisiones de `perform` y `user_event`. Lo que dependa de la ventana o la GPU se extrae antes como función pura.
5. **Dividir `src/app.rs`, solo moviendo código:** primero `bench_run.rs` y `settings_ui.rs`, luego `actions.rs` y `user_events.rs`, después `keys_ui.rs` y `pointer_ui.rs`, y al final `window_ui.rs` y `frame_ui.rs`. Un commit por módulo.
6. **Partir las funciones largas** de esos módulos y de `src/app/` hasta cumplir los límites. Comparar capturas y `--bench typing` al terminar.
7. **Revisar `src/app.rs` y `src/app/`:** hallazgos, marcas `dead_code` y accesos a disco.
8. **Revisar `src/ui/`,** empezando por `viewer/`. Incluye los iconos y los emojis (puntos 8 y 9), cada uno en su commit y con capturas propias.
9. **Revisar `src/files/`, `src/editor/`, `src/lsp/`, `src/lint/` y `src/markdown/`.**
10. **Revisar `src/config/`, `src/restore/`, `src/history/`, `src/session.rs` y `src/tabs.rs`.** Aquí se tocan datos del usuario, así que se añaden tests de lectura con archivos de la v1.15.0.
11. **Revisar `src/renderer/`, `src/blocks/`, `src/input/`, `src/shell/` y `src/suggest/`.** Medir `--bench typing` y `--bench perf` al terminar.
12. **Revisar `src/scm/`, `src/git.rs`, `src/project/`, `src/project_search/` y `src/media/`.**
13. **Revisar `src/api/`, `src/sql/`, `src/ssh/`, `src/remote/`, `src/browser/`, `src/ai/` y `src/utilities/`.**
14. **Revisar los demás archivos sueltos de `src/`, `build.rs` y `Cargo.toml`,** con las dependencias y sus features (punto 20).
15. **Segunda pasada de duplicados** entre módulos, con todo ya leído.
16. **Comprobación final:** capturas, mediciones, 20 ejecuciones de `cargo test` con carga y CI en los tres sistemas. **Parar y pedir la señal del usuario antes de cada push.**
17. **Cierre:** `CHANGELOG.md`, `README.md` si procede, `docs/ROADMAP.md` (sin los errores corregidos y con los emojis de la terminal anotados), `docs/SPEC-PLAN.md`, `docs/remote.md`, `docs/PERFORMANCE.md` y versión 1.15.1.

---

## Criterios de aceptación

### Revisión

- [x] La tabla de cobertura incluye todos los módulos de `src/`, `build.rs` y `Cargo.toml`, con su fecha.
- [x] Todo hallazgo tiene tipo y resultado, y los que no se aplican llevan su motivo.
- [x] Todo error corregido tiene un test que falla sin el arreglo, o el registro explica por qué no es posible.

### Errores

- [x] Un `.jsx` con etiquetas, cadenas y palabras clave se resalta igual que el mismo texto en `.tsx`. (test)
- [x] El diff de un `.env` que recibe el teléfono no contiene ningún valor: modificado, preparado, sin seguimiento, en un commit, renombrado y con un valor de varias líneas cortado por el diff. (test)
- [x] Con `project.hide_env_values: false`, ese diff llega completo. (test)
- [x] A escalas 1,25, 1,5 y 2, el tamaño de un icono dividido entre la escala difiere del de escala 1 en 0,5 píxeles lógicos como máximo. (test)
- [x] Con `ui_scale` de 1,5 y 2, ningún icono pisa el texto en la barra lateral, la cabecera del visor ni la barra de estado. (capturas)
- [x] Un emoji en una pestaña, un menú y el editor de código se ve en color, y el texto que lo rodea no se mueve. (capturas)
- [x] Si `config.json` existe pero no se puede leer, importar snippets avisa y el archivo no cambia. (test)
- [x] 20 ejecuciones seguidas de `cargo test` con la CPU ocupada, sin fallos de `patch_reaches_the_watcher_as_settings_reloaded` y sin que el test use una espera fija.

### Código

- [x] `src/app.rs` tiene como máximo 3.000 líneas, y ningún módulo nuevo las supera.
- [x] Ninguna función de `src/app.rs` ni de `src/app/` supera las 300 líneas.
- [x] No queda ningún `allow(dead_code)` sin condición de sistema o feature ni motivo escrito.
- [x] Todo `unwrap()`, `expect()` o `unreachable!` fuera de tests lleva un comentario que explica por qué no puede fallar.
- [x] Todo acceso a disco, proceso o espera que quede en el hilo de UI está justificado en el registro.
- [x] `Cargo.lock` no gana ningún crate y no hay hilos permanentes nuevos.
- [x] Hay al menos los mismos tests que en la v1.15.0. Los borrados constan en el registro con su motivo.

### Sin cambios para el usuario

- [x] Capturas de la v1.15.0 y la v1.15.1 en Windows a escala 1, en oscuro y claro, con el mismo perfil aislado, proyecto y tamaño de ventana. Son idénticas píxel a píxel, salvo emojis y contenido variable (hora, consumo o cursor). Toda otra diferencia se explica o se corrige. Pantallas:
  - terminal con bloques, paleta y selector de perfiles;
  - Files, visor de código, diff, vista previa de Markdown y Problems;
  - Changes, gráfico de commits y Project;
  - cliente de APIs, SQL, navegador y Remote;
  - Settings (todas sus páginas) y Stats.
- [x] Los archivos de configuración, sesión, historial y estadísticas de la v1.15.0 se leen en la v1.15.1 y se vuelven a guardar con el mismo formato. (test)

### Rendimiento y cierre

- [ ] `--bench perf`, `--bench typing` y `--bench files`: seis ejecuciones alternadas frente a la v1.15.0 en la misma máquina, por medianas. Ninguna medida empeora más de un 5 %.
- [ ] Si una supera ese 5 %, solo se acepta si los rangos se solapan y otras seis ejecuciones no confirman la subida. Se anotan las dos tandas.
- [x] El binario no crece.
- [x] fmt, clippy y tests pasan en CI en Windows, Ubuntu y macOS, con y sin las features por defecto.

---

## Decisiones

**Elegidas por el usuario:**

- **Sí:** los cinco errores ya anotados, aunque dos cambien lo que se ve. **No:** dejar los visuales en el ROADMAP.
- **Sí:** dividir `src/app.rs` por área y mantener un solo `App`. **No:** limitarse a limpiar, que lo deja enorme. **No:** repartir su estado en varios structs, con mucho más riesgo de regresiones.
- **Sí:** corregir los errores claros y preguntar si el arreglo cambia algo visible o un formato. **No:** corregir solo los graves.
- **Sí:** capturas automáticas comparadas píxel a píxel. **No:** un modo de captura en el binario, que añade código a una spec que busca quitarlo.
- **Sí:** emojis en color solo en la interfaz. **No:** en la rejilla de la terminal, la ruta más sensible a la latencia.
- **Sí:** iconos con el tamaño del diseño en todas las escalas, aunque se vean más pequeños al 125 %. **No:** recortarlos solo desde 1,5, que deja la doble escala.
- **Sí:** 3.000 líneas para `src/app.rs` y 300 por función en `src/app/`. **No:** el límite de funciones en todo `src/`, que obligaría a partir código de dibujo con pocos tests.
- **Sí:** 5 % de margen con comprobación del ruido. **No:** 5 % estricto: en la SPEC 40 falló por 0,1 ms con rangos solapados.

**Propuestas, se confirman al aprobar la spec:**

- **Sí:** registro en un archivo aparte. **No:** dentro de esta spec, que se haría ilegible.
- **Sí:** corregir los errores antes de dividir `src/app.rs`. Así los arreglos quedan en commits pequeños y fáciles de revisar.
- **Sí:** ocultar los valores de `.env` en el servidor. **No:** en el teléfono, donde el valor ya habría salido del PC.
- **Sí:** incluir el error de importar snippets, hallado al preparar esta spec, porque puede perder la configuración.
- **Sí:** medir también `--bench typing` y `--bench files`. `--bench perf` no mide la latencia de tecla (SPEC 38).
- **Sí:** exigir que el binario no crezca, ya que se quita código.

### Desviaciones

**Sin cumplir o sin comprobar**

- **Lectura parcial.** El alcance pedía leer cada módulo. Se leyó entero el 22 % de `src/`, por partes otro 29 % y el 49 % restante solo se barrió con búsquedas de patrones, clippy y entradas aleatorias. El detalle por módulo está en el registro.
- **Desplazamiento del visor, sin resolver.** `scroll_frame_p99_ms` subió un 6,9 % y un 10,9 % en las dos primeras tandas y bajó un 1,0 % en la tercera; los rangos se solapan en las tres. Con la regla de esta spec no se puede aceptar: la segunda tanda confirmó la subida. No se encontró la causa en el código. La segunda tanda, en parte, y la tercera entera se midieron con un juego abierto; el usuario pidió seguir y estimar sin su efecto. Queda en el ROADMAP repetirla con el equipo libre.
- **Linux y macOS** no se han probado a mano. CI pasa en los tres sistemas desde `7b0dbbb`, tras adaptar tres líneas a clippy 1.101 y corregir un test intermitente en macOS.
- `--bench perf` y `--bench typing` se midieron antes del último cambio del dibujo de emojis (`208a3c0`) y no se repitieron.

**Distinto de lo previsto**

- **Los emojis** no usan una capa de imagen cada uno: comparten una textura y los de un texto se dibujan juntos. Con un dibujo por emoji, una pantalla llena se desplazaba un 13 % más lento. Tras el cambio se midieron tres parejas, no seis.
- **Botones de cabecera:** en una ventana muy estrecha se ocultan los que no caben. No estaba en la lista de cambios visibles.
- Importar un `curl` nombra por separado cada opción que ignora.
- `usvg` se compila para ocupar menos, para que el binario no crezca.
- Tres módulos de `src/app/` que ya existían siguen por encima de 3.000 líneas: `viewer_ui.rs` (5.191), `api_ui.rs` (3.237) y `scm_ui.rs` (3.116). El límite era para `src/app.rs` y los módulos nuevos.
- **Capturas a escala 1:** repetidas con el código final y un juego abierto, que descolocó parte de las pulsaciones. Se compararon varias tomas de cada pantalla. Settings, menús, Remote y Stats en oscuro son idénticos; en las demás solo cambian la hora, la duración o el texto tecleado en la terminal. SQL y el navegador coinciden en claro; en oscuro no salió la misma pantalla en las dos versiones y vale la comparación anterior al arreglo de los emojis.
- Algunos arreglos no tienen test; el registro dice por qué en cada uno.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Al partir `mouse_input` o `handle_key` cambia qué manejador responde primero. | Tests del orden antes de tocar nada, y commits que solo mueven código. |
| Se borra código que solo se usa en Linux o macOS. | Se busca su uso en todos los `cfg` y CI compila los tres sistemas. |
| CI pasa, pero algo falla a mano en Linux o macOS. | No hay máquinas de prueba. Los cambios en código propio de esos sistemas se reducen al mínimo y se añaden a `docs/manual-tests.md`. |
| Dos copias parecidas de una función difieren a propósito. | Se comparan con tests antes de unificarlas. En caso de duda se dejan y se anota. |
| Los iconos corregidos parecen un cambio de diseño. | Se explica en `CHANGELOG.md` con una captura de antes y después. |
| Los emojis en color gastan memoria de GPU o frenan el dibujo. | Usan la capa de imágenes, que ya tiene un límite. Se mide con una pantalla llena de emojis; si empeora más de un 5 %, se para y se pregunta. |
| Partir funciones de dibujo impide optimizaciones del compilador. | `--bench typing` después de los pasos 6 y 11. |
| La revisión crece sin fin. | Cada módulo se lee una vez, más la pasada de duplicados. Lo que surja después va al ROADMAP. |

---

## Qué **no** entra en esta spec

- Funciones, opciones y cambios de diseño nuevos.
- Extensiones activables (SPEC 42).
- Causas de los picos de CPU y GPU, memoria en reposo y redibujado completo (SPEC 43).
- Emojis en color en la terminal.
- Actualización de dependencias.

Cada una, si llega, va en su propia spec.
