# SPEC 41 — Registro de hallazgos

> Acompaña a [`41-revision-de-codigo.md`](41-revision-de-codigo.md). Cada hallazgo lleva número, archivo, tipo, descripción, resultado y commit.

## Punto de partida (v1.15.0, `05d59d1`)

Recuentos de un script que quita comentarios y cadenas, busca los patrones y descarta lo que está bajo `#[cfg(test)]`.

| Dato | Valor |
| --- | --- |
| Archivos `.rs` en `src/` · líneas | 392 · 242.321 |
| Tests | 1.864 |
| Funciones de 200 líneas o más | 58 |
| Funciones de más de 300 líneas en `src/app.rs` y `src/app/` | 8 |
| Marcas `dead_code` fuera de tests | 169 |
| `unwrap()`, `expect()` y `unreachable!` fuera de tests | 5 (más otros 5 en `src/scm/testutil.rs`, que solo se compila en los tests) |
| `src/app.rs` | 12.036 líneas |
| Binario (Windows) | 46.048.768 bytes |

## Cobertura

| Módulo | Líneas | Revisado | Hallazgos |
| --- | --- | --- | --- |

## Hallazgos

| N.º | Archivo | Tipo | Descripción | Resultado | Commit |
| --- | --- | --- | --- | --- | --- |
