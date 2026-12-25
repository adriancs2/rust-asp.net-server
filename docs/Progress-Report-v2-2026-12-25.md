# Progress Report v2: Classic ASP.NET Web Forms

**Date:** 25 December 2026
**Previous status:** v1, 23 December 2026 ([initial commit](https://github.com/adriancs2/rust-asp.net-server/commit/21219f3))

## Summary

The Rust server now runs a full classic ASP.NET Web Forms application from its compiled .NET Framework 4.8 DLL, with no .NET runtime.

The proof is a new 31-page sample that runs on both real ASP.NET and this server. A test runner replays the same browser sessions on both and compares the HTML:

| Measure | Result |
|---|---|
| Scripted browser steps that match real ASP.NET | 229 of 229 |
| Response lines that match | 124,568 of 124,568 |
| Missing shims found | 0 |
| Markup properties that are accepted but ignored | 0 |
| .NET members referenced by the sample DLL that ran | 570 of 585 |
| Concrete control classes declared in the sample's markup | 109 of 142 |

These numbers cover what the sample uses. They do not mean that every Web Forms application will run. See [Known limits](#known-limits).

## From v1 to v2

| Area | v1 | v2 |
|---|---|---|
| Server controls | `TextBox`, `Button`, `Label` | The classic control set (listed below) |
| Page model | One page, `Page_Load` and `OnClick` | Full lifecycle, nested master pages, user controls, custom controls, templates |
| Inline code | Not supported | `<%= %>`, `<%: %>`, `<%# %>`, `<%$ %>` and `<% %>` blocks |
| View state | Control text as unsigned JSON | Signed state for the whole control tree, plus control state |
| Control IDs | Plain ID | `ctl00$...` naming and predictable client IDs |
| Dependency DLLs | Single application DLL only | Dynamic on-demand loading of C# class library DLLs from `bin/` (direct and transitive) |
| Verification | Manual | Automatic comparison with real ASP.NET |

## The sample application

[`sample/Full-Classic-ASP.NET-WebForms`](../sample/Full-Classic-ASP.NET-WebForms) is a small admin site written as a target for the shims. Every page has compiled C# code-behind. The layout comes from `Site.Master`, and Font Awesome is hosted locally.

| Section | What it covers |
|---|---|
| Standard | Buttons, text boxes in every mode, lists, panels, `MultiView`, `Table`, `ImageMap`, `AdRotator`, `Xml`, `Calendar`, `Wizard`, `FileUpload` |
| Data | `GridView`, `DetailsView`, `FormView`, `Repeater`, `DataList`, `ListView`, `DataPager`, `DataGrid`, and the Object, SQL (SQLite), XML, LINQ and site map data sources |
| Validation | All validators, validation groups, `ValidationSummary` |
| Navigation | `Menu`, `SiteMapPath`, `TreeView` |
| Login | `Login`, `LoginView`, `LoginStatus`, `CreateUserWizard`, `ChangePassword`, `PasswordRecovery`, with custom membership and role providers |
| AJAX | `ScriptManager`, `UpdatePanel`, `UpdateProgress`, `Timer` |
| HTML controls | HTML elements that run on the server |
| Web Parts | `WebPartManager` and `WebPartZone` in browse mode |
| Framework | Page lifecycle, all state stores, cross-page posting, `Server.Transfer`, custom server controls, inline expressions, base class library calls, and dynamic dependency DLLs (`sample-dependency1` and `sample-dependency2`) |

## What changed in the runtime

**CIL virtual machine**

- Virtual and interface method dispatch, including explicit interface implementations.
- `finally`, `rethrow` and typed `catch` blocks.
- 32-bit, 64-bit, floating-point and `decimal` arithmetic with .NET formatting.
- `ref` and `out` arguments across calls, struct copy semantics, boxing, multicast delegates and iterators.
- Boxed `0` and `false` are no longer treated as `null`.
- Dynamic on-demand loading of dependency `.dll` files from `bin/` via `AssemblyRef` metadata, with per-frame assembly token resolution, cross-assembly inheritance, structs, delegates, exceptions, static constructors, and lazy x86-64 JIT compilation for eligible dependency methods. Framework and shimmed libraries (`mscorlib`, `System.*`, `Microsoft.*`, `Newtonsoft.Json`, `System.Data.SQLite`) keep using their native Rust shims.

**Web Forms engine**

- A parser for `.aspx`, `.ascx` and `.master` files, and a small C# interpreter for code inside markup.
- Class data for 1,311 framework types, exported from the real assemblies. Property types, defaults, enums and inheritance come from this data rather than from hand-written guesses.
- Session, application state, cache, cookies, forms authentication, URL authorization, request validation and event validation.
- Original client scripts for postbacks, validation, menus, trees and partial page updates.

**Base class library**

- Collections, LINQ, strings, dates, regular expressions, XML, JSON, `DataTable` and `DataView`, among others.

**JIT compiler**

- Fixed a v1 bug. A method such as `c => c` on a string was compiled as integer code and returned a number. The JIT now accepts only methods whose values are all 32-bit integers, with strings allowed as arguments.

## The A-to-Z runner

```powershell
.\tools\run-coverage.ps1
```

The script builds the sample and the server, replays every scenario on both hosts, and writes [`reports/webforms-coverage.md`](../reports/webforms-coverage.md). It takes about 50 seconds. A missing shim is recorded and the run continues, so one run finds every gap the scenarios reach. The report lists:

1. Missing shims, and where each was first needed.
2. Properties that markup sets but no Rust code reads.
3. .NET members that the DLL references but no scenario reaches.
4. Every line that differs from real ASP.NET.
5. Every control class, and whether the sample uses it.

Responses from real ASP.NET are saved in `tests/webforms/reference`, so the comparison also works on a machine without .NET.

### What the comparison ignores

- Whitespace and attribute order.
- View state, event validation and resource URLs, which are opaque values.
- The text of the postback, `TreeView`, `Menu` and Web Parts scripts, because this server ships its own, and how statements are grouped into `<script>` elements.
- The layout of error pages. Only the status and the start of the message are compared.

### Other checks

- The same 229 steps also pass with the JIT enabled, and with missing shims set to fail the request.
- Partial updates, client-side validation, menus and tree toggling were checked by hand in a browser.
- The pageless [Hearth File Manager](https://github.com/ASP-NET-Web-Forms-Club/Hearth-File-Manager) smoke test gives the same output as v1, except that one Boolean in its JSON is now correctly `false` instead of `0`.
- Everything here was tested on Windows. The new Web Forms engine has not yet been run on Linux or macOS.

## Known limits

**Not supported yet**

- Native / P/Invoke (`DllImport`) dependency DLLs and unshimmed `.NET Framework` BCL methods. Pure managed C# class library DLLs in `bin/` now load and run dynamically (including transitive dependencies, demonstrated by `sample-dependency1` and `sample-dependency2` on `Framework/Dependencies.aspx`), while `System.*`, `Microsoft.*`, `Newtonsoft.Json`, and `System.Data.SQLite` use Rust shims. Any `.NET Framework` library method not yet shimmed fails with an error naming the missing `Namespace.Type::Method` so it can be added one by one.
- Web Parts design, catalog, edit and connect modes. Personalization has not been tested.
- `SqlDataSource` with databases other than SQLite, and `AccessDataSource`.
- Sending mail.
- Client callbacks (`ICallbackEventHandler`, `TreeView` populate-on-demand).
- `TreeView` connecting lines, themes and skins, and output caching.
- C# lambdas inside markup expressions. Lambdas in code-behind work.

**Different from ASP.NET**

- `__VIEWSTATE` uses its own signed format, not the `ObjectStateFormatter` format.
- The signing key lives in memory. After a restart, open forms fail validation and users must sign in again.

**Not proven**

- 15 .NET members that the sample references are never reached by a scenario. The coverage report names them.
- 33 control classes do not appear in the sample's markup. Of these, 16 are base or container classes such as `GridViewRow`, 14 belong to Web Parts, and the other three are `AccessDataSource`, `ModelErrorMessage` and `HtmlElement`.
- Controls and properties outside the sample may have gaps. The runner finds a gap only when a page or scenario uses the feature.

## Next steps

1. Run more existing Web Forms applications and third-party C# class libraries, adding missing `.NET Framework` BCL and `System.*` shims one by one and capturing each gap as a new scenario.
2. Run the coverage suite on Linux and macOS with the saved responses.
3. Add database providers beyond SQLite.
4. Make the signing key configurable, so that restarts keep sessions and forms valid.
