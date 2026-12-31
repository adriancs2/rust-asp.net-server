//! System.Data.SqlClient & DbProviderFactories shim backed by Windows ODBC (odbc32.dll).
//! Supports SQL Server and LocalDB (`(LocalDB)\MSSQLLocalDB`, `Integrated Security=True`,
//! `AttachDBFilename=...`), parameterized queries, stored procedures, DeriveParameters,
//! multiple result sets (NextResult), transactions, and SqlDataAdapter.
#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use crate::datetime::format_ticks_iso;
use crate::decimal::Decimal;
use crate::value::{ObjData, Value};

// ---- Windows ODBC (odbc32.dll) FFI ----

type SQLSMALLINT = i16;
type SQLUSMALLINT = u16;
type SQLINTEGER = i32;
type SQLUINTEGER = u32;
type SQLRETURN = i16;
type SQLHANDLE = *mut c_void;
type SQLLEN = isize;
type SQLULEN = usize;

const SQL_HANDLE_ENV: SQLSMALLINT = 1;
const SQL_HANDLE_DBC: SQLSMALLINT = 2;
const SQL_HANDLE_STMT: SQLSMALLINT = 3;
const SQL_NULL_HANDLE: SQLHANDLE = std::ptr::null_mut();

const SQL_SUCCESS: SQLRETURN = 0;
const SQL_SUCCESS_WITH_INFO: SQLRETURN = 1;
const SQL_NO_DATA: SQLRETURN = 100;

const SQL_ATTR_ODBC_VERSION: SQLINTEGER = 200;
const SQL_OV_ODBC3: usize = 3;
const SQL_DRIVER_NOPROMPT: SQLUSMALLINT = 0;
const SQL_NTS: SQLSMALLINT = -3;
const SQL_NTS_LEN: SQLLEN = -3;
const SQL_NULL_DATA: SQLLEN = -1;

const SQL_PARAM_INPUT: SQLSMALLINT = 1;
const SQL_C_WCHAR: SQLSMALLINT = -8;
const SQL_WVARCHAR: SQLSMALLINT = -9;
const SQL_WLONGVARCHAR: SQLSMALLINT = -10;
const SQL_INTEGER: SQLSMALLINT = 4;
const SQL_SMALLINT: SQLSMALLINT = 5;
const SQL_TINYINT: SQLSMALLINT = -6;
const SQL_BIGINT: SQLSMALLINT = -5;
const SQL_BIT: SQLSMALLINT = -7;
const SQL_FLOAT: SQLSMALLINT = 6;
const SQL_REAL: SQLSMALLINT = 7;
const SQL_DOUBLE: SQLSMALLINT = 8;
const SQL_NUMERIC: SQLSMALLINT = 2;
const SQL_DECIMAL: SQLSMALLINT = 3;
const SQL_TYPE_TIMESTAMP: SQLSMALLINT = 93;
const SQL_TYPE_DATE: SQLSMALLINT = 91;
const SQL_BINARY: SQLSMALLINT = -2;
const SQL_VARBINARY: SQLSMALLINT = -3;
const SQL_LONGVARBINARY: SQLSMALLINT = -4;
const SQL_C_BINARY: SQLSMALLINT = -2;

#[cfg(unix)]
mod unix_odbc {
    use super::*;
    use std::ffi::c_char;
    use std::sync::OnceLock;

    const RTLD_NOW: i32 = 2;

    extern "C" {
        fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    pub struct Api {
        pub alloc_handle: unsafe extern "C" fn(SQLSMALLINT, SQLHANDLE, *mut SQLHANDLE) -> SQLRETURN,
        pub free_handle: unsafe extern "C" fn(SQLSMALLINT, SQLHANDLE) -> SQLRETURN,
        pub set_env_attr: unsafe extern "C" fn(SQLHANDLE, SQLINTEGER, *mut c_void, SQLINTEGER) -> SQLRETURN,
        pub driver_connect_w: unsafe extern "C" fn(SQLHANDLE, *mut c_void, *const u16, SQLSMALLINT, *mut u16, SQLSMALLINT, *mut SQLSMALLINT, SQLUSMALLINT) -> SQLRETURN,
        pub disconnect: unsafe extern "C" fn(SQLHANDLE) -> SQLRETURN,
        pub exec_direct_w: unsafe extern "C" fn(SQLHANDLE, *const u16, SQLINTEGER) -> SQLRETURN,
        pub bind_parameter: unsafe extern "C" fn(SQLHANDLE, SQLUSMALLINT, SQLSMALLINT, SQLSMALLINT, SQLSMALLINT, SQLULEN, SQLSMALLINT, *mut c_void, SQLLEN, *mut SQLLEN) -> SQLRETURN,
        pub num_result_cols: unsafe extern "C" fn(SQLHANDLE, *mut SQLSMALLINT) -> SQLRETURN,
        pub describe_col_w: unsafe extern "C" fn(SQLHANDLE, SQLUSMALLINT, *mut u16, SQLSMALLINT, *mut SQLSMALLINT, *mut SQLSMALLINT, *mut SQLULEN, *mut SQLSMALLINT, *mut SQLSMALLINT) -> SQLRETURN,
        pub fetch: unsafe extern "C" fn(SQLHANDLE) -> SQLRETURN,
        pub get_data: unsafe extern "C" fn(SQLHANDLE, SQLUSMALLINT, SQLSMALLINT, *mut c_void, SQLLEN, *mut SQLLEN) -> SQLRETURN,
        pub more_results: unsafe extern "C" fn(SQLHANDLE) -> SQLRETURN,
        pub set_connect_attr_w: unsafe extern "C" fn(SQLHANDLE, SQLINTEGER, *mut c_void, SQLINTEGER) -> SQLRETURN,
        pub get_connect_attr_w: unsafe extern "C" fn(SQLHANDLE, SQLINTEGER, *mut c_void, SQLINTEGER, *mut SQLINTEGER) -> SQLRETURN,
        pub set_stmt_attr_w: unsafe extern "C" fn(SQLHANDLE, SQLINTEGER, *mut c_void, SQLINTEGER) -> SQLRETURN,
        pub end_tran: unsafe extern "C" fn(SQLSMALLINT, SQLHANDLE, SQLSMALLINT) -> SQLRETURN,
        pub row_count: unsafe extern "C" fn(SQLHANDLE, *mut SQLLEN) -> SQLRETURN,
        pub get_diag_rec_w: unsafe extern "C" fn(SQLSMALLINT, SQLHANDLE, SQLSMALLINT, *mut u16, *mut SQLINTEGER, *mut u16, SQLSMALLINT, *mut SQLSMALLINT) -> SQLRETURN,
    }

    pub fn api() -> Result<&'static Api, String> {
        static API: OnceLock<Result<Api, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let mut h = std::ptr::null_mut();
            for lib in [b"libodbc.so.2\0".as_slice(), b"libodbc.so\0".as_slice(), b"libodbc.dylib\0".as_slice()] {
                h = dlopen(lib.as_ptr() as *const c_char, RTLD_NOW);
                if !h.is_null() { break; }
            }
            if h.is_null() {
                return Err("unixODBC (libodbc.so.2) not found; install unixodbc and msodbcsql18".into());
            }
            macro_rules! sym {
                ($name:literal) => {{
                    let p = dlsym(h, concat!($name, "\0").as_ptr() as *const c_char);
                    if p.is_null() { return Err(format!("Missing symbol {} in libodbc", $name)); }
                    std::mem::transmute(p)
                }};
            }
            Ok(Api {
                alloc_handle: sym!("SQLAllocHandle"),
                free_handle: sym!("SQLFreeHandle"),
                set_env_attr: sym!("SQLSetEnvAttr"),
                driver_connect_w: sym!("SQLDriverConnectW"),
                disconnect: sym!("SQLDisconnect"),
                exec_direct_w: sym!("SQLExecDirectW"),
                bind_parameter: sym!("SQLBindParameter"),
                num_result_cols: sym!("SQLNumResultCols"),
                describe_col_w: sym!("SQLDescribeColW"),
                fetch: sym!("SQLFetch"),
                get_data: sym!("SQLGetData"),
                more_results: sym!("SQLMoreResults"),
                set_connect_attr_w: sym!("SQLSetConnectAttrW"),
                get_connect_attr_w: sym!("SQLGetConnectAttrW"),
                set_stmt_attr_w: sym!("SQLSetStmtAttrW"),
                end_tran: sym!("SQLEndTran"),
                row_count: sym!("SQLRowCount"),
                get_diag_rec_w: sym!("SQLGetDiagRecW"),
            })
        })
        .as_ref()
        .map_err(|e| e.clone())
    }

    pub unsafe fn SQLAllocHandle(a: SQLSMALLINT, b: SQLHANDLE, c: *mut SQLHANDLE) -> SQLRETURN { api().map(|f| (f.alloc_handle)(a, b, c)).unwrap_or(-1) }
    pub unsafe fn SQLFreeHandle(a: SQLSMALLINT, b: SQLHANDLE) -> SQLRETURN { api().map(|f| (f.free_handle)(a, b)).unwrap_or(-1) }
    pub unsafe fn SQLSetEnvAttr(a: SQLHANDLE, b: SQLINTEGER, c: *mut c_void, d: SQLINTEGER) -> SQLRETURN { api().map(|f| (f.set_env_attr)(a, b, c, d)).unwrap_or(-1) }
    pub unsafe fn SQLDriverConnectW(a: SQLHANDLE, b: *mut c_void, c: *const u16, d: SQLSMALLINT, e: *mut u16, f: SQLSMALLINT, g: *mut SQLSMALLINT, h: SQLUSMALLINT) -> SQLRETURN { api().map(|x| (x.driver_connect_w)(a, b, c, d, e, f, g, h)).unwrap_or(-1) }
    pub unsafe fn SQLDisconnect(a: SQLHANDLE) -> SQLRETURN { api().map(|f| (f.disconnect)(a)).unwrap_or(-1) }
    pub unsafe fn SQLExecDirectW(a: SQLHANDLE, b: *const u16, c: SQLINTEGER) -> SQLRETURN { api().map(|f| (f.exec_direct_w)(a, b, c)).unwrap_or(-1) }
    pub unsafe fn SQLBindParameter(a: SQLHANDLE, b: SQLUSMALLINT, c: SQLSMALLINT, d: SQLSMALLINT, e: SQLSMALLINT, f: SQLULEN, g: SQLSMALLINT, h: *mut c_void, i: SQLLEN, j: *mut SQLLEN) -> SQLRETURN { api().map(|x| (x.bind_parameter)(a, b, c, d, e, f, g, h, i, j)).unwrap_or(-1) }
    pub unsafe fn SQLNumResultCols(a: SQLHANDLE, b: *mut SQLSMALLINT) -> SQLRETURN { api().map(|f| (f.num_result_cols)(a, b)).unwrap_or(-1) }
    pub unsafe fn SQLDescribeColW(a: SQLHANDLE, b: SQLUSMALLINT, c: *mut u16, d: SQLSMALLINT, e: *mut SQLSMALLINT, f: *mut SQLSMALLINT, g: *mut SQLULEN, h: *mut SQLSMALLINT, i: *mut SQLSMALLINT) -> SQLRETURN { api().map(|x| (x.describe_col_w)(a, b, c, d, e, f, g, h, i)).unwrap_or(-1) }
    pub unsafe fn SQLFetch(a: SQLHANDLE) -> SQLRETURN { api().map(|f| (f.fetch)(a)).unwrap_or(-1) }
    pub unsafe fn SQLGetData(a: SQLHANDLE, b: SQLUSMALLINT, c: SQLSMALLINT, d: *mut c_void, e: SQLLEN, f: *mut SQLLEN) -> SQLRETURN { api().map(|x| (x.get_data)(a, b, c, d, e, f)).unwrap_or(-1) }
    pub unsafe fn SQLMoreResults(a: SQLHANDLE) -> SQLRETURN { api().map(|f| (f.more_results)(a)).unwrap_or(-1) }
    pub unsafe fn SQLSetConnectAttrW(a: SQLHANDLE, b: SQLINTEGER, c: *mut c_void, d: SQLINTEGER) -> SQLRETURN { api().map(|f| (f.set_connect_attr_w)(a, b, c, d)).unwrap_or(-1) }
    pub unsafe fn SQLGetConnectAttrW(a: SQLHANDLE, b: SQLINTEGER, c: *mut c_void, d: SQLINTEGER, e: *mut SQLINTEGER) -> SQLRETURN { api().map(|f| (f.get_connect_attr_w)(a, b, c, d, e)).unwrap_or(-1) }
    pub unsafe fn SQLSetStmtAttrW(a: SQLHANDLE, b: SQLINTEGER, c: *mut c_void, d: SQLINTEGER) -> SQLRETURN { api().map(|f| (f.set_stmt_attr_w)(a, b, c, d)).unwrap_or(-1) }
    pub unsafe fn SQLEndTran(a: SQLSMALLINT, b: SQLHANDLE, c: SQLSMALLINT) -> SQLRETURN { api().map(|f| (f.end_tran)(a, b, c)).unwrap_or(-1) }
    pub unsafe fn SQLRowCount(a: SQLHANDLE, b: *mut SQLLEN) -> SQLRETURN { api().map(|f| (f.row_count)(a, b)).unwrap_or(-1) }
    pub unsafe fn SQLGetDiagRecW(a: SQLSMALLINT, b: SQLHANDLE, c: SQLSMALLINT, d: *mut u16, e: *mut SQLINTEGER, f: *mut u16, g: SQLSMALLINT, h: *mut SQLSMALLINT) -> SQLRETURN { api().map(|x| (x.get_diag_rec_w)(a, b, c, d, e, f, g, h)).unwrap_or(-1) }
}
#[cfg(unix)]
use unix_odbc::*;

#[cfg(windows)]
#[link(name = "odbc32")]
extern "system" {
    fn SQLAllocHandle(handle_type: SQLSMALLINT, input_handle: SQLHANDLE, output_handle: *mut SQLHANDLE) -> SQLRETURN;
    fn SQLFreeHandle(handle_type: SQLSMALLINT, handle: SQLHANDLE) -> SQLRETURN;
    fn SQLSetEnvAttr(env_handle: SQLHANDLE, attribute: SQLINTEGER, value_ptr: *mut c_void, string_length: SQLINTEGER) -> SQLRETURN;
    fn SQLDriverConnectW(
        dbc: SQLHANDLE,
        hwnd: *mut c_void,
        in_conn_str: *const u16,
        in_len: SQLSMALLINT,
        out_conn_str: *mut u16,
        out_max: SQLSMALLINT,
        out_len: *mut SQLSMALLINT,
        driver_completion: SQLUSMALLINT,
    ) -> SQLRETURN;
    fn SQLDisconnect(dbc: SQLHANDLE) -> SQLRETURN;
    fn SQLPrepareW(stmt: SQLHANDLE, sql: *const u16, len: SQLINTEGER) -> SQLRETURN;
    fn SQLExecDirectW(stmt: SQLHANDLE, sql: *const u16, len: SQLINTEGER) -> SQLRETURN;
    fn SQLExecute(stmt: SQLHANDLE) -> SQLRETURN;
    fn SQLBindParameter(
        stmt: SQLHANDLE,
        param_num: SQLUSMALLINT,
        io_type: SQLSMALLINT,
        value_type: SQLSMALLINT,
        param_type: SQLSMALLINT,
        col_size: SQLULEN,
        dec_digits: SQLSMALLINT,
        param_val_ptr: *mut c_void,
        buf_len: SQLLEN,
        str_len_or_ind: *mut SQLLEN,
    ) -> SQLRETURN;
    fn SQLNumResultCols(stmt: SQLHANDLE, col_count: *mut SQLSMALLINT) -> SQLRETURN;
    fn SQLDescribeColW(
        stmt: SQLHANDLE,
        col_num: SQLUSMALLINT,
        col_name: *mut u16,
        buf_len: SQLSMALLINT,
        name_len: *mut SQLSMALLINT,
        data_type: *mut SQLSMALLINT,
        col_size: *mut SQLULEN,
        dec_digits: *mut SQLSMALLINT,
        nullable: *mut SQLSMALLINT,
    ) -> SQLRETURN;
    fn SQLFetch(stmt: SQLHANDLE) -> SQLRETURN;
    fn SQLGetData(
        stmt: SQLHANDLE,
        col_num: SQLUSMALLINT,
        target_type: SQLSMALLINT,
        target_val: *mut c_void,
        buf_len: SQLLEN,
        str_len_or_ind: *mut SQLLEN,
    ) -> SQLRETURN;
    fn SQLMoreResults(stmt: SQLHANDLE) -> SQLRETURN;
    fn SQLSetConnectAttrW(dbc: SQLHANDLE, attribute: SQLINTEGER, value_ptr: *mut c_void, string_length: SQLINTEGER) -> SQLRETURN;
    fn SQLGetConnectAttrW(dbc: SQLHANDLE, attribute: SQLINTEGER, value_ptr: *mut c_void, buf_len: SQLINTEGER, out_len: *mut SQLINTEGER) -> SQLRETURN;
    fn SQLSetStmtAttrW(stmt: SQLHANDLE, attribute: SQLINTEGER, value_ptr: *mut c_void, string_length: SQLINTEGER) -> SQLRETURN;
    fn SQLEndTran(handle_type: SQLSMALLINT, handle: SQLHANDLE, completion: SQLSMALLINT) -> SQLRETURN;
    fn SQLRowCount(stmt: SQLHANDLE, row_count: *mut SQLLEN) -> SQLRETURN;
    fn SQLGetDiagRecW(
        handle_type: SQLSMALLINT,
        handle: SQLHANDLE,
        rec_number: SQLSMALLINT,
        sql_state: *mut u16,
        native_err: *mut SQLINTEGER,
        msg_text: *mut u16,
        buf_len: SQLSMALLINT,
        text_len: *mut SQLSMALLINT,
    ) -> SQLRETURN;
}

fn is_ok(rc: SQLRETURN) -> bool {
    rc == SQL_SUCCESS || rc == SQL_SUCCESS_WITH_INFO
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The errors of a statement or a connection. SqlException.Message joins the texts, Number is the first one's.
#[cfg(any(windows, unix))]
fn odbc_error(handle_type: SQLSMALLINT, handle: SQLHANDLE) -> String {
    let (mut texts, mut number, mut lost) = (Vec::new(), 0, false);
    for rec in 1..=20 {
        let mut state = [0u16; 6];
        let mut native: SQLINTEGER = 0;
        let mut msg = [0u16; 2100];
        let mut len: SQLSMALLINT = 0;
        if !is_ok(unsafe { SQLGetDiagRecW(handle_type, handle, rec, state.as_mut_ptr(), &mut native, msg.as_mut_ptr(), 2100, &mut len) }) { break; }
        let state = String::from_utf16_lossy(&state[..5]);
        let text = String::from_utf16_lossy(&msg[..(len.max(0) as usize).min(2099)]);
        lost |= state.starts_with("08");
        // Informational messages can accompany an error.
        if state.starts_with("01") { continue; }
        if texts.is_empty() { number = native; }
        texts.push(text.rsplit_once("][SQL Server]").map(|(_, t)| t.to_string()).unwrap_or(text));
    }
    if texts.is_empty() { texts.push("Unknown ODBC error".into()); }
    let text = texts.join("\r\n");
    let mut known = ERRORS.lock().unwrap();
    if known.len() > 32 { known.remove(0); }
    known.push((text.clone(), number));
    if lost { format!("{}{}", LOST, text) } else { text }
}

/// Text and number of the latest errors, for SqlException.Number.
static ERRORS: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());
/// Marks an error that means the connection is gone.
const LOST: &str = "\u{1}";

pub fn error_number(message: &str) -> i32 {
    ERRORS.lock().unwrap().iter().rev().find(|e| e.0 == message).map(|e| e.1).unwrap_or(0)
}

const SQL_ATTR_AUTOCOMMIT: SQLINTEGER = 102;
const SQL_ATTR_TXN_ISOLATION: SQLINTEGER = 108;
const SQL_ATTR_CONNECTION_DEAD: SQLINTEGER = 1209;
const SQL_COPT_SS_TXN_ISOLATION: SQLINTEGER = 1227;
const SQL_COPT_SS_RESET_CONNECTION: SQLINTEGER = 1246;
const SQL_ATTR_QUERY_TIMEOUT: SQLINTEGER = 0;

struct OdbcConn {
    dbc: SQLHANDLE,
    key: String,
    in_tx: bool,
    isolation: usize,
    /// Taken from the pool and not used since: the server may have closed it in the meantime.
    pooled: bool,
}

unsafe impl Send for OdbcConn {}
unsafe impl Sync for OdbcConn {}

impl Drop for OdbcConn {
    fn drop(&mut self) {
        #[cfg(any(windows, unix))]
        unsafe {
            if self.in_tx { SQLEndTran(SQL_HANDLE_DBC, self.dbc, 1); }
            SQLDisconnect(self.dbc);
            SQLFreeHandle(SQL_HANDLE_DBC, self.dbc);
        }
    }
}

/// Open connections that nobody uses, as SqlConnection keeps them by connection string.
static POOL: Mutex<Vec<(OdbcConn, std::time::Instant)>> = Mutex::new(Vec::new());
const POOL_SIZE: usize = 20;
const IDLE: std::time::Duration = std::time::Duration::from_secs(240);

#[cfg(any(windows, unix))]
impl OdbcConn {
    fn attr(&self, name: SQLINTEGER, v: usize) -> Result<(), String> {
        if is_ok(unsafe { SQLSetConnectAttrW(self.dbc, name, v as *mut c_void, 0) }) { Ok(()) } else { Err(odbc_error(SQL_HANDLE_DBC, self.dbc)) }
    }

    fn begin(&mut self, level: i64) -> Result<(), String> {
        let want = match level { 256 => 1, 65536 => 4, 1048576 => 8, 16777216 => 32, _ => 2 };
        if want != self.isolation {
            self.attr(if want == 32 { SQL_COPT_SS_TXN_ISOLATION } else { SQL_ATTR_TXN_ISOLATION }, want)?;
            self.isolation = want;
        }
        self.attr(SQL_ATTR_AUTOCOMMIT, 0)?;
        self.in_tx = true;
        self.pooled = false;
        Ok(())
    }

    fn end(&mut self, commit: bool) -> Result<(), String> {
        if !self.in_tx { return Ok(()); }
        let rc = unsafe { SQLEndTran(SQL_HANDLE_DBC, self.dbc, !commit as SQLSMALLINT) };
        let r = if is_ok(rc) { Ok(()) } else { Err(odbc_error(SQL_HANDLE_DBC, self.dbc)) };
        self.in_tx = false;
        let auto = self.attr(SQL_ATTR_AUTOCOMMIT, 1);
        r.and(auto)
    }

    /// Back to the pool. An unfinished transaction is undone; the next user gets a clean session.
    fn release(mut self) {
        if self.end(false).is_err() || self.isolation != 2 && self.attr(SQL_ATTR_TXN_ISOLATION, 2).is_err() { return; }
        self.isolation = 2;
        if self.attr(SQL_COPT_SS_RESET_CONNECTION, 1).is_err() { return; }
        self.pooled = true;
        let mut pool = POOL.lock().unwrap();
        pool.retain(|c| c.1.elapsed() < IDLE);
        if pool.len() < POOL_SIZE { pool.push((self, std::time::Instant::now())); }
    }
}

#[cfg(not(any(windows, unix)))]
impl OdbcConn {
    fn begin(&mut self, _level: i64) -> Result<(), String> { Ok(()) }
    fn end(&mut self, _commit: bool) -> Result<(), String> { Ok(()) }
    fn release(self) {}
}
#[derive(Clone)]
struct ResultSet {
    columns: Vec<(String, i16)>, // (name, sql_type)
    rows: Vec<Vec<Value>>,
}

struct SqlConnState {
    conn_str: String,
    odbc: Option<OdbcConn>,
}

impl SqlConnState {
    fn close(&mut self) {
        if let Some(o) = self.odbc.take() { o.release(); }
    }
}

impl Drop for SqlConnState {
    fn drop(&mut self) { self.close(); }
}

struct SqlCmdState {
    conn: Option<Value>,
    sql: String,
    cmd_type: i32, // 1 = Text, 4 = StoredProcedure
    timeout: i32,
    params: Vec<Value>, // managed SqlParameter objects
}

struct SqlReaderState {
    sets: Vec<ResultSet>,
    set_idx: usize,
    row_idx: isize,
    closed: bool,
}

fn dotnet_to_odbc_conn_str(cs: &str) -> String {
    let mut server = String::new();
    let mut database = String::new();
    let mut attach = String::new();
    let mut trusted = false;
    let mut uid = String::new();
    let mut pwd = String::new();
    let mut trust_cert = false;
    for part in cs.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        match k.as_str() {
            "data source" | "server" | "address" | "addr" => server = v.to_string(),
            "initial catalog" | "database" => database = v.to_string(),
            "attachdbfilename" => attach = v.to_string(),
            "integrated security" | "trusted_connection" => {
                trusted = v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("sspi") || v.eq_ignore_ascii_case("yes");
            }
            "trustservercertificate" => {
                trust_cert = v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes");
            }
            "user id" | "uid" => uid = v.to_string(),
            "password" | "pwd" => pwd = v.to_string(),
            _ => {}
        }
    }
    let driver = std::env::var("RUST_ASPNET_ODBC_DRIVER").unwrap_or_else(|_| {
        if cfg!(windows) {
            "ODBC Driver 17 for SQL Server".to_string()
        } else {
            let ini = std::fs::read_to_string("/etc/odbcinst.ini").unwrap_or_default();
            if ini.contains("ODBC Driver 18 for SQL Server") {
                "ODBC Driver 18 for SQL Server".to_string()
            } else {
                "ODBC Driver 17 for SQL Server".to_string()
            }
        }
    });
    let mut out = format!("Driver={{{}}};", driver);
    if !server.is_empty() {
        out.push_str(&format!("Server={};", server));
    }
    if !database.is_empty() {
        out.push_str(&format!("Database={};", database));
    }
    if !attach.is_empty() {
        out.push_str(&format!("AttachDBFilename={};", attach));
    }
    if trusted || (uid.is_empty() && pwd.is_empty()) {
        out.push_str("Trusted_Connection=Yes;");
    } else {
        out.push_str(&format!("Uid={};Pwd={};", uid, pwd));
    }
    if trust_cert || driver.contains("Driver 18") {
        out.push_str("TrustServerCertificate=Yes;");
    }
    out
}

#[cfg(any(windows, unix))]
fn open_odbc(dotnet_cs: &str, reuse: bool) -> Result<OdbcConn, String> {
    #[cfg(unix)]
    unix_odbc::api()?;
    if reuse {
        let mut pool = POOL.lock().unwrap();
        while let Some(i) = pool.iter().rposition(|c| c.0.key == dotnet_cs) {
            let (c, since) = pool.remove(i);
            let mut dead: SQLUINTEGER = 0;
            unsafe { SQLGetConnectAttrW(c.dbc, SQL_ATTR_CONNECTION_DEAD, &mut dead as *mut _ as *mut c_void, 4, std::ptr::null_mut()) };
            if dead == 0 && since.elapsed() < IDLE { return Ok(c); }
        }
    }
    static ENV: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let env = *ENV.get_or_init(|| unsafe {
        let mut env: SQLHANDLE = SQL_NULL_HANDLE;
        SQLAllocHandle(SQL_HANDLE_ENV, SQL_NULL_HANDLE, &mut env);
        SQLSetEnvAttr(env, SQL_ATTR_ODBC_VERSION, SQL_OV_ODBC3 as *mut c_void, 0);
        env as usize
    }) as SQLHANDLE;
    let wide_cs = to_wide(&dotnet_to_odbc_conn_str(dotnet_cs));
    let mut dbc: SQLHANDLE = SQL_NULL_HANDLE;
    unsafe {
        if !is_ok(SQLAllocHandle(SQL_HANDLE_DBC, env, &mut dbc)) { return Err("SQLAllocHandle(DBC) failed".into()); }
        let mut out_buf = [0u16; 1024];
        let mut out_len: SQLSMALLINT = 0;
        if !is_ok(SQLDriverConnectW(dbc, std::ptr::null_mut(), wide_cs.as_ptr(), SQL_NTS, out_buf.as_mut_ptr(), 1024, &mut out_len, SQL_DRIVER_NOPROMPT)) {
            let err = odbc_error(SQL_HANDLE_DBC, dbc);
            SQLFreeHandle(SQL_HANDLE_DBC, dbc);
            return Err(err);
        }
    }
    Ok(OdbcConn { dbc, key: dotnet_cs.to_string(), in_tx: false, isolation: 2, pooled: false })
}
#[cfg(not(any(windows, unix)))]
fn open_odbc(_dotnet_cs: &str, _reuse: bool) -> Result<OdbcConn, String> {
    Err("System.Data.SqlClient ODBC shim is not supported on this platform".into())
}

fn param_name_norm(s: &str) -> String {
    let s = s.trim();
    if s.starts_with('@') { s.to_ascii_lowercase() } else { format!("@{}", s.to_ascii_lowercase()) }
}

/// A parameter as the server sees it.
struct Param {
    name: String,
    value: Value,
    /// 1 input, 2 output, 3 both, 6 return value
    direction: i32,
    sql_type: SQLSMALLINT,
    /// Length for output values; 0 when not given
    size: usize,
}

const SQL_GUID: SQLSMALLINT = -11;
const SQL_SS_TIME2: SQLSMALLINT = -154;

/// SqlDbType and DbType numbers as ODBC types.
fn declared_type(p: &Value) -> Option<SQLSMALLINT> {
    if let Some(v) = p.f_opt("$SqlDbType") {
        return Some(match v.as_i32() {
            0 => SQL_BIGINT, 1 | 7 | 19 | 21 => SQL_VARBINARY, 2 => SQL_BIT, 4 | 15 | 31 | 33 => SQL_TYPE_TIMESTAMP, 5 | 9 | 17 => SQL_DECIMAL, 6 | 13 => SQL_DOUBLE,
            8 => SQL_INTEGER, 14 => SQL_GUID, 16 => SQL_SMALLINT, 20 => SQL_TINYINT, 32 => SQL_SS_TIME2, _ => SQL_WVARCHAR,
        });
    }
    let v = p.f_opt("$DbType")?;
    Some(match v.as_i32() {
        1 => SQL_VARBINARY, 2 => SQL_TINYINT, 3 => SQL_BIT, 4 | 7 | 21 => SQL_DECIMAL, 5 | 6 | 26 => SQL_TYPE_TIMESTAMP, 8 | 15 => SQL_DOUBLE, 9 => SQL_GUID,
        10 | 14 => SQL_SMALLINT, 11 | 18 => SQL_INTEGER, 12 | 19 | 20 => SQL_BIGINT, 17 => SQL_SS_TIME2, _ => SQL_WVARCHAR,
    })
}

fn param_of(p: &Value) -> Param {
    let value = p.get("Value");
    let value = if value.ftype() == "System.DBNull" { Value::Null } else { value.unzero() };
    let natural = match &value {
        Value::Bool(_) => SQL_BIT,
        Value::I4(_) | Value::Enum(..) | Value::Zero(_) => SQL_INTEGER,
        Value::I8(_) => SQL_BIGINT,
        Value::R8(_) => SQL_DOUBLE,
        Value::Dec(_) => SQL_DECIMAL,
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::DateTime(..) => SQL_TYPE_TIMESTAMP,
            ObjData::TimeSpan(_) => SQL_SS_TIME2,
            ObjData::Array { .. } => SQL_VARBINARY,
            _ => SQL_WVARCHAR,
        },
        _ => SQL_WVARCHAR,
    };
    let sql_type = declared_type(p).filter(|t| value.is_null() || !matches!((natural, *t), (SQL_VARBINARY, x) if x != SQL_VARBINARY)).unwrap_or(natural);
    Param { name: p.gs("ParameterName").trim_start_matches('@').to_string(), value, direction: p.gi("Direction").max(1), sql_type, size: p.gi("Size").max(0) as usize }
}

/// A value in the text form that the driver converts to the parameter type.
fn param_text(p: &Param) -> Option<String> {
    // Any other object counts with its text. That locks the object, so it has to happen outside the match below.
    let other = matches!(&p.value, Value::Obj(o) if !matches!(&*o.lock().unwrap(), ObjData::DateTime(..) | ObjData::TimeSpan(_)));
    if other { return Some(p.value.to_display_string()); }
    Some(match &p.value {
        Value::Null | Value::Ref(_) => return None,
        Value::Bool(b) => if p.sql_type == SQL_WVARCHAR { b.to_string() } else { (*b as i32).to_string() },
        Value::Str(s) if p.sql_type == SQL_BIT => match s.to_ascii_lowercase().as_str() { "true" => "1".into(), "false" => "0".into(), _ => s.clone().to_string() },
        Value::Enum(_, n) => n.to_string(),
        Value::R8(f) => format!("{:e}", f),
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::DateTime(ticks, _) => {
                // datetime counts in 1/300 s
                let t300 = ((*ticks % 10_000_000) * 300 + 5_000_000) / 10_000_000;
                let ticks = *ticks - *ticks % 10_000_000 + if t300 >= 300 { 10_000_000 } else { 0 };
                let ms = [0, 3, 7][(t300 % 3) as usize] + t300 / 3 * 10;
                format!("{}.{:03}", format_ticks_iso(ticks).replace('T', " ").trim_end_matches('Z'), if t300 >= 300 { 0 } else { ms })
            }
            ObjData::TimeSpan(t) => format!("{:02}:{:02}:{:02}.{:07}", t / 36_000_000_000, t / 600_000_000 % 60, t / 10_000_000 % 60, t % 10_000_000),
            _ => String::new(),
        },
        v => v.to_display_string(),
    })
}

/// How the parameter is declared for sp_executesql.
fn sql_decl(p: &Param) -> String {
    match p.sql_type {
        SQL_BIT => "bit".into(), SQL_TINYINT => "tinyint".into(), SQL_SMALLINT => "smallint".into(), SQL_INTEGER => "int".into(), SQL_BIGINT => "bigint".into(),
        SQL_DOUBLE => "float".into(), SQL_TYPE_TIMESTAMP => "datetime".into(), SQL_GUID => "uniqueidentifier".into(), SQL_SS_TIME2 => "time".into(),
        SQL_DECIMAL => { let s = if let Value::Dec(d) = &p.value { d.scale().min(28) } else { 4 }; format!("decimal(38,{})", s) }
        SQL_VARBINARY => "varbinary(max)".into(),
        _ => if p.value.to_display_string().encode_utf16().count() > 4000 || p.direction != 1 && p.size == 0 { "nvarchar(max)".into() } else { "nvarchar(4000)".into() },
    }
}

/// Whether the statement text uses the parameter outside of literals; the server rejects nothing extra, so this only saves work.
fn sql_uses(sql: &str, name: &str) -> bool {
    let (sql, name) = (sql.to_ascii_lowercase(), format!("@{}", name.to_ascii_lowercase()));
    sql.match_indices(&name).any(|(i, _)| !sql[i + name.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

struct Bound { io: SQLSMALLINT, ctype: SQLSMALLINT, sql_type: SQLSMALLINT, size: SQLULEN, digits: SQLSMALLINT, buf: Vec<u8>, ind: SQLLEN, back: Option<usize> }

fn bind_value(p: &Param, back: Option<usize>) -> Bound {
    let bytes = match &p.value { Value::Obj(o) if p.sql_type == SQL_VARBINARY => match &*o.lock().unwrap() { ObjData::Array { items, .. } => Some(items.iter().map(|b| b.as_i32() as u8).collect::<Vec<u8>>()), _ => None }, _ => None };
    let binary = p.sql_type == SQL_VARBINARY;
    let null = p.value.is_null() || p.direction == 2 || p.direction == 6;
    let mut buf = if null { Vec::new() } else if let Some(b) = bytes { b } else { param_text(p).unwrap_or_default().encode_utf16().flat_map(|u| u.to_le_bytes()).collect() };
    let ind = if null { SQL_NULL_DATA } else { buf.len() as SQLLEN };
    let units = if binary { buf.len() } else { buf.len() / 2 };
    let (size, digits) = match p.sql_type {
        SQL_WVARCHAR => (if units > 4000 || p.direction != 1 && p.size == 0 { 0 } else { units.max(p.size).max(1) }, 0),
        SQL_VARBINARY => (if units > 8000 || p.direction != 1 { 0 } else { units.max(1) }, 0),
        SQL_TYPE_TIMESTAMP => (23, 3),
        SQL_DECIMAL => (38, if let Value::Dec(d) = &p.value { d.scale().min(28) as i16 } else { 4 }),
        SQL_SS_TIME2 => (16, 7),
        SQL_GUID => (36, 0),
        _ => (0, 0),
    };
    let io = match p.direction { 2 | 6 => 4, 3 => 2, _ => SQL_PARAM_INPUT };
    // Room for what comes back
    if io != SQL_PARAM_INPUT { buf.resize(buf.len().max(p.size.max(4000) * 2 + 2), 0); }
    if buf.is_empty() { buf.resize(2, 0); }
    Bound { io, ctype: if binary { SQL_C_BINARY } else { SQL_C_WCHAR }, sql_type: p.sql_type, size, digits, buf, ind, back }
}

struct Outcome { sets: Vec<ResultSet>, affected: i32, back: Vec<(usize, Value)> }

#[cfg(any(windows, unix))]
fn execute_odbc(dbc: SQLHANDLE, sql: &str, cmd_type: i32, timeout: i32, params: &[Param]) -> Result<Outcome, String> {
    let text = |s: String| Param { name: String::new(), value: Value::str(s), direction: 1, sql_type: SQL_WVARCHAR, size: 0 };
    let mut bound: Vec<Bound> = Vec::new();
    let final_sql = if cmd_type == 4 || !params.is_empty() {
        let used: Vec<(usize, &Param)> = params.iter().enumerate().filter(|(_, p)| cmd_type == 4 || sql_uses(sql, &p.name)).collect();
        let result = used.iter().find(|(_, p)| p.direction == 6);
        let mut out = String::from("EXEC ");
        if let Some((i, p)) = result { out.push_str("? = "); bound.push(bind_value(p, Some(*i))); }
        let mut sep = " ";
        if cmd_type == 4 { out.push_str(sql.trim()); } else {
            out.push_str("sp_executesql ?");
            bound.push(bind_value(&text(sql.to_string()), None));
            sep = ", ";
            if !used.is_empty() {
                out.push_str(", ?");
                let decls: Vec<String> = used.iter().filter(|(_, p)| p.direction != 6).map(|(_, p)| format!("@{} {}{}", p.name, sql_decl(p), if p.direction == 1 { "" } else { " OUTPUT" })).collect();
                bound.push(bind_value(&text(decls.join(",")), None));
            }
        }
        for (i, p) in used.iter().filter(|(_, p)| p.direction != 6) {
            out.push_str(sep);
            sep = ", ";
            if !p.name.is_empty() { out.push_str(&format!("@{} = ", p.name)); }
            // The driver writes OUTPUT itself for a parameter that is bound as one.
            out.push('?');
            bound.push(bind_value(p, (p.direction != 1).then_some(*i)));
        }
        out
    } else {
        sql.to_string()
    };

    struct Stmt(SQLHANDLE);
    impl Drop for Stmt { fn drop(&mut self) { unsafe { SQLFreeHandle(SQL_HANDLE_STMT, self.0); } } }
    let mut handle: SQLHANDLE = SQL_NULL_HANDLE;
    unsafe {
        if !is_ok(SQLAllocHandle(SQL_HANDLE_STMT, dbc, &mut handle)) { return Err(odbc_error(SQL_HANDLE_DBC, dbc)); }
        let stmt = Stmt(handle);
        if timeout > 0 { SQLSetStmtAttrW(stmt.0, SQL_ATTR_QUERY_TIMEOUT, timeout as usize as *mut c_void, 0); }
        for (i, b) in bound.iter_mut().enumerate() {
            let len = b.buf.len() as SQLLEN;
            if !is_ok(SQLBindParameter(stmt.0, i as SQLUSMALLINT + 1, b.io, b.ctype, b.sql_type, b.size, b.digits, b.buf.as_mut_ptr() as *mut c_void, len, &mut b.ind)) {
                return Err(odbc_error(SQL_HANDLE_STMT, stmt.0));
            }
        }
        let wide_sql = to_wide(&final_sql);
        let rc = SQLExecDirectW(stmt.0, wide_sql.as_ptr(), SQL_NTS as SQLINTEGER);
        if !is_ok(rc) && rc != SQL_NO_DATA {
            let e = odbc_error(SQL_HANDLE_STMT, stmt.0);
            if std::env::var_os("RUST_ASPNET_SQL").is_some() { eprintln!("SQL failed: {} {:?} -> {}", final_sql, params.iter().map(|p| (p.sql_type, param_text(p).unwrap_or_default().chars().take(60).collect::<String>())).collect::<Vec<_>>(), e); }
            return Err(e);
        }

        let (mut sets, mut affected) = (Vec::new(), -1);
        loop {
            let mut ncols: SQLSMALLINT = 0;
            if is_ok(SQLNumResultCols(stmt.0, &mut ncols)) && ncols > 0 {
                let mut columns = Vec::with_capacity(ncols as usize);
                for c in 1..=ncols {
                    let mut name_buf = [0u16; 256];
                    let (mut name_len, mut data_type, mut dec_digits, mut nullable): (SQLSMALLINT, SQLSMALLINT, SQLSMALLINT, SQLSMALLINT) = (0, 0, 0, 0);
                    let mut col_size: SQLULEN = 0;
                    let _ = SQLDescribeColW(stmt.0, c as SQLUSMALLINT, name_buf.as_mut_ptr(), 256, &mut name_len, &mut data_type, &mut col_size, &mut dec_digits, &mut nullable);
                    columns.push((String::from_utf16_lossy(&name_buf[..(name_len.max(0) as usize).min(255)]), data_type));
                }
                let (mut rows, mut buf) = (Vec::new(), vec![0u16; 4096]);
                loop {
                    let rc = SQLFetch(stmt.0);
                    if rc == SQL_NO_DATA { break; }
                    if !is_ok(rc) { return Err(odbc_error(SQL_HANDLE_STMT, stmt.0)); }
                    rows.push(columns.iter().enumerate().map(|(i, c)| read_odbc_col(stmt.0, (i + 1) as SQLUSMALLINT, c.1, &mut buf)).collect());
                }
                sets.push(ResultSet { columns, rows });
            } else {
                let mut n: SQLLEN = -1;
                if is_ok(SQLRowCount(stmt.0, &mut n)) && n >= 0 { affected = affected.max(0) + n as i32; }
            }
            let rc = SQLMoreResults(stmt.0);
            if rc == SQL_NO_DATA { break; }
            if !is_ok(rc) { return Err(odbc_error(SQL_HANDLE_STMT, stmt.0)); }
        }
        drop(stmt);
        let back = bound.iter().filter_map(|b| b.back.map(|i| (i, b))).map(|(i, b)| {
            if b.ind == SQL_NULL_DATA { return (i, crate::bcl::dbnull()); }
            let n = (b.ind.max(0) as usize).min(b.buf.len());
            if b.ctype == SQL_C_BINARY { return (i, Value::array("System.Byte", b.buf[..n].iter().map(|x| Value::I4(*x as i32)).collect())); }
            let units: Vec<u16> = b.buf[..n].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            (i, from_text(String::from_utf16_lossy(&units), b.sql_type))
        }).collect();
        Ok(Outcome { sets, affected, back })
    }
}

#[cfg(not(any(windows, unix)))]
fn execute_odbc(_dbc: SQLHANDLE, _sql: &str, _cmd_type: i32, _timeout: i32, _params: &[Param]) -> Result<Outcome, String> {
    Err("System.Data.SqlClient ODBC shim is not supported on this platform".into())
}

fn from_text(text: String, sql_ty: SQLSMALLINT) -> Value {
    let t = text.trim();
    match sql_ty {
        SQL_BIT => Value::Bool(t == "1" || t.eq_ignore_ascii_case("true")),
        SQL_TINYINT | SQL_SMALLINT | SQL_INTEGER => Value::I4(t.parse().unwrap_or(0)),
        SQL_BIGINT => Value::I8(t.parse().unwrap_or(0)),
        SQL_REAL | SQL_FLOAT | SQL_DOUBLE => Value::R8(t.parse().unwrap_or(0.0)),
        SQL_NUMERIC | SQL_DECIMAL => Decimal::parse(t).map(Value::Dec).unwrap_or_else(|| Value::str(text)),
        SQL_TYPE_TIMESTAMP | SQL_TYPE_DATE => crate::format::parse_date(t).map(Value::date).unwrap_or(Value::str(text)),
        SQL_SS_TIME2 => {
            let mut p = t.split([':', '.']);
            let mut n = || p.next().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let secs = n() * 3600 + n() * 60 + n();
            let frac = t.split_once('.').map(|(_, f)| format!("{:0<7}", f)[..7].parse().unwrap_or(0)).unwrap_or(0);
            Value::obj(ObjData::TimeSpan(secs * 10_000_000 + frac))
        }
        // Guid values are lower-case text everywhere in this runtime.
        SQL_GUID => Value::str(text.to_ascii_lowercase()),
        _ => Value::str(text),
    }
}

fn clr_type(sql_ty: SQLSMALLINT) -> &'static str {
    match sql_ty {
        SQL_BIT => "System.Boolean",
        SQL_TINYINT => "System.Byte",
        SQL_SMALLINT => "System.Int16",
        SQL_INTEGER => "System.Int32",
        SQL_BIGINT => "System.Int64",
        SQL_REAL => "System.Single",
        SQL_FLOAT | SQL_DOUBLE => "System.Double",
        SQL_NUMERIC | SQL_DECIMAL => "System.Decimal",
        SQL_TYPE_TIMESTAMP | SQL_TYPE_DATE => "System.DateTime",
        SQL_SS_TIME2 => "System.TimeSpan",
        SQL_GUID => "System.Guid",
        SQL_BINARY | SQL_VARBINARY | SQL_LONGVARBINARY => "System.Byte[]",
        _ => "System.String",
    }
}

#[cfg(any(windows, unix))]
unsafe fn read_odbc_col(stmt: SQLHANDLE, col: SQLUSMALLINT, sql_ty: i16, buf: &mut [u16]) -> Value {
    let mut ind: SQLLEN = 0;
    match sql_ty {
        SQL_BIT | SQL_TINYINT | SQL_SMALLINT | SQL_INTEGER | SQL_BIGINT => {
            let mut n = 0i64;
            const SQL_C_SBIGINT: SQLSMALLINT = -25;
            let rc = SQLGetData(stmt, col, SQL_C_SBIGINT, &mut n as *mut _ as *mut c_void, 8, &mut ind);
            return if !is_ok(rc) || ind == SQL_NULL_DATA { Value::Null } else if sql_ty == SQL_BIT { Value::Bool(n != 0) } else if sql_ty == SQL_BIGINT { Value::I8(n) } else { Value::I4(n as i32) };
        }
        SQL_BINARY | SQL_VARBINARY | SQL_LONGVARBINARY => {
            let (mut all, size) = (Vec::new(), buf.len() * 2);
            loop {
                let rc = SQLGetData(stmt, col, SQL_C_BINARY, buf.as_mut_ptr() as *mut c_void, size as SQLLEN, &mut ind);
                if ind == SQL_NULL_DATA && all.is_empty() { return Value::Null; }
                if !is_ok(rc) { break; }
                let got = if ind < 0 || ind as usize > size { size } else { ind as usize };
                all.extend(buf.iter().flat_map(|u| u.to_le_bytes()).take(got).map(|b| Value::I4(b as i32)));
                if rc == SQL_SUCCESS { break; }
            }
            return Value::array("System.Byte", all);
        }
        _ => {}
    }
    // Everything else arrives as text.
    let mut text: Vec<u16> = Vec::new();
    loop {
        let rc = SQLGetData(stmt, col, SQL_C_WCHAR, buf.as_mut_ptr() as *mut c_void, (buf.len() * 2) as SQLLEN, &mut ind);
        if ind == SQL_NULL_DATA { return Value::Null; }
        if !is_ok(rc) { break; }
        let max = buf.len() - 1;
        let n = if ind < 0 { buf.iter().position(|&c| c == 0).unwrap_or(max) } else { (ind as usize / 2).min(max) };
        text.extend_from_slice(&buf[..n]);
        if rc == SQL_SUCCESS { break; }
    }
    from_text(String::from_utf16_lossy(&text), sql_ty)
}
fn is_sqlclient_obj(v: Option<&Value>, tag: &str) -> bool {
    v.map(|x| x.ftype() == tag || x.f_opt("$sql_kind").map(|k| k.to_display_string() == tag).unwrap_or(false)).unwrap_or(false)
}

fn make_conn(cs: String) -> Value {
    let v = Value::managed("System.Data.SqlClient.SqlConnection");
    v.setf("$sql_kind", Value::str("SqlConnection"));
    v.setf("$state", Value::native(Arc::new(Mutex::new(SqlConnState { conn_str: cs, odbc: None }))));
    v
}

fn make_cmd(sql: String, conn: Option<Value>) -> Value {
    let v = Value::managed("System.Data.SqlClient.SqlCommand");
    v.setf("$sql_kind", Value::str("SqlCommand"));
    v.setf("$state", Value::native(Arc::new(Mutex::new(SqlCmdState { conn, sql, cmd_type: 1, timeout: 30, params: Vec::new() }))));
    v
}

fn make_param(name: String, val: Value) -> Value {
    let v = Value::managed("System.Data.SqlClient.SqlParameter");
    v.setf("$sql_kind", Value::str("SqlParameter"));
    v.set("ParameterName", Value::str(name));
    v.set("Value", val);
    v.set("Direction", Value::I4(1));
    v
}

/// `(name, value)`, `(name, SqlDbType)` or `(name, SqlDbType, size)` after the receiver.
fn typed_param(args: &[Value]) -> Value {
    let p = make_param(args.get(1).map(|v| v.to_display_string()).unwrap_or_default(), Value::Null);
    match args.get(2) {
        Some(t @ Value::Enum(n, _)) if &**n == "System.Data.SqlDbType" => { p.set("SqlDbType", t.clone()); if let Some(size) = args.get(3) { p.set("Size", size.clone()); } }
        Some(v) => p.set("Value", v.clone()),
        None => {}
    }
    p
}

fn make_reader(sets: Vec<ResultSet>) -> Value {
    let v = Value::managed("System.Data.SqlClient.SqlDataReader");
    v.setf("$sql_kind", Value::str("SqlDataReader"));
    v.setf("$state", Value::native(Arc::new(Mutex::new(SqlReaderState { sets, set_idx: 0, row_idx: -1, closed: false }))));
    v
}

fn exec_cmd(cmd: &Value) -> Result<(Vec<ResultSet>, i32), String> {
    let st = cmd.f("$state").as_native::<Mutex<SqlCmdState>>().ok_or("Expected SqlCommand")?;
    let (conn_val, sql, cmd_type, timeout, objects) = {
        let g = st.lock().unwrap();
        (g.conn.clone(), g.sql.clone(), g.cmd_type, g.timeout, g.params.clone())
    };
    let params: Vec<Param> = objects.iter().map(param_of).collect();
    let conn_v = conn_val.ok_or("ExecuteReader: Connection property has not been initialized.")?;
    let cst = conn_v.f("$state").as_native::<Mutex<SqlConnState>>().ok_or("Invalid SqlConnection")?;
    let mut cg = cst.lock().unwrap();
    if cg.odbc.is_none() {
        let odbc = open_odbc(&cg.conn_str, true)?;
        cg.odbc = Some(odbc);
    }
    let pooled = std::mem::take(&mut cg.odbc.as_mut().unwrap().pooled);
    let mut r = execute_odbc(cg.odbc.as_ref().unwrap().dbc, &sql, cmd_type, timeout, &params);
    // The server closed a connection that waited in the pool; nothing has run on it yet.
    if pooled && matches!(&r, Err(e) if e.starts_with(LOST)) {
        cg.odbc = None;
        let odbc = open_odbc(&cg.conn_str, false)?;
        r = execute_odbc(odbc.dbc, &sql, cmd_type, timeout, &params);
        cg.odbc = Some(odbc);
    }
    if std::env::var_os("RUST_ASPNET_SQL").is_some() { eprintln!("SQL {} {:?} -> {:?}", sql, params.iter().map(|p| (&p.name, p.value.to_display_string())).collect::<Vec<_>>(), r.as_ref().map(|r| r.sets.iter().map(|s| s.rows.len()).collect::<Vec<_>>())); }
    let r = r.map_err(|e| e.trim_start_matches(LOST).to_string())?;
    for (i, v) in r.back { objects[i].set("Value", v); }
    Ok((r.sets, r.affected))
}
pub type Row = Vec<Value>;

/// Runs a stored procedure for the runtime itself: rows of the first result, return value and one output parameter.
pub fn run_procedure(conn_str: &str, name: &str, params: &[(&str, Value)], out: Option<&str>) -> Result<(Vec<Row>, i32, Value), String> {
    let fail = |e: String| crate::vm::throw::<()>("System.Data.SqlClient.SqlException", e.trim_start_matches(LOST)).unwrap_err();
    let mut list: Vec<Param> = params.iter().map(|(k, v)| param_of(&make_param(k.to_string(), v.clone()))).collect();
    if let Some(o) = out { list.push(Param { name: o.trim_start_matches('@').into(), value: Value::Null, direction: 2, sql_type: if o.ends_with("UserId") { SQL_GUID } else { SQL_INTEGER }, size: 0 }); }
    list.push(Param { name: "$return".into(), value: Value::Null, direction: 6, sql_type: SQL_INTEGER, size: 0 });
    let mut conn = open_odbc(conn_str, true).map_err(fail)?;
    let mut r = execute_odbc(conn.dbc, name, 4, 30, &list);
    if conn.pooled && matches!(&r, Err(e) if e.starts_with(LOST)) {
        conn = open_odbc(conn_str, false).map_err(fail)?;
        r = execute_odbc(conn.dbc, name, 4, 30, &list);
    }
    conn.release();
    let r = r.map_err(fail)?;
    let at = |i: usize| r.back.iter().find(|b| b.0 == i).map(|b| b.1.clone()).unwrap_or(Value::Null);
    let (code, value) = (at(list.len() - 1).as_i32(), if out.is_some() { at(list.len() - 2) } else { Value::Null });
    Ok((r.sets.into_iter().next().map(|s| s.rows).unwrap_or_default(), code, value))
}

fn reader_cell(reader: &Value, col_arg: Option<&Value>) -> Value {
    let Some(st) = reader.f("$state").as_native::<Mutex<SqlReaderState>>() else { return Value::Null };
    let g = st.lock().unwrap();
    let Some(rs) = g.sets.get(g.set_idx) else { return Value::Null };
    if g.row_idx < 0 || (g.row_idx as usize) >= rs.rows.len() {
        return Value::Null;
    }
    let row = &rs.rows[g.row_idx as usize];
    let idx = match col_arg {
        Some(Value::Str(name)) => rs.columns.iter().position(|(c, _)| c.eq_ignore_ascii_case(name)).unwrap_or(usize::MAX),
        Some(v) => v.as_i32() as usize,
        None => 0,
    };
    row.get(idx).cloned().unwrap_or(Value::Null)
}

pub fn dispatch_sqlclient(class_name: &str, method_name: &str, args: &[Value]) -> Option<Result<Option<Value>, String>> {
    let s = |i: usize| args.get(i).map(|v| v.to_display_string()).unwrap_or_default();
    let a = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let some = |v: Value| Some(Ok(Some(v)));
    let void = Some(Ok(None));

    // ---- DbProviderFactories & SqlClientFactory ----
    if class_name == "System.Data.Common.DbProviderFactories" {
        return match method_name {
            "GetFactory" => some(Value::managed("System.Data.SqlClient.SqlClientFactory")),
            "GetFactoryClasses" => some(crate::bcl::new_table("DbProviderFactories", vec![("InvariantName".into(), "System.String".into())])),
            _ => None,
        };
    }
    if matches!(class_name, "System.Data.SqlClient.SqlClientFactory" | "System.Data.Common.DbProviderFactory")
        && (class_name == "System.Data.SqlClient.SqlClientFactory" || args.first().map(|v| v.ftype() == "System.Data.SqlClient.SqlClientFactory").unwrap_or(false))
    {
        return match method_name {
            "CreateConnection" => some(make_conn(String::new())),
            "CreateCommand" => some(make_cmd(String::new(), None)),
            "CreateParameter" => some(make_param(String::new(), Value::Null)),
            "CreateDataAdapter" => some(Value::managed("System.Data.SqlClient.SqlDataAdapter")),
            "CreateConnectionStringBuilder" => some(Value::managed("System.Data.SqlClient.SqlConnectionStringBuilder")),
            "CreateCommandBuilder" => some(Value::managed("System.Data.SqlClient.SqlCommandBuilder")),
            _ => None,
        };
    }

    // ---- SqlConnectionStringBuilder ----
    if matches!(class_name, "System.Data.SqlClient.SqlConnectionStringBuilder" | "System.Data.Common.DbConnectionStringBuilder") {
        return match method_name {
            ".ctor" => {
                let b = Value::managed("System.Data.SqlClient.SqlConnectionStringBuilder");
                if args.len() > 1 {
                    let cs = s(1);
                    b.set("ConnectionString", Value::str(cs.clone()));
                    for part in cs.split(';') {
                        if let Some((k, v)) = part.split_once('=') {
                            match k.trim().to_ascii_lowercase().as_str() {
                                "data source" | "server" => b.set("DataSource", Value::str(v.trim())),
                                "initial catalog" | "database" => b.set("InitialCatalog", Value::str(v.trim())),
                                "integrated security" => b.set("IntegratedSecurity", Value::Bool(v.trim().eq_ignore_ascii_case("true") || v.trim().eq_ignore_ascii_case("sspi"))),
                                "user id" | "uid" => b.set("UserID", Value::str(v.trim())),
                                "password" | "pwd" => b.set("Password", Value::str(v.trim())),
                                "attachdbfilename" => b.set("AttachDBFilename", Value::str(v.trim())),
                                _ => {}
                            }
                        }
                    }
                }
                some(b)
            }
            n if n.starts_with("get_") => some(a(0).get(&n[4..])),
            n if n.starts_with("set_") => { a(0).set(&n[4..], a(1)); void }
            "ToString" => some(a(0).get("ConnectionString")),
            _ => None,
        };
    }

    // ---- SqlConnection ----
    if class_name == "System.Data.SqlClient.SqlConnection"
        || (matches!(class_name, "System.Data.Common.DbConnection" | "System.Data.IDbConnection") && is_sqlclient_obj(args.first(), "SqlConnection"))
    {
        return match method_name {
            ".ctor" => some(make_conn(if args.len() > 1 { s(1) } else { String::new() })),
            "get_ConnectionString" => {
                let cs = a(0).f("$state").as_native::<Mutex<SqlConnState>>().map(|st| st.lock().unwrap().conn_str.clone()).unwrap_or_default();
                some(Value::str(cs))
            }
            "set_ConnectionString" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlConnState>>() {
                    st.lock().unwrap().conn_str = s(1);
                }
                void
            }
            "Open" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlConnState>>() {
                    let mut g = st.lock().unwrap();
                    if g.odbc.is_none() {
                        match open_odbc(&g.conn_str, true) {
                            Ok(o) => g.odbc = Some(o),
                            Err(e) => return Some(crate::vm::throw("System.Data.SqlClient.SqlException", e.trim_start_matches(LOST))),
                        }
                    }
                }
                void
            }
            "Close" | "Dispose" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlConnState>>() {
                    st.lock().unwrap().close();
                }
                void
            }
            "get_State" => {
                let open = a(0).f("$state").as_native::<Mutex<SqlConnState>>().map(|st| st.lock().unwrap().odbc.is_some()).unwrap_or(false);
                some(Value::Enum("System.Data.ConnectionState".into(), if open { 1 } else { 0 }))
            }
            "CreateCommand" => some(make_cmd(String::new(), Some(a(0)))),
            "BeginTransaction" | "BeginDbTransaction" => {
                let level = args.iter().skip(1).find(|v| !v.is_str()).map(|v| v.as_i64()).unwrap_or(4096);
                let Some(st) = a(0).f("$state").as_native::<Mutex<SqlConnState>>() else { return None };
                let mut g = st.lock().unwrap();
                let Some(odbc) = g.odbc.as_mut() else { return Some(crate::vm::throw("System.InvalidOperationException", "Invalid operation. The connection is closed.")) };
                if odbc.in_tx { return Some(crate::vm::throw("System.InvalidOperationException", "SqlConnection does not support parallel transactions.")); }
                if let Err(e) = odbc.begin(level) { return Some(crate::vm::throw("System.Data.SqlClient.SqlException", e.trim_start_matches(LOST))); }
                some(Value::managed("System.Data.SqlClient.SqlTransaction").with("Connection", a(0)).with("IsolationLevel", Value::Enum("System.Data.IsolationLevel".into(), if level <= 0 { 4096 } else { level })))
            }
            "get_Database" => some(Value::str("Database")),
            "get_DataSource" => some(Value::str("(LocalDB)\\MSSQLLocalDB")),
            "get_ServerVersion" => some(Value::str("17.00.4025")),
            "ClearPool" | "ClearAllPools" => void,
            _ => None,
        };
    }

    // ---- SqlTransaction ----
    if matches!(class_name, "System.Data.SqlClient.SqlTransaction" | "System.Data.Common.DbTransaction" | "System.Data.IDbTransaction")
        && (class_name.contains("SqlTransaction") || args.first().map(|v| v.ftype() == "System.Data.SqlClient.SqlTransaction").unwrap_or(false))
    {
        return match method_name {
            "Commit" | "Rollback" | "Dispose" => {
                let conn = a(0).get("Connection");
                if conn.is_null() { return if method_name == "Dispose" { void } else { Some(crate::vm::throw("System.InvalidOperationException", "This SqlTransaction has completed; it is no longer usable.")) }; }
                a(0).set("Connection", Value::Null);
                let done = conn.f("$state").as_native::<Mutex<SqlConnState>>().and_then(|st| st.lock().unwrap().odbc.as_mut().map(|o| o.end(method_name == "Commit")));
                match done { Some(Err(e)) => Some(crate::vm::throw("System.Data.SqlClient.SqlException", e.trim_start_matches(LOST))), _ => void }
            }
            "get_IsolationLevel" => some(a(0).get("IsolationLevel")),
            "get_Connection" => some(a(0).get("Connection")),
            _ => None,
        };
    }

    // ---- SqlCommand ----
    if class_name == "System.Data.SqlClient.SqlCommand"
        || (matches!(class_name, "System.Data.Common.DbCommand" | "System.Data.IDbCommand") && is_sqlclient_obj(args.first(), "SqlCommand"))
    {
        return match method_name {
            ".ctor" => {
                let (sql, conn) = if args.len() >= 3 {
                    (s(1), Some(a(2)))
                } else if args.len() == 2 {
                    if is_sqlclient_obj(args.get(1), "SqlConnection") {
                        (String::new(), Some(a(1)))
                    } else {
                        (s(1), None)
                    }
                } else {
                    (String::new(), None)
                };
                some(make_cmd(sql, conn))
            }
            "get_CommandText" => {
                let sql = a(0).f("$state").as_native::<Mutex<SqlCmdState>>().map(|st| st.lock().unwrap().sql.clone()).unwrap_or_default();
                some(Value::str(sql))
            }
            "set_CommandText" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlCmdState>>() {
                    st.lock().unwrap().sql = s(1);
                }
                void
            }
            "get_CommandType" => {
                let ct = a(0).f("$state").as_native::<Mutex<SqlCmdState>>().map(|st| st.lock().unwrap().cmd_type).unwrap_or(1);
                some(Value::Enum("System.Data.CommandType".into(), ct as i64))
            }
            "set_CommandType" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlCmdState>>() {
                    st.lock().unwrap().cmd_type = a(1).as_i32();
                }
                void
            }
            "get_CommandTimeout" => {
                let t = a(0).f("$state").as_native::<Mutex<SqlCmdState>>().map(|st| st.lock().unwrap().timeout).unwrap_or(30);
                some(Value::I4(t))
            }
            "set_CommandTimeout" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlCmdState>>() {
                    st.lock().unwrap().timeout = a(1).as_i32();
                }
                void
            }
            "get_Connection" => {
                let c = a(0).f("$state").as_native::<Mutex<SqlCmdState>>().and_then(|st| st.lock().unwrap().conn.clone()).unwrap_or(Value::Null);
                some(c)
            }
            "set_Connection" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlCmdState>>() {
                    st.lock().unwrap().conn = if a(1).is_null() { None } else { Some(a(1)) };
                }
                void
            }
            "Dispose" | "Prepare" | "Cancel" => void,
            "set_Transaction" => { a(0).setf("$tx", a(1)); void }
            "get_Transaction" => some(a(0).f("$tx")),
            "CreateParameter" => some(make_param(String::new(), Value::Null)),
            "get_Parameters" => {
                let pc = Value::managed("System.Data.SqlClient.SqlParameterCollection");
                pc.setf("$sql_kind", Value::str("SqlParameterCollection"));
                pc.setf("$cmd", a(0));
                some(pc)
            }
            "ExecuteNonQuery" => match exec_cmd(&a(0)) {
                Ok((_, n)) => some(Value::I4(n)),
                Err(e) => Some(crate::vm::throw("System.Data.SqlClient.SqlException", e)),
            },
            "ExecuteScalar" => match exec_cmd(&a(0)) {
                Ok((sets, _)) => {
                    let v = sets.first().and_then(|rs| rs.rows.first()).and_then(|r| r.first()).cloned().unwrap_or(Value::Null);
                    some(v)
                }
                Err(e) => Some(crate::vm::throw("System.Data.SqlClient.SqlException", e)),
            },
            "ExecuteReader" => match exec_cmd(&a(0)) {
                Ok((sets, _)) => some(make_reader(sets)),
                Err(e) => Some(crate::vm::throw("System.Data.SqlClient.SqlException", e)),
            },
            _ => None,
        };
    }

    // ---- SqlParameter & SqlParameterCollection ----
    if class_name == "System.Data.SqlClient.SqlParameter"
        || (matches!(class_name, "System.Data.Common.DbParameter" | "System.Data.IDbDataParameter" | "System.Data.IDataParameter")
            && is_sqlclient_obj(args.first(), "SqlParameter"))
    {
        return match method_name {
            ".ctor" => {
                some(typed_param(args))
            }
            n if n.starts_with("get_") => some(a(0).get(&n[4..])),
            n if n.starts_with("set_") => { a(0).set(&n[4..], a(1)); void }
            _ => None,
        };
    }
    if class_name == "System.Data.SqlClient.SqlParameterCollection"
        || (matches!(class_name, "System.Data.Common.DbParameterCollection" | "System.Data.IDataParameterCollection" | "System.Collections.IList" | "System.Collections.ICollection" | "System.Collections.IEnumerable")
            && is_sqlclient_obj(args.first(), "SqlParameterCollection"))
    {
        let cmd = a(0).f("$cmd");
        let st = cmd.f("$state").as_native::<Mutex<SqlCmdState>>()?;
        return match method_name {
            "Add" => {
                let p = if args.len() >= 3 {
                    typed_param(args)
                } else if a(1).is_managed() {
                    a(1)
                } else {
                    make_param(String::new(), a(1))
                };
                let idx = {
                    let mut g = st.lock().unwrap();
                    g.params.push(p.clone());
                    g.params.len() as i32 - 1
                };
                some(if class_name == "System.Data.SqlClient.SqlParameterCollection" { p } else { Value::I4(idx) })
            }
            "AddWithValue" => {
                let p = make_param(s(1), a(2));
                st.lock().unwrap().params.push(p.clone());
                some(p)
            }
            "AddRange" => {
                let items = a(1).items();
                st.lock().unwrap().params.extend(items);
                void
            }
            "Clear" => { st.lock().unwrap().params.clear(); void }
            "get_Count" => some(Value::I4(st.lock().unwrap().params.len() as i32)),
            "get_Item" => {
                let g = st.lock().unwrap();
                let v = match &args[1] {
                    Value::I4(i) => g.params.get(*i as usize).cloned(),
                    _ => {
                        let k = param_name_norm(&s(1));
                        g.params.iter().find(|p| param_name_norm(&p.gs("ParameterName")) == k).cloned()
                    }
                };
                some(v.unwrap_or(Value::Null))
            }
            "GetEnumerator" => {
                let items = st.lock().unwrap().params.clone();
                some(Value::obj(ObjData::Enumerator { items, index: -1 }))
            }
            "CopyTo" => {
                let src = st.lock().unwrap().params.clone();
                let at = a(2).as_i32().max(0) as usize;
                a(1).edit_items(|dst| {
                    for (i, p) in src.into_iter().enumerate() {
                        if at + i < dst.len() { dst[at + i] = p; }
                    }
                });
                void
            }
            _ => None,
        };
    }

    // ---- SqlCommandBuilder ----
    if class_name == "System.Data.SqlClient.SqlCommandBuilder" && method_name == "DeriveParameters" {
        let cmd = a(0);
        if let Some(st) = cmd.f("$state").as_native::<Mutex<SqlCmdState>>() {
            let (conn_val, sp_name) = {
                let g = st.lock().unwrap();
                (g.conn.clone(), g.sql.clone())
            };
            if let Some(conn_v) = conn_val {
                let qcmd = make_cmd(
                    format!("SELECT name FROM sys.parameters WHERE object_id = OBJECT_ID(N'{}') ORDER BY parameter_id", sp_name.replace('\'', "''")),
                    Some(conn_v),
                );
                if let Ok((sets, _)) = exec_cmd(&qcmd) {
                    let mut g = st.lock().unwrap();
                    g.params.clear();
                    if let Some(rs) = sets.first() {
                        for row in &rs.rows {
                            if let Some(pname) = row.first() {
                                g.params.push(make_param(pname.to_display_string(), Value::Null));
                            }
                        }
                    }
                }
            }
        }
        return void;
    }

    // ---- SqlDataReader ----
    if class_name == "System.Data.SqlClient.SqlDataReader"
        || (matches!(class_name, "System.Data.Common.DbDataReader" | "System.Data.IDataReader" | "System.Data.IDataRecord")
            && is_sqlclient_obj(args.first(), "SqlDataReader"))
    {
        return match method_name {
            "Read" => {
                let ok = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().map(|st| {
                    let mut g = st.lock().unwrap();
                    let len = g.sets.get(g.set_idx).map(|rs| rs.rows.len()).unwrap_or(0);
                    g.row_idx += 1;
                    (g.row_idx as usize) < len
                }).unwrap_or(false);
                some(Value::Bool(ok))
            }
            "NextResult" => {
                let ok = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().map(|st| {
                    let mut g = st.lock().unwrap();
                    if g.set_idx + 1 < g.sets.len() {
                        g.set_idx += 1;
                        g.row_idx = -1;
                        true
                    } else {
                        false
                    }
                }).unwrap_or(false);
                some(Value::Bool(ok))
            }
            "get_HasRows" => {
                let has = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().map(|st| {
                    let g = st.lock().unwrap();
                    g.sets.get(g.set_idx).map(|rs| !rs.rows.is_empty()).unwrap_or(false)
                }).unwrap_or(false);
                some(Value::Bool(has))
            }
            "get_FieldCount" => {
                let n = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().map(|st| {
                    let g = st.lock().unwrap();
                    g.sets.get(g.set_idx).map(|rs| rs.columns.len() as i32).unwrap_or(0)
                }).unwrap_or(0);
                some(Value::I4(n))
            }
            "get_IsClosed" => {
                let c = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().map(|st| st.lock().unwrap().closed).unwrap_or(true);
                some(Value::Bool(c))
            }
            "GetName" => {
                let idx = a(1).as_i32().max(0) as usize;
                let n = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().and_then(|st| {
                    let g = st.lock().unwrap();
                    g.sets.get(g.set_idx).and_then(|rs| rs.columns.get(idx)).map(|c| c.0.clone())
                }).unwrap_or_default();
                some(Value::str(n))
            }
            "GetOrdinal" => {
                let name = s(1);
                let idx = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().and_then(|st| {
                    let g = st.lock().unwrap();
                    g.sets.get(g.set_idx).and_then(|rs| rs.columns.iter().position(|(c, _)| c.eq_ignore_ascii_case(&name))).map(|i| i as i32)
                }).unwrap_or(-1);
                some(Value::I4(idx))
            }
            "GetFieldType" => {
                let idx = a(1).as_i32().max(0) as usize;
                let ty = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().and_then(|st| {
                    let g = st.lock().unwrap();
                    g.sets.get(g.set_idx).and_then(|rs| rs.columns.get(idx)).map(|(_, t)| clr_type(*t))
                }).unwrap_or("System.Object");
                some(Value::str(ty))
            }
            "GetSchemaTable" => {
                let tbl = crate::bcl::new_table(
                    "SchemaTable",
                    vec![
                        ("ColumnName".into(), "System.String".into()),
                        ("ColumnOrdinal".into(), "System.Int32".into()),
                        ("DataType".into(), "System.Type".into()),
                    ],
                );
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlReaderState>>() {
                    let g = st.lock().unwrap();
                    if let Some(rs) = g.sets.get(g.set_idx) {
                        for (i, (cname, sql_ty)) in rs.columns.iter().enumerate() {
                            let ty = clr_type(*sql_ty);
                            crate::bcl::add_row(&tbl, vec![Value::str(cname.clone()), Value::I4(i as i32), Value::str(ty)]);
                        }
                    }
                }
                some(tbl)
            }
            "IsDBNull" => {
                let c = reader_cell(&a(0), args.get(1));
                some(Value::Bool(c.is_null() || c.ftype() == "System.DBNull"))
            }
            "GetValue" | "get_Item" => {
                let c = reader_cell(&a(0), args.get(1));
                if c.is_null() { return some(crate::bcl::dbnull()); }
                let ty = a(0).f("$state").as_native::<Mutex<SqlReaderState>>().and_then(|st| { let g = st.lock().unwrap(); let rs = g.sets.get(g.set_idx)?; let i = match &args[1] { Value::Str(n) => rs.columns.iter().position(|(c, _)| c.eq_ignore_ascii_case(n))?, v => v.as_i32() as usize }; rs.columns.get(i).map(|c| c.1) });
                some(crate::vm::box_small(c, ty.map(clr_type).unwrap_or("")).unwrap_or_else(|v| v))
            }
            "GetString" => some(Value::str(reader_cell(&a(0), args.get(1)).to_display_string())),
            "GetInt32" | "GetInt16" | "GetByte" => some(Value::I4(reader_cell(&a(0), args.get(1)).as_i32())),
            "GetInt64" => some(Value::I8(reader_cell(&a(0), args.get(1)).as_i64())),
            "GetDouble" | "GetFloat" => some(Value::R8(reader_cell(&a(0), args.get(1)).as_f64())),
            "GetBoolean" => some(Value::Bool(reader_cell(&a(0), args.get(1)).as_bool())),
            "GetDecimal" => {
                let v = reader_cell(&a(0), args.get(1));
                some(match v {
                    Value::Dec(_) => v,
                    _ => Decimal::parse(&v.to_display_string()).map(Value::Dec).unwrap_or(Value::Dec(Decimal::new(0, 0))),
                })
            }
            "GetDateTime" => {
                let v = reader_cell(&a(0), args.get(1));
                some(if v.ticks().is_some() { v } else { Value::date(crate::format::parse_date(&v.to_display_string()).unwrap_or(0)) })
            }
            "GetGuid" => some(Value::str(reader_cell(&a(0), args.get(1)).to_display_string())),
            "GetValues" => {
                let st = a(0).f("$state").as_native::<Mutex<SqlReaderState>>();
                let mut count = 0;
                if let Some(st) = st {
                    let g = st.lock().unwrap();
                    if let Some(rs) = g.sets.get(g.set_idx) {
                        if g.row_idx >= 0 && (g.row_idx as usize) < rs.rows.len() {
                            let row = &rs.rows[g.row_idx as usize];
                            a(1).edit_items(|dst| {
                                count = row.len().min(dst.len());
                                for i in 0..count { dst[i] = row[i].clone(); }
                            });
                        }
                    }
                }
                some(Value::I4(count as i32))
            }
            "Close" | "Dispose" => {
                if let Some(st) = a(0).f("$state").as_native::<Mutex<SqlReaderState>>() {
                    st.lock().unwrap().closed = true;
                }
                void
            }
            _ => None,
        };
    }

    // ---- SqlDataAdapter ----
    if class_name == "System.Data.SqlClient.SqlDataAdapter" {
        return match method_name {
            ".ctor" => {
                let da = Value::managed(class_name);
                if args.len() > 1 { da.set("SelectCommand", a(1)); }
                some(da)
            }
            "set_SelectCommand" => { a(0).set("SelectCommand", a(1)); void }
            "get_SelectCommand" => some(a(0).get("SelectCommand")),
            "Fill" => {
                let cmd = a(0).get("SelectCommand");
                match exec_cmd(&cmd) {
                    Ok((sets, _)) => {
                        let target = a(1);
                        let mut total = 0;
                        for (idx, rs) in sets.into_iter().enumerate() {
                            let cols: Vec<(String, String)> = rs.columns.iter().map(|(n, t)| (n.clone(), clr_type(*t).into())).collect();
                            let tbl = if target.ftype() == "System.Data.DataSet" {
                                let t = crate::bcl::new_table(&format!("Table{}", if idx == 0 { String::new() } else { idx.to_string() }), cols);
                                target.f("$tables").edit_items(|x| x.push(t.clone()));
                                t
                            } else {
                                target.setf("$cols", crate::bcl::new_table("", cols).f("$cols"));
                                target.clone()
                            };
                            total += rs.rows.len();
                            for row in rs.rows {
                                crate::bcl::add_row(&tbl, row);
                            }
                        }
                        some(Value::I4(total as i32))
                    }
                    Err(e) => Some(crate::vm::throw("System.Data.SqlClient.SqlException", e)),
                }
            }
            "Dispose" => void,
            _ => None,
        };
    }

    None
}
