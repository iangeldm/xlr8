# Roadmap

Specs pendientes de xlr8 después de v1.16.1. El prompt de cada una para `/spec` está en [`SPEC-PLAN.md`](SPEC-PLAN.md). Lo ya publicado está en [`CHANGELOG.md`](../CHANGELOG.md) y en [`specs/`](../specs/); las ideas descartadas de este archivo siguen en el historial de git.

Estados: `Pendiente` → `Borrador` → `Aprobado` → `Implementado`.

| Spec | Tema | Versión | Tipo | Estado |
| ---- | ---- | ------- | ---- | ------ |
| 38 | [Fixes pendientes](#38--fixes-pendientes) | v1.13.1 | Patch | Implementado |
| 39 | [Mejoras de interfaz y de funciones](#39--mejoras-de-interfaz-y-de-funciones) | v1.14.0 | Minor | Implementado |
| 40 | [Editor inteligente y edición en los diffs](#40--editor-inteligente-y-edición-en-los-diffs) | v1.15.0 | Minor | Implementado |
| 41 | [Revisión de código](#41--revisión-de-código) | v1.15.1 | Patch | Implementado |
| 42 | [Extensiones](#42--extensiones) | v1.16.0 | Minor | Implementado |
| 43 | [Optimización de consumo](#43--optimización-de-consumo) | v1.16.1 | Patch | Implementado |
| 44 | [Rediseño web y benchmarks](../specs/44-rediseno-web-y-benchmarks.md) | Web v0.6.0 | Minor | Implementado |
| 45 | [Auditoría de seguridad](#45--auditoría-de-seguridad) | v1.16.2 | Patch | Pendiente |

Criterio de versión: patch si solo corrige o mejora por dentro, minor si añade funciones compatibles, major si rompe la compatibilidad. Si una spec acaba añadiendo una función o una opción de configuración, pasa a minor y se corren las siguientes.

Con la 45 se da por terminado el proyecto. Después, solo correcciones, actualización de dependencias y lo que se decida añadir.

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

Hecho en la [SPEC 41](../specs/41-revision-de-codigo.md); cada hallazgo está en su [registro](../specs/41-hallazgos.md). Quedan las pruebas a mano en Linux y macOS, en [`manual-tests.md`](manual-tests.md).

### Errores conocidos, sin corregir

| Error | Motivo |
| ----- | ------ |
| Los emojis de la terminal salen de un solo color | Es la ruta más sensible a la latencia. |
| Guardar los ajustes sustituye un `config.json` que es un enlace simbólico | Cambia dónde queda la configuración. |
| Un archivo UTF-8 con algún byte dañado muestra `�` y lo pierde al guardar | Leerlo en otra codificación estropearía el resto de sus acentos. |
| Buscar en los archivos no encuentra una palabra con acento en uno Windows-1252 | La búsqueda va sobre los bytes, en UTF-8. |
| Los finales de línea mezclados se igualan al guardar | Cambia lo que se guarda. |
| En Linux, Source Control no prepara una ruta que no es UTF-8 | Pide llevar bytes por todo el módulo. |
| Git Output guarda hasta 64 MB y puede enseñar valores de un `.env` | Es local y es lo que imprimió git. |
| SQL parte mal `$` dentro de un identificador y los cuerpos `BEGIN ATOMIC` | Pide un analizador completo. |
| La vista previa en vivo no comprueba la cabecera `Host` | Solo escucha en `localhost`. Para la auditoría de seguridad. |
| En Linux y macOS, un pegado de hasta 64 KB aún puede bloquear si el búfer está lleno | Poco probable. |
| Al 200 % y con la ventana muy estrecha, la hora de un bloque pisa su carpeta | Cambia lo que se ve. |
| El desplazamiento del visor puede ser un 6 % más lento que en la v1.15.0 | Subió en dos de tres tandas (0,14 y 0,27 ms), sin causa encontrada. Hay que repetir `--bench files` con el equipo libre ([`PERFORMANCE.md`](PERFORMANCE.md)). |
| `--bench typing` deja carpetas en la carpeta temporal | Solo afecta a quien mide. |

Funciones que nunca se conectaron y cuyo código se quitó: el tope de tamaño de archivo para los servidores de lenguaje, la detección de rutas externas de solo lectura y los caracteres que abren el autocompletado según el servidor.

## 42 · Extensiones

Hecho en la [SPEC 42](../specs/42-extensiones.md). Quedan las pruebas a mano en Linux y macOS, en [`manual-tests.md`](manual-tests.md).

En reposo, desactivar extensiones no baja la memoria ni el arranque, porque casi todo se cargaba ya al usarlo: bajar los 250 MB y el segundo y medio de arranque es de la 43 ([`PERFORMANCE.md`](PERFORMANCE.md)).

| Pendiente | Motivo |
| --------- | ------ |
| Un salto de unos 2 MB, una sola vez, al repetir el uso de una extensión | No se acumula y no se encontró la causa. |
| SQL Client deja entre 10,7 y 11,5 MB si es lo primero que se usa | Parece el resaltado de código, que se comparte con los archivos; sin demostrar. |
| Los tests que abren la app no corren en macOS ni en Linux sin pantalla | CI no tiene pantalla en esos sistemas. |

## 43 · Optimización de consumo

Publicada en la v1.16.1 ([SPEC 43](../specs/43-optimizacion-de-consumo-y-source-control.md)); cifras en [`PERFORMANCE.md`](PERFORMANCE.md).

| Pendiente | Motivo |
| --------- | ------ |
| Pruebas a mano en Linux y macOS | Sin máquina de prueba; están en [`manual-tests.md`](manual-tests.md). |
| Entre 9 y 11 MB tras cerrar SQL, y 8 MB tras cerrar SSH | Están sobre todo en el driver de vídeo y en páginas del ejecutable. |

## 45 · Auditoría de seguridad

Auditoría de todo el proyecto con la skill [`security-audit`](https://github.com/cloudflare/security-audit-skill) de Cloudflare y corrección de lo que encuentre. Prioridad: Remote, porque quien entre puede ejecutar comandos en el PC. Va al final para cubrir todo lo anterior.
