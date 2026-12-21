# Specs por crear

Prompts listos para pegar en `/spec`, en el orden recomendado. `/spec` asigna el número según lo que haya en `specs/` y deja la spec en `Borrador`; los números y versiones de abajo asumen que se crean en este orden. Si se cambia el orden, se intercambian.

| Orden | Spec | Versión | Esfuerzo | Estado |
| ----- | ---- | ------- | -------- | ------ |
| 28 | [Cliente de APIs](#28--cliente-de-apis) | v1.6.0 | Alto | Hecha |
| 29 | [Remote: terminal desde el teléfono](#29--remote-terminal-desde-el-teléfono) | v1.7.0 | Alto | Hecha |
| 30 | [Remote II](../specs/30-remote-ii-comandos-bloques-y-escritorio.md) | v1.9.0 | Medio | Hecha |
| 31 | [Actualizador y correcciones](../specs/31-actualizador-y-correcciones-de-interfaz.md) | v1.7.1 | Medio | Hecha |
| 32 | [Panel de proyecto](../specs/32-panel-de-proyecto-y-buscador-rapido.md) | v1.8.0 | Medio | Hecha |
| 33 | [Remote III](../specs/33-remote-iii-archivos-cambios-proyecto-y-web.md) | v1.9.0 | Alto | Hecha |
| 34 | [Correcciones y mejoras de interfaz](../specs/34-correcciones-y-mejoras-de-interfaz.md) | v1.10.0 | Medio | Hecha |
| 35 | [Búsqueda, mosaico y utilidades](../specs/35-busqueda-splits-y-utilidades.md) | v1.11.0 | Medio | Hecha |
| 36 | [Perfiles SSH](#36--perfiles-ssh) | v1.12.0 | Medio-alto | Hecho |
| 37 | [Cliente SQL](#37--cliente-sql-opcional) (opcional) | v1.13.0 | Alto | Pendiente |

Todas las specs priorizan rendimiento, bajo consumo y optimización sin perder lo ya construido; cada prompt lo incluye como requisito.

La 28 va antes que la 32 porque la 32 reutiliza las `{{variables}}`. La 29 es independiente y puede adelantarse.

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

Implementada en la [SPEC 29](../specs/29-remote-terminal-desde-el-telefono.md). La segunda parte está en la [SPEC 30](../specs/30-remote-ii-comandos-bloques-y-escritorio.md).

## 32 · Panel de proyecto

Implementada en la [SPEC 32](../specs/32-panel-de-proyecto-y-buscador-rapido.md), junto con un buscador rápido (`Ctrl+P`).

## 34 · Correcciones y mejoras de interfaz

Implementada en la [SPEC 34](../specs/34-correcciones-y-mejoras-de-interfaz.md).

## 35 · Búsqueda, mosaico y utilidades

Hecha en v1.11.0: [SPEC 35](../specs/35-busqueda-splits-y-utilidades.md).

## 36 · Perfiles SSH

Hecha en v1.12.0: [SPEC 36](../specs/36-perfiles-ssh-e-integracion-remota.md), [guía](ssh.md).

```text
/spec Perfiles SSH: guardar hosts y conectarse desde xlr8 como un perfil más.

Hosts con nombre, usuario, puerto, clave y carpeta inicial; importar ~/.ssh/config; abrir desde el menú de perfiles y la paleta; usar el ssh del sistema (sin cliente propio). Integración de shell en el host remoto (bloques, cwd, estado) sin modificar sus dotfiles, y gestión de reenvío de puertos. Contraseñas y passphrases nunca en JSON: ssh-agent o keyring del sistema.

Fuera de alcance: SFTP, explorador de archivos remoto y editor remoto.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```

## 37 · Cliente SQL (opcional)

Antes de crearla, medir cuánto suma al binario (33,6 MB) y a la memoria en reposo (~250 MB).

```text
/spec Cliente SQL mínimo para SQLite y PostgreSQL: conexiones guardadas (contraseña en el keyring), árbol de tablas y columnas, editor SQL con resaltado, resultados en tabla virtualizada con exportación a CSV y JSON, historial de consultas, y modo solo lectura por defecto en conexiones marcadas como producción. Sin coste de arranque ni memoria si no se usa; feature de Cargo desactivable.

Fuera de alcance: otros motores, diseñador de esquemas, migraciones y edición de celdas.

Requisito prioritario: rendimiento, bajo consumo y optimización antes que funciones; ante una duda de diseño se elige la opción más ligera y se anota en la spec. Sin coste de arranque, memoria, CPU ni GPU mientras no se use (carga perezosa y memoria liberada al cerrar), nada bloqueante en el hilo de UI y sin redibujados en reposo. Evitar dependencias nuevas y justificar cada una por su peso en el binario. No se pierde ni se degrada nada de lo ya construido. Los criterios de aceptación incluyen mediciones antes y después (--bench perf, memoria en reposo, arranque y tamaño del binario) con límites concretos.
```
