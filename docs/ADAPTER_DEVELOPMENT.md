# Rust Source Adapter Development Guide

MangaX uses explicitly registered, reviewed Rust source adapters implementing the `MangaSource` trait (`src-tauri/src/services/sources/types.rs`).

## Adding a New Adapter

1. Create a module in `src-tauri/src/services/sources/custom/<site_name>.rs`.
2. Implement `#[async_trait] impl MangaSource for MySiteSource`:
   - `id()`, `name()`, `base_url()`, `domains()`, and `allow_subdomains()` (default `false`, exact host match preferred).
   - `can_handle(url)`: validate HTTP/HTTPS, reject embedded credentials, and match the exact allowed host(s).
   - `extract_manga(url)`, `extract_chapters(url_or_external_id)`, and `extract_pages(chapter_url_or_id)`.
3. Use `safe_fetch` from `crate::services::safe_http` with explicit `allowed_domains`, `timeout_ms`, and `max_bytes`.
4. Register the adapter in `trusted_source_adapters()` inside `src-tauri/src/services/sources/custom/mod.rs`. The `SourceRegistry` automatically rejects invalid domains, duplicate IDs, and overlapping domain registrations.
5. Add offline HTML fixtures under `tests/fixtures/` and Rust `#[cfg(test)]` unit tests using `include_str!` to verify metadata, chapter parsing, error handling, and page filtering.
6. Run `npm test` (`cargo test --manifest-path src-tauri/Cargo.toml`) to verify all unit tests pass.
