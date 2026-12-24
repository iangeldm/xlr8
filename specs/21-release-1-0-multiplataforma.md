# SPEC 21 — Release 1.0 multiplataforma

> **Estado:** Implementado
> **Depende de:** SPEC 01–20 (todas las specs anteriores, incluida SPEC 19 implementada en `v0.22.0`)
> **Fecha:** 2026-12-10
> **Versión:** v1.0.0
> **Objetivo:** Preparar y publicar `xlr8 v1.0.0` como proyecto open source multiplataforma con auditoría de rendimiento verificada sin regresiones, workflow automático de release con binarios e instaladores para Windows, Linux y macOS, documentación completa, archivos de comunidad y limpieza previa a 1.0.

## Por qué existe esta spec

Tras veinte specs funcionales y de optimización (`v0.1.0` a `v0.22.0`), `xlr8` ya cuenta con todo el conjunto de capacidades previsto para 1.0, pero todavía se distribuye compilando desde código fuente y carece de empaquetado nativo, guías de contribución, política de seguridad, consolidación de licencias de terceros y una auditoría final de rendimiento y calidad previa a la primera versión estable.

Esta spec cierra el ciclo 0.x y deja el repositorio listo para etiquetar `v1.0.0` con artefactos reproducibles y verificables en los tres sistemas operativos.

## Alcance

**Dentro:**

- **Auditoría de rendimiento y ampliación de benchmarks (`src/bench.rs`, `src/app.rs`, `scripts/bench-compare.ps1`, `docs/PERFORMANCE.md`):**
  - Ampliar `xlr8 --bench perf` para medir también la memoria en reposo con **10 pestañas abiertas** (`idle_10_tabs_rss_bytes`, `idle_10_tabs_private_bytes`), además de los campos ya existentes (`first_frame_ms`, `idle_rss_bytes`, `idle_private_bytes`, `idle_cpu_ms`, `idle_cpu_pct`, `idle_redraws`, `tab_cached_us`, `tab_uncached_ms`, `binary_bytes`).
  - Ejecutar la batería completa sobre la compilación `release` (`--bench`, `--bench typing`, `--bench files`, `--bench session`, `--bench perf`) y verificar que ninguna métrica empeora frente a la línea base de `v0.22.0` (y respecto a `v0.21.0`). Corregir cualquier regresión detectada antes de cerrar la auditoría.
  - Añadir `scripts/bench-compare.ps1` para medir localmente arranque, throughput (100 MB) y memoria en reposo frente a los terminales disponibles en la máquina de pruebas (Windows Terminal, Alacritty y WezTerm) y publicar la tabla comparativa actualizada en `docs/PERFORMANCE.md` (marcando explícitamente como `N/A` los terminales no instalados).

- **Workflow de release multiplataforma y empaquetado nativo (`.github/workflows/release.yml`, `packaging/`, `build.rs`):**
  - Workflow propio en `.github/workflows/release.yml` disparado al hacer push de un tag `v*.*.*` (con opción `workflow_dispatch` para pruebas en seco sin publicar release).
  - **Windows (`x86_64-pc-windows-msvc`):**
    - Completar metadatos del ejecutable en `build.rs` (`FileDescription`, `ProductName`, `OriginalFilename`, `LegalCopyright`, `CompanyName`, versión desde `Cargo.toml` e icono `assets/logo/xlr8.ico`).
    - Empaquetado en `.zip` portable (`xlr8-vX.Y.Z-windows-x86_64.zip`) e instalador `.msi` mediante WiX (`packaging/windows/main.wxs` → `xlr8-vX.Y.Z-windows-x86_64.msi`) con acceso directo en el menú Inicio, opción de añadir al `PATH` y desinstalador limpio.
  - **macOS (universal `aarch64-apple-darwin` + `x86_64-apple-darwin`):**
    - Compilar ambos targets en `macos-latest` y combinarlos con `lipo` en un binario universal.
    - Construir `xlr8.app` usando `packaging/macos/Info.plist` (`CFBundleIdentifier`: `io.github.iangelmanuel.xlr8`, versión inyectada desde el tag, `CFBundleIconFile`: `xlr8.icns`) y `assets/logo/xlr8.icns`, y empaquetarlo en `xlr8-vX.Y.Z-macos-universal.dmg` con `hdiutil`.
    - Documentar en `README.md` y `docs/FAQ.md` cómo abrir la app sin firma/notarización (`xattr -cr /Applications/xlr8.app` / clic derecho → Abrir).
  - **Linux (`x86_64-unknown-linux-gnu`, compilado con feature `browser` activo):**
    - Añadir `packaging/linux/io.github.iangelmanuel.xlr8.desktop` e `io.github.iangelmanuel.xlr8.metainfo.xml` junto con `assets/logo/xlr8.png`.
    - Generar `xlr8-vX.Y.Z-linux-x86_64.tar.gz`, paquete `.deb` (`xlr8_X.Y.Z_amd64.deb`, declarando `libwebkit2gtk-4.1-0` y `libgtk-3-0` en `Depends:`) y `xlr8-vX.Y.Z-linux-x86_64.AppImage` con `appimagetool`.
  - **Integridad y notas de release:**
    - Generar `SHA256SUMS.txt` con los hashes de todos los artefactos publicados.
    - Extraer automáticamente la sección `## [X.Y.Z]` de `CHANGELOG.md` como cuerpo de la GitHub Release.

- **Iconos y metadatos de la aplicación (`assets/logo/`, `build.rs`, `packaging/`):**
  - Verificar que `assets/logo/xlr8.ico`, `assets/logo/xlr8.icns` y `assets/logo/xlr8.png` están presentes, íntegros y correctamente referenciados en Windows (`build.rs` y `.msi`), macOS (`Info.plist` dentro de `.app`) y Linux (`.desktop`, `.deb` y `AppImage`).

- **Documentación final (`README.md`, `docs/`, `assets/screenshots/`):**
  - Reescribir `README.md` para `v1.0.0`: presentación concisa, badges actualizados (`v1.0.0`, CI, licencia MIT, plataformas), galería de capturas y GIF de uso en `assets/screenshots/` (capturados manualmente antes de etiquetar `v1.0.0`), lista clara de funcionalidades, instalación por SO (Windows `.msi`/`.zip`, macOS `.dmg` + nota de Gatekeeper, Linux `.deb`/AppImage/`.tar.gz` + compilación desde fuente), tabla de atajos principales y enlaces a toda la documentación.
  - Crear `docs/FAQ.md` cubriendo: Gatekeeper en macOS sin firma, requisitos de WebKitGTK en Linux, integración de shells, recuperación de sesiones, rendimiento y solución de problemas comunes.
  - Revisar y poner al día con el estado final de `v1.0.0` los documentos existentes: `docs/configuration.md`, `docs/themes.md` (formato `theme.json` y guía para compartir temas), `docs/design.md`, `docs/shortcuts.md`, `docs/shell-integration.md`, `docs/PERFORMANCE.md`, `docs/editor.md`, `docs/sessions.md` y `docs/source-control.md`.

- **Archivos de comunidad (`CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/`):**
  - `CONTRIBUTING.md`: explicación del flujo spec-driven (`/spec`, `/spec-impl`, estados), cómo compilar, formatear, pasar clippy y ejecutar tests y benchmarks en Windows, Linux y macOS, y convenciones de commits y PRs.
  - `CODE_OF_CONDUCT.md`: Contributor Covenant v2.1 con contacto a través de los canales del repositorio GitHub.
  - `SECURITY.md`: versiones soportadas (`1.x`) y procedimiento de reporte privado mediante GitHub Security Advisories (`https://github.com/iangeldm/xlr8/security/advisories/new`).
  - Plantillas en `.github/ISSUE_TEMPLATE/bug_report.yml`, `.github/ISSUE_TEMPLATE/feature_request.yml`, `.github/ISSUE_TEMPLATE/config.yml` y `.github/PULL_REQUEST_TEMPLATE.md`.

- **Limpieza de código, dependencias y licencias (`src/`, `Cargo.toml`, `Cargo.lock`, `THIRD_PARTY_LICENSES.md`):**
  - Auditoría de `.unwrap()` y `.expect()` en código no-test (`src/`): reemplazar cualquier llamada que pueda fallar en tiempo de ejecución por manejo explícito con log y degradación limpia (manteniendo solo invariantes demostrables con comentario breve).
  - Auditoría de logs ruidosos (`info!` / `warn!` en bucles calientes o rutas normales de arranque/interacción): bajar a `debug!` o `trace!` para que una ejecución normal con `RUST_LOG=info` sea limpia.
  - Actualizar `Cargo.lock` (`cargo update`) manteniendo compatibilidad estricta con MSRV `1.85` y respetando los pines documentados en `Cargo.toml` (`keyring`, `notify-rust`, `rfd`, `trash`, `wry`), verificando compilación y tests en CI.
  - Crear `scripts/gen_third_party_licenses.py` y generar `THIRD_PARTY_LICENSES.md` consolidando todas las licencias de terceros: assets embebidos (temas en `assets/themes/LICENSES.md`, logos de marcas en `assets/brands/LICENSE.md`, iconos de archivos/UI y fuentes si aplica) y tabla completa de dependencias Rust extraída desde `cargo metadata`.

- **Cierre de versión `v1.0.0` (`Cargo.toml`, `CHANGELOG.md`, `README.md`, `docs/ROADMAP.md`, `docs/SPEC_PLAN.md`):**
  - Actualizar versión a `1.0.0` en `Cargo.toml`.
  - Redactar la entrada `## [1.0.0]` en `CHANGELOG.md` con un resumen estructurado de todo lo entregado desde `0.1.0` hasta `1.0.0`, más los enlaces de comparación.
  - Actualizar `README.md`, `docs/ROADMAP.md` (marcando el hito 1.0 completado y listando el trabajo futuro post-1.0) y `docs/SPEC_PLAN.md`.

**Fuera de alcance (para specs futuras):**

- Autoactualización integrada (check de nuevas versiones y descarga automática desde la app).
- Firma de código de pago (certificado Authenticode en Windows, Apple Developer ID + notarización en macOS). Se documenta como trabajo futuro en `docs/ROADMAP.md` y en `docs/FAQ.md`.
- Publicación en gestores de paquetes (`winget`, `Homebrew`, `AUR`, `Flathub`, `crates.io`). Se documenta como trabajo futuro en `docs/ROADMAP.md`.
- Nuevas funcionalidades de terminal, editor o UI no relacionadas con corrección de regresiones o limpieza de 1.0.

## Modelo de datos

### Ampliación de `PerfMetrics` (`src/bench.rs`)

```rust
#[derive(Debug, Clone, Default, Serialize)]
pub struct PerfMetrics {
    pub binary_bytes: u64,
    pub first_frame_ms: f64,
    pub startup_pty_resizes: u32,
    pub idle_rss_bytes: u64,
    pub idle_private_bytes: u64,
    pub idle_10_tabs_rss_bytes: u64,
    pub idle_10_tabs_private_bytes: u64,
    pub idle_threads: u32,
    pub idle_cpu_ms: f64,
    pub idle_cpu_pct: f64,
    pub idle_redraws: u32,
    pub tab_cached_us: f64,
    pub tab_uncached_ms: f64,
}
```

### Metadatos de empaquetado (`packaging/`)

No se introducen formatos persistentes de usuario. Los artefactos de empaquetado usan los identificadores fijos:

- **App ID / Bundle ID:** `io.github.iangelmanuel.xlr8`
- **Nombre visible:** `xlr8`
- **Versión:** leída de `Cargo.toml` / tag `vX.Y.Z` (sin prefijo `v` en `Info.plist`, `main.wxs` y `.deb`)
- **Nombres de artefactos de release:**
  - `xlr8-vX.Y.Z-windows-x86_64.zip`
  - `xlr8-vX.Y.Z-windows-x86_64.msi`
  - `xlr8-vX.Y.Z-macos-universal.dmg`
  - `xlr8-vX.Y.Z-linux-x86_64.tar.gz`
  - `xlr8_X.Y.Z_amd64.deb`
  - `xlr8-vX.Y.Z-linux-x86_64.AppImage`
  - `SHA256SUMS.txt`

## Plan de implementación

1. **Ampliar `xlr8 --bench perf` con medición de memoria en reposo a 10 pestañas (`src/bench.rs`, `src/app.rs`):** tras muestrear el reposo con 1 pestaña, abrir 9 pestañas adicionales del perfil por defecto, esperar estabilización (2 s) y registrar `idle_10_tabs_rss_bytes` e `idle_10_tabs_private_bytes` en el JSON de salida. Verificación manual: ejecutar `cargo run --release -- --bench perf` y comprobar ambos campos > 0.
2. **Auditoría de rendimiento y corrección de regresiones (`docs/PERFORMANCE.md`, `scripts/bench-compare.ps1`):** ejecutar la batería completa (`--bench`, `typing`, `files`, `session`, `perf`) sobre `release`, comparar contra la línea base de `v0.22.0` y corregir cualquier regresión encontrada antes de continuar. Añadir `scripts/bench-compare.ps1`, ejecutar la comparativa contra los terminales disponibles localmente (Windows Terminal, Alacritty, WezTerm) y publicar la tabla 1.0 en `docs/PERFORMANCE.md`.
3. **Limpieza de `unwrap()`, logs ruidosos y actualización de dependencias (`src/`, `Cargo.toml`, `Cargo.lock`):** auditar `.unwrap()`/`.expect()` en rutas no-test de `src/` y sustituir los falibles por manejo con log/degradación; revisar `info!`/`warn!` ruidosos y bajarlos a `debug!`/`trace!`; ejecutar `cargo update` respetando MSRV `1.85` y los pines de `Cargo.toml`. Verificar `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` y `cargo build --release`.
4. **Licencias de terceros (`scripts/gen_third_party_licenses.py`, `THIRD_PARTY_LICENSES.md`):** auditar todos los assets de terceros (`assets/themes/`, `assets/brands/`, `assets/file-icons/`, `assets/icons/`) y escribir `scripts/gen_third_party_licenses.py` para generar `THIRD_PARTY_LICENSES.md` combinando los avisos de assets con la tabla completa de crates desde `cargo metadata`.
5. **Metadatos de Windows y archivos de empaquetado nativo (`build.rs`, `packaging/`):**
   - Completar metadatos en `build.rs` (`FileDescription`, `ProductName`, `OriginalFilename`, `LegalCopyright`, `CompanyName`) y verificar los iconos en `assets/logo/xlr8.{ico,icns,png}`.
   - Crear `packaging/windows/main.wxs` (WiX v4/v3 compatible con el runner `windows-latest`), `packaging/macos/Info.plist`, `packaging/linux/io.github.iangelmanuel.xlr8.desktop` y `packaging/linux/io.github.iangelmanuel.xlr8.metainfo.xml`.
6. **Workflow de release en GitHub Actions (`.github/workflows/release.yml`):** implementar el workflow activado por tags `v*.*.*` (y `workflow_dispatch` para pruebas en seco) con 4 jobs:
   - `build-windows`: compila `release`, empaqueta `.zip` y construye `.msi` con WiX.
   - `build-macos`: compila `aarch64-apple-darwin` y `x86_64-apple-darwin`, une con `lipo`, monta `xlr8.app` y crea el `.dmg` con `hdiutil`.
   - `build-linux`: instala dependencias de sistema (incluidas WebKitGTK/GTK3), compila `release`, empaqueta `.tar.gz`, `.deb` (con `.desktop`, metainfo, icono y `Depends:`) y `.AppImage` (con `appimagetool`).
   - `release`: descarga todos los artefactos, genera `SHA256SUMS.txt`, extrae las notas de `CHANGELOG.md` para la versión del tag y publica la GitHub Release.
7. **Archivos de comunidad (`CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/`):** crear los tres documentos en la raíz y las plantillas de issues (`bug_report.yml`, `feature_request.yml`, `config.yml`) y PR (`PULL_REQUEST_TEMPLATE.md`).
8. **Documentación de usuario y `docs/FAQ.md` (`docs/`, `README.md`, `assets/screenshots/`):** crear `docs/FAQ.md`, revisar y actualizar `docs/configuration.md`, `docs/themes.md`, `docs/design.md`, `docs/shortcuts.md`, `docs/shell-integration.md`, `docs/editor.md`, `docs/sessions.md` y `docs/source-control.md`, y redactar el `README.md` final de `v1.0.0` (enlazando las capturas y GIF de `assets/screenshots/` que el mantenedor captura antes de etiquetar `v1.0.0`).
9. **Cierre de versión `v1.0.0` (`Cargo.toml`, `CHANGELOG.md`, `README.md`, `docs/ROADMAP.md`, `docs/SPEC_PLAN.md`):** subir `version` a `"1.0.0"` en `Cargo.toml`, redactar la sección `## [1.0.0]` en `CHANGELOG.md` con el resumen completo desde `0.1.0`, actualizar `docs/ROADMAP.md` y `docs/SPEC_PLAN.md`, y ejecutar la batería final de verificación (`cargo fmt`, `cargo clippy`, `cargo test`, `cargo build --release`).

## Criterios de aceptación

- [x] `xlr8 --bench perf` reporta memoria en reposo con 1 pestaña y con 10 pestañas (`idle_10_tabs_rss_bytes`, `idle_10_tabs_private_bytes`), además de `first_frame_ms`, CPU en reposo y latencia de `Tab`.
- [x] Ningún benchmark (`--bench`, `typing`, `files`, `session`, `perf`) empeora respecto a la línea base de `v0.22.0` (ni respecto a `v0.21.0`).
- [x] `docs/PERFORMANCE.md` incluye la tabla final de `v1.0.0` y la comparativa con Windows Terminal, Alacritty y WezTerm (o `N/A` justificado para los no disponibles en la máquina de pruebas).
- [ ] `.github/workflows/release.yml` se dispara al hacer push de un tag `v*.*.*` y genera los 6 artefactos de los 3 SO (`.zip`, `.msi`, `.dmg` universal, `.tar.gz`, `.deb`, `.AppImage`), `SHA256SUMS.txt` y las notas de release extraídas de `CHANGELOG.md`. *(Workflow creado; verificar en GitHub Actions mediante `workflow_dispatch` y al empujar el tag `v1.0.0`.)*
- [ ] Cada binario/instalador de los 3 SO se instala y arranca correctamente en una máquina limpia (o runner/VM limpia) mostrando el icono y metadatos de `xlr8`. *(Verificación manual tras generar los artefactos en CI.)*
- [x] `assets/logo/xlr8.{ico,icns,png}` existen y el ejecutable de Windows embebe icono, nombre, descripción y versión `1.0.0`.
- [ ] `README.md` está actualizado para `v1.0.0` con capturas/GIF, funcionalidades, instalación por SO (incluyendo nota de Gatekeeper en macOS y dependencias Linux) y atajos principales. *(`README.md` actualizado; falta añadir las capturas/GIF manuales en `assets/screenshots/` antes de etiquetar `v1.0.0`.)*
- [x] Existen y están actualizados `docs/configuration.md`, `docs/themes.md`, `docs/design.md`, `docs/shortcuts.md`, `docs/shell-integration.md`, `docs/PERFORMANCE.md` y `docs/FAQ.md`.
- [x] Existen `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, `.github/ISSUE_TEMPLATE/{bug_report.yml,feature_request.yml,config.yml}` y `.github/PULL_REQUEST_TEMPLATE.md`.
- [x] No quedan `.unwrap()` falibles en rutas de producción de `src/` ni logs `info!`/`warn!` ruidosos en ejecución normal.
- [x] `THIRD_PARTY_LICENSES.md` recoge todas las licencias de assets y dependencias Rust, y `Cargo.lock` compila con MSRV `1.85` (`cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo build --release` en verde).
- [x] `Cargo.toml` marca `version = "1.0.0"`, `CHANGELOG.md` contiene `## [1.0.0]` con el resumen desde `0.1.0`, y `README.md` y `docs/ROADMAP.md` reflejan `v1.0.0`.

## Decisiones

- **Sí:** numerar esta spec como **SPEC 21** y mantener dependencia de SPEC 19 (`v0.22.0`). SPEC 20 ya se implementó como `v0.21.0` (optimización) y SPEC 19 está aprobado para entrar antes de `v1.0.0`.
- **Sí:** workflow propio en `.github/workflows/release.yml` en lugar de `cargo-dist`. `xlr8` necesita `.msi` (WiX), `.app` en `.dmg` universal (`lipo`), `.deb` con dependencias WebKitGTK y `.AppImage`; un workflow propio evita capas de abstracción y reproduce exactamente las dependencias de `.github/workflows/ci.yml`.
- **No:** `cargo-dist`. No cubre de forma nativa el `.dmg` universal con `.app` ni `.deb`/`.AppImage` con WebKitGTK sin scripts auxiliares equivalentes a un workflow propio.
- **Sí:** instalador `.msi` (WiX) en Windows y mantener el feature `browser` activo en los binarios de release de Linux. El `.msi` facilita futura integración con `winget` y entornos corporativos; mantener `browser` asegura paridad funcional en Linux declarando `libwebkit2gtk-4.1-0` en `.deb` y en la documentación.
- **No:** NSIS ni compilar Linux sin `browser`.
- **Sí:** `io.github.iangelmanuel.xlr8` como identificador reverse-DNS en macOS (`Info.plist`) y Linux (`.desktop`/AppStream). Coincide con el repositorio oficial sin requerir dominio propio.
- **Sí:** GitHub Security Advisories privados en `SECURITY.md` y Contributor Covenant 2.1 en `CODE_OF_CONDUCT.md`, evitando exponer correos personales en el repositorio.
- **Sí:** actualizar dependencias solo dentro de MSRV `1.85` (conservando los pins documentados en `Cargo.toml`) y generar `THIRD_PARTY_LICENSES.md` de forma reproducible con un script sobre `cargo metadata` + avisos de assets.
- **Sí:** capturas y GIF de `README.md` tomados manualmente en `assets/screenshots/` antes de etiquetar `v1.0.0`, y comparativa de terminales mediante script local en `scripts/bench-compare.ps1`.

## Riesgos

| Riesgo                                                                                               | Mitigación                                                                                                                                                                                                                                          |
| ---------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| El `.msi` de WiX o el `.AppImage` fallan en el primer tag `v1.0.0` al no haberse probado antes en CI | Incluir trigger `workflow_dispatch` en `release.yml` para validar la construcción completa de los 3 SO en modo borrador/artefacto antes de empujar el tag `v1.0.0`.                                                                                 |
| AppImage en Linux falla en distros con distinta versión de `libwebkit2gtk-4.1` o `glibc`             | Compilar en `ubuntu-22.04` (o la versión LTS más conservadora con `libwebkit2gtk-4.1-dev` disponible en runners de GitHub), no empaquetar `libc`/WebKitGTK dentro del AppImage y documentar claramente el requisito en `README.md` y `docs/FAQ.md`. |
| Gatekeeper en macOS bloquea el `.dmg`/`.app` sin firma                                               | Documentar paso a paso la apertura sin firma en `README.md` y `docs/FAQ.md`, y registrar firma/notarización en `docs/ROADMAP.md`.                                                                                                                   |
| `cargo update` introduce un crate transitivo que rompe MSRV `1.85`                                   | Verificar compilación explícitamente con `rustup` 1.85 (o añadir paso de verificación MSRV local) y fijar cualquier crate conflictivo en `Cargo.toml` con comentario justificativo.                                                                 |
| La apertura de 10 pestañas en `--bench perf` dispara procesos shell pesados en máquinas lentas       | Dar un margen de estabilización configurable y timeout de seguridad en `src/bench.rs`, reutilizando el mismo patrón ya probado en `--bench session`.                                                                                                |

## Qué **no** está en esta spec

- Autoactualización dentro de `xlr8`.
- Firma de código de pago (Windows Authenticode) y notarización de Apple (macOS).
- Publicación en gestores de paquetes (`winget`, `Homebrew`, `AUR`, `Flathub`, `crates.io`).
- Nuevas características de terminal, editor o UI más allá de corrección de regresiones y limpieza previa a 1.0.

Cada uno de estos puntos queda registrado como trabajo futuro en `docs/ROADMAP.md` y, si se aborda, irá en su propia spec post-1.0.
