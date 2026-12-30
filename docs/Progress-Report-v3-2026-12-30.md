# Progress Report v3: DotNetNuke (DNN 10.4.1), SQL Server & VM Optimization

**Date:** 30 December 2026
**Previous status:** v2, 25 December 2026 ([Progress Report v2](Progress-Report-v2-2026-12-25.md))

## Summary

The Rust server now runs **DotNetNuke (DNN Platform 10.4.1)**, one of the largest real-world classic ASP.NET Web Forms CMS applications ever built, directly from its compiled .NET Framework 4.8 DLLs against **SQL Server LocalDB** with no .NET runtime and no Mono.

All five DNN engineering milestones (authenticated sessions, PersonaBar admin & content editing, compiler warning cleanup & release verification, pre-commit audit, and VM performance/memory optimization) are complete:

| Measure | Result |
|---|---|
| Public & signed-in DNN pages (`/`, `/About-Us`, `/Products`, `/News`, `/Contact`, `/Login`) | HTTP 200, markup closely matching IIS Express, 0 unhandled 500s |
| Admin write operations (roles, users, pages, settings, vocabularies, SQL console, edit mode) | 48 of 48 pass |
| File Management (folders, uploads, duplicate check, 10 sort orders, download, rename, search, delete) | 17 of 17 pass |
| HTML module editing (`DNN_HTML`) | Edit, save, and reload verified across server restarts in LocalDB |
| Read-only PersonaBar admin API sweep (205 endpoints vs IIS Express) | 176 identical, 28 same status with dynamic/date/host differences, 1 status diff |
| Live browser tour (`mcp-browser`: public pages, login, PersonaBar panels, search, 404, logout) | 0 console errors, 0 failed network requests, 0 server 500s |
| Release warm page speed (after VM optimization) | 108 to 111 ms anonymous, 194 to 216 ms signed in (**4.3x faster** than initial DNN build) |
| Steady-state working set memory | **304 MB** (down from 737 MB, **-59%**, on par with IIS Express at 277 MB) |
| Build & unit tests (`cargo build`, `cargo build --release`, `cargo test`) | 0 warnings, 23 of 23 unit tests pass |

## From v1 to v2 to v3

| Area | v1 (23 Dec 2026) | v2 (25 Dec 2026) | v3 (30 Dec 2026) |
|---|---|---|---|
| Target apps | Pageless ASP.NET (Hearth CMS, Hearth File Manager) | 31-page classic Web Forms sample (229/229 steps) | Full DotNetNuke (DNN Platform 10.4.1) CMS |
| Database | SQLite (`rusqlite`) | SQLite (`rusqlite`) | SQLite + SQL Server / LocalDB (`System.Data.SqlClient` via Windows ODBC) |
| Dependency loading | Single app DLL | On-demand dynamic loading of pure-C# DLLs from `bin/` | Full multi-assembly DI (`Microsoft.Extensions.*`), MEF, PetaPoco, Serilog, Lucene.NET, Web API |
| HTTP pipeline & auth | Basic `Application_BeginRequest` | Classic page lifecycle, forms auth, master pages, AJAX | Full `IHttpModule` pipeline, URL rewriting, `FormsAuthentication` tickets, PersonaBar APIs, Razor/MVC modules |
| VM execution & memory | Raw IL byte interpreter + basic x86-64 JIT | Virtual dispatch, `finally`, boxing, decimals | Pre-decoded IL (`exec.rs`), call-site caches (`sites.rs`), fast-paths (`quick.rs`), 24-byte `Value`, cycle collector (`shared.rs`) |

## What works in DotNetNuke (DNN 10.4.1)

- **Public site:** Home, About Us, Products, News, Contact, Search Results, and custom 404 Error Page render via `Default.aspx`, dynamic `.ascx` Aperture skins, DDRMenu navigation, and DNN's `UrlRewriteModule`.
- **Authentication & security:** Full `POST /Login` and `Logoff` round-trip with encrypted `.DOTNETNUKE` `FormsAuthentication` cookies (`HttpOnly; SameSite=Lax`), `returnurl` redirects, PBKDF2 / AES / DES / TripleDES crypto, and rejection of tampered, invalid, or missing tickets.
- **PersonaBar & admin panels:** Pages, Recycle Bin, Users, Roles, Site Assets (File Management), Themes, Sites, Admin Logs, Site Settings, Security, SEO, Vocabularies, Connectors, Extensions, Servers, Import/Export, Task Scheduler, Custom CSS, SQL Console, Config Manager, and Prompt all load live data in a real browser.
- **Content editing & persistence:** Editing an `DNN_HTML` module saves a new version to LocalDB (`HtmlText`) and persists across server restarts.
- **File Management:** Creating folders, uploading text and PNG files (with proper `FileStream` flush on `using` dispose and real Windows file locks), sorting via `System.Linq.Queryable` expression trees, downloading exact bytes, renaming, searching, syncing, and deleting all pass.

## What changed in the runtime

**Database & data layer**

- [`src/sqlclient_shim.rs`](../src/sqlclient_shim.rs): Direct Windows `odbc32.dll` FFI shim (`ODBC Driver 17 for SQL Server`, zero external crates) implementing `DbProviderFactories`, `SqlClientFactory`, `SqlConnection`, `SqlCommand` (Text and StoredProcedure), `SqlParameter`, `SqlCommandBuilder.DeriveParameters`, `SqlDataReader` (including `GetSchemaTable` and `NextResult`), `SqlTransaction`, `SqlDataAdapter`, and `SqlDateTime`.
- [`src/petapoco.rs`](../src/petapoco.rs) and `bcl.rs`: `DataSet.ReadXml`, relations, constraints, `DataTable.Load`, real `System.DBNull.Value` singleton, and `SqlException` details.

**VM performance, memory & architecture**

- [`src/exec.rs`](../src/exec.rs), [`src/sites.rs`](../src/sites.rs), [`src/quick.rs`](../src/quick.rs): Pre-decoded IL instruction streams, per-call-site resolution caches, direct fast-paths for frequent framework members, flat non-recursive value stack, and call-site property-field caching.
- [`src/text.rs`](../src/text.rs), [`src/value.rs`](../src/value.rs): Interned names, shared strings, compact object fields fitting one cache line, and 24-byte `Value`.
- [`src/shared.rs`](../src/shared.rs): Request-scoped non-atomic object pointers plus a background cycle collector that frees unreachable reference cycles (cutting per-page memory growth from ~2.4 MB/page to ~0.1 MB/page).
- [`src/vm.rs`](../src/vm.rs), [`src/main.rs`](../src/main.rs): Stopped preloading `bin\roslyn` compiler DLLs, switched `mimalloc` to on-demand memory commit, and improved overload resolution, explicit interface dispatch, and constructed-generic instantiation.

**Expanded .NET Framework & Web Forms shims**

- Added 35 new modules covering `System.Linq.Expressions` / `Queryable` (`linqexpr.rs`), XML DOM & `XmlSerializer` (`dom.rs`, `xmlser.rs`), cryptography (`crypto.rs`), `System.Drawing` (`drawing.rs`), `System.Net.Http` (`nethttp.rs`), regex balancing groups (`netregex.rs`), `System.IO` & compression (`io.rs`, `archive.rs`), reflection & attributes (`reflect.rs`, `attrs.rs`, `typedesc.rs`), threading/tasks (`threads.rs`, `tasks.rs`), DI/MEF (`di.rs`, `mef.rs`), URI/VB/Dynamic (`uri.rs`, `vb.rs`, `dynamic.rs`), and Web Forms pipeline (`webforms/config.rs`, `membership.rs`, `routing.rs`, `razor.rs`, rewritten `webforms/client/ajax.js`).

## Speed and memory (release build vs IIS Express)

Measured back to back on the same machine, DNN folder, and LocalDB database (8 to 10 warm requests per page):

| Request / Metric | Rust v3 (initial) | Rust v3 (optimized) | IIS Express (reference) |
|---|---|---|---|
| `/` anonymous (median / p95) | 470 / 496 ms | **111 / 126 ms** | 16 / 29 ms |
| `/News` anonymous (median / p95) | 380 / 402 ms | **108 / 140 ms** | 15 / 30 ms |
| `/` signed in (median / p95) | 925 / 1081 ms | **216 / 224 ms** | 27 / 61 ms |
| `/About-Us`, `/Products`, `/News`, `/Contact` signed in | 826 to 856 ms | **194 to 204 ms** | 24 to 25 ms |
| Page details API (median / p95) | 333 / 424 ms | **63 / 79 ms** | 16 / 19 ms |
| Static file (median / p95) | 0 / 15 ms | **0 / 1 ms** | 0 / 1 ms |
| Server start to first page | 6.5 s | **3.0 to 3.8 s** | 19.8 s (cold compile) |
| Working set memory after benchmark | 737 MB | **304 MB** | 277 MB |
| Private memory after benchmark | 945 MB | **363 MB** | 262 MB |

## Regression checks

- **`cargo build` and `cargo build --release`:** 0 warnings.
- **`cargo test`:** 23 of 23 unit tests pass.
- **Classic Web Forms sample (`sample/Full-Classic-ASP.NET-WebForms`):** 125,805 of 125,844 lines match live ASP.NET (differences are local date format and `/` vs `/Default.aspx`); `/Framework/Dependencies.aspx` matches IIS Express line-for-line (490 lines).
- **Hearth File Manager (`--smoke`, tested on copies):** Identical responses to v2, with file timestamps now properly reported in UTC instead of local time marked as UTC.

## Known limits

- **Speed vs IIS:** Signed-in DNN pages are still about 8x slower than IIS Express (~200 ms vs ~25 ms) because IIS runs JIT-compiled machine code while DNN executes in the interpreter. Pushing below 100 ms requires expanding native x86-64 JIT compilation (`jit.rs`) to hot methods.
- **Not implemented yet:** Outbound `WebRequest.Create` calls, `DirectoryInfo.GetAccessControl`, full Windows culture list (20 cultures vs 573 on Windows), and `TestUrlRewrite` with partially unencoded URLs.
- **Platform:** Tested on Windows; `sqlclient_shim.rs` currently uses Windows `odbc32.dll`, and Unicode normalization is Windows-only.
- **Minor differences:** HTML Editor Manager opens with HTTP 200 but differs from IIS in some lines; saved responses in `tests/webforms/reference` need re-recording to include the new `Dependencies.aspx` menu item.

## Next steps

1. Expand lazy x86-64 JIT compilation (`jit.rs`) for hot CIL methods to bring signed-in DNN pages under 100 ms.
2. Cache call-site lookups for less-frequent framework shims and tune worker thread count.
3. Re-record `tests/webforms/reference` snapshots including `/Framework/Dependencies.aspx`.
4. Add Linux/macOS ODBC or TDS support for `System.Data.SqlClient`.
