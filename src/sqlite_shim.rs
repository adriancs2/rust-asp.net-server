use rusqlite::types::Value as SqlVal;
use rusqlite::{params_from_iter, Connection};

use crate::datetime::format_ticks_iso;
use crate::value::{ObjData, Value, ObjRef};

pub fn dispatch_sqlite(
    class_name: &str,
    method_name: &str,
    args: Vec<Value>,
) -> Option<Result<Option<Value>, String>> {
    match (class_name, method_name) {
        // ---- SQLiteConnection ----
        ("System.Data.SQLite.SQLiteConnection", ".ctor") => {
            let cs = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            Some(Ok(Some(Value::obj(ObjData::SqliteConn {
                conn_str: cs,
                conn: None,
            }))))
        }
        ("System.Data.SQLite.SQLiteConnection", "Open")
        | ("System.Data.Common.DbConnection", "Open") => {
            if let Some(Value::Obj(o)) = args.first() {
                let mut g = o.lock().unwrap();
                if let ObjData::SqliteConn { ref conn_str, ref mut conn } = *g {
                    let path = parse_data_source(conn_str);
                    let res = if path == ":memory:" || path.is_empty() {
                        Connection::open_in_memory()
                    } else {
                        Connection::open(&path)
                    };
                    match res {
                        Ok(c) => {
                            let _ = c.execute_batch("PRAGMA foreign_keys = ON;");
                            *conn = Some(Box::new(c));
                            return Some(Ok(None));
                        }
                        Err(e) => return Some(Err(format!("SQLiteConnection.Open({}): {}", path, e))),
                    }
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteConnection", "Close")
        | ("System.Data.SQLite.SQLiteConnection", "Dispose")
        | ("System.Data.Common.DbConnection", "Close")
        | ("System.Data.Common.DbConnection", "Dispose") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteConn { ref mut conn, .. } = *o.lock().unwrap() {
                    *conn = None;
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteConnection", "get_State")
        | ("System.Data.Common.DbConnection", "get_State") => {
            let open = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteConn { ref conn, .. } = *o.lock().unwrap() {
                    conn.is_some()
                } else {
                    false
                }
            } else {
                false
            };
            Some(Ok(Some(Value::I4(if open { 1 } else { 0 }))))
        }
        ("System.Data.SQLite.SQLiteConnection", "CreateCommand")
        | ("System.Data.Common.DbConnection", "CreateCommand") => {
            if let Some(Value::Obj(conn_arc)) = args.first() {
                return Some(Ok(Some(Value::obj(ObjData::SqliteCmd {
                    conn: ObjRef::clone(conn_arc),
                    sql: String::new(),
                    params: Default::default(),
                }))));
            }
            Some(Err("CreateCommand on non-connection".into()))
        }
        ("System.Data.SQLite.SQLiteConnection", "BeginTransaction")
        | ("System.Data.Common.DbConnection", "BeginTransaction") => {
            if let Some(Value::Obj(conn_arc)) = args.first() {
                let g = conn_arc.lock().unwrap();
                if let ObjData::SqliteConn { conn: Some(ref c), .. } = *g {
                    if let Err(e) = c.execute_batch("BEGIN") {
                        return Some(Err(format!("SQLite BeginTransaction: {}", e)));
                    }
                }
                drop(g);
                let tx = Value::managed("System.Data.SQLite.SQLiteTransaction")
                    .with_raw("$conn", Value::Obj(ObjRef::clone(conn_arc)))
                    .with_raw("$done", Value::Bool(false));
                return Some(Ok(Some(tx)));
            }
            Some(Err("BeginTransaction on non-connection".into()))
        }
        ("System.Data.SQLite.SQLiteTransaction", "Commit")
        | ("System.Data.Common.DbTransaction", "Commit") => {
            if let Some(tx) = args.first() {
                if !tx.f("$done").as_bool() {
                    tx.setf("$done", Value::Bool(true));
                    if let Value::Obj(conn_arc) = tx.f("$conn") {
                        let g = conn_arc.lock().unwrap();
                        if let ObjData::SqliteConn { conn: Some(ref c), .. } = *g {
                            if let Err(e) = c.execute_batch("COMMIT") {
                                return Some(Err(format!("SQLite Commit: {}", e)));
                            }
                        }
                    }
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteTransaction", "Rollback")
        | ("System.Data.Common.DbTransaction", "Rollback") => {
            if let Some(tx) = args.first() {
                if !tx.f("$done").as_bool() {
                    tx.setf("$done", Value::Bool(true));
                    if let Value::Obj(conn_arc) = tx.f("$conn") {
                        let g = conn_arc.lock().unwrap();
                        if let ObjData::SqliteConn { conn: Some(ref c), .. } = *g {
                            let _ = c.execute_batch("ROLLBACK");
                        }
                    }
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteTransaction", "Dispose")
        | ("System.Data.Common.DbTransaction", "Dispose") => {
            if let Some(tx) = args.first() {
                if !tx.f("$done").as_bool() {
                    tx.setf("$done", Value::Bool(true));
                    if let Value::Obj(conn_arc) = tx.f("$conn") {
                        let g = conn_arc.lock().unwrap();
                        if let ObjData::SqliteConn { conn: Some(ref c), .. } = *g {
                            let _ = c.execute_batch("ROLLBACK");
                        }
                    }
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteCommand", "set_Transaction")
        | ("System.Data.Common.DbCommand", "set_Transaction") => Some(Ok(None)),

        // ---- SQLiteCommand ----
        ("System.Data.SQLite.SQLiteCommand", ".ctor") => {
            let (sql, conn_val) = if args.len() >= 3 {
                (args[1].to_display_string(), args[2].clone())
            } else if args.len() == 2 {
                if let Value::Obj(ref o) = args[1] {
                    if matches!(*o.lock().unwrap(), ObjData::SqliteConn { .. }) {
                        (String::new(), args[1].clone())
                    } else {
                        (args[1].to_display_string(), Value::Null)
                    }
                } else {
                    (args[1].to_display_string(), Value::Null)
                }
            } else {
                (String::new(), Value::Null)
            };
            let conn = match conn_val {
                Value::Obj(o) => o,
                _ => ObjRef::new(ObjData::SqliteConn {
                    conn_str: String::new(),
                    conn: None,
                }),
            };
            Some(Ok(Some(Value::obj(ObjData::SqliteCmd {
                conn,
                sql,
                params: Default::default(),
            }))))
        }
        ("System.Data.SQLite.SQLiteCommand", "set_CommandText")
        | ("System.Data.Common.DbCommand", "set_CommandText") => {
            let sql = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteCmd { sql: ref mut s, .. } = *o.lock().unwrap() {
                    *s = sql;
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteCommand", "get_CommandText")
        | ("System.Data.Common.DbCommand", "get_CommandText") => {
            let sql = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteCmd { ref sql, .. } = *o.lock().unwrap() {
                    sql.clone()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            Some(Ok(Some(Value::str(sql))))
        }
        ("System.Data.SQLite.SQLiteCommand", "set_Connection")
        | ("System.Data.Common.DbCommand", "set_Connection") => {
            if let (Some(Value::Obj(cmd_o)), Some(Value::Obj(conn_o))) = (args.first(), args.get(1)) {
                if let ObjData::SqliteCmd { ref mut conn, .. } = *cmd_o.lock().unwrap() {
                    *conn = ObjRef::clone(conn_o);
                }
            }
            Some(Ok(None))
        }
        ("System.Data.SQLite.SQLiteCommand", "get_Parameters")
        | ("System.Data.Common.DbCommand", "get_Parameters") => {
            if let Some(Value::Obj(cmd_o)) = args.first() {
                return Some(Ok(Some(Value::obj(ObjData::SqliteParamList {
                    cmd: ObjRef::clone(cmd_o),
                }))));
            }
            Some(Ok(Some(Value::Null)))
        }
        ("System.Data.SQLite.SQLiteCommand", "Dispose")
        | ("System.Data.Common.DbCommand", "Dispose") => Some(Ok(None)),

        ("System.Data.SQLite.SQLiteCommand", "ExecuteNonQuery")
        | ("System.Data.Common.DbCommand", "ExecuteNonQuery") => {
            Some(exec_non_query(args.first()))
        }
        ("System.Data.SQLite.SQLiteCommand", "ExecuteScalar")
        | ("System.Data.Common.DbCommand", "ExecuteScalar") => {
            Some(exec_scalar(args.first()))
        }
        ("System.Data.SQLite.SQLiteCommand", "ExecuteReader")
        | ("System.Data.Common.DbCommand", "ExecuteReader") => {
            Some(exec_reader(args.first()))
        }

        // ---- SQLiteParameter & SQLiteParameterCollection ----
        ("System.Data.SQLite.SQLiteParameter", ".ctor") => {
            let name = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            Some(Ok(Some(Value::obj(ObjData::Tuple(vec![Value::str(name), val])))))
        }
        ("System.Data.SQLite.SQLiteParameterCollection", "Add")
        | ("System.Data.Common.DbParameterCollection", "Add") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteParamList { ref cmd } = *o.lock().unwrap() {
                    let pair = if args.len() >= 3 {
                        (args[1].to_display_string(), args[2].clone())
                    } else if let Some(Value::Obj(p)) = args.get(1) {
                        if let ObjData::Tuple(ref items) = *p.lock().unwrap() {
                            (
                                items.first().map(|v| v.to_display_string()).unwrap_or_default(),
                                items.get(1).cloned().unwrap_or(Value::Null),
                            )
                        } else {
                            (String::new(), Value::Null)
                        }
                    } else {
                        (String::new(), Value::Null)
                    };
                    if !pair.0.is_empty() {
                        if let ObjData::SqliteCmd { ref mut params, .. } = *cmd.lock().unwrap() {
                            params.push(pair);
                        }
                    }
                }
            }
            Some(Ok(Some(Value::Null)))
        }
        ("System.Data.SQLite.SQLiteParameterCollection", "AddWithValue") => {
            let name = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteParamList { ref cmd } = *o.lock().unwrap() {
                    if let ObjData::SqliteCmd { ref mut params, .. } = *cmd.lock().unwrap() {
                        params.push((name, val));
                    }
                }
            }
            Some(Ok(Some(Value::Null)))
        }
        ("System.Data.SQLite.SQLiteParameterCollection", "Clear")
        | ("System.Data.Common.DbParameterCollection", "Clear") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteParamList { ref cmd } = *o.lock().unwrap() {
                    if let ObjData::SqliteCmd { ref mut params, .. } = *cmd.lock().unwrap() {
                        params.clear();
                    }
                }
            }
            Some(Ok(None))
        }

        // ---- SQLiteDataReader ----
        ("System.Data.SQLite.SQLiteDataReader", "Read")
        | ("System.Data.Common.DbDataReader", "Read") => {
            let ok = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteReader { ref rows, ref mut index, .. } = *o.lock().unwrap() {
                    *index += 1;
                    (*index as usize) < rows.len()
                } else {
                    false
                }
            } else {
                false
            };
            Some(Ok(Some(Value::I4(if ok { 1 } else { 0 }))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "get_FieldCount")
        | ("System.Data.Common.DbDataReader", "get_FieldCount") => {
            let n = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteReader { ref columns, .. } = *o.lock().unwrap() {
                    columns.len() as i32
                } else {
                    0
                }
            } else {
                0
            };
            Some(Ok(Some(Value::I4(n))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetName")
        | ("System.Data.Common.DbDataReader", "GetName") => {
            let idx = args.get(1).map(|v| v.as_i32() as usize).unwrap_or(0);
            let name = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteReader { ref columns, .. } = *o.lock().unwrap() {
                    columns.get(idx).cloned().unwrap_or_default()
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            Some(Ok(Some(Value::str(name))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "IsDBNull")
        | ("System.Data.Common.DbDataReader", "IsDBNull") => {
            let v = reader_cell(args.first(), args.get(1));
            Some(Ok(Some(Value::I4(if v.is_null() { 1 } else { 0 }))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetValue")
        | ("System.Data.SQLite.SQLiteDataReader", "get_Item")
        | ("System.Data.Common.DbDataReader", "GetValue")
        | ("System.Data.Common.DbDataReader", "get_Item") => {
            Some(Ok(Some(reader_cell(args.first(), args.get(1)))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetString")
        | ("System.Data.Common.DbDataReader", "GetString") => {
            Some(Ok(Some(Value::str(reader_cell(args.first(), args.get(1)).to_display_string()))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetInt32")
        | ("System.Data.Common.DbDataReader", "GetInt32") => {
            Some(Ok(Some(Value::I4(reader_cell(args.first(), args.get(1)).as_i32()))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetInt64")
        | ("System.Data.Common.DbDataReader", "GetInt64") => {
            Some(Ok(Some(Value::I8(reader_cell(args.first(), args.get(1)).as_i64()))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetDouble")
        | ("System.Data.Common.DbDataReader", "GetDouble") => {
            Some(Ok(Some(Value::R8(reader_cell(args.first(), args.get(1)).as_f64()))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "GetBoolean")
        | ("System.Data.Common.DbDataReader", "GetBoolean") => {
            Some(Ok(Some(Value::Bool(reader_cell(args.first(), args.get(1)).as_bool()))))
        }
        ("System.Data.SQLite.SQLiteDataReader", "Close")
        | ("System.Data.SQLite.SQLiteDataReader", "Dispose")
        | ("System.Data.Common.DbDataReader", "Close")
        | ("System.Data.Common.DbDataReader", "Dispose") => Some(Ok(None)),

        // ---- SQLiteDataAdapter & DataTable / DataRow ----
        ("System.Data.SQLite.SQLiteDataAdapter", ".ctor") => {
            if let Some(Value::Obj(cmd_o)) = args.get(1) {
                return Some(Ok(Some(Value::obj(ObjData::SqliteAdapter {
                    cmd: ObjRef::clone(cmd_o),
                }))));
            }
            Some(Ok(Some(Value::Null)))
        }
        ("System.Data.SQLite.SQLiteDataAdapter", "Dispose")
        | ("System.Data.Common.DbDataAdapter", "Dispose")
        | ("System.ComponentModel.Component", "Dispose") => Some(Ok(None)),
        ("System.Data.Common.DbDataAdapter", "Fill")
        | ("System.Data.Common.DataAdapter", "Fill")
        | ("System.Data.SQLite.SQLiteDataAdapter", "Fill") => {
            let cmd_val = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::SqliteAdapter { ref cmd } = *o.lock().unwrap() {
                    Some(Value::Obj(ObjRef::clone(cmd)))
                } else { None }
            } else { None };
            match exec_reader(cmd_val.as_ref()) {
                Ok(Some(Value::Obj(r_o))) => {
                    let (cols, rows) = if let ObjData::SqliteReader { ref columns, ref rows, .. } = *r_o.lock().unwrap() {
                        (columns.clone(), rows.to_vec())
                    } else { (Vec::new(), Vec::new()) };
                    let count = rows.len() as i32;
                    if let Some(Value::Obj(dt_o)) = args.get(1) {
                        if let ObjData::DataTable { ref mut columns, rows: ref mut dt_rows } = *dt_o.lock().unwrap() {
                            *columns = cols;
                            **dt_rows = rows;
                        }
                    }
                    Some(Ok(Some(Value::I4(count))))
                }
                Ok(_) => Some(Ok(Some(Value::I4(0)))),
                Err(e) => Some(Err(e)),
            }
        }
        ("System.Data.DataTable", ".ctor") => {
            Some(Ok(Some(Value::obj(ObjData::DataTable {
                columns: Vec::new(),
                rows: Default::default(),
            }))))
        }
        ("System.Data.DataTable", "get_Rows") => {
            let row_objs: Vec<Value> = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::DataTable { ref columns, ref rows } = *o.lock().unwrap() {
                    rows.iter()
                        .map(|vals| Value::obj(ObjData::DataRow { columns: columns.clone(), values: Box::new(vals.clone()) }))
                        .collect()
                } else { Vec::new() }
            } else { Vec::new() };
            Some(Ok(Some(Value::obj(ObjData::List(row_objs)))))
        }
        ("System.Data.DataTable", "get_Columns") => {
            let cols: Vec<Value> = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::DataTable { ref columns, .. } = *o.lock().unwrap() {
                    columns.iter().map(|c| Value::str(c.clone())).collect()
                } else { Vec::new() }
            } else { Vec::new() };
            Some(Ok(Some(Value::obj(ObjData::List(cols)))))
        }
        ("System.Data.DataRowCollection", "get_Count")
        | ("System.Data.InternalDataCollectionBase", "get_Count") => {
            let n = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() { items.len() as i32 } else { 0 }
            } else { 0 };
            Some(Ok(Some(Value::I4(n))))
        }
        ("System.Data.DataRowCollection", "get_Item") => {
            let idx = args.get(1).map(|v| v.as_i32() as usize).unwrap_or(0);
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref items) = *o.lock().unwrap() {
                    return Some(Ok(Some(items.get(idx).cloned().unwrap_or(Value::Null))));
                }
            }
            Some(Ok(Some(Value::Null)))
        }
        ("System.Data.DataRowCollection", "GetEnumerator")
        | ("System.Data.InternalDataCollectionBase", "GetEnumerator") => {
            let items = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref v) = *o.lock().unwrap() { v.clone() } else { Vec::new() }
            } else { Vec::new() };
            Some(Ok(Some(Value::obj(ObjData::Enumerator { items, index: -1 }))))
        }
        ("System.Data.DataColumnCollection", "Contains") => {
            let needle = args.get(1).map(|v| v.to_display_string()).unwrap_or_default();
            let has = if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::List(ref cols) = *o.lock().unwrap() {
                    cols.iter().any(|c| c.to_display_string().eq_ignore_ascii_case(&needle))
                } else { false }
            } else { false };
            Some(Ok(Some(Value::I4(if has { 1 } else { 0 }))))
        }
        ("System.Data.DataRow", "get_Item") => {
            if let Some(Value::Obj(o)) = args.first() {
                if let ObjData::DataRow { ref columns, ref values } = *o.lock().unwrap() {
                    let idx = match args.get(1) {
                        Some(Value::Str(name)) => columns
                            .iter()
                            .position(|c| c.eq_ignore_ascii_case(name))
                            .unwrap_or(usize::MAX),
                        Some(v) => v.as_i32() as usize,
                        None => 0,
                    };
                    return Some(Ok(Some(values.get(idx).cloned().unwrap_or(Value::Null))));
                }
            }
            Some(Ok(Some(Value::Null)))
        }

        _ => None,
    }
}

fn parse_data_source(conn_str: &str) -> String {
    for part in conn_str.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case("data source") {
                return v.trim().to_string();
            }
        }
    }
    conn_str.trim().to_string()
}

fn to_sql_val(v: &Value) -> SqlVal {
    match v {
        Value::Null => SqlVal::Null,
        Value::Bool(b) => SqlVal::Integer(if *b { 1 } else { 0 }),
        Value::I4(n) => SqlVal::Integer(*n as i64),
        Value::I8(n) => SqlVal::Integer(*n),
        Value::R8(f) => SqlVal::Real(*f),        Value::Dec(d) => SqlVal::Real(d.to_f64()),        Value::Char(_) => SqlVal::Text(v.to_display_string()),        Value::Enum(_, n) => SqlVal::Integer(*n),
        Value::Str(s) => SqlVal::Text(s.clone().to_string()),
        Value::Obj(o) => match &*o.lock().unwrap() {
            ObjData::DateTime(ticks, _) => SqlVal::Text(format_ticks_iso(*ticks)),
            ObjData::StringBuilder(s) => SqlVal::Text(s.clone()),
            _ => SqlVal::Text(v.to_display_string()),
        },
        Value::Ref(_) => SqlVal::Null,
        Value::Zero(_) => SqlVal::Integer(0),
    }
}

fn from_sql_val(v: SqlVal) -> Value {
    match v {
        SqlVal::Null => Value::Null,
        SqlVal::Integer(n) => {
            if n >= i32::MIN as i64 && n <= i32::MAX as i64 {
                Value::I4(n as i32)
            } else {
                Value::I8(n)
            }
        }
        SqlVal::Real(f) => Value::R8(f),
        SqlVal::Text(s) => Value::str(s),
        SqlVal::Blob(b) => Value::obj(ObjData::Array {
            elem_type: "System.Byte".into(),
            items: b.into_iter().map(|x| Value::I4(x as i32)).collect(),
        }),
    }
}

fn extract_cmd(arg: Option<&Value>) -> Result<(ObjRef, String, Vec<(String, Value)>), String> {
    if let Some(Value::Obj(o)) = arg {
        if let ObjData::SqliteCmd { ref conn, ref sql, ref params } = *o.lock().unwrap() {
            return Ok((ObjRef::clone(conn), sql.clone(), params.to_vec()));
        }
    }
    Err("Expected SQLiteCommand".into())
}

fn exec_non_query(arg: Option<&Value>) -> Result<Option<Value>, String> {
    let (conn_arc, sql, params) = extract_cmd(arg)?;
    let g = conn_arc.lock().unwrap();
    let ObjData::SqliteConn { conn: Some(ref c), .. } = *g else {
        return Err("SQLiteConnection is not open".into());
    };
    if params.is_empty() && sql.contains(';') {
        c.execute_batch(&sql).map_err(|e| format!("SQLite execute_batch: {}", e))?;
        return Ok(Some(Value::I4(0)));
    }
    let named: Vec<(String, SqlVal)> = params
        .iter()
        .map(|(k, v)| {
            let key = if k.starts_with('@') || k.starts_with(':') || k.starts_with('$') {
                k.clone()
            } else {
                format!("@{}", k)
            };
            (key, to_sql_val(v))
        })
        .collect();
    let param_refs: Vec<(&str, &dyn rusqlite::ToSql)> = named
        .iter()
        .map(|(k, v)| (k.as_str(), v as &dyn rusqlite::ToSql))
        .collect();
    if sql.contains(';') {
        let mut total = 0usize;
        for stmt_sql in split_sql_statements(&sql) {
            let trimmed = stmt_sql.trim();
            if trimmed.is_empty() { continue; }
            let used: Vec<(&str, &dyn rusqlite::ToSql)> = param_refs
                .iter()
                .copied()
                .filter(|(k, _)| trimmed.contains(*k))
                .collect();
            let n = if used.is_empty() {
                c.execute(trimmed, []).map_err(|e| format!("SQLite execute: {}", e))?
            } else {
                c.execute(trimmed, used.as_slice()).map_err(|e| format!("SQLite execute: {}", e))?
            };
            total += n;
        }
        return Ok(Some(Value::I4(total as i32)));
    }
    let n = if param_refs.is_empty() {
        c.execute(&sql, []).map_err(|e| format!("SQLite execute: {}", e))?
    } else {
        c.execute(&sql, param_refs.as_slice())
            .map_err(|e| format!("SQLite execute: {}", e))?
    };
    Ok(Some(Value::I4(n as i32)))
}

fn split_sql_statements(sql: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_single = false;
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_single && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 1;
                } else {
                    in_single = !in_single;
                }
            }
            b';' if !in_single => {
                out.push(&sql[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < sql.len() {
        out.push(&sql[start..]);
    }
    out
}

fn exec_scalar(arg: Option<&Value>) -> Result<Option<Value>, String> {
    let reader_val = exec_reader(arg)?.unwrap_or(Value::Null);
    if let Value::Obj(o) = reader_val {
        if let ObjData::SqliteReader { ref rows, .. } = *o.lock().unwrap() {
            if let Some(first_row) = rows.first() {
                return Ok(Some(first_row.first().cloned().unwrap_or(Value::Null)));
            }
        }
    }
    Ok(Some(Value::Null))
}

fn exec_reader(arg: Option<&Value>) -> Result<Option<Value>, String> {
    let (conn_arc, sql, params) = extract_cmd(arg)?;
    let g = conn_arc.lock().unwrap();
    let ObjData::SqliteConn { conn: Some(ref c), .. } = *g else {
        return Err("SQLiteConnection is not open".into());
    };
    let mut stmt = c.prepare(&sql).map_err(|e| format!("SQLite prepare: {} | SQL={}", e, sql))?;
    let col_count = stmt.column_count();
    let columns: Vec<String> = (0..col_count)
        .map(|i| stmt.column_name(i).unwrap_or("").to_string())
        .collect();

    let named: Vec<(String, SqlVal)> = params
        .iter()
        .map(|(k, v)| {
            let key = if k.starts_with('@') || k.starts_with(':') || k.starts_with('$') {
                k.clone()
            } else {
                format!("@{}", k)
            };
            (key, to_sql_val(v))
        })
        .collect();
    let param_refs: Vec<(&str, &dyn rusqlite::ToSql)> = named
        .iter()
        .map(|(k, v)| (k.as_str(), v as &dyn rusqlite::ToSql))
        .collect();

    let mut rows_out = Vec::new();
    let mut rows = if param_refs.is_empty() {
        stmt.query(params_from_iter(std::iter::empty::<SqlVal>()))
            .map_err(|e| format!("SQLite query: {}", e))?
    } else {
        stmt.query(param_refs.as_slice())
            .map_err(|e| format!("SQLite query: {}", e))?
    };
    while let Some(row) = rows.next().map_err(|e| format!("SQLite row: {}", e))? {
        let mut r = Vec::with_capacity(col_count);
        for i in 0..col_count {
            let sv: SqlVal = row.get(i).unwrap_or(SqlVal::Null);
            r.push(from_sql_val(sv));
        }
        rows_out.push(r);
    }

    Ok(Some(Value::obj(ObjData::SqliteReader {
        columns,
        rows: Box::new(rows_out),
        index: -1,
    })))
}

fn reader_cell(reader: Option<&Value>, col_arg: Option<&Value>) -> Value {
    if let Some(Value::Obj(o)) = reader {
        if let ObjData::SqliteReader { ref columns, ref rows, index } = *o.lock().unwrap() {
            if index >= 0 && (index as usize) < rows.len() {
                let row = &rows[index as usize];
                let idx = match col_arg {
                    Some(Value::Str(name)) => columns
                        .iter()
                        .position(|c| c.eq_ignore_ascii_case(name))
                        .unwrap_or(usize::MAX),
                    Some(v) => v.as_i32() as usize,
                    None => 0,
                };
                if idx < row.len() {
                    return row[idx].clone();
                }
            }
        }
    }
    Value::Null
}
