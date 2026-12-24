# Roadmap

Specs pendientes de xlr8 después de v1.15.0. El prompt de cada una para `/spec` está en [`SPEC-PLAN.md`](SPEC-PLAN.md). Lo ya publicado está en [`CHANGELOG.md`](../CHANGELOG.md) y en [`specs/`](../specs/); las ideas descartadas de este archivo siguen en el historial de git.

Estados: `Pendiente` → `Borrador` → `Aprobado` → `Implementado`.

| Spec | Tema | Versión | Tipo | Estado |
| ---- | ---- | ------- | ---- | ------ |
| 38 | [Fixes pendientes](#38--fixes-pendientes) | v1.13.1 | Patch | Implementado |
| 39 | [Mejoras de interfaz y de funciones](#39--mejoras-de-interfaz-y-de-funciones) | v1.14.0 | Minor | Implementado |
| 40 | [Editor inteligente y edición en los diffs](#40--editor-inteligente-y-edición-en-los-diffs) | v1.15.0 | Minor | Implementado |
| 41 | [Revisión de código](#41--revisión-de-código) | v1.15.1 | Patch | Pendiente |
| 42 | [Extensiones](#42--extensiones) | v1.16.0 | Minor | Pendiente |
| 43 | [Optimización de consumo](#43--optimización-de-consumo) | v1.16.1 | Patch | Pendiente |
| 44 | [Auditoría de seguridad](#44--auditoría-de-seguridad) | v1.16.2 | Patch | Pendiente |

Criterio de versión: patch si solo corrige o mejora por dentro, minor si añade funciones compatibles, major si rompe la compatibilidad. Si una spec acaba añadiendo una función o una opción de configuración, pasa a minor y se corren las siguientes.

Con la 44 se da por terminado el proyecto. Después, solo correcciones, actualización de dependencias y lo que se decida añadir.

## 38 · Fixes pendientes

Hecho en la [SPEC 38](../specs/38-fixes-pendientes.md). Solo quedan las pruebas a mano.

### Pendiente de prueba en Linux y macOS

Pasos en [`manual-tests.md`](manual-tests.md).

| Prueba | Sistemas |
| ------ | -------- |
| Ventanas propias y zona de soltar | Linux (X11 y Wayland), macOS |
| Navegador integrado; aviso y navegador del sistema en Wayland | Linux (X11 y Wayland), macOS |
| Cierre seguro con `Cmd+Q` con un proceso en marcha | macOS |
| `Cmd+Q` con un archivo sin guardar | macOS |
| `Cmd+Q` mantenido cuenta como una pulsación; la segunda cierra | macOS |
| Salir desde el Dock | macOS |
| Cerrar sesión con xlr8 abierto | macOS |
| Bloque de `(exit 7)` en el bash del sistema | macOS |

## 39 · Mejoras de interfaz y de funciones

Hecho en la [SPEC 39](../specs/39-mejoras-de-interfaz-y-de-funciones.md). Solo quedan las pruebas a mano en Linux y macOS de **Close page**, del menú de la carpeta y de las ventanas independientes ([`manual-tests.md`](manual-tests.md)).

## 40 · Editor inteligente y edición en los diffs

Hecho en la [SPEC 40](../specs/40-editor-inteligente-y-edicion-en-los-diffs.md). Quedan las pruebas a mano en Linux y macOS, en [`manual-tests.md`](manual-tests.md).

## 41 · Revisión de código

Inspección de todo el código para simplificar, quitar lo que no se usa y corregir errores, sin cambiar funciones, diseño ni experiencia de uso. Si algo hace la interfaz más rápida, mejor.

Error visto al hacer la 40: los archivos `.jsx` se abren sin resaltado, porque ninguna gramática incluye esa extensión.

Otros tres, sin corregir por quedar fuera de su alcance:

- Los diffs que Remote envía al teléfono (`src/remote/repo.rs`) muestran los valores de un `.env`.
- Los emojis de la interfaz fuera de la vista previa de Markdown salen como siluetas de un color.
- Con `ui_scale` de 1.5 o más, los iconos crecen más que el texto y llegan a pisarlo (barra lateral, cabecera del visor y barra de estado). Ya pasaba en la v1.14.0.

## 42 · Extensiones

Una vista con icono en la barra superior para activar y desactivar las funciones opcionales, al estilo de VS Code. Todo viene incluido en el programa, sin descargas. Lo desactivado no aparece en la interfaz y no carga código propio, hilos ni memoria, así que desactivar mejora el rendimiento.

Una instalación nueva trae activos la terminal, Files, Changes con control de versiones y Project; el resto se activa desde la vista. Quien actualice conserva activo lo que ya usaba.

El tamaño del binario no baja con esto: las funciones desactivadas siguen dentro.

## 43 · Optimización de consumo

Encontrar la causa de los picos al hacer clic y usar algunas funciones (GPU al 20 % y CPU al 10 %) y bajar el consumo sin que se note en funciones, diseño ni uso. Va después de la 42 para medir con las extensiones activadas y desactivadas.

| Pendiente de specs anteriores | Notas |
| ----------------------------- | ----- |
| Memoria en reposo | 245 MB de RSS en v1.13.0. |
| Redibujado completo de la UI | Cada frame redibuja todas las superficies, también al teclear. |
| Memoria tras cerrar SQL y SSH, y binario | Límites sin cumplir en las SPEC 36 y 37 (`docs/PERFORMANCE.md`). |
| Mediciones pendientes | `--bench files`, `context_menu_open` y la VRAM de imágenes en `--bench perf`, y repetir `idle_cpu_pct` y la exportación de SQL con la máquina libre. |

## 44 · Auditoría de seguridad

Auditoría de todo el proyecto con la skill [`security-audit`](https://github.com/cloudflare/security-audit-skill) de Cloudflare y corrección de lo que encuentre. Prioridad: Remote, porque quien entre puede ejecutar comandos en el PC. Va al final para cubrir todo lo anterior.
