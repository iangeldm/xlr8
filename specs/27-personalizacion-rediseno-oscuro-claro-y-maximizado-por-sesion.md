# SPEC 27 — Personalización total, rediseño de xlr8 Dark/Light y maximizado por sesión

> **Estado:** Implementado
> **Depende de:** SPEC 04 (config.json y temas), SPEC 10 (centro de configuración), SPEC 12 (sistema de diseño), SPEC 15 (paneles laterales), SPEC 16 (mosaico y grupos), SPEC 18 (editor de código)
> **Fecha:** 2026-12-16
> **Versión:** v1.5.0
> **Objetivo:** Rediseñar los temas xlr8 Dark y xlr8 Light con la guía de grises neutros y el azul `#61A4FF`, hacer que el modo maximizado del mosaico se mantenga por sesión al cambiar de ventana, y permitir personalizar colores, forma, densidad, posiciones, barra de estado y mosaico desde `config.json` y desde una página nueva de Settings.

---

## Por qué existe esta spec

Tres cambios que se publican juntos en v1.5.0:

1. **Personalización.** Hoy solo se puede cambiar el aspecto creando un tema completo. El usuario quiere ajustar cualquier color, la forma, la densidad y la posición de las piezas de la interfaz desde `config.json` y desde la propia app, sin escribir un tema.
2. **Bug de maximizado.** `MosaicState.maximized` es un `Option<TabId>` global. Con una ventana maximizada, al elegir otra ventana de la misma sesión desde el panel Sessions, la ventana vieja sigue maximizada y la nueva no se ve. El maximizado debe ser un **modo de la sesión**, no una ventana concreta.
3. **Rediseño.** Los temas xlr8 Dark y xlr8 Light pasan a seguir la guía `desktop-style.md` (grises puros, negro para el contenido, un gris para las superficies, uno para el relleno, uno para los bordes). Los temas Mono no cambian.

**Regla de rendimiento:** los overrides, la densidad y el radio se resuelven una vez al cargar o recargar la configuración o el tema. El coste por frame es cero. La latencia de tecla a `present` y `frame p99 < 2 ms` no cambian.

---

## Alcance

### Dentro

#### A. Rediseño de xlr8 Dark y xlr8 Light

1. **Paleta oscura (`assets/themes/xlr8-dark.json`)**, tomada de `desktop-style.md`:

   | Token de la guía | Color | Uso en xlr8 |
   | --- | --- | --- |
   | `stage` | `#000000` | Fondo de la terminal (siempre `#000000` en xlr8 Dark), del editor de código, del visor y del diff. |
   | `surface` | `#0C0C0C` | Title bar, pestañas, paneles laterales (Sessions, Files, Changes, Tools), status bar, **fondo que separa las ventanas del mosaico**, diálogos, menús, popups (autocompletado, hover), tarjetas. |
   | `fill` | `#1F1F1F` | Hover de filas y botones sin fondo, chips (cwd, rama, estado), fila seleccionada (`accent_soft`), controles agrupados. |
   | `border` | `#242424` | Bordes, divisores de 1 px entre zonas grandes, campos de texto, estado pulsado, guías de indentación del editor. |
   | `switch-off` | `#6B6B6B` | Interruptor apagado. |
   | `text-muted` | `#A3A3A3` | Descripciones, títulos de sección, iconos secundarios, números de línea. |
   | `text` | `#F5F5F5` | Texto principal de la UI y `foreground` de la terminal. |
   | Azul principal | `#61A4FF` | `accent` y `focus`. |
   | Blanco | `#FFFFFF` | `on_accent` (texto sobre el azul) y `cursor`. |

   - `surface_elevated`, `surface_overlay` y `chrome` valen `#0C0C0C`. La profundidad de lo que flota (menús, diálogos, popups) se marca con borde `#242424` y sombra, no con otro gris.
   - `selection_background` = `mix(#000000, #61A4FF, 0.30)` = `#1D314D`. Es el único tono derivado del azul y se documenta como tal.
   - `chip_background` = `#1F1F1F`, `chip_text` = `#A3A3A3`, `scrim` = `#000000`.
   - Los colores ANSI, de sintaxis, de git (`git_added`, `git_deleted`, diffs) y de estado (`success`, `warning`, `error`) **se conservan**: son necesarios para que la terminal, el diff y los diagnósticos sigan siendo legibles.

2. **Paleta clara (`assets/themes/xlr8-light.json`)**, espejo de la oscura con la misma regla de grises puros:

   | Token | Color | Uso |
   | --- | --- | --- |
   | `stage` | `#FFFFFF` | Terminal, editor, visor, diff. |
   | `surface` | `#F3F3F3` | Barras, paneles, fondo del mosaico, diálogos, menús, popups. |
   | `fill` | `#E0E0E0` | Hover, chips, fila seleccionada. |
   | `border` | `#DBDBDB` | Bordes, divisores, campos, pulsado. |
   | `switch-off` | `#949494` | Interruptor apagado. |
   | `text-muted` | `#5C5C5C` | Texto secundario. |
   | `text` | `#0A0A0A` | Texto principal y `foreground` de la terminal. |
   | Azul principal | `#61A4FF` | `accent` y `focus`. |
   | Blanco | `#FFFFFF` | `on_accent`. |

   - `selection_background` = `mix(#FFFFFF, #61A4FF, 0.25)` = `#D8E8FF`.
   - ANSI, sintaxis, git y estados se conservan como en Dark.

3. **Tokens nuevos de tema (`src/config/theme.rs`):** `ui.fill` y `ui.switch_off`, opcionales, con derivación cuando un tema no los define (ver Modelo de datos). Los temas de usuario existentes siguen cargando sin cambios.

4. **Aplicación en la interfaz:**
   - Hover = `fill` sólido; pulsado = `border` sólido. Sustituye las capas alfa de `StateAlpha::HOVER`/`PRESSED` en filas, botones sin fondo y pestañas.
   - Zonas grandes (title bar ↔ contenido, paneles ↔ mosaico, status bar ↔ contenido) separadas por una línea de 1 px `border`.
   - El fondo detrás de las ventanas del mosaico usa `chrome` (`surface`), de modo que las ventanas (`stage`) se recortan sobre `#0C0C0C` en Dark y sobre `#F3F3F3` en Light, sin borde alrededor de cada ventana (salvo el borde de foco).
   - Radios: 6 px en controles y bloques (`RADIUS_MD`), 10 px en contenedores grandes (`RADIUS_LG`: diálogos, paleta, ventanas del mosaico). `RADIUS_SM` (4 px) queda solo para chips e indicadores pequeños.
   - Títulos de sección de los paneles en mayúsculas, seminegrita y `text_muted`.
   - Interruptor apagado usa `switch_off`; encendido usa `accent`.

5. **Pulido visual del editor de código** (con los mismos tokens, sin colores nuevos):
   - Fondo y gutter del editor en `stage`; números de línea en `text_muted`; número de la línea activa en `text`.
   - Línea activa con fondo `surface`.
   - Guías de indentación en `border`; la guía del bloque activo en `text_muted`.
   - Barra de pestañas del editor en `surface`; pestaña activa en `stage` con una línea superior de 2 px `accent`; hover de pestaña `fill`.
   - Popups (autocompletado, hover, firma, quick fixes) en `surface`, borde `border`, radio 6 px; ítem seleccionado `fill`.
   - Breadcrumb y cabecera del archivo en `surface` con divisor `border`.
   - El tema de código `"xlr8"` (por defecto) sigue al tema de la app: la sintaxis no cambia.

6. **Temas no tocados:** `xlr8 Mono`, `xlr8 Mono Light` y los temas de terceros incluidos (Gruvbox, etc.) no cambian sus archivos. Sí heredan los tokens nuevos por derivación.

#### B. Maximizado por sesión (corrección del bug)

7. **El maximizado es un modo de la sesión (grupo).** Pulsar el icono de monitor en la cabecera de una ventana activa el modo en su sesión; pulsarlo de nuevo lo desactiva.
8. **Con el modo activo y `layout.maximize_on_switch = "keep"` (defecto):**
   - Elegir otra ventana de la misma sesión (desde el panel Sessions, una pestaña, un atajo o la paleta) la muestra maximizada.
   - Abrir un archivo desde Files o desde Source Control, abrir un diff, crear una terminal nueva o abrir Git Output en esa sesión muestra la ventana nueva maximizada.
   - La regla vale para todo tipo de ventana: terminal, editor, visor, diff, imagen/PDF, Markdown y navegador.
9. **Con `layout.maximize_on_switch = "restore"`:** cambiar a otra ventana de la sesión o abrir una nueva desactiva el modo y vuelve al mosaico.
10. **Entre sesiones:** cada sesión guarda su propio modo. Ir de la sesión A (maximizada) a la sesión B muestra B en su estado (mosaico si nunca se maximizó). Volver a A la muestra maximizada con su ventana activa.
11. **Fin del modo automático:** si la sesión se queda con una sola ventana, o se cierra, su modo se borra. Las ventanas separadas (`detach`) no se ven afectadas.
12. **Atajo nuevo `toggle_maximize_pane`** (por defecto `ctrl+shift+enter`; en macOS `cmd+shift+enter`), configurable en `keybindings` y en la página Keybindings. Hace lo mismo que el icono de monitor sobre la ventana enfocada.
13. El modo maximizado **no se guarda** en `session.json`: al reiniciar, todas las sesiones arrancan en mosaico.

#### C. Personalización desde `config.json` y desde la app

14. **Overrides de color por variante (`appearance.dark` y `appearance.light`):** cada clave es un token de la guía (`stage`, `surface`, `fill`, `border`, `switch_off`, `text`, `text_muted`, `accent`, `on_accent`, `focus`, `selection`, `success`, `warning`, `error`). Se aplican encima de cualquier tema de esa variante. Cambiar de tema conserva los overrides. Un valor `null` o ausente usa el del tema.
15. **Forma y densidad (`appearance`):**
    - `density`: `"normal"` (defecto) o `"compact"`. Compacta reduce `ROW_H` 32→28, `ROW_COMPACT_H` 28→24, `CONTROL_H` 28→24, `INPUT_H` 32→28, `TITLEBAR_H` 40→36 y `STATUSBAR_H` 28→24 (px lógicos, antes de `ui_scale`).
    - `corner_radius`: multiplicador de `RADIUS_SM/MD/LG`, rango `0.0..=2.0`, defecto `1.0`. `0.0` da esquinas rectas.
    - `ui_font_size`: tamaño base del texto de la UI en px lógicos, rango `11.0..=18.0`, `null` (defecto) = 13. Escala todos los `TypeStyle` en proporción (`size * ui_font_size / 13`). No afecta a la fuente de la terminal ni del editor.
16. **Posición por defecto de los paneles (`layout.panels`):** lado (`"left"` o `"right"`) de `sessions`, `files` y `changes`. Se usa al arrancar sin disposición guardada en `session.json` y al pulsar el botón nuevo **Restablecer posiciones** de la página Customize. Mover un panel a mano sigue funcionando y se sigue guardando en `session.json`.
17. **Barra de estado (`layout.status_bar`):**
    - `visible`: `true` (defecto) muestra la barra; `false` la oculta y el mosaico ocupa su alto.
    - `items`: lista ordenada de `"profile"`, `"cwd"`, `"branch"`, `"activity"`. Defecto: los cuatro en ese orden. El uso de CPU/GPU/RAM sigue controlado por `ui.show_app_usage`.
18. **Mosaico (`layout.mosaic`):**
    - `gap`: hueco entre ventanas y alrededor del mosaico, px lógicos, rango `0.0..=16.0`, defecto `6.0` (valor actual de `mosaic::GAP`).
    - `pane_headers`: `true` (defecto) muestra la cabecera de cada ventana (logo, título, maximizar, separar, cerrar); `false` la oculta. Sin cabecera, maximizar se hace con `toggle_maximize_pane` y cerrar con `close_tab`.
    - `focus_border`: `true` (defecto) dibuja el borde de la ventana enfocada.
19. **Página nueva de Settings "Customize"** (`SettingsPage::Customize`, justo después de `Themes`), con:
    - **Colors:** selector Dark/Light, una fila por token con muestra, campo hex, selector de color (`color_picker.rs`) y botón de restablecer; botón **Restablecer todos** de la variante.
    - **Shape & density:** `density`, `corner_radius`, `ui_font_size`.
    - **Panels:** lado de Sessions, Files y Changes, y botón **Restablecer posiciones**.
    - **Status bar:** `visible` y una casilla por ítem con orden fijo de la lista.
    - **Mosaic:** `gap`, `pane_headers`, `focus_border`, `maximize_on_switch`.
    - Cada cambio escribe en `config.json` con el mecanismo existente (`src/config/patch.rs`) y se aplica en caliente, igual que el resto de páginas. La búsqueda de Settings encuentra todos los campos nuevos.
20. **Esquemas:** `schemas/config.schema.json` y `schemas/theme.schema.json` se regeneran con las claves nuevas.

#### D. Release v1.5.0 y documentación

21. `Cargo.toml` a `1.5.0`; `CHANGELOG.md` con `## [1.5.0] - <fecha>` y enlaces de comparación.
22. Documentación del repo: `README.md`, `docs/configuration.md` (claves `appearance.*`, `layout.panels`, `layout.status_bar`, `layout.mosaic`, `layout.maximize_on_switch`, atajo `toggle_maximize_pane`), `docs/themes.md` (tokens `fill` y `switch_off`, paleta nueva), `docs/design.md` (reglas de la guía aplicadas), `docs/shortcuts.md`, `docs/sessions.md` (maximizado por sesión), `docs/ROADMAP.md`.
23. Website:
    - `website/src/config/release.ts`: `RELEASE_VERSION = "1.5.0"`.
    - Blog nuevo `website/src/content/blog/en/v1-5-0.md` y `website/src/content/blog/es/v1-5-0.md` (mismo formato de frontmatter que `v1-4-0.md`, `order: 1500`, `compareUrl` `v1.4.0...v1.5.0`).
    - Docs en inglés y español: `configuration/config-json.mdx`, `configuration/themes.mdx`, `configuration/settings-center.mdx`, `configuration/keybindings.mdx`, `daily-use/interface-and-panels.mdx`.

### Fuera de alcance

- Colores propios por vista (bloques `views.*` para que el editor o un panel se salgan del tema). Los tokens cubren cada zona.
- Overrides por nombre de tema.
- Mover la barra de pestañas al borde inferior o cambiar la posición de la title bar.
- Cambios en los temas `xlr8 Mono`, `xlr8 Mono Light` y de terceros.
- Cambiar colores ANSI, de sintaxis o de git de xlr8 Dark/Light.
- Guardar el modo maximizado en `session.json`.
- Perfiles de apariencia múltiples o intercambiables (varios juegos de overrides con nombre).
- Fuente distinta (familia) para la UI.

---

## Modelo de datos

### Tokens de tema (`src/config/theme.rs`)

```rust
pub struct UiTokens {
    // ... campos existentes ...
    /// Hover, chips, selected rows, grouped controls (SPEC 27).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    /// Switch in the off state (SPEC 27).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_off: Option<Rgb>,
}

pub struct ResolvedUiTokens {
    // ... campos existentes ...
    pub fill: Rgb,
    pub switch_off: Rgb,
}
```

Derivación cuando faltan (en `resolve_ui`):

| Token | Derivación |
| --- | --- |
| `fill` | `mix(surface, foreground, 0.08)` |
| `switch_off` | `mix(surface, foreground, 0.42)` |

### Apariencia (`src/config/mod.rs`)

```rust
/// Look of the interface on top of the active theme (SPEC 27).
pub struct AppearanceConfig {
    /// Color overrides applied to every dark theme.
    pub dark: ColorOverrides,
    /// Color overrides applied to every light theme.
    pub light: ColorOverrides,
    /// "normal" or "compact" row and bar heights.
    pub density: Density,
    /// Multiplier of the corner radii (0.0..=2.0).
    pub corner_radius: f32,
    /// Base size of the interface text in logical px (11.0..=18.0); null = 13.
    pub ui_font_size: Option<f32>,
}

/// Every field is optional: null keeps the theme's color.
pub struct ColorOverrides {
    pub stage: Option<Rgb>,      // theme.background (terminal, editor, viewers)
    pub surface: Option<Rgb>,    // ui.surface, surface_elevated, surface_overlay, chrome
    pub fill: Option<Rgb>,       // ui.fill, accent_soft, chip_background
    pub border: Option<Rgb>,     // ui.border
    pub switch_off: Option<Rgb>, // ui.switch_off
    pub text: Option<Rgb>,       // theme.foreground
    pub text_muted: Option<Rgb>, // ui.text_muted, chip_text
    pub accent: Option<Rgb>,     // ui.accent
    pub on_accent: Option<Rgb>,  // ui.on_accent
    pub focus: Option<Rgb>,      // ui.focus
    pub selection: Option<Rgb>,  // selection_background
    pub success: Option<Rgb>,
    pub warning: Option<Rgb>,
    pub error: Option<Rgb>,
}

#[serde(rename_all = "lowercase")]
pub enum Density { #[default] Normal, Compact }
```

`Config` gana el campo `appearance: AppearanceConfig`. Los overrides se aplican al `Theme` ya resuelto, antes de `resolve_ui`, en la misma función que hoy carga el tema; la recarga en caliente los vuelve a aplicar. Un override cuyo color no sea hex válido produce un `ConfigWarning` y se ignora.

### Layout (`src/config/mod.rs`)

```rust
pub struct LayoutConfig {
    pub mode: LayoutMode,
    pub sidebar_width: f32,
    pub sidebar_open: bool,
    /// Default side of each side panel (SPEC 27).
    pub panels: PanelSidesConfig,
    /// Status bar visibility and items (SPEC 27).
    pub status_bar: StatusBarConfig,
    /// Mosaic gap, headers and focus border (SPEC 27).
    pub mosaic: MosaicConfig,
    /// What happens to a maximized session when another window of it is focused.
    pub maximize_on_switch: MaximizeOnSwitch,
}

pub struct PanelSidesConfig {
    pub sessions: PanelSide, // defecto Left
    pub files: PanelSide,    // defecto Left
    pub changes: PanelSide,  // defecto Left
}

#[serde(rename_all = "lowercase")]
pub enum PanelSide { #[default] Left, Right } // se convierte a ui::dock::DockSide

pub struct StatusBarConfig {
    pub visible: bool,             // defecto true
    pub items: Vec<StatusItem>,    // defecto [profile, cwd, branch, activity]
}

#[serde(rename_all = "lowercase")]
pub enum StatusItem { Profile, Cwd, Branch, Activity }

pub struct MosaicConfig {
    pub gap: f32,           // 0.0..=16.0, defecto 6.0
    pub pane_headers: bool, // defecto true
    pub focus_border: bool, // defecto true
}

#[serde(rename_all = "lowercase")]
pub enum MaximizeOnSwitch { #[default] Keep, Restore }
```

Todos con `#[serde(default)]` y `deny_unknown_fields` en el esquema, como el resto de `Config`. `CONFIG_VERSION` no cambia: las claves son aditivas.

### Estado del mosaico (`src/ui/mosaic.rs`)

```rust
pub struct MosaicState {
    // ... campos existentes, sin `maximized: Option<TabId>` ...
    /// Sessions (groups) in maximized mode; each shows its active window alone.
    pub maximized_groups: HashSet<u64>,
}
```

`visible_panes()` devuelve `vec![id_activo_del_grupo]` cuando el grupo activo está en `maximized_groups`, en vez de leer una ventana fija.

### Atajo (`src/bindings.rs`)

Acción nueva `toggle_maximize_pane`, combinación por defecto `ctrl+shift+enter` (`cmd+shift+enter` en macOS).

### Ejemplo de `config.json`

```json
{
  "theme": "xlr8 Dark",
  "appearance": {
    "dark": { "surface": "#0A0A0A", "accent": "#61A4FF" },
    "light": {},
    "density": "compact",
    "corner_radius": 1.0,
    "ui_font_size": 13
  },
  "layout": {
    "panels": { "sessions": "left", "files": "right", "changes": "right" },
    "status_bar": { "visible": true, "items": ["profile", "cwd", "branch"] },
    "mosaic": { "gap": 4, "pane_headers": true, "focus_border": true },
    "maximize_on_switch": "keep"
  },
  "keybindings": { "toggle_maximize_pane": "ctrl+shift+enter" }
}
```

---

## Plan de implementación

> **Regla obligatoria en cada paso:** antes de cerrar cada paso, ejecutar `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings` y `cargo test`.

1. **Tokens `fill` y `switch_off`.** Añadirlos a `UiTokens` y `ResolvedUiTokens` con su derivación en `resolve_ui`. Tests de derivación. Regenerar `schemas/theme.schema.json`.
2. **Hover y pulsado sólidos.** Cambiar filas, botones sin fondo y pestañas para usar `fill` (hover) y `border` (pulsado) en lugar de `StateAlpha::HOVER/PRESSED`. Interruptor apagado con `switch_off`.
3. **Nueva paleta xlr8 Dark.** Reescribir `assets/themes/xlr8-dark.json` con la tabla de la sección A.1. Ajustar el test de contraste (ver Decisiones).
4. **Nueva paleta xlr8 Light.** Reescribir `assets/themes/xlr8-light.json` con la tabla de la sección A.2.
5. **Superficies y bordes.** Fondo del mosaico en `chrome`, divisores de 1 px `border` entre zonas grandes, radios 6/10 px, títulos de sección en mayúsculas seminegrita `text_muted`.
6. **Pulido del editor de código.** Gutter, línea activa, guías de indentación, barra de pestañas, popups y breadcrumb según la sección A.5.
7. **Maximizado por sesión.** Sustituir `maximized: Option<TabId>` por `maximized_groups: HashSet<u64>`; actualizar `visible_panes`, `toggle_maximize`, la activación de grupo (`activate_group` y similares), `spawn_viewer_tab`, `ensure_viewer_tab`, la creación de terminal y el cierre de ventanas/grupos. Tests unitarios del modo con dos grupos y tres ventanas.
8. **`layout.maximize_on_switch` y atajo.** Añadir `MaximizeOnSwitch` y aplicar `"restore"` en los mismos puntos del paso 7. Añadir la acción `toggle_maximize_pane` a `src/bindings.rs` y a la página Keybindings. Comprobar que la combinación por defecto no choca con ninguna existente (test de colisiones).
9. **`appearance` (overrides de color).** `AppearanceConfig`, `ColorOverrides`, aplicación sobre el tema activo según su variante, avisos de color inválido, recarga en caliente. Tests: override en Dark no afecta a Light; cambiar de tema conserva el override.
10. **Forma y densidad.** `density`, `corner_radius` y `ui_font_size` aplicados en `src/ui/design.rs` (`Design` en tiempo de ejecución en lugar de las constantes directas donde haga falta). Tests de los valores resultantes.
11. **Paneles, status bar y mosaico.** `layout.panels` (arranque sin disposición guardada y "Restablecer posiciones"), `layout.status_bar` (`visible` e `items` en `render_statusbar` y en el cálculo del área de trabajo), `layout.mosaic` (`gap` sustituye a `mosaic::GAP`, `pane_headers`, `focus_border`).
12. **Página Customize.** `SettingsPage::Customize` en `src/ui/settings/fields.rs` y su render en `src/ui/settings/pages.rs` (o un módulo nuevo `src/ui/settings/customize.rs` si `pages.rs` pasa de ~1 000 líneas), reutilizando `color_picker.rs`, `controls.rs` y `patch.rs`. Búsqueda de Settings incluida.
13. **Esquemas.** Regenerar `schemas/config.schema.json` y `schemas/theme.schema.json`.
14. **Release.** `Cargo.toml` 1.5.0, `CHANGELOG.md`, `README.md`, docs del repo de la sección D.22, `docs/ROADMAP.md`, website (sección D.23), spec en `Implementado`.

---

## Criterios de aceptación

### Rediseño

- [ ] Con xlr8 Dark, el fondo de cada terminal es `#000000` y el fondo visible entre ventanas del mosaico es `#0C0C0C`.
- [ ] Con xlr8 Dark, title bar, paneles laterales y status bar usan `#0C0C0C`, separados del contenido por una línea de 1 px `#242424`.
- [ ] Con xlr8 Dark, el hover de una fila del panel Sessions es `#1F1F1F` sólido y el estado pulsado `#242424`.
- [ ] `accent` y `focus` valen `#61A4FF` en xlr8 Dark y xlr8 Light, y el texto de un botón primario es `#FFFFFF`.
- [ ] Con xlr8 Light, terminal y editor tienen fondo `#FFFFFF` y barras/paneles/fondo del mosaico `#F3F3F3`.
- [ ] Los archivos `xlr8-mono.json` y `xlr8-mono-light.json` no cambian (diff vacío).
- [ ] Los UI tokens de xlr8 Dark solo usan colores de la guía, `#61A4FF`, `#FFFFFF` y `#1D314D` (selección); ANSI, sintaxis, git y estados quedan iguales que en v1.4.0.
- [ ] En el editor de código: línea activa con fondo `surface`, número de línea activa en `text`, pestaña activa con línea superior `accent` de 2 px, popup de autocompletado con borde `border` y radio 6 px.
- [ ] Un tema de usuario sin `fill` ni `switch_off` carga sin avisos y obtiene los valores derivados.

### Maximizado

- [ ] Sesión con 3 ventanas, maximizo la 1 y elijo la 2 desde el panel Sessions: se ve la 2 maximizada.
- [ ] Con la sesión maximizada, abrir un archivo desde Files muestra la ventana del archivo maximizada; igual desde Source Control (diff) y al crear una terminal nueva.
- [ ] Pulsar el icono de monitor con el modo activo vuelve al mosaico con todas las ventanas de la sesión.
- [ ] Sesión A maximizada → cambio a sesión B (nunca maximizada) → B se ve en mosaico → vuelvo a A → A se ve maximizada.
- [ ] Con `"maximize_on_switch": "restore"`, elegir otra ventana de la sesión maximizada vuelve al mosaico.
- [ ] Al cerrar ventanas hasta dejar una sola en la sesión, el modo se borra; volver a abrir otra muestra el mosaico.
- [ ] `ctrl+shift+enter` (`cmd+shift+enter` en macOS) alterna el modo sobre la ventana enfocada, y se puede reasignar en `keybindings`.
- [ ] Reiniciar xlr8 con una sesión maximizada la restaura en mosaico.

### Personalización

- [ ] `"appearance": { "dark": { "surface": "#141414" } }` cambia barras, paneles y fondo del mosaico en xlr8 Dark al guardar el archivo, sin reiniciar, y no cambia xlr8 Light.
- [ ] Cambiar de xlr8 Dark a Gruvbox Dark conserva el override `surface`.
- [ ] Un override `"accent": "azul"` produce un aviso de configuración y el acento del tema se mantiene.
- [ ] `"density": "compact"` reduce la altura de las filas de los paneles a 28 px lógicos y la status bar a 24 px lógicos.
- [ ] `"corner_radius": 0` deja diálogos, botones y ventanas del mosaico con esquinas rectas.
- [ ] `"ui_font_size": 15` agranda el texto de la UI y no cambia el tamaño de la terminal ni del editor.
- [ ] `"layout.panels.files": "right"` sin disposición guardada abre Files a la derecha; "Restablecer posiciones" lleva los paneles a los lados configurados.
- [ ] `"status_bar.visible": false` oculta la barra y el mosaico gana su altura; `"items": ["branch"]` muestra solo la rama.
- [ ] `"mosaic.gap": 0` junta las ventanas; `"pane_headers": false` oculta las cabeceras; `"focus_border": false` quita el borde de foco.
- [ ] La página Customize aparece después de Themes, edita todas las claves nuevas, escribe en `config.json` y el cambio se ve al instante.
- [ ] Buscar "density", "status bar" o "maximize" en Settings encuentra el campo en Customize.
- [ ] Un `config.json` de v1.4.0 sin las claves nuevas carga sin avisos y se ve con los valores por defecto.

### Release

- [ ] `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release` pasan.
- [ ] `Cargo.toml` en `1.5.0` y `CHANGELOG.md` con la sección `[1.5.0]` y sus enlaces.
- [ ] `schemas/config.schema.json` y `schemas/theme.schema.json` contienen las claves nuevas.
- [ ] `website/src/config/release.ts` tiene `RELEASE_VERSION = "1.5.0"` y existen `blog/en/v1-5-0.md` y `blog/es/v1-5-0.md`.
- [ ] Las docs del repo y del website (en y es) listadas en la sección D documentan todas las claves y el atajo nuevos.

---

## Decisiones

- **Sí:** azul principal `#61A4FF` con texto blanco encima. Regla del proyecto fijada por el usuario.
- **Sí:** excepción documentada en el test de contraste (`src/config/contrast.rs`) para el par `on_accent on accent` de xlr8 Dark/Light (blanco sobre `#61A4FF` ≈ 2,5:1, por debajo de 4,5:1). El resto de pares sigue exigiendo AA. La regla del proyecto prevalece sobre la de la guía.
- **No:** `#519AFD` (azul exacto del SVG del logo) ni `#1D6FF2` (acento de v1.4.0). El usuario eligió `#61A4FF`.
- **Sí:** terminal en Dark siempre `#000000`; el gris `#0C0C0C` va al fondo que separa las ventanas y a las superficies.
- **Sí:** Light como espejo de luminosidad de la paleta oscura (4,7 % → 95,3 %, 12 % → 88 %, 14 % → 86 %…), en grises puros. El usuario delegó la adaptación.
- **Sí:** `surface_elevated` y `surface_overlay` iguales a `surface`; lo que flota se distingue con borde y sombra. La guía pide un solo gris para superficies.
- **Sí:** selección derivada del azul (`#1D314D` / `#D8E8FF`). Ningún gris de la guía da una selección visible sobre `stage` sin chocar con hover.
- **No:** tocar ANSI, sintaxis, git y estados. Son necesarios y cambiarlos rompería la legibilidad del output y del diff.
- **Sí:** maximizado como modo de la sesión (`HashSet<u64>` de grupos), no como ventana fija. Arregla el bug de raíz.
- **Sí:** cada sesión recuerda su modo al ir y volver. Elegido por el usuario.
- **Sí:** con el modo activo, una ventana nueva de la sesión se ve maximizada. Elegido por el usuario.
- **No:** guardar el modo en `session.json`. Es un estado de trabajo momentáneo; arrancar en mosaico es lo esperado.
- **Sí:** atajo `toggle_maximize_pane`. Sin él, `pane_headers: false` dejaría el modo inaccesible.
- **Sí:** overrides por variante (`appearance.dark` / `appearance.light`). Elegido por el usuario: cambiar de tema conserva los ajustes.
- **No:** overrides por nombre de tema ni un bloque global único.
- **No:** bloques de color por vista. Los tokens de la guía ya asignan un color fijo a cada zona; el usuario prefirió la opción simple.
- **Sí:** página nueva `Customize` en Settings. Ya existe una página `Appearance` (fuente, cursor, animaciones), así que la nueva lleva otro nombre para no duplicar.
- **No:** mover la barra de pestañas abajo. Toca la title bar custom y su hit-test; no compensa en esta spec.
- **Sí:** una sola release v1.5.0 con docs del repo, docs del website, blog y `release.ts`. Elegido por el usuario.
- **Sí:** overrides, densidad y radio resueltos al cargar la configuración. Coste por frame cero.

---

## Riesgos

| Riesgo | Mitigación |
| --- | --- |
| Blanco sobre `#61A4FF` tiene poco contraste en botones primarios. | Decisión explícita del usuario; texto de botón en seminegrita. Los overrides permiten cambiar `on_accent` a quien lo necesite. |
| `#61A4FF` como texto o icono sobre `#FFFFFF` (Light) se lee mal. | En Light el azul se usa en indicadores, bordes de foco y fondos de botón, no como color de texto largo. |
| Los grises cerca del negro (`#000000` / `#0C0C0C`) no se distinguen en algunos monitores. | La guía lo prevé; `appearance.dark.surface` permite subirlo sin tocar el tema. |
| `ctrl+shift+enter` choca con un atajo existente o de una app de terminal. | Test de colisiones en `src/bindings.rs`; reasignable o desactivable con `null`. |
| Pasar de constantes (`ROW_H`, `RADIUS_*`, `GAP`) a valores en tiempo de ejecución deja usos sin migrar. | Grep de cada constante en el paso 10/11; las constantes quedan como valores base de `Design`. |
| `release.ts` en 1.5.0 antes de que exista la GitHub Release rompe los enlaces de descarga. | El website se despliega después de que `release.yml` publique los binarios del tag `v1.5.0`. |
| Temas de usuario con `ui.surface` igual a `background` dejan el mosaico sin separación visible. | `focus_border` y `gap` siguen marcando las ventanas; documentado en `docs/themes.md`. |

---

## Qué **no** entra en esta spec

- Colores propios por vista (`views.*`).
- Overrides por nombre de tema o perfiles de apariencia con nombre.
- Barra de pestañas abajo o title bar en otra posición.
- Cambios en xlr8 Mono, xlr8 Mono Light y temas de terceros.
- Cambios en colores ANSI, de sintaxis o de git.
- Persistir el modo maximizado entre reinicios.
- Familia de fuente propia para la UI.

Cada una, si llega, va en su propia spec.

---

## Desviaciones (pendientes de aprobación)

1. **Files y Changes comparten panel.** Desde v0.17.0 son pestañas del panel de herramientas, así que no pueden estar en dos lados a la vez: el panel toma el lado de la pestaña con la que se abre (`layout.panels.files` o `changes`), solo mientras no se haya movido a mano ni haya disposición guardada.
2. **Lado por defecto.** `layout.panels.files`/`changes` valen `left`, como pide la spec; hasta v1.4.0 el panel de herramientas arrancaba a la derecha en una instalación nueva.
3. **Orden de la status bar.** `profile` y `cwd` van a la izquierda en el orden de la lista; `branch` y `activity` a la derecha (el primero, más exterior).
4. **Fondo del mosaico.** Se pinta alrededor de las ventanas (la terminal nativa conserva el color de fondo del renderer).
5. **Estructura.** `AppearanceConfig` vive en `src/config/appearance.rs` y la página en `src/ui/settings/customize.rs`. La página se creó en el paso 8 y se completó en el 12, porque cada clave de `config.json` exige su campo.
6. **Selección no enfocada.** Las filas seleccionadas sin foco y los botones activos siguen usando el tinte de `foreground` al 14 %; la spec solo sustituye hover y pulsado.
7. **Visores.** Con `pane_headers: false` las ventanas de archivo y diff conservan su barra propia.

## Ajustes posteriores (misma versión v1.5.0)

Pedidos por el usuario tras revisar la versión publicada:

- **xlr8 Dark más oscuro:** `surface` `#080808`, `fill` `#141414`, `border` `#202020` (sustituyen a `#0C0C0C`, `#1F1F1F`, `#242424`).
- **Sesión activa:** fondo `selection_background`, sin borde. La cabecera del grupo activo ya no lleva fondo.
- **Ventanas del mosaico:** todas con línea `border`; la enfocada, un gris un paso más claro.
- **Campos de texto:** fondo `fill` en lugar del fondo de la terminal.
- **Corrección:** con la pestaña Browser abierta, el panel de herramientas no se podía agrandar (la vista web y el borde del navegador tapaban el tirador).
