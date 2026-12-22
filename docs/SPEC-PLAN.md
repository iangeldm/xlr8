# Specs por crear

Prompts listos para pegar en `/spec`, en orden. `/spec` asigna el número según lo que haya en `specs/`; los números y versiones de abajo asumen este orden. El detalle de cada punto está en [`ROADMAP.md`](ROADMAP.md).

| Spec | Tema | Versión | Estado |
| ---- | ---- | ------- | ------ |
| 38 | [Fixes pendientes](#38--fixes-pendientes) | v1.13.1 | Implementado |
| 39 | [Mejoras de interfaz y de funciones](#39--mejoras-de-interfaz-y-de-funciones) | v1.14.0 | Pendiente |
| 40 | [Edición en los diffs](#40--edición-en-los-diffs) | v1.15.0 | Pendiente |
| 41 | [Revisión de código](#41--revisión-de-código) | v1.15.1 | Pendiente |
| 42 | [Extensiones](#42--extensiones) | v1.16.0 | Pendiente |
| 43 | [Optimización de consumo](#43--optimización-de-consumo) | v1.16.1 | Pendiente |
| 44 | [Auditoría de seguridad](#44--auditoría-de-seguridad) | v1.16.2 | Pendiente |

## 38 · Fixes pendientes

```text
/spec Fixes pendientes (v1.13.1): resolver todos los de la sección 38 de docs/ROADMAP.md.

Cada fix parte de la causa, no del síntoma: los tests intermitentes se arreglan esperando a la condición real, sin subir tiempos a ciegas ni desactivarlos. Separar lo que se puede verificar en Windows y en CI de lo que necesita probarse a mano en Linux o macOS, y no dar esto último por hecho sin la prueba.

Fuera de alcance: funciones nuevas y cambios de diseño.
```

## 39 · Mejoras de interfaz y de funciones

```text
/spec Mejoras de interfaz y de funciones (v1.14.0): todos los puntos de la sección 39 de docs/ROADMAP.md, en una sola spec.

- OpenRouter: la lista de modelos ofrece variantes :batch, que fallan con un error 404 porque no funcionan con chat/completions. No ofrecer modelos incompatibles, tampoco desde la caché ya guardada, y avisar con un mensaje claro si el modelo configurado es uno de ellos.
- SQL: iconos del tamaño del resto de paneles.
- Terminal: al subir con el scroll, la vista se queda donde la deja el usuario, también con output llegando. Reproducir y encontrar la causa antes de corregir, y cubrirlo con un test.
- Files: mejorar el cambio entre Tree y Search. Los atajos no cambian: Ctrl+Alt+F sigue abriendo la búsqueda en el proyecto.
- Stats: rediseño con identidad propia, más atractivo y menos genérico, con toda la IA (hoy AI usage, Models y Tasks) en una sola sección bien organizada y sin perder datos.
- Barra de estado: al hacer clic en el directorio actual, abajo, no abre. Reproducir, corregir y permitir elegir gestor de archivos o editor.
- Abrir en editor: detectar Antigravity IDE, que se instala en Programs\Antigravity IDE\bin\antigravity-ide.cmd y src/files/editors.rs busca en otra ruta.
- Diseño de los editores: el icono de cada uno es su logo oficial, bien adaptado: mismo tamaño y peso visual que los demás iconos, nítido a cualquier escala y legible en temas claros y oscuros. Icono genérico solo si no hay logo.
- Menú contextual de Files: evitar las dos franjas rojas seguidas de «Move to Trash» y «Delete Permanently», conservando las dos acciones y la confirmación del borrado permanente.

Requisito: sin perder funciones ni empeorar --bench perf.
```

## 40 · Edición en los diffs

```text
/spec Edición en los diffs (v1.15.0): poder modificar el archivo directamente en la ventana de diff, como en VS Code.

El lado nuevo se edita con el mismo editor de Files, sin duplicarlo: lint y diagnósticos, ayuda de tipos, autocompletado, ayuda en los imports, snippets, ir a la definición, deshacer y guardado atómico. En vista lado a lado y en línea. El lado antiguo es de solo lectura.

El diff se recalcula mientras se escribe, fuera del hilo de UI, sin mover el cursor ni el scroll. Si el archivo también está abierto en Files, los dos comparten contenido, cambios sin guardar e historial de deshacer.

Definir qué diffs se editan: los que comparan con el archivo del disco sí; los de staged, commits y stash son de solo lectura, con un botón para abrir el archivo. Stage y Discard por hunk siguen funcionando: decidir qué hacen con cambios sin guardar. Cubrir archivos borrados, en conflicto, binarios, demasiado grandes o modificados fuera de xlr8.

Los valores de un .env siguen el mismo criterio que en el editor.

Fuera de alcance: editor de conflictos de 3 vías y stage por línea.

Aceptación: latencia de tecla en el diff dentro del límite del editor, sin coste mientras no se edita y sin empeorar --bench files ni --bench perf.
```

## 41 · Revisión de código

```text
/spec Revisión de código completa (v1.15.1): inspeccionar todo src/ para simplificar, quitar código muerto o duplicado y corregir errores, sin cambiar funciones, diseño ni experiencia de uso.

Trabajar por módulos, en pasos pequeños que compilen y pasen los tests, empezando por los archivos más grandes (src/app.rs tiene casi 12.000 líneas). Registrar cada hallazgo como simplificación, código muerto o error. Antes de refactorizar algo sin tests, añadir los que fijen su comportamiento actual. Revisar también dependencias y features de Cargo sin uso, unwrap() que puedan fallar en ejecución y trabajo bloqueante en el hilo de UI.

Las mejoras de velocidad entran si son seguras y se miden; la investigación de consumo es de la SPEC 43.

Fuera de alcance: funciones nuevas, rediseños y cambios de formato en los archivos del usuario.

Aceptación: fmt, clippy y tests en los tres sistemas, comparación visual de las pantallas principales y --bench perf sin empeorar.
```

## 42 · Extensiones

```text
/spec Extensiones (v1.16.0): una vista para activar y desactivar las funciones opcionales de xlr8, de modo que desactivarlas mejore el rendimiento.

Todas las funciones vienen incluidas en el programa: sin descargas, tienda ni código de terceros.

Vista: icono en la barra superior y modal como Configuración, Remote o Stats, al estilo de las extensiones de VS Code. Buscar, ver qué hace cada una, su estado y lo que consume, y activarla o desactivarla sin reiniciar cuando sea posible.

Siempre activas: terminal, Files, Changes con control de versiones y Project. Opcionales: cliente de APIs, SQL, navegador, Remote y las que proponga la spec (servidores de lenguaje, linters, utilidades, SSH, IA…). Proponer la lista completa, con lo que ahorra cada una y las dependencias entre ellas.

Al activar una, aparece automáticamente donde le toca. Desactivada, no aparece en el sidebar, los menús, la paleta, los atajos ni Configuración, y no tiene hilos, procesos, temporizadores, memoria ni recursos de GPU. Desactivar con trabajo abierto (consultas, conexiones, cambios sin guardar) avisa antes y lo cierra bien. Los datos y la configuración se conservan.

Una instalación nueva trae activo solo lo básico. Quien actualice conserva activo lo que usaba.

Fuera de alcance: descargar extensiones, extensiones de terceros y reducir el tamaño del binario.

Aceptación: por cada extensión, memoria, hilos, CPU y arranque medidos activada y desactivada, sin consumo propio cuando está desactivada, y activar y desactivar varias veces sin que crezca la memoria.
```

## 43 · Optimización de consumo

```text
/spec Optimización de consumo (v1.16.1): bajar el uso de GPU, CPU y memoria sin perder funciones, diseño ni experiencia de uso.

Problema: al hacer clic en algunas cosas o usar ciertas funciones, la GPU llega al 20 % y el procesador al 10 %. Primero medir e identificar qué acciones lo provocan y por qué (redibujados completos, animaciones, reconstrucción de texto, subidas a la GPU, hilos que despiertan sin motivo); después corregir por orden de impacto. Ninguna optimización sin medición antes y después.

Incluir lo pendiente de la sección 43 de docs/ROADMAP.md: memoria en reposo, redibujado parcial de la UI, memoria que no se devuelve al cerrar paneles, tamaño del binario y mediciones sin hacer.

Medir con las extensiones de la SPEC 42 activadas y desactivadas. Añadir a --bench un escenario que reproduzca los picos por interacción, para que no vuelvan. Repetir las mediciones con la máquina libre y publicar los resultados en docs/PERFORMANCE.md.

Aceptación: límites concretos de GPU y CPU por interacción, cero redibujados en reposo, y latencia de tecla y throughput sin empeorar.
```

## 44 · Auditoría de seguridad

La skill es [`cloudflare/security-audit-skill`](https://github.com/cloudflare/security-audit-skill). Se instala en el proyecto y la spec se trabaja con ella; la skill es gratuita. Leer su `SKILL.md` antes de usarla.

```text
/spec Auditoría de seguridad de todo el proyecto (v1.16.2) con la skill security-audit de Cloudflare (github.com/cloudflare/security-audit-skill), y corrección de lo que encuentre.

Alcance: la aplicación, la web app de website/, los workflows de CI y las dependencias. Prioridad:
- Remote: emparejamiento, autenticación, cifrado, permisos, revocación y exposición en la red. Quien entre puede ejecutar comandos en el PC.
- Actualizador y servidores de lenguaje: firma, integridad y origen de las descargas.
- Secretos: keyring, claves de API, contraseñas SSH y SQL, logs, sesiones guardadas y exportaciones.
- Entradas no confiables: secuencias de escape de la terminal, enlaces, archivos abiertos, repositorios ajenos, .xlr8/ de un proyecto, importaciones y navegador integrado.
- Ejecución de procesos: comillas y argumentos en shells, git, ssh, editores y linters.

Verificar cada hallazgo a mano y clasificarlo por gravedad. Corregir todos los críticos, altos y medios, con un test de regresión cuando sea posible; los bajos se corrigen o se justifican. No publicar los detalles de una vulnerabilidad hasta que haya una versión con el arreglo.

Aceptación: segunda pasada de la skill sin hallazgos críticos, altos ni medios abiertos, y funciones y rendimiento sin cambios.
```
