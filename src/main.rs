mod archive;
mod attrs;
mod bcl;
mod crypto;
mod datetime;
mod decimal;
mod di;
mod dom;
mod drawing;
mod dynamic;
mod equality;
mod exec;
mod format;
mod io;
mod jit;
mod json;
mod linked;
mod linqexpr;
mod mef;
mod metadata;
mod netfx;
mod nethttp;
mod netregex;
mod obj;
mod petapoco;
mod quick;
mod reflect;
mod shared;
mod shims;
mod sites;
mod slice;
mod sqlclient_shim;
mod sqlite_shim;
mod tasks;
mod text;
mod threads;
mod typedesc;
mod uri;
mod value;
mod vb;
mod vm;
mod webforms;
mod xml;
mod xmlser;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusthttp::web::static_files;
use rusthttp::{ambient, default_log, HttpContext, HttpServer, ServerOptions};

use crate::metadata::Assembly;
use crate::value::{ObjData, Value};
use crate::vm::Vm;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Every thread of the server gets memory blocks of its own, and most of them stay nearly empty. Windows then only has
/// to provide the parts that are used.
fn commit_on_demand() {
    // `mi_option_page_commit_on_demand` of mimalloc 3 (Cargo.lock holds the version). An unknown number is ignored.
    const OPTION: std::ffi::c_int = 40;
    unsafe extern "C" { fn mi_option_set(option: std::ffi::c_int, value: std::ffi::c_long); }
    // SAFETY: the allocator is part of this program, and no other thread runs yet.
    unsafe { mi_option_set(OPTION, 1) }
}

fn main() {
    commit_on_demand();
    let args: Vec<String> = env::args().collect();
    let app_root = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"D:\aifiles\Hearth-File-Manager\HearthFileManager\HearthFileManager"));
    let port: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(5053);

    let dll_path = find_app_dll(&app_root).unwrap_or_else(|e| {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    });

    println!("Loading .NET assembly: {}", dll_path.display());
    let asm = Arc::new(Assembly::load(&dll_path).unwrap_or_else(|e| {
        eprintln!("Failed to load assembly: {}", e);
        std::process::exit(1);
    }));
    println!(
        "Loaded {} types, {} methods, {} fields, {} external refs.",
        asm.type_defs.len(),
        asm.method_defs.len(),
        asm.field_defs.len(),
        asm.member_refs.len()
    );

    // An application with pages runs the Web Forms pipeline, which also raises the Global.asax events.
    // Without pages, Application_BeginRequest is the whole application (the pageless architecture).
    let classic = has_pages(&app_root, 0) || args.iter().any(|a| a == "--webforms");
    let global_type: Option<String> = asm
        .method_defs
        .iter()
        .find(|m| m.name == "Application_BeginRequest" && !classic)
        .map(|m| m.owner_type.to_string());
    match &global_type {
        Some(gt) => println!("Detected Pageless Global type: {}", gt),
        None => println!("Running in classic Web Forms (.aspx) mode"),
    }

    crate::vm::CLASSIC.store(classic && app_root.join("bin").join("Newtonsoft.Json.dll").is_file(), std::sync::atomic::Ordering::Relaxed);
    let vm = Arc::new(Mutex::new(Vm::new(Arc::clone(&asm), app_root.clone())));
    if let Some(parent) = dll_path.parent() {
        vm.lock().unwrap().add_probe_dir(parent.to_path_buf());
    }

    if classic {
        vm.lock().unwrap().strict = true;
    }

    if args.iter().any(|a| a == "--jit" || a == "--jit-demo") {
        let mut guard = vm.lock().unwrap();
        guard.jit_enabled = true;
        let compiled = guard.compile_all_eligible_jit();
        println!(
            "x86-64 JIT compiled {} methods from {} into native CPU machine code!",
            compiled.len(),
            dll_path.file_name().unwrap().to_string_lossy()
        );
        if args.iter().any(|a| a == "--jit-demo") {
            drop(guard);
            run_jit_demo(&vm, &compiled);
            return;
        }
    }

    if classic && args.iter().any(|a| a == "--coverage") {
        std::process::exit(webforms::coverage::run(vm, &app_root, &args));
    }

    // Run Application_Start if present
    if let Some(ref gt) = global_type {
        let mut guard = vm.lock().unwrap();
        let global_inst = Value::obj(ObjData::Managed {
            type_name: gt.clone().into(),
            targs: Default::default(),
            fields: Default::default(),
        });
        if asm.find_method(gt, "Application_Start").is_some() {
            println!("Running {}.Application_Start()...", gt);
            match guard.invoke_by_name(gt, "Application_Start", vec![global_inst, Value::Null, Value::Null]) {
                Ok(_) => println!("Application_Start() completed!"),
                Err(e) => eprintln!("Application_Start() warning: {}", e),
            }
        }
    }

    if args.iter().any(|a| a == "--smoke") {
        if let Some(ref gt) = global_type {
            run_smoke_test(&vm, &app_root, gt);
        }
        return;
    }

    let host = args
        .windows(2)
        .find(|w| w[0] == "--host")
        .map(|w| w[1].clone())
        .or_else(|| env::var("RUST_ASPNET_HOST").ok())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let mut options = ServerOptions::new(format!("{}:{}", host, port));
    // Browsers try the IPv6 address of "localhost" first.
    if host == "127.0.0.1" {
        let v6 = format!("[::1]:{}", port);
        if std::net::TcpListener::bind(&v6).is_ok() { options.bindings.push(v6); }
    }
    options.content_root = app_root.clone();
    options.server_header = None; // Pageless hardening: hide server header
    options.log = Some(default_log);

    println!("rust-aspnet-server (powered by rusthttp) listening on http://{}:{}/", host, port);
    println!(
        "Zero .NET runtime. Zero Mono. Executing {}",
        dll_path.file_name().unwrap().to_string_lossy()
    );

    let vm_handle = Arc::clone(&vm);
    let root_handle = app_root.clone();
    let global_handle = global_type.clone();

    HttpServer::bind(options)
        .unwrap_or_else(|e| {
            eprintln!("Failed to bind server: {}", e);
            std::process::exit(1);
        })
        .run(move |ctx| {
            if let Some(ref gt) = global_handle {
                handle_http_request(ctx, &vm_handle, &root_handle, gt);
            } else {
                webforms::page::handle_request(ctx, &vm_handle, &root_handle);
            }
        })
        .unwrap();
}

fn handle_http_request(
    ctx: &mut HttpContext,
    vm: &Arc<Mutex<Vm>>,
    app_root: &Path,
    global_type: &str,
) {
    let path_lower = ctx.request.path().to_ascii_lowercase();
    let method = ctx.request.http_method().to_string();
    let raw_url = ctx.request.raw_url().to_string();

    let (exec_res, completed) = ambient::enter(ctx, || {
        let mut guard = vm.lock().unwrap();
        guard.http_items.clear();
        guard.request_completed = false;
        guard.web.flushed = false;
        let global_inst = Value::obj(ObjData::HttpApplicationMarker);
        let res = guard.invoke_by_name(
            global_type,
            "Application_BeginRequest",
            vec![global_inst, Value::Null, Value::Null],
        );
        let done = guard.request_completed;
        guard.http_items.clear();
        (res, done)
    });

    if let Err(err) = exec_res {
        eprintln!("[500] {} {} -> {}", method, raw_url, err);
        ctx.response.status_code = 500;
        ctx.response.content_type = "text/plain; charset=utf-8".into();
        ctx.response.clear();
        ctx.response.write(format!("VM Error: {}", err));
        return;
    }

    if !completed {
        // Static file fallback (blocking private ASP.NET folders)
        if !is_private_path(&path_lower) && static_files::try_serve(ctx, app_root) {
            return;
        }
        ctx.response.status_code = 404;
        ctx.response.write("404 Not Found");
    }
}

/// True when the application folder contains .aspx files.
fn has_pages(dir: &Path, depth: usize) -> bool {
    let Ok(rd) = fs::read_dir(dir) else { return false };
    rd.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            depth < 4 && !matches!(p.file_name().and_then(|n| n.to_str()), Some("bin" | "obj" | "packages" | ".git" | ".vs")) && has_pages(&p, depth + 1)
        } else {
            p.extension().map(|x| x.eq_ignore_ascii_case("aspx")).unwrap_or(false)
        }
    })
}

fn is_private_path(lower: &str) -> bool {
    lower.starts_with("/app_data")
        || lower.starts_with("/bin")
        || lower.starts_with("/obj")
        || lower.ends_with(".config")
        || lower.ends_with(".cs")
        || lower.ends_with(".csproj")
}

fn run_jit_demo(vm: &Arc<Mutex<Vm>>, compiled: &[Arc<crate::jit::CompiledMethod>]) {
    println!("\n=== JIT-Compiled Methods in HearthFileManager.dll ===");
    for cm in compiled {
        println!(
            "  {} (IL: {} bytes -> x86-64: {} bytes)",
            cm.name,
            cm.il_len,
            cm.code_bytes.len()
        );
    }

    // Show actual raw x86-64 CPU machine code bytes for AppConfig::FixedEquals
    if let Some(fe) = compiled.iter().find(|c| c.name.ends_with("AppConfig::FixedEquals")) {
        println!("\n=== Generated x86-64 Machine Code for {} ===", fe.name);
        println!("IL bytes: {} -> Native x86-64 bytes: {}", fe.il_len, fe.code_bytes.len());
        println!("Hex: {}", fe.hex_dump());

        // Benchmark Interpreter vs Native x86-64 JIT on AppConfig::FixedEquals!
        let s1 = Value::Str("a3f9b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1".into());
        let s2 = Value::Str("a3f9b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1".into());
        let s3 = Value::Str("a3f9b2c1d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a2".into());

        let mut guard = vm.lock().unwrap();
        let m_idx = guard.asm.find_method("HearthFileManager.engine.AppConfig", "FixedEquals").unwrap();

        // Correctness check
        guard.jit_enabled = false;
        let interp_eq = guard.exec_method_def(0, m_idx, vec![s1.clone(), s2.clone()]).unwrap().unwrap().as_bool();
        let interp_neq = guard.exec_method_def(0, m_idx, vec![s1.clone(), s3.clone()]).unwrap().unwrap().as_bool();

        guard.jit_enabled = true;
        let jit_eq = guard.exec_method_def(0, m_idx, vec![s1.clone(), s2.clone()]).unwrap().unwrap().as_bool();
        let jit_neq = guard.exec_method_def(0, m_idx, vec![s1.clone(), s3.clone()]).unwrap().unwrap().as_bool();
        println!(
            "\nCorrectness: Interp(eq={}, neq={}) == JIT(eq={}, neq={})",
            interp_eq, interp_neq, jit_eq, jit_neq
        );
        assert_eq!(interp_eq, true);
        assert_eq!(interp_neq, false);
        assert_eq!(jit_eq, true);
        assert_eq!(jit_neq, false);

        // Speed benchmark (20,000 iterations of 64-char constant-time SHA-256 hash comparison)
        let iters = 20_000;
        guard.jit_enabled = false;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = guard.exec_method_def(0, m_idx, vec![s1.clone(), s2.clone()]);
        }
        let interp_ms = t0.elapsed().as_secs_f64() * 1000.0;

        guard.jit_enabled = true;
        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            let _ = guard.exec_method_def(0, m_idx, vec![s1.clone(), s2.clone()]);
        }
        let jit_ms = t1.elapsed().as_secs_f64() * 1000.0;

        println!(
            "Benchmark ({} calls to AppConfig.FixedEquals on 64-char strings):",
            iters
        );
        println!("  Interpreter:    {:>8.2} ms", interp_ms);
        println!("  Native x86-64:  {:>8.2} ms  ({:.1}x faster!)", jit_ms, interp_ms / jit_ms.max(0.001));
    }
}

fn run_smoke_test(vm: &Arc<Mutex<Vm>>, app_root: &Path, global_type: &str) {
    let requests = [
        ("GET /", "GET / HTTP/1.1\r\nHost: localhost:5053\r\n\r\n".to_string()),
        ("GET /login", "GET /login HTTP/1.1\r\nHost: localhost:5053\r\n\r\n".to_string()),
        (
            "POST /loginapi (wrong pw)",
            "POST /loginapi HTTP/1.1\r\nHost: localhost:5053\r\nX-Hearth: 1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 43\r\n\r\naction=login&username=admin&password=wrong1".to_string(),
        ),
    ];
    for (label, raw) in &requests {
        let (mut ctx, out) = HttpContext::from_raw(raw.as_bytes()).unwrap();
        handle_http_request(&mut ctx, vm, app_root, global_type);
        let _ = ctx.response.complete();
        let text = out.text();
        println!("=== SMOKE {} ({} bytes) ===", label, text.len());
        let end = text.len().min(450);
        println!("{}", &text[..end]);
    }

    // Also test authenticated GET /files and POST /fileapi (action=list) using first configured user in memory
    let first_user = {
        let mut guard = vm.lock().unwrap();
        if let Ok(Some(Value::Obj(cfg_o))) = guard.invoke_by_name("HearthFileManager.engine.AppConfig", "Get", vec![]) {
            if let ObjData::Managed { ref fields, .. } = *cfg_o.lock().unwrap() {
                if let Some(Value::Obj(list_o)) = fields.get("<Users>k__BackingField") {
                    if let ObjData::List(ref items) = *list_o.lock().unwrap() {
                        items.first().cloned()
                    } else { None }
                } else { None }
            } else { None }
        } else { None }
    };

    if let Some(user) = first_user {
        let auth_requests = [
            ("GET /files", "GET /files HTTP/1.1\r\nHost: localhost:5053\r\n\r\n"),
            ("POST /fileapi list", "POST /fileapi HTTP/1.1\r\nHost: localhost:5053\r\nX-Hearth: 1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 17\r\n\r\naction=list&path="),
            ("GET /users", "GET /users HTTP/1.1\r\nHost: localhost:5053\r\n\r\n"),
            ("POST /userapi list", "POST /userapi HTTP/1.1\r\nHost: localhost:5053\r\nX-Hearth: 1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 11\r\n\r\naction=list"),
            ("GET /settings", "GET /settings HTTP/1.1\r\nHost: localhost:5053\r\n\r\n"),
            ("GET /account", "GET /account HTTP/1.1\r\nHost: localhost:5053\r\n\r\n"),
            ("POST /accountapi list-tokens", "POST /accountapi HTTP/1.1\r\nHost: localhost:5053\r\nX-Hearth: 1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 18\r\n\r\naction=list-tokens"),
            ("GET /ai", "GET /ai HTTP/1.1\r\nHost: localhost:5053\r\n\r\n"),
        ];
        for (label, raw) in &auth_requests {
            let (mut ctx, out) = HttpContext::from_raw(raw.as_bytes()).unwrap();
            let res = ambient::enter(&mut ctx, || {
                let mut guard = vm.lock().unwrap();
                guard.http_items.clear();
                guard.http_items.insert("hfm.user".into(), user.clone());
                guard.request_completed = false;
                let global_inst = Value::obj(ObjData::HttpApplicationMarker);
                let r = guard.invoke_by_name(global_type, "Application_BeginRequest", vec![global_inst, Value::Null, Value::Null]);
                guard.http_items.clear();
                r
            });
            let _ = ctx.response.complete();
            let text = out.text();
            println!("=== SMOKE {} ({} bytes, err={:?}) ===", label, text.len(), res.err());
            let end = text.len().min(600);
            println!("{}", &text[..end]);
        }
    }
}

fn find_app_dll(app_root: &Path) -> Result<PathBuf, String> {
    let bin = app_root.join("bin");
    if !bin.is_dir() {
        return Err(format!("No bin directory at {}", bin.display()));
    }
    let mut candidates = Vec::new();
    for entry in fs::read_dir(&bin).map_err(|e| e.to_string())?.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("dll") {
            let name = p.file_name().unwrap().to_string_lossy().to_lowercase();
            if name.starts_with("newtonsoft")
                || name.starts_with("system.")
                || name.starts_with("microsoft.")
                || name.contains("portablewebserver")
            {
                continue;
            }
            candidates.push(p);
        }
    }
    // Prefer the DLL that actually defines Application_BeginRequest
    for p in &candidates {
        if let Ok(asm) = Assembly::load(p) {
            if asm.method_defs.iter().any(|m| m.name == "Application_BeginRequest") {
                return Ok(p.clone());
            }
        }
    }
    candidates
        .into_iter()
        .next()
        .ok_or_else(|| format!("No application DLL found in {}", bin.display()))
}
