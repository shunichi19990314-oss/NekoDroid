//! Loaded APK + VM session.

use crate::android::apk::{self, LoadedApk};
use crate::android::error::{AndroidError, Result};
use crate::android::fixture;
use crate::android::hle::Value;
use crate::android::interp::Vm;

#[derive(Debug)]
pub struct AppRuntime {
    pub apk: LoadedApk,
    pub vm: Vm,
}

impl AppRuntime {
    pub fn load(apk_bytes: &[u8]) -> Result<Self> {
        let apk = apk::load_apk_bytes(apk_bytes)?;
        let mut vm = Vm::new(apk.dex.clone());
        // Share the resource table with the HLE host so
        // setContentView(int) can inflate layouts (milestone 7).
        vm.host.resources = apk.resources.clone();
        Ok(Self { apk, vm })
    }

    pub fn load_hello_fixture() -> Result<Self> {
        let bytes = fixture::build_hello_apk()?;
        Self::load(&bytes)
    }

    pub fn info_json(&self) -> String {
        let act = self
            .apk
            .launcher_activity
            .clone()
            .unwrap_or_else(|| "".into());
        format!(
            r#"{{"package":"{}","activity":"{}","apk_size":{},"classes":{},"halted":{},"steps":{},"logs":{}}}"#,
            escape(&self.apk.package_name),
            escape(&act),
            self.apk.apk_size,
            self.apk.dex.classes.len(),
            self.vm.halted,
            self.vm.steps,
            self.vm.host.logs.len()
        )
    }

    pub fn launch(&mut self) -> Result<()> {
        let class = self
            .apk
            .launcher_activity
            .clone()
            .or_else(|| {
                self.apk
                    .dex
                    .classes
                    .first()
                    .map(|c| c.descriptor.clone())
            })
            .ok_or_else(|| AndroidError::Runtime("no activity/class".into()))?;

        // Milestone 5: the Activity launch path. When the manifest's
        // launcher activity is an `android.app.Activity` subclass
        // defined in the DEX, instantiate it and call
        // `onCreate(android.os.Bundle)` resolved through the class
        // hierarchy, so the subclass override runs — exactly what the
        // "Run APK (HLE)" flow should do for an ordinary APK.
        if self.apk.launcher_activity.is_some()
            && self.apk.dex.class_def(&class).is_some()
            && self.vm.class_is_a(&class, "Landroid/app/Activity;")
        {
            return self.launch_activity(&class);
        }

        // Prefer main(String[]), then onCreate.
        if self.apk.dex.find_method(&class, "main").is_some() {
            let args = [Value::Obj(0)]; // null String[] is fine for our fixture
            self.vm.call_method(&class, "main", &args)?;
        } else if self.apk.dex.find_method(&class, "onCreate").is_some() {
            let this = self.vm.host.alloc_instance(class.clone());
            self.vm.call_method(&class, "onCreate", &[this])?;
        } else {
            return Err(AndroidError::Runtime(format!(
                "no main/onCreate on {class}"
            )));
        }
        Ok(())
    }

    /// Instantiate the launcher Activity and dispatch `onCreate`.
    /// Logs logcat-style lines so the web UI shows what happened.
    fn launch_activity(&mut self, class: &str) -> Result<()> {
        let dotted = crate::android::hle::dotted_name(class);
        self.vm.host.log_line(format!(
            "launch: package={} activity={}",
            self.apk.package_name, dotted
        ));
        // Instantiating a class is an active use: run its <clinit>
        // (and its superclasses') before the constructor (milestone 8).
        self.vm.ensure_initialized(class)?;
        if self.vm.halted {
            return Ok(());
        }
        let this = self.vm.host.alloc_instance(class.to_string());
        // Real Android instantiates an Activity by running its
        // constructor (milestone 6): when the DEX defines a no-arg
        // `<init>` on the activity class itself, execute it to
        // completion before onCreate so field initializers run. (The
        // constructor's own invoke-direct chain reaches framework
        // `<init>`s, which stay HLE stubs.)
        let has_init = self.apk.dex.class_def(class).is_some_and(|cd| {
            cd.direct_methods.iter().any(|m| {
                let mid = &self.apk.dex.methods[m.method_idx as usize];
                mid.name == "<init>" && mid.proto.parameters.is_empty()
            })
        });
        if has_init {
            self.vm.call_resolved(class, "<init>", &[], "V", &[this])?;
            let _ = self.vm.run_batch(100_000)?;
            if self.vm.halt_reason.is_some() {
                // The constructor itself faulted; do not paper over
                // it by pushing onCreate on top.
                return Ok(());
            }
        }
        // A Bundle stub object: a plain instance of android.os.Bundle;
        // its HLE surface (getString etc.) is stubbed for now.
        let bundle = self.vm.host.alloc_instance("Landroid/os/Bundle;".to_string());
        self.vm.host.log_line(format!(
            "launch: calling {dotted}.onCreate(Bundle)"
        ));
        match self.vm.call_resolved(
            class,
            "onCreate",
            &["Landroid/os/Bundle;"],
            "V",
            &[this, bundle],
        ) {
            Ok(()) => Ok(()),
            Err(_) => {
                // Tolerate a no-arg onCreate (some hand-written code).
                self.vm.call_resolved(class, "onCreate", &[], "V", &[this])
            }
        }
    }

    /// Deliver a click to a view in the current content tree
    /// (fork milestone 7). The view is located by resource ID; the
    /// special ID -1 (`View.NO_ID`) targets the first view in
    /// depth-first order that has a click listener, which is what
    /// makes programmatic UIs (views built in code, never given IDs)
    /// clickable at all. When the view has an `OnClickListener`, its
    /// `onClick(View)` is dispatched through the VM's virtual
    /// dispatch into DEX code and the VM runs to completion; the
    /// rendered content text is refreshed afterwards. Returns true
    /// when a listener was actually invoked.
    pub fn click(&mut self, view_id: i32) -> bool {
        let Some(root) = self.vm.host.content_view else {
            self.vm
                .host
                .log_line("click: no content view".to_string());
            return false;
        };
        // NO_ID (-1) is not a real search key — every programmatic
        // view carries it — so it goes straight to the clickable
        // fallback instead of matching the first id-less view.
        let target = if view_id == -1 {
            self.vm.host.find_first_clickable(root)
        } else {
            self.vm.host.find_view_by_id(root, view_id)
        };
        let Some(view) = target else {
            self.vm
                .host
                .log_line(format!("click: no view with id {view_id}"));
            return false;
        };
        let Some(listener) = self.vm.host.view_on_click(view) else {
            self.vm
                .host
                .log_line(format!("click: view id {view_id} has no OnClickListener"));
            return false;
        };
        let Some(lclass) = self.vm.host.class_of(listener) else {
            self.vm
                .host
                .log_line("click: listener has no runtime class".to_string());
            return false;
        };
        self.vm.host.log_line(format!(
            "click: dispatching onClick to {}",
            crate::android::hle::dotted_name(&lclass)
        ));
        // call_object_method (not call_resolved): the listener may
        // be a lambda object, whose onClick lives in the lambda's
        // implementation method, not in any DEX class (milestone 8).
        match self.vm.call_object_method(
            listener,
            "onClick",
            &["Landroid/view/View;"],
            "V",
            &[listener, view],
        ) {
            Ok(()) => {
                let _ = self.vm.run_batch(100_000);
            }
            Err(e) => {
                self.vm
                    .host
                    .log_line(format!("click: onClick dispatch failed: {e}"));
                return false;
            }
        }
        if let Some(reason) = self.vm.halt_reason.clone() {
            self.vm
                .host
                .log_line(format!("click: onClick halted: {reason}"));
        }
        self.vm.host.refresh_content_text();
        true
    }

    /// Simulate the user typing into a view (an `EditText`): set the
    /// text of the view with the given resource ID and refresh the
    /// rendered content text. False when no such view exists.
    pub fn set_view_text(&mut self, view_id: i32, text: &str) -> bool {
        let Some(root) = self.vm.host.content_view else {
            return false;
        };
        let Some(view) = self.vm.host.find_view_by_id(root, view_id) else {
            return false;
        };
        let ok = self.vm.host.set_view_text_value(view, text);
        if ok {
            self.vm.host.refresh_content_text();
        }
        ok
    }

    /// The current text of the view with the given resource ID.
    pub fn view_text(&self, view_id: i32) -> Option<String> {
        let root = self.vm.host.content_view?;
        let view = self.vm.host.find_view_by_id(root, view_id)?;
        self.vm.host.view_text(view)
    }

    pub fn step(&mut self) -> Result<bool> {
        self.vm.step()
    }

    pub fn run_batch(&mut self, n: u32) -> Result<u32> {
        self.vm.run_batch(n)
    }

    pub fn logs_text(&self) -> String {
        self.vm.host.logs.join("\n")
    }

    pub fn canvas_text(&self) -> String {
        self.vm.host.canvas_text.clone()
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_apk_runs_and_logs() {
        let mut rt = AppRuntime::load_hello_fixture().expect("load");
        assert!(rt.apk.package_name.contains("nekodroid") || rt.apk.package_name == "com.nekodroid");
        rt.launch().expect("launch");
        let n = rt.run_batch(10_000).expect("run");
        assert!(n > 0);
        assert!(rt.vm.halted);
        let logs = rt.logs_text();
        assert!(
            logs.contains("Hello from NekoDroid"),
            "logs were: {logs}"
        );
    }

    #[test]
    fn write_fixtures_to_testdata() {
        use crate::android::fixture;
        let dex = fixture::build_hello_dex().expect("dex");
        let apk = fixture::build_hello_apk().expect("apk");
        let _ = std::fs::create_dir_all("testdata");
        std::fs::write("testdata/hello_println.dex", &dex).expect("write dex");
        std::fs::write("testdata/hello.apk", &apk).expect("write apk");
        std::fs::write("testdata/bad.apk", b"not-an-apk").expect("write bad");
        assert!(apk.len() > 64);
        assert_eq!(&dex[0..4], b"dex\n");
    }

    #[test]
    fn bad_apk_errors() {
        let err = AppRuntime::load(b"not an apk");
        assert!(err.is_err());
    }

    #[test]
    fn dalvik_array_and_binop_helpers() {
        use crate::android::decode;
        use crate::android::hle::Value;
        use crate::android::opcodes;

        let insns = [
            0x0312u16, // const/4 v0, #3
            0x0412,    // const/4 v1, #4
            0x10b0,    // add-int/2addr v0, v1
            0x000f,    // return v0
        ];
        assert_eq!(decode::decode(&insns, 0).unwrap().op, opcodes::CONST_4);
        assert_eq!(decode::decode(&insns, 2).unwrap().op, opcodes::ADD_INT_2ADDR);
        assert_eq!(decode::decode(&insns, 2).unwrap().size, 1);

        let mut host = crate::android::hle::HleHost::default();
        let arr = host.alloc_array(2);
        assert_eq!(host.array_len(arr), Some(2));
        assert!(host.array_set(arr, 1, Value::Int(9)));
        assert_eq!(host.array_get(arr, 1), Some(Value::Int(9)));
    }

    #[test]
    fn ops_dex_exercises_arith_and_fields() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_ops_dex().expect("ops dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        assert_eq!(dex.fields.len(), 2, "counter + value field ids");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Ops;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "164".to_string(),
                "78".to_string(),
                "15".to_string(),
                "10".to_string()
            ],
            "lit-arith chain, field round-trips, and loop sum"
        );
    }

    #[test]
    fn strings_dex_exercises_string_hle() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_strings_dex().expect("strings dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Strings;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "Hello, count=42".to_string(),
                "1".to_string(),
                "15".to_string(),
                "Hello".to_string(),
                "7".to_string()
            ],
            "StringBuilder append chain, equals, length, substring, valueOf"
        );
    }

    #[test]
    fn wide_dex_exercises_longs_and_arrays() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_wide_dex().expect("wide dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Wide;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "14999999921".to_string(),
                "150".to_string(),
                "7".to_string(),
                "5000000007".to_string(),
                "beta".to_string(),
                "2".to_string()
            ],
            "long round-trip, fill-array-data sums, object array readback"
        );
    }

    #[test]
    fn exceptions_dex_exercises_catch_switches_and_doubles() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_exceptions_dex().expect("exceptions dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        // The try tables survived the round trip: main has two try
        // items, each with one typed ArithmeticException handler.
        let main_code = dex
            .classes
            .iter()
            .flat_map(|c| c.direct_methods.iter().chain(c.virtual_methods.iter()))
            .find(|m| dex.methods[m.method_idx as usize].name == "main")
            .and_then(|m| m.code.as_ref())
            .expect("main code");
        assert_eq!(main_code.tries.len(), 2);
        assert_eq!(main_code.handlers.len(), 2);
        for t in &main_code.tries {
            let h = &main_code.handlers[t.handler];
            assert_eq!(h.typed.len(), 1);
            assert_eq!(
                dex.types[h.typed[0].0 as usize],
                "Ljava/lang/ArithmeticException;"
            );
            assert_eq!(h.catch_all, None);
        }

        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Exc;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(vm.halt_reason, None, "main returns normally");
        assert_eq!(
            vm.host.logs,
            vec![
                "/ by zero".to_string(),
                "200".to_string(),
                "700".to_string(),
                "3.75".to_string(),
                "21".to_string(),
                "55".to_string()
            ],
            "caught getMessage, packed/sparse switch, double add, invoke-range sum, propagated catch"
        );
    }

    #[test]
    fn uncaught_exception_halts_with_report() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_exceptions_dex().expect("exceptions dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Exc;", "boom", &[] as &[Value])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted);
        assert_eq!(
            vm.halt_reason.as_deref(),
            Some("Uncaught exception: java.lang.ArithmeticException: / by zero")
        );
        assert!(vm.host.logs.is_empty());
    }

    #[test]
    fn wide_decode_formats() {
        use crate::android::decode;
        use crate::android::opcodes;

        // const-wide v0, #5000000000 (51l)
        let insn = decode::decode(&[0x0018, 0xf200, 0x2a05, 0x0001, 0x0000], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE);
        assert_eq!((insn.a, insn.wide), (0, 5_000_000_000));
        assert_eq!(insn.size, 5);

        // const-wide/16 v3, #-2 (21s sign-extends)
        let insn = decode::decode(&[0x0316, 0xfffe], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE_16);
        assert_eq!((insn.a, insn.wide), (3, -2));

        // const-wide/32 v1, #-70000 (31i sign-extends)
        let insn = decode::decode(&[0x0117, 0xee90, 0xfffe], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE_32);
        assert_eq!((insn.a, insn.wide), (1, -70_000));

        // move-wide v1, v2 (12x) / move-result-wide v4 / return-wide v5
        let insn = decode::decode(&[0x2104], 0).unwrap();
        assert_eq!(insn.op, opcodes::MOVE_WIDE);
        assert_eq!((insn.a, insn.b), (1, 2));
        let insn = decode::decode(&[0x040b], 0).unwrap();
        assert_eq!(insn.op, opcodes::MOVE_RESULT_WIDE);
        assert_eq!(insn.a, 4);
        let insn = decode::decode(&[0x0510], 0).unwrap();
        assert_eq!(insn.op, opcodes::RETURN_WIDE);
        assert_eq!(insn.a, 5);

        // filled-new-array {v11, v12}, type@9 (35c)
        let insn = decode::decode(&[0x2024, 9, 0x00cb], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILLED_NEW_ARRAY);
        assert_eq!((insn.a, insn.b, insn.c, insn.d), (2, 9, 11, 12));
        assert_eq!(insn.size, 3);

        // filled-new-array/range {v5..v6}, type@9 (3rc)
        let insn = decode::decode(&[0x0225, 9, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILLED_NEW_ARRAY_RANGE);
        assert_eq!((insn.a, insn.b, insn.c), (2, 9, 5));

        // fill-array-data v4, +86 (31t)
        let insn = decode::decode(&[0x0426, 86, 0], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILL_ARRAY_DATA);
        assert_eq!((insn.a, insn.b as i32), (4, 86));
        assert_eq!(insn.size, 3);

        // aget-wide / aput-object (23x)
        let insn = decode::decode(&[0x0845, 10, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::AGET_WIDE);
        assert_eq!((insn.a, insn.b, insn.c), (8, 10, 5));
        let insn = decode::decode(&[0x0c4d, 11, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::APUT_OBJECT);
        assert_eq!((insn.a, insn.b, insn.c), (12, 11, 5));
    }

    #[test]
    fn dalvik_lit_and_field_decode() {
        use crate::android::decode;
        use crate::android::opcodes;

        // add-int/lit8 v3, v3, #1
        let insn = decode::decode(&[0x03d8, 0x0103], 0).unwrap();
        assert_eq!(insn.op, opcodes::ADD_INT_LIT8);
        assert_eq!((insn.a, insn.b, insn.c as i32), (3, 3, 1));
        assert_eq!(insn.size, 2);

        // mul-int/lit16 v6, v6, #-3
        let insn = decode::decode(&[0x06d2, 6, 0xfffd], 0).unwrap();
        assert_eq!(insn.op, opcodes::MUL_INT_LIT16);
        assert_eq!((insn.a, insn.b, insn.c as i32), (6, 6, -3));
        assert_eq!(insn.size, 3);

        // iget v3, v1, field@9
        let insn = decode::decode(&[0x1352, 9], 0).unwrap();
        assert_eq!(insn.op, opcodes::IGET);
        assert_eq!((insn.a, insn.b, insn.c), (3, 1, 9));

        // sput-boolean v5, field@7 — 0x6a per the Dalvik opcode table
        // (milestone 3 renumbered the field family; 0x68 is sput-wide).
        let insn = decode::decode(&[0x056a, 7], 0).unwrap();
        assert_eq!(insn.op, opcodes::SPUT_BOOLEAN);
        assert_eq!((insn.a, insn.b), (5, 7));

        // sput-wide v5, field@7
        let insn = decode::decode(&[0x0568, 7], 0).unwrap();
        assert_eq!(insn.op, opcodes::SPUT_WIDE);
        assert_eq!((insn.a, insn.b), (5, 7));

        // iget-wide v3, v1, field@9
        let insn = decode::decode(&[0x1353, 9], 0).unwrap();
        assert_eq!(insn.op, opcodes::IGET_WIDE);
        assert_eq!((insn.a, insn.b, insn.c), (3, 1, 9));

        // goto/32 +0x20000
        let insn = decode::decode(&[0x002a, 0x0000, 0x0002], 0).unwrap();
        assert_eq!(insn.op, opcodes::GOTO_32);
        assert_eq!(insn.b as i32, 0x20000);
        assert_eq!(insn.size, 3);

        // if-lez v2, +5
        let insn = decode::decode(&[0x023d, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::IF_LEZ);
        assert_eq!((insn.a, insn.b as i32), (2, 5));
    }

    #[test]
    fn activity_apk_launches_oncreate_and_renders_text() {
        use crate::android::fixture;

        let bytes = fixture::build_activity_apk().expect("activity apk");
        let mut rt = AppRuntime::load(&bytes).expect("load");
        // The binary AXML manifest was parsed for real.
        assert_eq!(rt.apk.package_name, "com.nekodroid.app");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/app/MainActivity;")
        );
        rt.launch().expect("launch");
        let _ = rt.run_batch(10_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");

        // Logcat-style launch lines.
        let logs = rt.logs_text();
        assert!(
            logs.contains(
                "launch: package=com.nekodroid.app activity=com.nekodroid.app.MainActivity"
            ),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("onCreate(Bundle)"),
            "logs were: {logs}"
        );
        // "main-title" comes from the subclass override of title();
        // "from-base" from BaseActivity.label(), defined only on the
        // base class. Both prove hierarchy dispatch worked.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Activity: main-title / from-base")
        );
        assert_eq!(rt.canvas_text(), "Activity: main-title / from-base");
    }

    #[test]
    fn cast_checks_dex_exercises_instanceof_and_checkcast() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_activity_dex().expect("activity dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        // The interface list survived the DEX round trip.
        let dog = dex
            .class_def("Lcom/nekodroid/app/Dog;")
            .expect("Dog class def");
        assert_eq!(dog.interfaces, vec!["Lcom/nekodroid/app/Greeter;".to_string()]);
        let greeter = dex
            .class_def("Lcom/nekodroid/app/Greeter;")
            .expect("Greeter class def");
        assert!(greeter.access_flags & 0x0200 != 0, "ACC_INTERFACE set");
        // onCreate / label / title are true virtual methods.
        let main_act = dex
            .class_def("Lcom/nekodroid/app/MainActivity;")
            .expect("MainActivity class def");
        assert_eq!(main_act.virtual_methods.len(), 2);
        assert_eq!(
            main_act.superclass.as_deref(),
            Some("Lcom/nekodroid/app/BaseActivity;")
        );

        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/app/CastChecks;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(vm.halt_reason, None);
        assert_eq!(
            vm.host.logs,
            vec![
                "1".to_string(), // MainActivity instanceof Activity
                "1".to_string(), // MainActivity instanceof BaseActivity
                "0".to_string(), // MainActivity instanceof TextView
                "1".to_string(), // String instanceof CharSequence (interface)
                "1".to_string(), // Dog instanceof Greeter (DEX interface)
                "0".to_string(), // null instanceof Activity
                "cast-caught".to_string(), // check-cast to TextView caught
                "done".to_string(),
            ],
            "instance-of positive/negative, interface matches, caught ClassCastException"
        );
    }

    #[test]
    fn real_sdk_apk_launches_and_renders() {
        // Milestone 6: an APK produced by the REAL Android toolchain
        // (javac -> d8 -> aapt2 -> zipalign -> apksigner; sources and
        // build script in examples/real-hello/). This is the first
        // fixture the DexBuilder did not hand-craft.
        let bytes = std::fs::read("testdata/real-hello.apk")
            .expect("testdata/real-hello.apk (rebuild: examples/real-hello/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realhello");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realhello/MainActivity;")
        );
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.realhello"),
            "logs were: {logs}"
        );
        // The TextView text is composed by the app's own StringBuilder
        // chain: a long accumulator (5000000007*3-100) and the message
        // of an ArithmeticException the app caught itself. The Button
        // label follows as the second view-tree line.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Real APK: sum=14999999921 caught=/ by zero\nTap me"),
            "logs were: {logs}"
        );
        assert_eq!(
            rt.canvas_text(),
            "Real APK: sum=14999999921 caught=/ by zero\nTap me"
        );

        // Milestone 7: click delivery. The Button was built in code
        // and never given an ID (View.NO_ID = -1), so click(-1) falls
        // back to the first view with a listener — the Button. Its
        // anonymous OnClickListener (MainActivity$1) runs in the VM
        // and swaps the TextView text to "Tapped!".
        assert!(rt.click(-1), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Tapped!\nTap me"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.canvas_text(), "Tapped!\nTap me");
    }

    #[test]
    fn real_layout_apk_inflates_and_greets() {
        // Milestone 7: a second real-toolchain APK whose UI comes
        // from an XML layout (examples/real-layout/). Launching it
        // requires the resources.arsc reader, binary layout
        // inflation, @string resolution and findViewById; the
        // greeting requires click delivery into DEX code.
        let bytes = std::fs::read("testdata/real-layout.apk")
            .expect("testdata/real-layout.apk (rebuild: examples/real-layout/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real layout apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.reallayout");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/reallayout/MainActivity;")
        );

        // The resource table resolves the same IDs the DEX code
        // passes (both sides come from one aapt2 link).
        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let title_id = res.id_of("id", "title").expect("R.id.title") as i32;
        let input_id = res.id_of("id", "name_input").expect("R.id.name_input") as i32;
        let greet_id = res
            .id_of("id", "greet_button")
            .expect("R.id.greet_button") as i32;
        let hello_id = res.id_of("string", "hello_title").expect("R.string.hello_title");
        assert_eq!(res.name_of(hello_id), Some(("string", "hello_title")));
        assert_eq!(res.string(hello_id).as_deref(), Some("Enter your name"));
        let layout_id = res.id_of("layout", "main").expect("R.layout.main");
        assert_eq!(res.name_of(layout_id), Some(("layout", "main")));

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.reallayout"),
            "logs were: {logs}"
        );
        // The inflated tree: title text came from @string/hello_title,
        // the button label from @string/greet_label. The EditText
        // contributes no line — its text is empty and its hint is not
        // modelled as text.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Enter your name\nGreet"),
            "logs were: {logs}"
        );
        assert_eq!(rt.view_text(title_id).as_deref(), Some("Enter your name"));
        assert_eq!(rt.view_text(input_id).as_deref(), Some(""));

        // Simulate typing into the EditText, then click Greet: the
        // DEX listener reads getText().toString() and rewrites the
        // title through the inflated view objects.
        assert!(rt.set_view_text(input_id, "Neko"));
        assert!(rt.click(greet_id), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(rt.view_text(title_id).as_deref(), Some("Hello, Neko!"));
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello, Neko!\nNeko\nGreet"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.canvas_text(), "Hello, Neko!\nNeko\nGreet");
    }

    #[test]
    fn real_modern_apk_runs_lambda_concat_clinit_and_multidex() {
        // Milestone 8: a real-toolchain APK compiled with DEFAULT
        // javac settings and d8 --no-desugaring (sources in
        // examples/real-modern/), so its DEX carries the constructs
        // the earlier real APKs avoided:
        //   * invoke-custom / LambdaMetafactory for the click lambda
        //   * invoke-custom / StringConcatFactory for `+` concat
        //   * a <clinit>-initialized static field, read via sget
        //   * multidex: the helper class lives in classes2.dex
        let bytes = std::fs::read("testdata/real-modern.apk")
            .expect("testdata/real-modern.apk (rebuild: examples/real-modern/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real modern apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realmodern");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realmodern/MainActivity;")
        );

        // Multidex: the helper class was merged in from classes2.dex,
        // and the invoke-custom tables were parsed.
        assert!(
            rt.apk
                .dex
                .class_def("Lcom/nekodroid/realmodern/lib/GreetingHelper;")
                .is_some(),
            "GreetingHelper merged from classes2.dex"
        );
        assert_eq!(rt.apk.dex.method_handles.len(), 3);
        assert_eq!(rt.apk.dex.call_sites.len(), 2);
        // Site 0 is the string concat: recipe with one \u{1} slot.
        let concat = rt
            .apk
            .dex
            .call_sites
            .iter()
            .find(|s| s.name == "makeConcatWithConstants")
            .expect("concat call site");
        assert_eq!(
            concat.args.first(),
            Some(&crate::android::dex::CallSiteArg::Str(
                "Tapped: \u{1}!".to_string()
            ))
        );
        // Site 1 is the lambda: its impl handle names the synthetic
        // lambda method in MainActivity.
        let lambda_site = rt
            .apk
            .dex
            .call_sites
            .iter()
            .find(|s| s.name == "onClick")
            .expect("lambda call site");
        let impl_idx = lambda_site
            .args
            .iter()
            .find_map(|a| match a {
                crate::android::dex::CallSiteArg::MethodHandle(h) => Some(*h),
                _ => None,
            })
            .expect("impl handle arg");
        let handle = &rt.apk.dex.method_handles[impl_idx as usize];
        assert_eq!(handle.kind, crate::android::dex::HandleKind::InvokeStatic);
        let impl_id = &rt.apk.dex.methods[handle.field_or_method_idx as usize];
        assert_eq!(impl_id.name, "lambda$onCreate$0");
        assert_eq!(impl_id.class, "Lcom/nekodroid/realmodern/MainActivity;");

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let title_id = res.id_of("id", "title").expect("R.id.title") as i32;
        let tap_id = res
            .id_of("id", "tap_button")
            .expect("R.id.tap_button") as i32;

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.realmodern"),
            "logs were: {logs}"
        );
        // The title text is GreetingHelper.PREFIX — a value that only
        // exists because <clinit> ran (StringBuilder-built in a
        // static block, in a class from classes2.dex) when onCreate's
        // sget-object first touched the class.
        assert_eq!(
            rt.view_text(title_id).as_deref(),
            Some("Greeting from clinit #42"),
            "logs were: {logs}"
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Greeting from clinit #42\nTap")
        );

        // Click the button: the listener is the lambda object. Its
        // implementation re-reads PREFIX and builds the new title
        // with StringConcatFactory invokedynamic.
        assert!(rt.click(tap_id), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(
            rt.view_text(title_id).as_deref(),
            Some("Tapped: Greeting from clinit #42!"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Tapped: Greeting from clinit #42!\nTap")
        );
        assert_eq!(rt.canvas_text(), "Tapped: Greeting from clinit #42!\nTap");
    }

    #[test]
    fn multidex_merge_keeps_both_dexes_runnable() {
        // Milestone 8: merging two independently-built DEXes (each
        // with its own string/type/method tables) must remap the
        // second one's code operands so both classes still run.
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let ops = DexFile::parse(&fixture::build_ops_dex().expect("ops dex")).expect("parse ops");
        let strings =
            DexFile::parse(&fixture::build_strings_dex().expect("strings dex")).expect("parse strings");
        let mut merged = ops;
        merged.merge(strings);
        assert!(merged.class_def("Lcom/nekodroid/Ops;").is_some());
        assert!(merged.class_def("Lcom/nekodroid/Strings;").is_some());

        // The base DEX still runs.
        let mut vm = Vm::new(merged.clone());
        vm.call_method("Lcom/nekodroid/Ops;", "main", &[Value::Obj(0)])
            .expect("call ops main");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "164".to_string(),
                "78".to_string(),
                "15".to_string(),
                "10".to_string()
            ]
        );

        // And so does the merged-in DEX, whose const-string and
        // method operands were rewritten to the unified tables.
        let mut vm = Vm::new(merged);
        vm.call_method("Lcom/nekodroid/Strings;", "main", &[Value::Obj(0)])
            .expect("call strings main");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "Hello, count=42".to_string(),
                "1".to_string(),
                "15".to_string(),
                "Hello".to_string(),
                "7".to_string()
            ]
        );
    }

    #[test]
    fn arith_dex_prints_five() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_arith_dex().expect("arith dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Arith;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(1_000).expect("run");
        assert!(vm.halted);
        let logs = vm.host.logs.join("\n");
        assert!(logs.contains('5'), "logs were: {logs}");
    }
}
