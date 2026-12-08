//! The `android.database.sqlite` HLE surface (fork milestone
//! 19): `SQLiteOpenHelper`, `SQLiteDatabase`, `Cursor`,
//! `SQLiteStatement` and `android.content.ContentValues`, backed
//! by the real SQL engine in `android::sqlite`.
//!
//! Shape of the model:
//!
//! - Tables live in `HleHost::databases`, keyed by database name
//!   and shared by every handle on that name — the file's role.
//!   In-memory only, for the session, like the prefs stores.
//! - A `SQLiteOpenHelper` instance records its constructor's
//!   name/version in `HleHost::db_helpers`. The first
//!   `getWritableDatabase` / `getReadableDatabase` opens the
//!   store and queues the lifecycle callbacks (`onConfigure`,
//!   `onCreate` / `onUpgrade` / `onDowngrade`, `onOpen`) the
//!   app's subclass implements in DEX; the interpreter drains
//!   them right after the call, before the caller's next
//!   instruction — the `pending_sync_inits` pattern, so by the
//!   time app code uses the returned database, `onCreate` has
//!   genuinely run.
//! - SQL errors raise `SQLiteException` (constraint failures
//!   `SQLiteConstraintException` from the throwing APIs) through
//!   `pending_throw`, so app `try/catch` blocks see them.
//! - A `Cursor` is a snapshot: rows are materialised at query
//!   time. Positions and the accessor conversions follow AOSP's
//!   `AbstractCursor` / `CursorWindow` behaviour.

use std::collections::BTreeMap;

use crate::android::dex::MethodId;
use crate::android::hle::{
    java_double_string, wide_pair, BoxedValue, DbCallback, DbCallbackKind, DbHelperState,
    HleHost, HleObject, Value,
};
use crate::android::sqlite::{execute, DbValue, SqlOutcome};

pub const SQLITE_EXCEPTION: &str = "Landroid/database/sqlite/SQLiteException;";
pub const SQLITE_CONSTRAINT_EXCEPTION: &str =
    "Landroid/database/sqlite/SQLiteConstraintException;";

impl HleHost {
    /// Entry point hooked into `try_invoke`. Returns `Some` for
    /// every call this surface owns; `None` leaves the call to
    /// the rest of the dispatch (and eventually the generic
    /// stub).
    pub fn try_invoke_sqlite(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();

        if class == "Landroid/content/ContentValues;" {
            return self.invoke_content_values(method, args);
        }
        if class == "Landroid/database/sqlite/SQLiteOpenHelper;" {
            return self.invoke_sqlite_helper(method, args);
        }
        // SQLiteDatabase statics (no receiver in `args`).
        if class == "Landroid/database/sqlite/SQLiteDatabase;"
            && matches!(
                name,
                "openOrCreateDatabase" | "openDatabase" | "create" | "releaseMemory"
            )
        {
            return self.invoke_sqlite_statics(method, args);
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        // Helper methods ref'd through the app subclass (javac
        // does this, as with Activity methods): the receiver's
        // recorded helper state is the giveaway.
        if self.db_helpers.contains_key(&(slot as u32))
            && matches!(
                name,
                "getWritableDatabase"
                    | "getReadableDatabase"
                    | "getDatabaseName"
                    | "close"
                    | "setWriteAheadLoggingEnabled"
                    | "setLookasideConfig"
                    | "setIdleConnectionTimeout"
            )
        {
            return self.invoke_sqlite_helper(method, args);
        }
        match &self.objects[slot] {
            HleObject::SqliteDatabase { .. } => self.invoke_sqlite_database(method, args),
            HleObject::SqliteCursor { .. } => self.invoke_sqlite_cursor(method, args),
            HleObject::SqliteStatement { .. } => self.invoke_sqlite_statement(method, args),
            _ => None,
        }
    }

    // ------------------------------------------------------------
    // Shared helpers
    // ------------------------------------------------------------

    /// The conventional on-device path of a database name.
    pub fn database_path(&self, name: &str) -> String {
        if name.starts_with(":memory:") {
            name.to_string()
        } else {
            format!("/data/data/{}/databases/{}", self.package_name, name)
        }
    }

    /// Open (creating if needed) a handle on the named store,
    /// with no helper callbacks — the `openOrCreateDatabase` /
    /// `openDatabase` path. Returns the handle object.
    pub fn open_database_handle(&mut self, name: &str) -> Value {
        self.databases.entry(name.to_string()).or_default();
        self.objects.push(HleObject::SqliteDatabase {
            name: name.to_string(),
            open: true,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// A VM value as a SQL bind value (the `Object[]` bind-arg
    /// conversion): strings, boxed primitives and `byte[]` map
    /// naturally; anything else falls back to its string form,
    /// which is what an app would have had to do by hand anyway.
    pub fn value_to_db(&self, v: Value) -> DbValue {
        match v {
            Value::Obj(0) => DbValue::Null,
            Value::Int(i) => DbValue::Int(i as i64),
            Value::Wide(w) => DbValue::Int(w),
            Value::Obj(_) => {
                let Some(slot) = self.obj_slot(v) else {
                    return DbValue::Null;
                };
                match &self.objects[slot] {
                    HleObject::String(s) => DbValue::Text(s.clone()),
                    HleObject::Boxed(b) => match b {
                        BoxedValue::Int(i) => DbValue::Int(*i as i64),
                        BoxedValue::Long(l) => DbValue::Int(*l),
                        BoxedValue::Double(d) => DbValue::Real(*d),
                        BoxedValue::Float(f) => DbValue::Real(*f as f64),
                        BoxedValue::Bool(b) => DbValue::Int(if *b { 1 } else { 0 }),
                        BoxedValue::Char(c) => DbValue::Int(*c as i64),
                        BoxedValue::Byte(b) => DbValue::Int(*b as i64),
                        BoxedValue::Short(s) => DbValue::Int(*s as i64),
                    },
                    HleObject::Array { elems, component, .. } => {
                        if component.as_deref() == Some("B") {
                            DbValue::Blob(
                                elems.iter().map(|e| e.as_int() as u8).collect(),
                            )
                        } else {
                            DbValue::Text(self.value_of_string(v))
                        }
                    }
                    _ => match self.string_content(v) {
                        Some(s) => DbValue::Text(s),
                        None => DbValue::Null,
                    },
                }
            }
        }
    }

    /// Bind arguments from an `Object[]` (execSQL's second form).
    fn object_array_binds(&self, v: Value) -> Vec<DbValue> {
        let Some(slot) = self.obj_slot(v) else {
            return Vec::new();
        };
        match &self.objects[slot] {
            HleObject::Array { elems, .. } => {
                elems.iter().map(|e| self.value_to_db(*e)).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Bind arguments from a `String[]` (rawQuery/query args):
    /// every element binds as TEXT; column affinity in the engine
    /// does the numeric coercion, as in SQLite.
    fn string_array_binds(&self, v: Value) -> Vec<DbValue> {
        let Some(slot) = self.obj_slot(v) else {
            return Vec::new();
        };
        match &self.objects[slot] {
            HleObject::Array { elems, .. } => elems
                .iter()
                .map(|e| match self.string_content(*e) {
                    Some(s) => DbValue::Text(s),
                    None => DbValue::Null,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Run SQL against a named store, translating an engine
    /// error into the pending SQLite exception. `constraint_class`
    /// picks the exception class for constraint failures (the
    /// throwing APIs use SQLiteConstraintException).
    fn run_sql(
        &mut self,
        db_name: &str,
        sql: &str,
        binds: &[DbValue],
    ) -> Result<SqlOutcome, ()> {
        let store = self.databases.entry(db_name.to_string()).or_default();
        match execute(store, sql, binds) {
            Ok(outcome) => Ok(outcome),
            Err(msg) => {
                let class = if msg.contains("constraint failed") {
                    SQLITE_CONSTRAINT_EXCEPTION
                } else {
                    SQLITE_EXCEPTION
                };
                self.raise_exception(class, format!("{msg} (while executing: {sql})"));
                Err(())
            }
        }
    }

    /// Materialise a query outcome as a Cursor object.
    fn alloc_cursor(&mut self, outcome: SqlOutcome) -> Value {
        let (columns, rows) = match outcome {
            SqlOutcome::Query { columns, rows } => (columns, rows),
            _ => (Vec::new(), Vec::new()),
        };
        self.objects.push(HleObject::SqliteCursor {
            columns,
            rows,
            pos: -1,
            closed: false,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The database name behind a SQLiteDatabase handle (used by
    /// the interpreter's helper-callback drain to stamp the
    /// version after a version callback completes).
    pub(crate) fn database_name_of(&self, v: Value) -> Option<String> {
        self.db_handle(v).map(|(name, _)| name)
    }

    /// The version a SQLiteOpenHelper was constructed with.
    pub(crate) fn helper_version_of(&self, helper: Value) -> Option<i32> {
        let slot = self.obj_slot(helper)?;
        self.db_helpers.get(&(slot as u32)).map(|s| s.version)
    }

    /// The open-check shared by database operations: a closed
    /// handle raises IllegalStateException, as Android's does.
    fn db_handle(&self, recv: Value) -> Option<(String, bool)> {
        let slot = self.obj_slot(recv)?;
        match &self.objects[slot] {
            HleObject::SqliteDatabase { name, open } => Some((name.clone(), *open)),
            _ => None,
        }
    }

    fn check_open(&mut self, name: &str, open: bool) -> bool {
        if open {
            true
        } else {
            self.raise_exception(
                "Ljava/lang/IllegalStateException;",
                format!("database {name} is closed"),
            );
            false
        }
    }

    // ------------------------------------------------------------
    // SQLiteOpenHelper
    // ------------------------------------------------------------

    fn invoke_sqlite_helper(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)? as u32;
        match name {
            "<init>" => {
                // (Context, String name, CursorFactory, int
                // version [, DatabaseErrorHandler]) or the
                // OpenParams form (Context, String, int,
                // OpenParams): find the name and version by
                // parameter type, not position.
                let mut db_name: Option<String> = None;
                let mut version: i32 = 1;
                for (i, param) in method.proto.parameters.iter().enumerate() {
                    let arg = args.get(i + 1).copied().unwrap_or(Value::Obj(0));
                    match param.as_str() {
                        "Ljava/lang/String;" if db_name.is_none() => {
                            db_name = self.string_content(arg);
                        }
                        "I" => version = arg.as_int(),
                        _ => {}
                    }
                }
                self.db_helpers.insert(
                    slot,
                    DbHelperState {
                        name: db_name,
                        version,
                        db: None,
                    },
                );
                Some(Value::Int(0))
            }
            "getWritableDatabase" | "getReadableDatabase" => {
                self.helper_open(recv, slot)
            }
            "getDatabaseName" => {
                let state = self.db_helpers.get(&slot)?;
                match &state.name {
                    Some(n) => Some(self.alloc_string(n.clone())),
                    None => Some(Value::Obj(0)),
                }
            }
            "close" => {
                if let Some(state) = self.db_helpers.get_mut(&slot) {
                    if let Some(dbv) = state.db.take() {
                        if let Some(dslot) = self.obj_slot(dbv) {
                            if let HleObject::SqliteDatabase { open, .. } =
                                &mut self.objects[dslot]
                            {
                                *open = false;
                            }
                        }
                    }
                }
                Some(Value::Int(0))
            }
            // Recorded nowhere: there is no WAL or lookaside
            // machinery behind the handle for these to configure.
            "setWriteAheadLoggingEnabled" | "setLookasideConfig"
            | "setIdleConnectionTimeout" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// The first `getWritableDatabase` on a helper: open the
    /// store, remember the handle, and queue the lifecycle
    /// callbacks the subclass owes (drained by the interpreter
    /// before the caller's next instruction).
    fn helper_open(&mut self, helper: Value, slot: u32) -> Option<Value> {
        let state = self.db_helpers.get(&slot)?.clone();
        if let Some(dbv) = state.db {
            if let Some((_, true)) = self.db_handle(dbv) {
                return Some(dbv);
            }
        }
        let name = state
            .name
            .clone()
            .unwrap_or_else(|| format!(":memory:{}:{slot}", self.package_name));
        let existed = self.databases.contains_key(&name);
        let stored_version = self
            .databases
            .entry(name.clone())
            .or_default()
            .version;
        let db_obj = self.open_database_handle(&name);
        // Android's order: onConfigure, then the version
        // callback, then onOpen.
        let queue = |kind: DbCallbackKind| DbCallback {
            helper,
            db: db_obj,
            kind,
        };
        self.pending_db_callbacks.push_back(queue(DbCallbackKind::Configure));
        if !existed {
            self.pending_db_callbacks.push_back(queue(DbCallbackKind::Create));
        } else if stored_version < state.version {
            self.pending_db_callbacks.push_back(queue(DbCallbackKind::Upgrade(
                stored_version,
                state.version,
            )));
        } else if stored_version > state.version {
            self.pending_db_callbacks.push_back(queue(DbCallbackKind::Downgrade(
                stored_version,
                state.version,
            )));
        }
        self.pending_db_callbacks.push_back(queue(DbCallbackKind::Open));
        // The store's version is NOT stamped here: Android sets
        // it only after onCreate/onUpgrade/onDowngrade returns,
        // and callbacks legitimately read and write the version
        // meanwhile (uhabits' onCreate setVersion(8)s a base
        // version, then migrates upward itself). The interpreter
        // stamps it when the version callback completes (see
        // `run_db_callback`).
        if let Some(state) = self.db_helpers.get_mut(&slot) {
            state.db = Some(db_obj);
        }
        self.log_line(format!(
            "sqlite: opened database '{name}' (helper version {})",
            state.version
        ));
        Some(db_obj)
    }

    // ------------------------------------------------------------
    // SQLiteDatabase statics
    // ------------------------------------------------------------

    fn invoke_sqlite_statics(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        match method.name.as_str() {
            "releaseMemory" => Some(Value::Int(0)),
            "create" => {
                let name = format!(":memory:{}:create", self.objects.len());
                Some(self.open_database_handle(&name))
            }
            "openOrCreateDatabase" | "openDatabase" => {
                // Path comes as a String or a java.io.File.
                let mut name: Option<String> = None;
                for (i, param) in method.proto.parameters.iter().enumerate() {
                    let arg = args.get(i).copied().unwrap_or(Value::Obj(0));
                    match param.as_str() {
                        "Ljava/lang/String;" => {
                            if let Some(path) = self.string_content(arg) {
                                name = Some(base_name(&path));
                                break;
                            }
                        }
                        "Ljava/io/File;" => {
                            if let Some(slot) = self.obj_slot(arg) {
                                if let HleObject::FilePath(path) = &self.objects[slot] {
                                    name = Some(base_name(path));
                                    break;
                                }
                            }
                        }
                        _ => {}
                    }
                }
                let name = name?;
                self.log_line(format!("sqlite: openDatabase '{name}'"));
                Some(self.open_database_handle(&name))
            }
            _ => None,
        }
    }
}

/// The file-name component of a database path: database stores
/// are keyed by name, and Android keys the file by its path —
/// two paths with the same basename collide here, which no
/// ordinary app does.
fn base_name(path: &str) -> String {
    path.rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

impl HleHost {
    // ------------------------------------------------------------
    // SQLiteDatabase
    // ------------------------------------------------------------

    fn invoke_sqlite_database(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let (db_name, open) = self.db_handle(recv)?;
        let name = method.name.as_str();
        match name {
            "execSQL" => {
                if !self.check_open(&db_name, open) {
                    return Some(Value::Int(0));
                }
                let sql = self.string_content(*args.get(1)?)?;
                let binds = match args.get(2) {
                    Some(v) if !matches!(v, Value::Obj(0)) => self.object_array_binds(*v),
                    _ => Vec::new(),
                };
                let _ = self.run_sql(&db_name, &sql, &binds);
                Some(Value::Int(0))
            }
            "rawQuery" | "rawQueryWithFactory" => {
                if !self.check_open(&db_name, open) {
                    return Some(Value::Obj(0));
                }
                let sql = self.string_content(*args.get(1)?)?;
                // The String[] is the parameter of that descriptor,
                // wherever the overload puts it.
                let mut binds = Vec::new();
                for (i, param) in method.proto.parameters.iter().enumerate() {
                    if param == "[Ljava/lang/String;" {
                        if let Some(v) = args.get(i + 1) {
                            binds = self.string_array_binds(*v);
                        }
                    }
                }
                match self.run_sql(&db_name, &sql, &binds) {
                    Ok(outcome) => Some(self.alloc_cursor(outcome)),
                    Err(()) => Some(Value::Obj(0)),
                }
            }
            "query" | "queryWithFactory" => {
                if !self.check_open(&db_name, open) {
                    return Some(Value::Obj(0));
                }
                let (sql, binds) = self.build_query(method, args)?;
                match self.run_sql(&db_name, &sql, &binds) {
                    Ok(outcome) => Some(self.alloc_cursor(outcome)),
                    Err(()) => Some(Value::Obj(0)),
                }
            }
            "insert" | "insertOrThrow" | "insertWithOnConflict" | "replace"
            | "replaceOrThrow" => Some(self.db_insert(method, args, &db_name, open)),
            "update" | "updateWithOnConflict" => {
                Some(self.db_update(method, args, &db_name, open))
            }
            "delete" => Some(self.db_delete(method, args, &db_name, open)),
            "compileStatement" => {
                if !self.check_open(&db_name, open) {
                    return Some(Value::Obj(0));
                }
                let sql = self.string_content(*args.get(1)?)?;
                self.objects.push(HleObject::SqliteStatement {
                    db: db_name,
                    sql,
                    bindings: BTreeMap::new(),
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "beginTransaction" | "beginTransactionNonExclusive"
            | "beginTransactionWithListener" | "beginTransactionWithListenerNonExclusive" => {
                // The TransactionListener callbacks (onBegin /
                // onCommit / onRollback) are not delivered — the
                // transaction state itself is real (documented).
                if let Some(store) = self.databases.get_mut(&db_name) {
                    store.begin_transaction();
                }
                Some(Value::Int(0))
            }
            "setTransactionSuccessful" => {
                if let Some(store) = self.databases.get_mut(&db_name) {
                    store.set_transaction_successful();
                }
                Some(Value::Int(0))
            }
            "endTransaction" => {
                if let Some(store) = self.databases.get_mut(&db_name) {
                    store.end_transaction();
                }
                Some(Value::Int(0))
            }
            "inTransaction" => {
                let in_txn = self
                    .databases
                    .get(&db_name)
                    .map(|d| d.in_transaction())
                    .unwrap_or(false);
                Some(Value::Int(if in_txn { 1 } else { 0 }))
            }
            "yieldIfContendedSafely" => Some(Value::Int(0)),
            "getVersion" => {
                let v = self.databases.get(&db_name).map(|d| d.version).unwrap_or(0);
                Some(Value::Int(v))
            }
            "setVersion" => {
                let v = args.get(1)?.as_int();
                if let Some(store) = self.databases.get_mut(&db_name) {
                    store.version = v;
                }
                Some(Value::Int(0))
            }
            "isOpen" => Some(Value::Int(if open { 1 } else { 0 })),
            "close" => {
                let slot = self.obj_slot(recv)?;
                if let HleObject::SqliteDatabase { open, .. } = &mut self.objects[slot] {
                    *open = false;
                }
                Some(Value::Int(0))
            }
            "getPath" => Some(self.alloc_string(self.database_path(&db_name))),
            "isReadOnly" => Some(Value::Int(0)),
            "needsUpgrade" => {
                let v = args.get(1)?.as_int();
                let cur = self.databases.get(&db_name).map(|d| d.version).unwrap_or(0);
                Some(Value::Int(if v > cur { 1 } else { 0 }))
            }
            "isWriteAheadLoggingEnabled" => Some(Value::Int(0)),
            "enableWriteAheadLogging" => Some(Value::Int(0)),
            "getPageSize" => Some(Value::Wide(4096)),
            "setPageSize" => Some(Value::Int(0)),
            "getMaximumSize" => Some(Value::Wide(i64::MAX)),
            "setMaximumSize" => Some(Value::Wide(args.get(1).map(|v| v.as_wide()).unwrap_or(0))),
            "setLocale" | "setLockingEnabled" | "setMaxSqlCacheSize"
            | "setForeignKeyConstraintsEnabled" | "dump" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// Assemble the SQL for `SQLiteDatabase.query(...)` from its
    /// parts, exactly as `SQLiteQueryBuilder` does: the selection
    /// is a raw WHERE fragment and the selection args bind in
    /// order.
    fn build_query(
        &self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<(String, Vec<DbValue>)> {
        let params = &method.proto.parameters;
        let mut idx = 1usize; // args[0] is the receiver
        let mut distinct = false;
        if params.first().map(|s| s.as_str()) == Some("Z") {
            distinct = args.get(idx).map(|v| v.as_int()) == Some(1);
            idx += 1;
        }
        let arg = |i: usize| args.get(i).copied().unwrap_or(Value::Obj(0));
        let table = self.string_content(arg(idx))?;
        idx += 1;
        let columns = {
            let v = arg(idx);
            idx += 1;
            match self.obj_slot(v) {
                Some(slot) => match &self.objects[slot] {
                    HleObject::Array { elems, .. } => Some(
                        elems
                            .iter()
                            .filter_map(|e| self.string_content(*e))
                            .collect::<Vec<_>>(),
                    ),
                    _ => None,
                },
                None => None,
            }
        };
        let selection = {
            let s = self.string_content(arg(idx));
            idx += 1;
            s
        };
        let selection_args = {
            let v = arg(idx);
            idx += 1;
            if matches!(v, Value::Obj(0)) {
                Vec::new()
            } else {
                self.string_array_binds(v)
            }
        };
        let group_by = {
            let s = self.string_content(arg(idx));
            idx += 1;
            s
        };
        let having = {
            let s = self.string_content(arg(idx));
            idx += 1;
            s
        };
        let order_by = {
            let s = self.string_content(arg(idx));
            idx += 1;
            s
        };
        let limit = {
            let s = self.string_content(arg(idx));
            s
        };
        let cols = match &columns {
            Some(list) if !list.is_empty() => list.join(", "),
            _ => "*".to_string(),
        };
        let mut sql = format!(
            "SELECT {}{} FROM \"{}\"",
            if distinct { "DISTINCT " } else { "" },
            cols,
            table.replace('"', "\"\"")
        );
        if let Some(sel) = &selection {
            sql.push_str(&format!(" WHERE {sel}"));
        }
        if let Some(g) = &group_by {
            sql.push_str(&format!(" GROUP BY {g}"));
        }
        if let Some(h) = &having {
            sql.push_str(&format!(" HAVING {h}"));
        }
        if let Some(o) = &order_by {
            sql.push_str(&format!(" ORDER BY {o}"));
        }
        if let Some(l) = &limit {
            sql.push_str(&format!(" LIMIT {l}"));
        }
        Some((sql, selection_args))
    }

    /// `insert` / `replace` and their throwing / conflict
    /// variants. Returns the new rowid as a wide, or -1 on a
    /// constraint failure for the non-throwing forms (Android's
    /// contract).
    fn db_insert(
        &mut self,
        method: &MethodId,
        args: &[Value],
        db_name: &str,
        open: bool,
    ) -> Value {
        if !self.check_open(db_name, open) {
            return Value::Wide(-1);
        }
        let throwing = method.name.contains("OrThrow");
        let replace = method.name.starts_with("replace");
        let table = match args.get(1).and_then(|v| self.string_content(*v)) {
            Some(t) => t,
            None => return Value::Wide(-1),
        };
        let null_hack = args.get(2).and_then(|v| self.string_content(*v));
        let values = match args.get(3) {
            Some(v) => *v,
            None => return Value::Wide(-1),
        };
        // The conflict algorithm of insertWithOnConflict is the
        // last parameter when present.
        let mut conflict = if replace { 5 } else { 0 };
        if method.name == "insertWithOnConflict" || method.name == "updateWithOnConflict" {
            if let Some(last) = args.get(4) {
                conflict = last.as_int();
            }
        }
        let entries: Vec<(String, DbValue)> = match self.obj_slot(values) {
            Some(slot) => match &self.objects[slot] {
                HleObject::ContentValues(entries) => entries.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let verb = match conflict {
            4 => "INSERT OR IGNORE",
            5 => "INSERT OR REPLACE",
            _ => "INSERT",
        };
        let outcome = if entries.is_empty() {
            match null_hack {
                Some(hack) => {
                    let sql = format!("INSERT INTO \"{}\" (\"{}\") VALUES (NULL)", table.replace('"', "\"\""), hack.replace('"', "\"\""));
                    self.run_sql(db_name, &sql, &[])
                }
                None => {
                    self.raise_exception(
                        SQLITE_EXCEPTION,
                        "Empty values".to_string(),
                    );
                    Err(())
                }
            }
        } else {
            let cols: Vec<String> = entries.iter().map(|(k, _)| format!("\"{}\"", k.replace('"', "\"\""))).collect();
            let marks: Vec<String> = entries.iter().map(|_| "?".to_string()).collect();
            let sql = format!(
                "{verb} INTO \"{}\" ({}) VALUES ({})",
                table.replace('"', "\"\""),
                cols.join(", "),
                marks.join(", ")
            );
            let binds: Vec<DbValue> = entries.iter().map(|(_, v)| v.clone()).collect();
            self.run_sql(db_name, &sql, &binds)
        };
        match outcome {
            Ok(_) => {
                let rid = self
                    .databases
                    .get(db_name)
                    .map(|d| d.last_rowid)
                    .unwrap_or(-1);
                Value::Wide(rid)
            }
            Err(()) => {
                if throwing {
                    // run_sql already raised; for constraint
                    // failures Android's throwing form raises
                    // SQLiteConstraintException, which is the
                    // class run_sql picked. Nothing more to do.
                    Value::Wide(-1)
                } else {
                    // The non-throwing insert swallows the error
                    // and returns -1: drop the pending throw.
                    self.pending_throw = None;
                    Value::Wide(-1)
                }
            }
        }
    }

    /// `update(table, values, whereClause, whereArgs)`: SET binds
    /// precede WHERE binds, as in the SQL Android builds.
    fn db_update(
        &mut self,
        _method: &MethodId,
        args: &[Value],
        db_name: &str,
        open: bool,
    ) -> Value {
        if !self.check_open(db_name, open) {
            return Value::Int(0);
        }
        let table = match args.get(1).and_then(|v| self.string_content(*v)) {
            Some(t) => t,
            None => return Value::Int(0),
        };
        let values = match args.get(2) {
            Some(v) => *v,
            None => return Value::Int(0),
        };
        let where_clause = args.get(3).and_then(|v| self.string_content(*v));
        let where_args = match args.get(4) {
            Some(v) if !matches!(v, Value::Obj(0)) => self.string_array_binds(*v),
            _ => Vec::new(),
        };
        let entries: Vec<(String, DbValue)> = match self.obj_slot(values) {
            Some(slot) => match &self.objects[slot] {
                HleObject::ContentValues(entries) => entries.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        if entries.is_empty() {
            self.raise_exception(
                SQLITE_EXCEPTION,
                "Empty values".to_string(),
            );
            return Value::Int(0);
        }
        let sets: Vec<String> = entries
            .iter()
            .map(|(k, _)| format!("\"{}\" = ?", k.replace('"', "\"\"")))
            .collect();
        let mut sql = format!(
            "UPDATE \"{}\" SET {}",
            table.replace('"', "\"\""),
            sets.join(", ")
        );
        if let Some(w) = &where_clause {
            sql.push_str(&format!(" WHERE {w}"));
        }
        let mut binds: Vec<DbValue> = entries.iter().map(|(_, v)| v.clone()).collect();
        binds.extend(where_args);
        match self.run_sql(db_name, &sql, &binds) {
            Ok(SqlOutcome::Affected(n)) => Value::Int(n as i32),
            Ok(_) => Value::Int(0),
            Err(()) => Value::Int(0),
        }
    }

    /// `delete(table, whereClause, whereArgs)`.
    fn db_delete(
        &mut self,
        method: &MethodId,
        args: &[Value],
        db_name: &str,
        open: bool,
    ) -> Value {
        let _ = method;
        if !self.check_open(db_name, open) {
            return Value::Int(0);
        }
        let table = match args.get(1).and_then(|v| self.string_content(*v)) {
            Some(t) => t,
            None => return Value::Int(0),
        };
        let where_clause = args.get(2).and_then(|v| self.string_content(*v));
        let where_args = match args.get(3) {
            Some(v) if !matches!(v, Value::Obj(0)) => self.string_array_binds(*v),
            _ => Vec::new(),
        };
        let mut sql = format!("DELETE FROM \"{}\"", table.replace('"', "\"\""));
        if let Some(w) = &where_clause {
            sql.push_str(&format!(" WHERE {w}"));
        }
        match self.run_sql(db_name, &sql, &where_args) {
            Ok(SqlOutcome::Affected(n)) => Value::Int(n as i32),
            Ok(_) => Value::Int(0),
            Err(()) => Value::Int(0),
        }
    }
}

impl HleHost {
    // ------------------------------------------------------------
    // Cursor
    // ------------------------------------------------------------

    /// The cursor's current row, or the AOSP out-of-bounds
    /// failure recorded as a pending throw.
    fn cursor_row(&mut self, slot: usize) -> Option<Vec<DbValue>> {
        let (pos, count, row) = match &self.objects[slot] {
            HleObject::SqliteCursor { rows, pos, closed, .. } => {
                if *closed {
                    self.raise_exception(
                        "Ljava/lang/IllegalStateException;",
                        "cursor is closed".to_string(),
                    );
                    return None;
                }
                (
                    *pos,
                    rows.len(),
                    rows.get(*pos as usize).cloned(),
                )
            }
            _ => return None,
        };
        match row {
            Some(r) => Some(r),
            None => {
                self.raise_exception(
                    "Landroid/database/CursorIndexOutOfBoundsException;",
                    format!("Index {pos} requested, with a size of {count}"),
                );
                None
            }
        }
    }

    fn invoke_sqlite_cursor(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = method.name.as_str();
        // Movement and metadata first (no row needed).
        let count = match &self.objects[slot] {
            HleObject::SqliteCursor { rows, .. } => rows.len() as i32,
            _ => return None,
        };
        match name {
            "getCount" => return Some(Value::Int(count)),
            "close" => {
                if let HleObject::SqliteCursor { closed, .. } = &mut self.objects[slot] {
                    *closed = true;
                }
                return Some(Value::Int(0));
            }
            "isClosed" => {
                let closed = matches!(
                    &self.objects[slot],
                    HleObject::SqliteCursor { closed: true, .. }
                );
                return Some(Value::Int(if closed { 1 } else { 0 }));
            }
            "getPosition" => {
                if let HleObject::SqliteCursor { pos, .. } = &self.objects[slot] {
                    return Some(Value::Int(*pos));
                }
                return None;
            }
            "moveToPosition" => {
                let target = args.get(1)?.as_int();
                return Some(Value::Int(self.cursor_move_to(slot, target)));
            }
            "moveToFirst" => return Some(Value::Int(self.cursor_move_to(slot, 0))),
            "moveToLast" => {
                return Some(Value::Int(self.cursor_move_to(slot, count - 1)))
            }
            "moveToNext" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(self.cursor_move_to(slot, pos + 1)));
            }
            "moveToPrevious" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(self.cursor_move_to(slot, pos - 1)));
            }
            "move" => {
                let offset = args.get(1)?.as_int();
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(self.cursor_move_to(slot, pos + offset)));
            }
            "isFirst" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(if count != 0 && pos == 0 { 1 } else { 0 }));
            }
            "isLast" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(if count != 0 && pos == count - 1 {
                    1
                } else {
                    0
                }));
            }
            "isBeforeFirst" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(if count == 0 || pos == -1 { 1 } else { 0 }));
            }
            "isAfterLast" => {
                let pos = match &self.objects[slot] {
                    HleObject::SqliteCursor { pos, .. } => *pos,
                    _ => return None,
                };
                return Some(Value::Int(if count == 0 || pos == count { 1 } else { 0 }));
            }
            "getColumnCount" => {
                if let HleObject::SqliteCursor { columns, .. } = &self.objects[slot] {
                    return Some(Value::Int(columns.len() as i32));
                }
                return None;
            }
            "getColumnIndex" => {
                let wanted = self.string_content(*args.get(1)?)?;
                if let HleObject::SqliteCursor { columns, .. } = &self.objects[slot] {
                    let idx = columns
                        .iter()
                        .position(|c| *c == wanted)
                        .or_else(|| {
                            columns
                                .iter()
                                .position(|c| c.eq_ignore_ascii_case(&wanted))
                        });
                    return Some(Value::Int(idx.map(|i| i as i32).unwrap_or(-1)));
                }
                return None;
            }
            "getColumnIndexOrThrow" => {
                let wanted = self.string_content(*args.get(1)?)?;
                if let HleObject::SqliteCursor { columns, .. } = &self.objects[slot] {
                    let idx = columns
                        .iter()
                        .position(|c| *c == wanted)
                        .or_else(|| {
                            columns
                                .iter()
                                .position(|c| c.eq_ignore_ascii_case(&wanted))
                        });
                    return Some(match idx {
                        Some(i) => Value::Int(i as i32),
                        None => {
                            self.raise_exception(
                                "Ljava/lang/IllegalArgumentException;",
                                format!("column '{wanted}' does not exist"),
                            );
                            Value::Int(-1)
                        }
                    });
                }
                return None;
            }
            "getColumnName" => {
                let i = args.get(1)?.as_int();
                if let HleObject::SqliteCursor { columns, .. } = &self.objects[slot] {
                    return match columns.get(i as usize) {
                        Some(c) => Some(self.alloc_string(c.clone())),
                        None => {
                            self.raise_exception(
                                "Landroid/database/CursorIndexOutOfBoundsException;",
                                format!(
                                    "Index {i} requested, with a size of {}",
                                    columns.len()
                                ),
                            );
                            Some(Value::Obj(0))
                        }
                    };
                }
                return None;
            }
            "getColumnNames" => {
                let columns = match &self.objects[slot] {
                    HleObject::SqliteCursor { columns, .. } => columns.clone(),
                    _ => return None,
                };
                let names: Vec<Value> = columns
                    .iter()
                    .map(|c| self.alloc_string(c.clone()))
                    .collect();
                return Some(
                    self.alloc_array_elems_typed(names, Some("Ljava/lang/String;".to_string())),
                );
            }
            "getExtras" => {
                self.objects.push(HleObject::Bundle(Default::default()));
                return Some(Value::Obj(self.objects.len() as u32));
            }
            "requery" => return Some(Value::Int(1)),
            "deactivate" | "registerContentObserver" | "unregisterContentObserver"
            | "registerDataSetObserver" | "unregisterDataSetObserver"
            | "setNotificationUri" | "setExtras" => {
                return Some(Value::Int(0));
            }
            "getNotificationUri" => return Some(Value::Obj(0)),
            "getWantsAllOnMoveCalls" => return Some(Value::Int(0)),
            _ => {}
        }
        // Row accessors.
        let col = args.get(1)?.as_int();
        let row = self.cursor_row(slot)?;
        let value = row.get(col as usize).cloned();
        let value = match value {
            Some(v) => v,
            None => {
                self.raise_exception(
                    "Landroid/database/CursorIndexOutOfBoundsException;",
                    format!("Index {col} requested, with a size of {}", row.len()),
                );
                return Some(Value::Int(0));
            }
        };
        match name {
            "getString" => Some(match &value {
                DbValue::Null => Value::Obj(0),
                DbValue::Text(s) => self.alloc_string(s.clone()),
                DbValue::Int(i) => self.alloc_string(i.to_string()),
                DbValue::Real(f) => self.alloc_string(java_double_string(*f)),
                DbValue::Blob(_) => {
                    self.raise_exception(
                        SQLITE_EXCEPTION,
                        "Unable to convert BLOB to string".to_string(),
                    );
                    Value::Obj(0)
                }
            }),
            "getInt" => Some(Value::Int(match &value {
                DbValue::Null => 0,
                DbValue::Int(i) => *i as i32,
                DbValue::Real(f) => *f as i32,
                DbValue::Text(s) => match s.trim().parse::<i64>() {
                    Ok(v) => v as i32,
                    Err(_) => {
                        self.raise_number_format_pub(s);
                        0
                    }
                },
                DbValue::Blob(_) => 0,
            })),
            "getLong" => Some(Value::Wide(match &value {
                DbValue::Null => 0,
                DbValue::Int(i) => *i,
                DbValue::Real(f) => *f as i64,
                DbValue::Text(s) => match s.trim().parse::<i64>() {
                    Ok(v) => v,
                    Err(_) => {
                        self.raise_number_format_pub(s);
                        0
                    }
                },
                DbValue::Blob(_) => 0,
            })),
            "getDouble" => Some(Value::Wide(
                match &value {
                    DbValue::Null => 0.0f64,
                    DbValue::Int(i) => *i as f64,
                    DbValue::Real(f) => *f,
                    DbValue::Text(s) => s.trim().parse::<f64>().unwrap_or(0.0),
                    DbValue::Blob(_) => 0.0,
                }
                .to_bits() as i64,
            )),
            "getFloat" => Some(Value::Int(
                (match &value {
                    DbValue::Null => 0.0f32,
                    DbValue::Int(i) => *i as f32,
                    DbValue::Real(f) => *f as f32,
                    DbValue::Text(s) => s.trim().parse::<f32>().unwrap_or(0.0),
                    DbValue::Blob(_) => 0.0,
                })
                .to_bits() as i32,
            )),
            "getShort" => Some(Value::Int(match &value {
                DbValue::Null => 0,
                DbValue::Int(i) => *i as i16 as i32,
                DbValue::Real(f) => *f as i16 as i32,
                DbValue::Text(s) => s.trim().parse::<i16>().unwrap_or(0) as i32,
                DbValue::Blob(_) => 0,
            })),
            "isNull" => Some(Value::Int(if value.is_null() { 1 } else { 0 })),
            "getType" => Some(Value::Int(match &value {
                DbValue::Null => 0,
                DbValue::Int(_) => 1,
                DbValue::Real(_) => 2,
                DbValue::Text(_) => 3,
                DbValue::Blob(_) => 4,
            })),
            "getBlob" => Some(match &value {
                DbValue::Blob(b) => {
                    let elems: Vec<Value> =
                        b.iter().map(|byte| Value::Int(*byte as i8 as i32)).collect();
                    self.alloc_array_elems_typed(elems, Some("B".to_string()))
                }
                DbValue::Text(s) => {
                    let elems: Vec<Value> = s
                        .as_bytes()
                        .iter()
                        .map(|byte| Value::Int(*byte as i8 as i32))
                        .collect();
                    self.alloc_array_elems_typed(elems, Some("B".to_string()))
                }
                _ => Value::Obj(0),
            }),
            _ => None,
        }
    }

    /// `AbstractCursor.moveToPosition` semantics: out-of-range
    /// targets clamp to before-first / after-last and report
    /// false.
    fn cursor_move_to(&mut self, slot: usize, target: i32) -> i32 {
        if let HleObject::SqliteCursor { rows, pos, .. } = &mut self.objects[slot] {
            let count = rows.len() as i32;
            if target >= count {
                *pos = count;
                0
            } else if target < 0 {
                *pos = -1;
                0
            } else {
                *pos = target;
                1
            }
        } else {
            0
        }
    }

    /// NumberFormatException through the shared raise path (the
    /// private helper in the string surface has the same job).
    fn raise_number_format_pub(&mut self, input: &str) {
        self.raise_exception(
            "Ljava/lang/NumberFormatException;",
            format!("For input string: \"{input}\""),
        );
    }

    // ------------------------------------------------------------
    // SQLiteStatement
    // ------------------------------------------------------------

    fn statement_binds(&self, slot: usize) -> Vec<DbValue> {
        match &self.objects[slot] {
            HleObject::SqliteStatement { bindings, .. } => {
                let max = bindings.keys().max().copied().unwrap_or(0);
                (1..=max)
                    .map(|i| bindings.get(&i).cloned().unwrap_or(DbValue::Null))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn invoke_sqlite_statement(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = method.name.as_str();
        match name {
            "bindNull" => {
                let idx = args.get(1)?.as_int();
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.insert(idx, DbValue::Null);
                }
                Some(Value::Int(0))
            }
            "bindLong" => {
                let idx = args.get(1)?.as_int();
                let v = wide_pair(args, 2);
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.insert(idx, DbValue::Int(v));
                }
                Some(Value::Int(0))
            }
            "bindDouble" => {
                let idx = args.get(1)?.as_int();
                let v = f64::from_bits(wide_pair(args, 2) as u64);
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.insert(idx, DbValue::Real(v));
                }
                Some(Value::Int(0))
            }
            "bindString" => {
                let idx = args.get(1)?.as_int();
                let v = match args.get(2).and_then(|a| self.string_content(*a)) {
                    Some(s) => DbValue::Text(s),
                    None => DbValue::Null,
                };
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.insert(idx, v);
                }
                Some(Value::Int(0))
            }
            "bindBlob" => {
                let idx = args.get(1)?.as_int();
                let v = match args.get(2) {
                    Some(a) => self.value_to_db(*a),
                    None => DbValue::Null,
                };
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.insert(idx, v);
                }
                Some(Value::Int(0))
            }
            "clearBindings" => {
                if let HleObject::SqliteStatement { bindings, .. } = &mut self.objects[slot] {
                    bindings.clear();
                }
                Some(Value::Int(0))
            }
            "close" | "releaseReference" | "acquireReference" => Some(Value::Int(0)),
            "execute" | "executeInsert" | "executeUpdateDelete" | "simpleQueryForLong"
            | "simpleQueryForString" => {
                let (db_name, sql) = match &self.objects[slot] {
                    HleObject::SqliteStatement { db, sql, .. } => (db.clone(), sql.clone()),
                    _ => return None,
                };
                let binds = self.statement_binds(slot);
                let outcome = self.run_sql(&db_name, &sql, &binds);
                match (name, outcome) {
                    (_, Err(())) => Some(match name {
                        "executeInsert" => Value::Wide(-1),
                        "simpleQueryForLong" => Value::Wide(0),
                        "simpleQueryForString" => Value::Obj(0),
                        _ => Value::Int(0),
                    }),
                    ("execute", Ok(_)) => Some(Value::Int(0)),
                    ("executeInsert", Ok(_)) => {
                        let rid = self
                            .databases
                            .get(&db_name)
                            .map(|d| d.last_rowid)
                            .unwrap_or(-1);
                        Some(Value::Wide(rid))
                    }
                    ("executeUpdateDelete", Ok(SqlOutcome::Affected(n))) => {
                        Some(Value::Int(n as i32))
                    }
                    ("executeUpdateDelete", Ok(_)) => {
                        self.raise_exception(
                            SQLITE_EXCEPTION,
                            "Queries cannot be performed using executeUpdateDelete"
                                .to_string(),
                        );
                        Some(Value::Int(0))
                    }
                    ("simpleQueryForLong", Ok(SqlOutcome::Query { rows, .. })) => {
                        match rows.first().and_then(|r| r.first()) {
                            Some(v) => Some(Value::Wide(v.as_int().unwrap_or(0))),
                            None => {
                                self.raise_exception(
                                    "Landroid/database/sqlite/SQLiteDoneException;",
                                    "no rows".to_string(),
                                );
                                Some(Value::Wide(0))
                            }
                        }
                    }
                    ("simpleQueryForString", Ok(SqlOutcome::Query { rows, .. })) => {
                        match rows.first().and_then(|r| r.first()) {
                            Some(DbValue::Null) | None => Some(Value::Obj(0)),
                            Some(v) => {
                                let s = v.as_text().unwrap_or_default();
                                Some(self.alloc_string(s))
                            }
                        }
                    }
                    (_, Ok(_)) => Some(Value::Int(0)),
                }
            }
            _ => None,
        }
    }
}

impl HleHost {
    // ------------------------------------------------------------
    // ContentValues
    // ------------------------------------------------------------

    fn cv_entries(&self, v: Value) -> Option<Vec<(String, DbValue)>> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::ContentValues(entries) => Some(entries.clone()),
            _ => None,
        }
    }

    fn invoke_content_values(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if name == "<init>" {
            // (), (int), or the copy constructor (ContentValues).
            let mut entries: Vec<(String, DbValue)> = Vec::new();
            if method.proto.parameters.len() == 1
                && method.proto.parameters[0] == "Landroid/content/ContentValues;"
            {
                if let Some(src) = args.get(1).and_then(|v| self.cv_entries(*v)) {
                    entries = src;
                }
            }
            self.objects[slot] = HleObject::ContentValues(entries);
            return Some(Value::Int(0));
        }
        // Every other method needs the converted object.
        if !matches!(self.objects[slot], HleObject::ContentValues(_)) {
            return None;
        }
        match name {
            "put" => {
                let key = self.string_content(*args.get(1)?)?;
                let value_arg = *args.get(2)?;
                let param = method.proto.parameters.get(1)?.as_str();
                let value = match param {
                    "Ljava/lang/String;" => match self.string_content(value_arg) {
                        Some(s) => DbValue::Text(s),
                        None => DbValue::Null,
                    },
                    "[B" => self.value_to_db(value_arg),
                    _ => self.value_to_db(value_arg),
                };
                if let HleObject::ContentValues(entries) = &mut self.objects[slot] {
                    if let Some(existing) =
                        entries.iter_mut().find(|(k, _)| *k == key)
                    {
                        existing.1 = value;
                    } else {
                        entries.push((key, value));
                    }
                }
                Some(Value::Int(0))
            }
            "putNull" => {
                let key = self.string_content(*args.get(1)?)?;
                if let HleObject::ContentValues(entries) = &mut self.objects[slot] {
                    if let Some(existing) = entries.iter_mut().find(|(k, _)| *k == key) {
                        existing.1 = DbValue::Null;
                    } else {
                        entries.push((key, DbValue::Null));
                    }
                }
                Some(Value::Int(0))
            }
            "putAll" => {
                let other = self.cv_entries(*args.get(1)?)?;
                if let HleObject::ContentValues(entries) = &mut self.objects[slot] {
                    for (k, v) in other {
                        if let Some(existing) = entries.iter_mut().find(|(ek, _)| *ek == k) {
                            existing.1 = v;
                        } else {
                            entries.push((k, v));
                        }
                    }
                }
                Some(Value::Int(0))
            }
            "size" => {
                let entries = self.cv_entries(recv)?;
                Some(Value::Int(entries.len() as i32))
            }
            "isEmpty" => {
                let entries = self.cv_entries(recv)?;
                Some(Value::Int(if entries.is_empty() { 1 } else { 0 }))
            }
            "containsKey" => {
                let key = self.string_content(*args.get(1)?)?;
                let entries = self.cv_entries(recv)?;
                Some(Value::Int(if entries.iter().any(|(k, _)| *k == key) {
                    1
                } else {
                    0
                }))
            }
            "remove" => {
                let key = self.string_content(*args.get(1)?)?;
                if let HleObject::ContentValues(entries) = &mut self.objects[slot] {
                    entries.retain(|(k, _)| *k != key);
                }
                Some(Value::Int(0))
            }
            "clear" => {
                if let HleObject::ContentValues(entries) = &mut self.objects[slot] {
                    entries.clear();
                }
                Some(Value::Int(0))
            }
            "keySet" => {
                let entries = self.cv_entries(recv)?;
                let keys: Vec<Value> = entries
                    .iter()
                    .map(|(k, _)| self.alloc_string(k.clone()))
                    .collect();
                self.objects.push(HleObject::HashSet(keys));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "getAsString" => {
                let key = self.string_content(*args.get(1)?)?;
                let entries = self.cv_entries(recv)?;
                match entries.iter().find(|(k, _)| *k == key) {
                    Some((_, DbValue::Text(s))) => Some(self.alloc_string(s.clone())),
                    Some((_, v)) => match v.as_text() {
                        Some(s) => Some(self.alloc_string(s)),
                        None => Some(Value::Obj(0)),
                    },
                    None => Some(Value::Obj(0)),
                }
            }
            "getAsInteger" => {
                let v = self.cv_get(recv, args)?;
                match v {
                    Some(DbValue::Int(i)) => Some(self.alloc_boxed(BoxedValue::Int(i as i32))),
                    Some(DbValue::Real(f)) => {
                        Some(self.alloc_boxed(BoxedValue::Int(f as i32)))
                    }
                    Some(DbValue::Text(s)) => match s.trim().parse::<i32>() {
                        Ok(i) => Some(self.alloc_boxed(BoxedValue::Int(i))),
                        Err(_) => Some(Value::Obj(0)),
                    },
                    _ => Some(Value::Obj(0)),
                }
            }
            "getAsLong" => {
                let v = self.cv_get(recv, args)?;
                match v {
                    Some(DbValue::Int(i)) => Some(self.alloc_boxed(BoxedValue::Long(i))),
                    Some(DbValue::Real(f)) => {
                        Some(self.alloc_boxed(BoxedValue::Long(f as i64)))
                    }
                    Some(DbValue::Text(s)) => match s.trim().parse::<i64>() {
                        Ok(i) => Some(self.alloc_boxed(BoxedValue::Long(i))),
                        Err(_) => Some(Value::Obj(0)),
                    },
                    _ => Some(Value::Obj(0)),
                }
            }
            "getAsDouble" => {
                let v = self.cv_get(recv, args)?;
                match v.and_then(|v| v.as_real()) {
                    Some(f) => Some(self.alloc_boxed(BoxedValue::Double(f))),
                    None => Some(Value::Obj(0)),
                }
            }
            "getAsFloat" => {
                let v = self.cv_get(recv, args)?;
                match v.and_then(|v| v.as_real()) {
                    Some(f) => Some(self.alloc_boxed(BoxedValue::Float(f as f32))),
                    None => Some(Value::Obj(0)),
                }
            }
            "getAsBoolean" => {
                let v = self.cv_get(recv, args)?;
                match v {
                    Some(DbValue::Int(i)) => {
                        Some(self.alloc_boxed(BoxedValue::Bool(i != 0)))
                    }
                    Some(DbValue::Text(s)) => Some(
                        self.alloc_boxed(BoxedValue::Bool(s.eq_ignore_ascii_case("true"))),
                    ),
                    _ => Some(Value::Obj(0)),
                }
            }
            "getAsByteArray" => {
                let v = self.cv_get(recv, args)?;
                match v {
                    Some(DbValue::Blob(b)) => {
                        let elems: Vec<Value> =
                            b.iter().map(|byte| Value::Int(*byte as i8 as i32)).collect();
                        Some(self.alloc_array_elems_typed(elems, Some("B".to_string())))
                    }
                    _ => Some(Value::Obj(0)),
                }
            }
            "getAsShort" => {
                let v = self.cv_get(recv, args)?;
                match v.and_then(|v| v.as_int()) {
                    Some(i) => Some(self.alloc_boxed(BoxedValue::Short(i as i16))),
                    None => Some(Value::Obj(0)),
                }
            }
            "getAsByte" => {
                let v = self.cv_get(recv, args)?;
                match v.and_then(|v| v.as_int()) {
                    Some(i) => Some(self.alloc_boxed(BoxedValue::Byte(i as i8))),
                    None => Some(Value::Obj(0)),
                }
            }
            "describeContents" => Some(Value::Int(0)),
            "writeToParcel" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// One ContentValues entry by the key in `args[1]`.
    fn cv_get(&self, recv: Value, args: &[Value]) -> Option<Option<DbValue>> {
        let key = self.string_content(*args.get(1)?)?;
        let entries = self.cv_entries(recv)?;
        Some(
            entries
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone()),
        )
    }

    // ------------------------------------------------------------
    // Context database methods (openOrCreateDatabase & friends),
    // called from `try_invoke_context`.
    // ------------------------------------------------------------

    /// `Context.openOrCreateDatabase(name, mode, factory[, errorHandler])`.
    pub fn context_open_database(&mut self, args: &[Value]) -> Option<Value> {
        let name = self.string_content(*args.get(1)?)?;
        self.log_line(format!("sqlite: openOrCreateDatabase '{name}'"));
        Some(self.open_database_handle(&name))
    }

    /// `Context.getDatabasePath(name)` — a `java.io.File` over
    /// the conventional path.
    pub fn context_database_path(&mut self, args: &[Value]) -> Option<Value> {
        let name = self.string_content(*args.get(1)?)?;
        let path = self.database_path(&name);
        self.objects.push(HleObject::FilePath(path));
        Some(Value::Obj(self.objects.len() as u32))
    }

    /// `Context.deleteDatabase(name)`.
    pub fn context_delete_database(&mut self, args: &[Value]) -> Option<Value> {
        let name = self.string_content(*args.get(1)?)?;
        let existed = self.databases.remove(&name).is_some();
        Some(Value::Int(if existed { 1 } else { 0 }))
    }

    /// `Context.databaseList()`.
    pub fn context_database_list(&mut self) -> Option<Value> {
        let keys: Vec<String> = self
            .databases
            .keys()
            .filter(|n| !n.starts_with(":memory:"))
            .cloned()
            .collect();
        let names: Vec<Value> = keys.iter().map(|n| self.alloc_string(n.clone())).collect();
        Some(self.alloc_array_elems_typed(names, Some("Ljava/lang/String;".to_string())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android::dex::ProtoId;

    const DB: &str = "Landroid/database/sqlite/SQLiteDatabase;";
    const CV: &str = "Landroid/content/ContentValues;";
    const CURSOR: &str = "Landroid/database/Cursor;";

    fn mid(class: &str, name: &str, ret: &str, params: &[&str]) -> MethodId {
        MethodId {
            class: class.to_string(),
            name: name.to_string(),
            proto: ProtoId {
                shorty: String::new(),
                return_type: ret.to_string(),
                parameters: params.iter().map(|s| s.to_string()).collect(),
            },
        }
    }

    fn open_test_db(host: &mut HleHost) -> Value {
        let name = host.alloc_string("notes.db".to_string());
        host.context_open_database(&[Value::Obj(0), name])
            .expect("openOrCreateDatabase")
    }

    fn exec(host: &mut HleHost, db: Value, sql: &str) {
        let s = host.alloc_string(sql.to_string());
        let out = host.try_invoke(
            &mid(DB, "execSQL", "V", &["Ljava/lang/String;"]),
            &[db, s],
        );
        assert_eq!(out, Some(Value::Int(0)), "execSQL {sql}");
        assert!(
            host.pending_throw.is_none(),
            "execSQL {sql} raised {:?}",
            host.pending_throw
        );
    }

    fn values(host: &mut HleHost, pairs: &[(&str, Value)]) -> Value {
        let cv = host.alloc_instance(CV.to_string());
        host.try_invoke(&mid(CV, "<init>", "V", &[]), &[cv]);
        for (k, v) in pairs {
            let key = host.alloc_string(k.to_string());
            let (ret, params) = match v {
                Value::Obj(_) => ("V", vec!["Ljava/lang/String;", "Ljava/lang/String;"]),
                _ => ("V", vec!["Ljava/lang/String;", "Ljava/lang/Integer;"]),
            };
            let val = match v {
                Value::Obj(o) => Value::Obj(*o),
                other => host.box_for_type("Ljava/lang/Integer;", *other),
            };
            let p: Vec<&str> = params.iter().map(|s| *s).collect();
            host.try_invoke(&mid(CV, "put", ret, &p), &[cv, key, val]);
        }
        cv
    }

    fn raw_query(host: &mut HleHost, db: Value, sql: &str) -> Value {
        let s = host.alloc_string(sql.to_string());
        host.try_invoke(
            &mid(
                DB,
                "rawQuery",
                "Landroid/database/Cursor;",
                &["Ljava/lang/String;", "[Ljava/lang/String;"],
            ),
            &[db, s, Value::Obj(0)],
        )
        .expect("rawQuery")
    }

    fn cursor_int(host: &mut HleHost, cur: Value, name: &str, args: &[Value]) -> i32 {
        let mut full = vec![cur];
        full.extend_from_slice(args);
        host.try_invoke(&mid(CURSOR, name, "I", &["I"][..args.len()]), &full)
            .expect(name)
            .as_int()
    }

    #[test]
    fn database_surface_roundtrip() {
        let mut host = HleHost::default();
        let db = open_test_db(&mut host);
        exec(
            &mut host,
            db,
            "CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT, \
             title TEXT NOT NULL, done INTEGER DEFAULT 0)",
        );
        // insert() with a real ContentValues map returns the rowid.
        let milk = host.alloc_string("buy milk".to_string());
        let cv = values(&mut host, &[("title", milk)]);
        let notes = host.alloc_string("notes".to_string());
        let rowid = host
            .try_invoke(
                &mid(
                    DB,
                    "insert",
                    "J",
                    &["Ljava/lang/String;", "Ljava/lang/String;", CV],
                ),
                &[db, notes, Value::Obj(0), cv],
            )
            .expect("insert");
        assert_eq!(rowid, Value::Wide(1));
        exec(
            &mut host,
            db,
            "INSERT INTO notes (title, done) VALUES ('write tests', 1)",
        );
        // rawQuery + Cursor navigation over the snapshot.
        let cur = raw_query(&mut host, db, "SELECT id, title FROM notes ORDER BY id");
        assert_eq!(cursor_int(&mut host, cur, "getCount", &[]), 2);
        let first = host
            .try_invoke(&mid(CURSOR, "moveToFirst", "Z", &[]), &[cur])
            .unwrap();
        assert_eq!(first, Value::Int(1));
        let title_name = host.alloc_string("title".to_string());
        let title_col = cursor_int(&mut host, cur, "getColumnIndex", &[title_name]);
        assert_eq!(title_col, 1);
        let s = host
            .try_invoke(
                &mid(CURSOR, "getString", "Ljava/lang/String;", &["I"]),
                &[cur, Value::Int(title_col)],
            )
            .unwrap();
        assert_eq!(host.string_content(s).as_deref(), Some("buy milk"));
        // update() with selectionArgs, then delete().
        let cv2 = values(&mut host, &[("done", Value::Int(1))]);
        let milk2 = host.alloc_string("buy milk".to_string());
        let arg_arr = host.alloc_array_elems_typed(
            vec![milk2],
            Some("Ljava/lang/String;".to_string()),
        );
        let notes2 = host.alloc_string("notes".to_string());
        let title_eq = host.alloc_string("title = ?".to_string());
        let updated = host
            .try_invoke(
                &mid(
                    DB,
                    "update",
                    "I",
                    &[
                        "Ljava/lang/String;",
                        CV,
                        "Ljava/lang/String;",
                        "[Ljava/lang/String;",
                    ],
                ),
                &[db, notes2, cv2, title_eq, arg_arr],
            )
            .unwrap();
        assert_eq!(updated, Value::Int(1));
        let notes3 = host.alloc_string("notes".to_string());
        let del_where =
            host.alloc_string("done = 1 AND title = 'write tests'".to_string());
        let deleted = host
            .try_invoke(
                &mid(
                    DB,
                    "delete",
                    "I",
                    &["Ljava/lang/String;", "Ljava/lang/String;", "[Ljava/lang/String;"],
                ),
                &[db, notes3, del_where, Value::Obj(0)],
            )
            .unwrap();
        assert_eq!(deleted, Value::Int(1));
        let cur = raw_query(&mut host, db, "SELECT count(*) FROM notes");
        assert_eq!(cursor_int(&mut host, cur, "getCount", &[]), 1);
        host.try_invoke(&mid(CURSOR, "moveToFirst", "Z", &[]), &[cur]);
        assert_eq!(cursor_int(&mut host, cur, "getInt", &[Value::Int(0)]), 1);
    }

    #[test]
    fn transaction_rolls_back_without_success() {
        let mut host = HleHost::default();
        let db = open_test_db(&mut host);
        exec(&mut host, db, "CREATE TABLE t (x INTEGER)");
        host.try_invoke(&mid(DB, "beginTransaction", "V", &[]), &[db]);
        exec(&mut host, db, "INSERT INTO t VALUES (1)");
        // No setTransactionSuccessful: the insert must roll back.
        host.try_invoke(&mid(DB, "endTransaction", "V", &[]), &[db]);
        let cur = raw_query(&mut host, db, "SELECT count(*) FROM t");
        host.try_invoke(&mid(CURSOR, "moveToFirst", "Z", &[]), &[cur]);
        assert_eq!(cursor_int(&mut host, cur, "getInt", &[Value::Int(0)]), 0);
        // With success marked, the insert commits.
        host.try_invoke(&mid(DB, "beginTransaction", "V", &[]), &[db]);
        exec(&mut host, db, "INSERT INTO t VALUES (2)");
        host.try_invoke(&mid(DB, "setTransactionSuccessful", "V", &[]), &[db]);
        host.try_invoke(&mid(DB, "endTransaction", "V", &[]), &[db]);
        let cur = raw_query(&mut host, db, "SELECT count(*) FROM t");
        host.try_invoke(&mid(CURSOR, "moveToFirst", "Z", &[]), &[cur]);
        assert_eq!(cursor_int(&mut host, cur, "getInt", &[Value::Int(0)]), 1);
    }

    #[test]
    fn helper_open_queues_lifecycle_callbacks() {
        let mut host = HleHost::default();
        let helper =
            host.alloc_instance("Landroid/database/sqlite/SQLiteOpenHelper;".to_string());
        let name = host.alloc_string("app.db".to_string());
        host.try_invoke(
            &mid(
                "Landroid/database/sqlite/SQLiteOpenHelper;",
                "<init>",
                "V",
                &[
                    "Landroid/content/Context;",
                    "Ljava/lang/String;",
                    "Landroid/database/sqlite/SQLiteDatabase$CursorFactory;",
                    "I",
                ],
            ),
            &[helper, Value::Obj(0), name, Value::Obj(0), Value::Int(7)],
        );
        let db = host
            .try_invoke(
                &mid(
                    "Landroid/database/sqlite/SQLiteOpenHelper;",
                    "getWritableDatabase",
                    "Landroid/database/sqlite/SQLiteDatabase;",
                    &[],
                ),
                &[helper],
            )
            .expect("getWritableDatabase");
        assert!(matches!(db, Value::Obj(_)));
        let kinds: Vec<DbCallbackKind> = host
            .pending_db_callbacks
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                DbCallbackKind::Configure,
                DbCallbackKind::Create,
                DbCallbackKind::Open
            ]
        );
        // The version is stamped by the interpreter only after
        // onCreate completes; until then the store reads 0.
        assert_eq!(host.databases.get("app.db").map(|d| d.version), Some(0));
        assert_eq!(host.helper_version_of(helper), Some(7));
    }

    #[test]
    fn unsupported_sql_raises_named_exception() {
        let mut host = HleHost::default();
        let db = open_test_db(&mut host);
        exec(&mut host, db, "CREATE TABLE a (x INTEGER)");
        exec(&mut host, db, "CREATE TABLE b (y INTEGER)");
        let s = host.alloc_string(
            "SELECT * FROM a JOIN b ON a.x = b.y".to_string(),
        );
        host.try_invoke(
            &mid(DB, "execSQL", "V", &["Ljava/lang/String;"]),
            &[db, s],
        );
        let thrown = host.pending_throw.take().expect("a throw is pending");
        let class = host.exception_class(thrown).unwrap_or_default();
        assert!(
            class.contains("SQLiteException"),
            "JOIN raises SQLiteException, got {class}"
        );
        let msg = host.exception_message(thrown).unwrap_or_default();
        assert!(
            msg.contains("JOIN"),
            "the error names the unsupported construct: {msg}"
        );
    }
}
