# SPEC 31 — Actualizador y correcciones de interfaz y Remote

> **Estado:** Implementado
> **Depende de:** SPEC 29 (Remote)
> **Fecha:** 2026-12-18
> **Versión:** v1.7.1
> **Objetivo:** Actualizar xlr8 desde la propia app y corregir lo observado al usar la v1.7.0.

Spec escrita después de implementar, a petición del autor, como registro de lo hecho.

---

## Alcance

1. **Terminal con el tamaño del teléfono, en el PC:** la rejilla va centrada en su ventana (si es más alta, conserva el final).
2. **Marco:** el resto de la ventana toma el color de las barras y la rejilla queda enmarcada.
3. **Botones rojos:** texto blanco en todos los temas.
4. **Botones de ventana:** 46 px de ancho y la altura de la barra; iconos de 10 px con trazo de 1 px y cierre en `#c42b1c`, como en Windows.
5. **Web de Remote:** **Stop** (`Ctrl+C`, y otro a los 700 ms si sigue), **Restart** (para y repite la línea de comando cuando vuelve el prompt) y selección de texto con pulsación larga; `Ctrl+C` copia si hay selección con el ratón. El protocolo no cambia.
6. **Files:** soltar archivos o carpetas del sistema sobre el árbol los **copia** en la carpeta bajo el puntero. No sobrescribe (añade `copy`) ni copia una carpeta dentro de sí misma.
7. **Actualizador:** botón amarillo translúcido **New update vX.Y.Z**.
8. **Menús de clic derecho:** ancho mínimo de 224 px (`MENU_W`) y filas compactas en todos.

## Actualizador

| Instalación | Qué hace |
| --- | --- |
| MSI (`Program Files`) | `msiexec /passive` tras cerrarse xlr8 (Windows pide permiso) |
| Zip portable | renombra el `.exe`, descomprime y reinicia; si falla, restaura |
| AppImage | reemplaza el archivo |
| macOS, `.deb`, compilado desde código | abre la página del release |

- Consulta `releases/latest` 5 s después del primer frame y cada 6 h, en su propio hilo. Sin red no hay aviso.
- Solo descarga archivos de `github.com/iangelmanuel/xlr8/releases/download/` y exige que coincidan con `SHA256SUMS.txt`.
- Antes de instalar pide confirmación: los programas en las terminales se detienen. La sesión se guarda con el cierre normal.
- `updates.check: false` lo apaga.

**Rendimiento:** un hilo dormido; nada antes del primer frame; sin dependencias nuevas; desactivado en los bench.

## Límites conocidos

- La suma SHA-256 viene del mismo release: detecta descargas rotas, no un release comprometido. Los binarios no están firmados.
- La actualización MSI y la de AppImage no se han probado de extremo a extremo: la primera actualización real es de la v1.7.1 a la siguiente.
- Quien tenga la v1.7.0 debe instalar la v1.7.1 a mano.
- **Restart** necesita la integración de shell.

## Decisiones

- **Sí:** copiar al soltar, no mover: soltar no debe quitar nada del origen.
- **Sí:** centrar, no escalar la rejilla del teléfono: escalar difumina el texto.
- **No:** instalar sin preguntar: detendría programas en marcha.
