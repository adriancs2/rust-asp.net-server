# Rust-ASP.NET Server

**A cross-platform ASP.NET Web Forms (.NET Framework 4.8) web server and multi-site hosting manager written in pure Rust, running compiled `.dll` applications without .NET Framework, .NET Core, or Mono.**

Powered by [rusthttp](https://github.com/adriancs2/rusthttp) (zero-dependency synchronous HTTP/1.1 server) and a custom ECMA-335 CIL runtime + hand-written x86-64 JIT compiler.

---

## How Can a Compiled .NET Framework `.dll` Run in Rust?

Every .NET Framework application (C#, VB.NET, F#) compiles down to **CIL (Common Intermediate Language)** inside its `.dll` file. CIL is defined by the open **ECMA-335** specification: a compact, stack-based bytecode (not yet CPU machine instructions).

Although the full ECMA-335 spec has around 220 opcodes, many are short-form aliases for the same operation. In practice, roughly **50 to 80 core instructions** cover almost all real-world C# code, all following the same simple pattern: **push, pop, operate, jump**.

Rust can parse the PE headers and CLI metadata tables directly out of the `.dll` and extract each method's raw IL bytecode. From there, there are three ways to turn those bytes into real CPU execution:

1. **Interpreter:** Read each IL byte in a loop and execute the matching Rust logic.
2. **JIT (Just-In-Time) Compilation:** Translate hot IL bytes into native CPU machine code in executable RAM at runtime.
3. **AOT (Ahead-Of-Time) Compilation:** Translate IL bytes into a standalone native executable before deployment.

This project implements **both an Interpreter and a hand-written x86-64 JIT compiler**, selectable per website right from the admin UI.

---

### How the Interpreter Works

The interpreter maps each IL byte to a small block of Rust code (inside a `match` statement) that performs the exact effect defined by ECMA-335 on an in-memory `stack` and `locals` array.

**3 real mappings straight from [`src/vm.rs`](src/vm.rs):**

1. **Byte `0x17` (`ldc.i4.1`):** Push the integer `1` onto the stack.
   ```rust
   0x17 => stack.push(Value::I4(1)),
   ```
2. **Byte `0x58` (`add`):** Pop two values, add them, and push the result.
   ```rust
   0x58 => {
       let b = pop(&mut stack)?;
       let a = pop(&mut stack)?;
       stack.push(Value::I4(a.as_i32().wrapping_add(b.as_i32())));
   }
   ```
3. **Byte `0x72` (`ldstr <4-byte token>`):** Read the next 4 bytes as a metadata token, look up the UTF-16 string in the DLL's `#US` heap, and push it.
   ```rust
   0x72 => {
       let tok = read_u32(code, &mut pc);
       stack.push(Value::Str(self.asm.read_user_string(tok)));
   }
   ```

#### Full trace of `return 1 + 2;`
Inside a compiled `.dll`, `return 1 + 2;` is just **4 bytes**: `[0x17, 0x18, 0x58, 0x2A]`.

The interpreter loops over those 4 bytes:
1. Reads `0x17` -> `stack` becomes `[1]`
2. Reads `0x18` -> `stack` becomes `[1, 2]`
3. Reads `0x58` -> pops `2` and `1`, computes `1 + 2` in Rust, `stack` becomes `[3]`
4. Reads `0x2A` (`ret`) -> pops `3` and returns `Value::I4(3)` to the caller

That is the entire core of a bytecode interpreter: a `while` loop reading one byte at a time, matching the opcode, and updating a `Vec<Value>` stack.

---

### How the Native x86-64 JIT Works

Instead of running a `while` / `match` loop on every call, [`src/jit.rs`](src/jit.rs) translates IL bytecode **once** into raw x86-64 CPU machine instructions, writes them into executable memory (`VirtualAlloc` on Windows / `mmap` on Linux and macOS), and calls the address directly as a native function pointer:

```text
IL bytecode              ->  x86-64 assembly    ->  Raw CPU bytes
0x17 (ldc.i4.1)          ->  mov eax, 1         ->  B8 01 00 00 00
0x18 (ldc.i4.2)          ->  mov ebx, 2         ->  BB 02 00 00 00
0x58 (add)               ->  add eax, ebx       ->  01 D8
0x2A (ret)               ->  ret                ->  C3
```

---

### Handling External Libraries (`System.Web`, `Newtonsoft.Json`, `SQLite`) via Shims

The VM executes your application's own compiled `.dll` directly. When your code calls external .NET libraries (`System.Web`, `System.IO`, `Newtonsoft.Json`, `System.Data.SQLite`, etc.), there is no .NET Framework installed on the host.

Instead of trying to load Microsoft's `mscorlib.dll` or Windows-only native interop DLLs, the VM intercepts external method calls and routes them to native Rust **shims** ([`src/shims.rs`](src/shims.rs) and [`src/sqlite_shim.rs`](src/sqlite_shim.rs)):

| .NET Call | Native Rust Backing |
|---|---|
| `System.Web` (`HttpContext`, `Request`, `Response`, `IHttpModule`, Cookies, Static Files) | `rusthttp` |
| `Newtonsoft.Json` (`JsonConvert`, `JObject`, `JToken`) | `serde_json` |
| `System.Data.SqlClient` (`SqlConnection`, `SqlCommand`, `SqlDataReader`, Stored Procs) | Windows `odbc32.dll` & Linux `unixODBC` (`libodbc.so.2` + `msodbcsql18`) |
| `System.Data.SQLite` (`SQLiteConnection`, `SQLiteCommand`, `SQLiteDataReader`, `DataTable`) | `rusqlite` (bundled SQLite) |
| `System.Text.RegularExpressions` (`Regex`, `MatchEvaluator`) | `regex` |
| `System.Security.Cryptography` (`SHA256`, `AES`, `DES`, `Rfc2898DeriveBytes`, `RandomNumberGenerator`) | `sha2`, `sha1`, `aes`, `pbkdf2`, `hmac`, `rand` |

---

## Architecture Overview

The system is split into two parts, mirroring IIS + ASP.NET:

```text
HTTP Traffic (Port 8080)                  Web Admin UI (Port 9090)
        │                                          │
        ▼                                          ▼
┌──────────────────────────────────────────────────────────┐
│              rust-aspnet-manager (IIS-alike)             │
│  Host-header reverse proxy · App Pool supervisor         │
│  Zero-downtime recycle · File-drop auto-reload · Logs    │
└───────┬────────────────────┬────────────────────┬────────┘
        │                    │                    │
        ▼                    ▼                    ▼
  [App Pool 1]         [App Pool 2]         [Static Site]
  Pageless .NET DLL    Classic .aspx App    HTML + Wasm
  (JIT or Interpreter) (ViewState/PostBack) (Served directly)
```

---

## Progress Reports & Milestones

| Milestone | Date | Summary |
|---|---|---|
| **v1** | 23 Dec 2026 | Initial release: ECMA-335 CIL interpreter + x86-64 JIT, Pageless ASP.NET Web Forms ([`sample/pageless-asp.net-webforms`](sample/pageless-asp.net-webforms), Hearth CMS & Hearth File Manager), basic `.aspx` proof of concept, and multi-site server manager ([initial commit](https://github.com/adriancs2/rust-asp.net-server/commit/21219f3)). |
| **v2** | 25 Dec 2026 | Full Classic ASP.NET Web Forms control set (31-page sample, 229/229 browser steps matching real ASP.NET) and dynamic on-demand loading of C# dependency DLLs from `bin/` ([Progress Report v2](docs/Progress-Report-v2-2026-12-25.md)). |
| **v3** | 30 Dec 2026 | Real-world **DotNetNuke (DNN 10.4.1)** CMS running cross-platform on **Windows & Ubuntu Linux** (without .NET Framework, Windows, or IIS) against SQL Server, with login/logoff, PersonaBar, 48/48 admin writes, HTML editing, file management, 4.3x VM speedup, and 59% memory reduction down to ~304 MB ([Progress Report v3](docs/Progress-Report-v3-2026-12-30.md)). |

### v3 (30 December 2026): Cross-Platform DotNetNuke (DNN 10.4.1), SQL Server & VM Optimization

The server now runs **DotNetNuke (DNN Platform 10.4.1)** directly from its compiled `.NET Framework 4.8` DLLs on both **Windows and Ubuntu Linux** (with or without Windows, no IIS, no iisexpress, and with zero .NET runtime or Mono):

- Public pages, FormsAuthentication login/logoff, PersonaBar admin panels, Activity Feed / Friends / Messages, **48/48** admin write operations, **17/17** File Management checks, and persistent `DNN_HTML` editing all pass with 0 unhandled 500s.
- Added a cross-platform ODBC `System.Data.SqlClient` shim (Windows `odbc32.dll` + Linux dynamic `libodbc.so.2` / `ODBC Driver 18 for SQL Server`), Linux path normalization and case-insensitive file/static resolution, `IHttpModule` pipeline, `System.Linq.Expressions` interpreter, `System.Drawing`, XML DOM/`XmlSerializer`, and 30+ expanded BCL/Web Forms modules.
- Rebuilt the interpreter around pre-decoded IL (`exec.rs`), call-site caches (`sites.rs`), fast-paths (`quick.rs`), 24-byte `Value`, and a background cycle collector (`shared.rs`), cutting warm signed-in DNN pages from ~850 ms to ~200 ms (**4.3x faster**) and working set memory from 737 MB to **304 MB** (**-59%**, ~318 MB RSS on Ubuntu Linux).

Full details: [Progress Report v3](docs/Progress-Report-v3-2026-12-30.md)

### v2 (25 December 2026): Classic Web Forms

The server now runs a full classic `.aspx` application from its compiled DLL. A new 31-page sample covers the classic control set, and an automatic runner compares this server with real ASP.NET:

- **229 of 229** scripted browser steps produce matching HTML, with no missing shims.
- Master pages, user controls, templates, data binding, view state, login controls and `UpdatePanel` all work.
- The VM gained virtual dispatch, `finally` blocks, full numeric types and correct boxing.
- Web Parts editing, databases other than SQLite, mail and themes are not supported yet.

Full details: [Progress Report v2](docs/Progress-Report-v2-2026-12-25.md)

### v1 (23 December 2026): Initial release

- ECMA-335 metadata reader, CIL interpreter and x86-64 JIT compiler.
- Pageless ASP.NET Web Forms applications: included demo suite ([`sample/pageless-asp.net-webforms`](sample/pageless-asp.net-webforms)), Hearth CMS, and Hearth File Manager.
- Classic `.aspx` proof of concept with `TextBox`, `Button` and `Label`.
- Multi-site manager with a web admin UI.

Recorded in the [initial commit](https://github.com/adriancs2/rust-asp.net-server/commit/21219f3).

---

## What Works Today

- **Pageless ASP.NET Web Forms (.NET 4.8):** Full support for real production apps built with the [Pageless ASP.NET Web Forms Architecture](https://adriancs.com/complete-architecture-reference-for-pageless-asp-net-web-forms-in-md-markdown-format) (`Global.asax.cs` routing, `HttpContext.Current`, `Newtonsoft.Json`, `System.Data.SQLite`, `DataTable`, reflection, PBKDF2 auth, static assets). Includes the self-contained [`sample/pageless-asp.net-webforms`](sample/pageless-asp.net-webforms) CMS demo suite, and we have successfully run two open-source Pageless ASP.NET Web Forms applications:
  - [Hearth CMS](https://github.com/ASP-NET-Web-Forms-Club/Hearth-CMS)
  - [Hearth File Manager](https://github.com/ASP-NET-Web-Forms-Club/Hearth-File-Manager)
- **Classic `.aspx` Web Forms:** Runs [`sample/Full-Classic-ASP.NET-WebForms`](sample/Full-Classic-ASP.NET-WebForms), a 31-page admin site that uses the classic control set with compiled C# code-behind: nested master pages, `.ascx` user controls, custom server controls, templates, data binding, view state, control state, `GridView`, `DetailsView`, `FormView`, `ListView`, `DataGrid`, `Repeater`, `DataList`, data sources, validators, `Menu`, `TreeView`, `Wizard`, `Calendar`, the login controls with membership providers, `UpdatePanel`, and Web Parts in browse mode. See [Web Forms coverage](#web-forms-coverage).
- **Multi-Site Server Manager & Web Admin UI:** IIS-style dashboard to host multiple websites simultaneously with Host-header routing, isolated App Pools, per-site **Interpreter vs. JIT** engine selection, one-click **Start / Stop / Restart / Zero-Downtime Recycle**, live log streaming, and automatic file-drop reload.
- **Static & Wasm Sites:** Serves pure HTML/CSS/JS/WebAssembly sites with automatic `index.html` resolution, `ETag`, `304 Not Modified`, and byte-range support.

---

## Quick Start

### 1. Run a single ASP.NET site directly (Worker)
```bash
cargo run -- "/path/to/your/aspnet-site" 5053
```
Optional flags:
- `--jit`: Enable the hand-written x86-64 JIT compiler for eligible CIL methods.
- `--jit-demo`: Dump generated x86-64 machine code hex bytes and benchmark Interpreter vs. JIT.
- `--smoke`: Run built-in socket-free HTTP smoke tests against the loaded `.dll`.

### 2. Run the Multi-Site Server Manager
Launch `rust-aspnet-manager` to start both the reverse proxy (`http://127.0.0.1:8080/`) and the Web Admin UI (`http://127.0.0.1:9090/`):
- Add websites through the **+ Add Website** button (saved to `sites.json`).
- Use `.localhost` subdomains (e.g., `files.localhost`, `cms.localhost`, `webforms.localhost`) for zero-config local virtual hosting.

---

## Scope, Reality Check & Roadmap

The hardest architectural foundation (PE/CLI metadata loading, CIL VM, x86-64 JIT, native shims, SQLite, and multi-site App Pool hosting) is already working. What remains for broader classic Web Forms compatibility is mostly volume rather than mystery:

- **Straightforward to expand:** additional BCL shims as real apps hit them. The VM reports the exact missing `Namespace.Type::Method` automatically, and the coverage runner lists every one it finds in a single pass.
- **Not supported yet:** Web Parts design, catalog, edit and connect modes; `AccessDataSource`; `SqlDataSource` with databases other than SQLite; sending mail; callbacks (`ICallbackEventHandler`, `TreeView` populate-on-demand); themes and skins; output caching; C# lambdas inside markup expressions.
- **Different by design:** `__VIEWSTATE` is a signed private format, not binary-compatible with `ObjectStateFormatter`, and its key lives in memory, so a server restart invalidates open forms.

---

## Web Forms coverage

```powershell
.\tools\run-coverage.ps1
```

One command builds the sample with MSBuild, builds the server, replays every browser session in [`tests/webforms/scenarios.json`](tests/webforms/scenarios.json) against both this server and real ASP.NET, and writes [`reports/webforms-coverage.md`](reports/webforms-coverage.md). A missing shim never stops the run. The report lists:

1. Missing shims, with the scenario that first reached each one.
2. Properties that markup sets but no Rust code reads.
3. External .NET members that the DLL references but no scenario exercises.
4. Every line that differs from real ASP.NET.
5. Every control class in `System.Web` and `System.Web.Extensions`, and whether the sample uses it.

The reference is a live ASP.NET host (`-Reference http://localhost:8091` by default). Its responses are saved in `tests/webforms/reference`, so later runs work on machines without .NET. The comparison ignores whitespace, attribute order, opaque values (view state, event validation, resource URLs) and the text of the postback, `TreeView` and `Menu` client scripts, because this server ships its own.

| Part | Source |
|---|---|
| Class metadata exported from the real assemblies (types, properties, defaults, enums) | [`src/webforms/types.txt`](src/webforms/types.txt), [`tools/export-framework-types.ps1`](tools/export-framework-types.ps1) |
| Markup parser and C# markup expressions | [`parser.rs`](src/webforms/parser.rs), [`expr.rs`](src/webforms/expr.rs) |
| Page lifecycle, control tree, view state | [`page.rs`](src/webforms/page.rs), [`tree.rs`](src/webforms/tree.rs), [`state.rs`](src/webforms/state.rs) |
| Controls | [`render.rs`](src/webforms/render.rs), [`data.rs`](src/webforms/data.rs), [`nav.rs`](src/webforms/nav.rs), [`login.rs`](src/webforms/login.rs) |
| Base class library | [`bcl.rs`](src/bcl.rs), [`format.rs`](src/format.rs), [`decimal.rs`](src/decimal.rs) |

`RUST_ASPNET_TRACE=1` prints the managed call chain of every error.

---

## Insights: Bytecode Is Not Ecosystem Lock-In

One of the biggest takeaways from this experiment is that **compiled IL bytecode is not locked to any single runtime or operating system**.

ECMA-335 CIL is an open, simple, portable instruction set. Once your code is compiled into a `.dll`, it is no longer trapped inside Windows IIS or Microsoft's .NET runtime: any language (like Rust) can read those bytes, interpret or JIT-compile them directly to native CPU instructions, and supply native shims for the surrounding libraries. The runtime is replaceable; only the high-level language and its proprietary libraries create ecosystem lock-in.

**What this also shows about modern .NET (.NET 8 / .NET 10):** Since Rust can already run `.NET Framework 4.8` Pageless Web Forms `.dll`s by interpreting IL and shimming the BCL from scratch, the gap to doing the same on modern .NET 8/10 could be even smaller: modern .NET already provides the CLR, JIT, and standard library out of the box, leaving mainly `System.Web` to fill in.

---

## Project Status

This project is an **experimental proof of concept** demonstrating that compiled `.NET Framework 4.8` web applications (especially Pageless Web Forms) can run natively across Windows, Linux, and macOS in a single standalone Rust binary with zero .NET runtime installed.
