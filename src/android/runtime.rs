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
        let vm = Vm::new(apk.dex.clone());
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
