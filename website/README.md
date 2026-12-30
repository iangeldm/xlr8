<div align="center">

<img src="public/icon.svg" width="112" height="112" alt="xlr8 logo">

# xlr8

### Landing page y documentación oficial de xlr8 — la terminal todo en uno, acelerada por GPU y escrita en Rust

[![Website CI](https://github.com/iangeldm/xlr8/actions/workflows/website-ci.yml/badge.svg?branch=main)](https://github.com/iangeldm/xlr8/actions/workflows/website-ci.yml)
[![Astro](https://img.shields.io/badge/Astro-7-BC52EE?logo=astro&logoColor=white)](https://astro.build/)
[![Tailwind CSS](https://img.shields.io/badge/Tailwind_CSS-4-38B2AC?logo=tailwindcss&logoColor=white)](https://tailwindcss.com/)
[![TypeScript](https://img.shields.io/badge/TypeScript-6-3178C6?logo=typescript&logoColor=white)](https://www.typescriptlang.org/)
[![Licencia MIT](https://img.shields.io/badge/c%C3%B3digo-MIT-000000)](LICENSE)

[**Ver el sitio**](https://xlr8-terminal-website.vercel.app) &nbsp;•&nbsp;
[**Repositorio de xlr8**](https://github.com/iangeldm/xlr8) &nbsp;•&nbsp;
[**Changelog**](CHANGELOG.md) &nbsp;•&nbsp;
[**Guía de contribución**](CONTRIBUTING.md)

<img src="public/preview.png" alt="Vista previa del sitio oficial de xlr8" width="880">

</div>

---

## Qué es

Es el sitio web oficial de [**xlr8**](https://github.com/iangeldm/xlr8): la
landing page del producto y su documentación, publicados como sitio estático.
Presenta qué resuelve **xlr8** —bloques de comandos, editor multilínea, git,
explorador de archivos, navegador integrado y estadísticas de uso de agentes de
IA en una sola app local— y concentra las guías de instalación, configuración y
uso diario.

- **Arquitectura modular por features**: `src/features/landingpage/` y
  `src/features/documentation/` encapsulan su propia lógica, datos y vistas.
  Dentro de cada feature, `components/` solo se importa en `sections/` y solo
  `sections/` entra en `src/pages/`, dejando cada página como una lista limpia
  de secciones.
- **Utilidades globales de cliente**: `src/libs/` centraliza helpers ligeros
  para el DOM (`$`, `$opt`, `$$`, eventos y observers), portapapeles
  (`copyToClipboard`) y almacenamiento local (`storage.ts`), evitando llamadas
  directas a `document.querySelector` en archivos `.astro`.
- **Una sola fuente de identidad y SEO**: `src/config/site.ts` (`SITE`)
  concentra metadatos, enlaces, Open Graph, JSON-LD, `manifest.webmanifest`,
  `robots.txt` y `sitemap.xml`.
- **Sitio 100 % estático**: generado en build time con Astro, sin backend propio
  y listo para desplegar en Vercel o cualquier CDN estático.

## Stack

Construido con [Astro](https://astro.build/) en modo `output: "static"` y
[TypeScript](https://www.typescriptlang.org/) en modo estricto. Los estilos usan
[Tailwind CSS](https://tailwindcss.com/) 4 vía `@tailwindcss/vite`, el formato
corre con [Prettier](https://prettier.io/) (con plugins para Astro, orden de
imports y clases de Tailwind) y la calidad de código con
[ESLint](https://eslint.org/) en configuración plana (`eslint.config.mjs`).

## Empezar

Requisitos:

- **Node.js** ≥ 26.13.0 (ver [`.nvmrc`](.nvmrc))
- **pnpm** ≥ 12.18.0 (el repo fija `pnpm@12.30.1` vía `packageManager`)

```bash
git clone https://github.com/iangeldm/xlr8.git
cd xlr8/website
cp .env.example .env
pnpm install
pnpm dev
```

El sitio queda disponible en `http://localhost:4321`.

| Comando               | Qué hace                                  |
| --------------------- | ----------------------------------------- |
| `pnpm dev`            | Servidor de desarrollo                    |
| `pnpm build`          | Build de producción (estático) en `dist/` |
| `pnpm preview`        | Sirve el build de producción localmente   |
| `pnpm sync`           | Sincroniza los tipos generados de Astro   |
| `pnpm check`          | `astro check`: tipos y archivos `.astro`  |
| `pnpm eslint`         | Lint sobre todo el proyecto               |
| `pnpm test`           | Pruebas de la lógica de la demo           |
| `pnpm prettier`       | Formatea el código                        |
| `pnpm prettier:check` | Verifica el formateo sin escribir         |

CI (`../.github/workflows/website-ci.yml`) corre `check`, `eslint` y
`prettier:check` en paralelo, y luego `build`, en cada push y pull request a
`main`.

## Estructura

```text
website/
├── public/                   Favicons, brand/logo.png y opengraph-image.png
│   ├── brands/               Logos oficiales de herramientas (Claude, Codex, pnpm, PowerShell)
│   └── file-icons/           Iconos de archivos y carpetas de xlr8 (variantes clara y oscura)
├── src/
│   ├── components/seo/       BaseHead.astro y JsonLd.astro
│   ├── config/site.ts        SITE: identidad, enlaces y configuración SEO
│   ├── config/benchmarks.json  Cifras medidas; las escribe ../scripts/bench-web.mjs
│   ├── config/themes.json      Temas de la app; los copia ../scripts/themes-web.mjs
│   ├── features/
│   │   ├── documentation/    components/ y sections/ de la documentación
│   │   └── landingpage/      components/ y sections/ de la landing page
│   │       └── components/terminal-demo/  Demo interactiva de xlr8 (mosaico, Source Control, Project, agentes)
│   ├── layouts/Layout.astro  Layout raíz, metadatos y JSON-LD
│   ├── libs/                 dom.ts, clipboard.ts, storage.ts y seo.ts
│   ├── pages/                Rutas públicas, manifest, robots.txt y sitemap.xml
│   └── styles/global.css     Entrada global de Tailwind CSS 4
├── AGENTS.md                 Convenciones de arquitectura y desarrollo
├── astro.config.mjs          Configuración de Astro y Tailwind
├── eslint.config.mjs         Configuración plana de ESLint
└── tsconfig.json             TypeScript estricto y alias @/*
```

## Documentación

| Documento                                  | Contenido                                       |
| ------------------------------------------ | ----------------------------------------------- |
| [`AGENTS.md`](AGENTS.md)                   | Arquitectura por features, `src/libs/` y reglas |
| [`CHANGELOG.md`](CHANGELOG.md)             | Historial de versiones                          |
| [`CONTRIBUTING.md`](CONTRIBUTING.md)       | Cómo contribuir y validaciones locales          |
| [`SECURITY.md`](SECURITY.md)               | Política de seguridad y reporte de fallos       |
| [`LICENSE-CONTENT.md`](LICENSE-CONTENT.md) | Condiciones de uso de textos y marca            |

## Support the project

[![Buy Me a Coffee](https://img.shields.io/badge/Buy%20Me%20a%20Coffee-Support%20xlr8-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/iangeldm)

## Licencias

- Código: [MIT](LICENSE), con derechos de [Verlun](https://verlun.com).
- Contenido editorial y marca de **xlr8**: ver [LICENSE-CONTENT.md](LICENSE-CONTENT.md).
- Marcas y logotipos de terceros: conservan sus respectivas licencias.

## Author

**Angel De La Torre**

- GitHub: [@iangeldm](https://github.com/iangeldm)
- LinkedIn: [@iangeldm](https://www.linkedin.com/in/iangeldm)
- X: [@iangeldm](https://x.com/iangeldm)
- Website: [angeldm.dev](https://angeldm.dev)

---

<div align="center">

If anything in this repo helped you, leave a star ⭐

A project by [Angel DM](https://angeldm.dev)

<a href="https://verlun.com">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="../assets/logo/verlun-signature-dark.svg">
    <img src="../assets/logo/verlun-signature-light.svg" width="136" height="48" alt="Developed by Verlun">
  </picture>
</a>

</div>
