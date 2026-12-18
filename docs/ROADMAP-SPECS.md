# Specs por crear

Prompts listos para pegar en `/spec`, en el orden recomendado. `/spec` asigna el número según lo que haya en `specs/` y deja la spec en `Borrador`; los números y versiones de abajo asumen que se crean en este orden. Si se cambia el orden, se intercambian.

| Orden | Spec | Versión | Esfuerzo | Estado |
| ----- | ---- | ------- | -------- | ------ |
| 28 | [Cliente de APIs](#28--cliente-de-apis) | v1.6.0 | Alto | Hecha |
| 29 | [Remote: terminal desde el teléfono](#29--remote-terminal-desde-el-teléfono) | v1.7.0 | Alto | Hecha |
| 30 | [Panel de proyecto](#30--panel-de-proyecto) | v1.8.0 | Medio | Pendiente |
| 31 | [Búsqueda, mosaico y utilidades](#31--búsqueda-mosaico-y-utilidades) | v1.9.0 | Medio | Pendiente |
| 32 | [Perfiles SSH](#32--perfiles-ssh) | v1.10.0 | Medio-alto | Pendiente |
| 33 | [Cliente SQL](#33--cliente-sql-opcional) (opcional) | v1.11.0 | Alto | Pendiente |

Todas las specs priorizan rendimiento, bajo consumo y optimización sin perder lo ya construido; cada prompt lo incluye como requisito.

La 28 va antes que la 30 porque la 30 reutiliza las `{{variables}}`. La 29 es independiente y puede adelantarse.

---

## 28 · Cliente de APIs

```text
/spec Cliente de APIs integrado, estilo Postman, para guardar y probar endpoints sin salir de xlr8.

Estructura: Proyectos → Carpetas (anidables) → Endpoints, más Entornos (local, staging, producción) por proyecto. Todo se guarda en JSON.

Funciona con cualquier URL, local o externa (APIs públicas, staging, producción): HTTPS con verificación de certificados, redirecciones configurables, proxy del sistema y opción por endpoint para aceptar certificados autofirmados con aviso visible.

Cada endpoint: método, URL, query params, path params, headers, body (JSON, form-data, urlencoded, texto, binario) y auth (Bearer, Basic, API key), heredable de proyecto o carpeta. El body JSON usa el editor de código existente, con validación y formato.

Variables: {{nombre}} en URL, params, headers, auth y body, resueltas por entorno activo, con autocompletado y aviso si falta alguna. Capturar un valor de una respuesta JSON a una variable (por ejemplo, login → {{token}}).

Respuesta: status, tiempo, tamaño, headers, body formateado con resaltado, plegado y búsqueda; historial de respuestas y diff entre dos con el visor de diff existente.

Importar y exportar: copiar como cURL, pegar un cURL para crear un endpoint, importar colecciones de Postman y OpenAPI. Los endpoints en localhost pueden usar el puerto detectado en las terminales.

Decisiones propuestas: los secretos van en el keyring del sistema, nunca en el JSON, para que exportar o commitear un proyecto no filtre tokens; almacenamiento en el directorio de datos por defecto, con opción de .xlr8/api/ dentro del repo para compartir con el equipo; las peticiones usan ureq en un hilo propio, sin bloquear la UI, con tiempo límite, cancelación y tope de tamaño de respuesta; sin coste de arranque ni memoria si no se abre.

Fuera de alcance: WebSocket, SSE, GraphQL, scripts pre/post, tests automatizados y sincronización en la nube.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 29 · Remote: terminal desde el teléfono

> **Riesgo:** quien consiga acceso a esta función puede ejecutar cualquier comando en el PC. La spec debe tratar la seguridad como requisito, no como mejora posterior.

Implementada en la [SPEC 29](../specs/29-remote-terminal-desde-el-telefono.md). Prompt de la segunda parte:

```text
/spec Remote II: completar la web app de Remote (SPEC 29) con una pestaña Comandos (historial y comandos guardados a un toque), los bloques de comandos con estado, duración y salida, gestos para cambiar de sesión y un diseño para PC con barra lateral. Sin cambiar el modelo de seguridad ni el coste con Remote apagado.
```

## 30 · Panel de proyecto

Junta comandos guardados, tareas, puertos y `.env`: todos dependen de la carpeta de la terminal enfocada.

```text
/spec Panel de proyecto en el panel de herramientas, según la carpeta de la terminal enfocada, con cuatro secciones.

1. Comandos guardados: globales y por proyecto, con nombre, descripción y {{variables}} que se piden al ejecutar (mismo motor que el cliente de APIs); accesibles desde la paleta.
2. Tareas: scripts de package.json, targets de cargo, make y just; ejecutar, parar y reiniciar con un clic en una terminal nueva o existente.
3. Puertos y procesos: puertos en escucha, qué proceso y sesión los usa, abrir en el navegador integrado y matar el proceso con confirmación.
4. Entorno: ver los archivos .env con valores ocultos por defecto, comparar con .env.example, avisar de claves que faltan y usar sus valores como variables en comandos y endpoints.

Todo el escaneo va fuera del hilo de UI, y en Windows, Linux y macOS.

Fuera de alcance: Docker, variables del sistema operativo y ejecución programada de tareas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 31 · Búsqueda, mosaico y utilidades

```text
/spec Productividad del espacio de trabajo: búsqueda en todo el proyecto, mosaico manual y utilidades para desarrollo.

1. Búsqueda de texto en todo el proyecto (respeta .gitignore, con regex, mayúsculas, palabra completa, filtros de inclusión y exclusión), resultados en streaming que abren el archivo en la línea, y reemplazo con vista previa.
2. Splits manuales horizontales y verticales dentro del mosaico, guardando tamaños en session.json.
3. Arrastrar archivos del árbol a la terminal para pegar la ruta escapada según el shell.
4. Utilidades desde la paleta, sobre texto seleccionado o pegado: decodificar JWT, base64, URL encode, timestamp, UUID, hash, formatear JSON y probar regex. Todo local.

Fuera de alcance: índice persistente del proyecto y refactorizaciones semánticas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 32 · Perfiles SSH

```text
/spec Perfiles SSH: guardar hosts y conectarse desde xlr8 como un perfil más.

Hosts con nombre, usuario, puerto, clave y carpeta inicial; importar ~/.ssh/config; abrir desde el menú de perfiles y la paleta; usar el ssh del sistema (sin cliente propio). Integración de shell en el host remoto (bloques, cwd, estado) sin modificar sus dotfiles, y gestión de reenvío de puertos. Contraseñas y passphrases nunca en JSON: ssh-agent o keyring del sistema.

Fuera de alcance: SFTP, explorador de archivos remoto y editor remoto.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 33 · Cliente SQL (opcional)

Antes de crearla, medir cuánto suma al binario (33,6 MB) y a la memoria en reposo (~250 MB).

```text
/spec Cliente SQL mínimo para SQLite y PostgreSQL: conexiones guardadas (contraseña en el keyring), árbol de tablas y columnas, editor SQL con resaltado, resultados en tabla virtualizada con exportación a CSV y JSON, historial de consultas, y modo solo lectura por defecto en conexiones marcadas como producción. Sin coste de arranque ni memoria si no se usa; feature de Cargo desactivable.

Fuera de alcance: otros motores, diseñador de esquemas, migraciones y edición de celdas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```
