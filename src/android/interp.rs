//! Register-based Dalvik interpreter (MVP opcodes).

use crate::android::decode::{self, Insn};
use crate::android::dex::{CodeItem, DexFile, EncodedMethod};
use crate::android::error::{AndroidError, Result};
use crate::android::hle::{HleHost, Value};
use crate::android::opcodes;

#[derive(Debug)]
struct Frame {
    regs: Vec<Value>,
    code: CodeItem,
    pc: usize,
    #[allow(dead_code)]
    method_idx: u32,
}

#[derive(Debug)]
pub struct Vm {
    pub dex: DexFile,
    pub host: HleHost,
    stack: Vec<Frame>,
    result: Value,
    pub halted: bool,
    pub halt_reason: Option<String>,
    pub steps: u64,
}

impl Vm {
    pub fn new(dex: DexFile) -> Self {
        Self {
            dex,
            host: HleHost::default(),
            stack: Vec::new(),
            result: Value::Int(0),
            halted: false,
            halt_reason: None,
            steps: 0,
        }
    }

    pub fn call_method(&mut self, class: &str, name: &str, args: &[Value]) -> Result<()> {
        let method = self
            .dex
            .find_method(class, name)
            .ok_or_else(|| AndroidError::Vm(format!("method not found: {class}->{name}")))?;
        let method_idx = method.method_idx;
        let code = method
            .code
            .clone()
            .ok_or_else(|| AndroidError::Vm(format!("no code for {class}->{name}")))?;
        self.push_frame(method_idx, code, args)?;
        self.halted = false;
        self.halt_reason = None;
        Ok(())
    }

    fn push_frame(&mut self, method_idx: u32, code: CodeItem, args: &[Value]) -> Result<()> {
        let mut regs = vec![Value::Int(0); code.registers_size as usize];
        // Ins are placed at the end of the register file.
        let start = code
            .registers_size
            .saturating_sub(code.ins_size) as usize;
        for (i, a) in args.iter().enumerate() {
            if start + i < regs.len() {
                regs[start + i] = *a;
            }
        }
        self.stack.push(Frame {
            regs,
            code,
            pc: 0,
            method_idx,
        });
        Ok(())
    }

    pub fn step(&mut self) -> Result<bool> {
        if self.halted {
            return Ok(false);
        }
        let Some(frame_idx) = self.stack.len().checked_sub(1) else {
            self.halted = true;
            return Ok(false);
        };

        let pc = self.stack[frame_idx].pc;
        let insns = self.stack[frame_idx].code.insns.clone();
        let insn = decode::decode(&insns, pc).ok_or_else(|| {
            AndroidError::Vm(format!("decode failed at pc={pc}"))
        })?;

        self.steps += 1;
        self.execute(frame_idx, insn)?;
        Ok(!self.halted && !self.stack.is_empty())
    }

    pub fn run_batch(&mut self, max_steps: u32) -> Result<u32> {
        let mut n = 0u32;
        while n < max_steps {
            if !self.step()? {
                break;
            }
            n += 1;
        }
        Ok(n)
    }

    fn execute(&mut self, frame_idx: usize, insn: Insn) -> Result<()> {
        let op = insn.op;
        match op {
            opcodes::NOP => {
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MOVE
            | opcodes::MOVE_FROM16
            | opcodes::MOVE_16
            | opcodes::MOVE_OBJECT
            | opcodes::MOVE_OBJECT_FROM16 => {
                let src = self.reg(frame_idx, insn.b)?;
                self.set_reg(frame_idx, insn.a, src)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MOVE_RESULT | opcodes::MOVE_RESULT_OBJECT => {
                let v = self.result;
                self.set_reg(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::RETURN_VOID => {
                self.stack.pop();
                if self.stack.is_empty() {
                    self.halted = true;
                }
            }
            opcodes::RETURN | opcodes::RETURN_OBJECT => {
                self.result = self.reg(frame_idx, insn.a)?;
                self.stack.pop();
                if self.stack.is_empty() {
                    self.halted = true;
                }
            }
            opcodes::CONST_4 | opcodes::CONST_16 => {
                let v = insn.b as i16 as i32;
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CONST | opcodes::CONST_HIGH16 => {
                let v = if op == opcodes::CONST_HIGH16 {
                    (insn.b as i32) << 16
                } else {
                    insn.b as i32
                };
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CONST_STRING | opcodes::CONST_STRING_JUMBO => {
                let s = self
                    .dex
                    .string(insn.b)
                    .ok_or_else(|| AndroidError::Vm("bad string idx".into()))?
                    .to_string();
                let obj = self.host.alloc_string(s);
                self.set_reg(frame_idx, insn.a, obj)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::NEW_INSTANCE => {
                let ty = self
                    .dex
                    .types
                    .get(insn.b as usize)
                    .cloned()
                    .unwrap_or_else(|| "Ljava/lang/Object;".into());
                let obj = self.host.alloc_instance(ty);
                self.set_reg(frame_idx, insn.a, obj)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::GOTO | opcodes::GOTO_16 | opcodes::GOTO_32 => {
                let off = if op == opcodes::GOTO_32 {
                    insn.b as i32
                } else {
                    insn.b as i16 as i32
                };
                let new_pc = (pc_i32(self.stack[frame_idx].pc) + off) as usize;
                self.stack[frame_idx].pc = new_pc;
            }
            opcodes::IF_EQZ
            | opcodes::IF_NEZ
            | opcodes::IF_LTZ
            | opcodes::IF_GEZ
            | opcodes::IF_GTZ
            | opcodes::IF_LEZ => {
                let v = self.reg(frame_idx, insn.a)?.as_int();
                let take = match op {
                    opcodes::IF_EQZ => v == 0,
                    opcodes::IF_NEZ => v != 0,
                    opcodes::IF_LTZ => v < 0,
                    opcodes::IF_GEZ => v >= 0,
                    opcodes::IF_GTZ => v > 0,
                    opcodes::IF_LEZ => v <= 0,
                    _ => false,
                };
                if take {
                    let off = insn.b as i16 as i32;
                    self.stack[frame_idx].pc =
                        (pc_i32(self.stack[frame_idx].pc) + off) as usize;
                } else {
                    self.stack[frame_idx].pc += insn.size;
                }
            }
            opcodes::IF_EQ | opcodes::IF_NE | opcodes::IF_LT | opcodes::IF_GE | opcodes::IF_GT | opcodes::IF_LE => {
                let a = self.reg(frame_idx, insn.a)?.as_int();
                let b = self.reg(frame_idx, insn.b)?.as_int();
                let take = match op {
                    opcodes::IF_EQ => a == b,
                    opcodes::IF_NE => a != b,
                    opcodes::IF_LT => a < b,
                    opcodes::IF_GE => a >= b,
                    opcodes::IF_GT => a > b,
                    opcodes::IF_LE => a <= b,
                    _ => false,
                };
                if take {
                    let off = insn.c as i16 as i32;
                    self.stack[frame_idx].pc =
                        (pc_i32(self.stack[frame_idx].pc) + off) as usize;
                } else {
                    self.stack[frame_idx].pc += insn.size;
                }
            }
            opcodes::CHECK_CAST => {
                // Soft check: keep object as-is
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::NEW_ARRAY => {
                let len = self.reg(frame_idx, insn.b)?.as_int();
                let arr = self.host.alloc_array(len);
                self.set_reg(frame_idx, insn.a, arr)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ARRAY_LENGTH => {
                let arr = self.reg(frame_idx, insn.b)?;
                let len = self.host.array_len(arr).unwrap_or(0);
                self.set_reg(frame_idx, insn.a, Value::Int(len))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::AGET => {
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let v = self.host.array_get(arr, idx).unwrap_or(Value::Int(0));
                self.set_reg(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::APUT => {
                let val = self.reg(frame_idx, insn.a)?;
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let _ = self.host.array_set(arr, idx, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_INT
            | opcodes::SUB_INT
            | opcodes::MUL_INT
            | opcodes::DIV_INT
            | opcodes::REM_INT
            | opcodes::AND_INT
            | opcodes::OR_INT
            | opcodes::XOR_INT
            | opcodes::SHL_INT
            | opcodes::SHR_INT
            | opcodes::USHR_INT => {
                let lhs = self.reg(frame_idx, insn.b)?.as_int();
                let rhs = self.reg(frame_idx, insn.c)?.as_int();
                let v = self.int_binop(op, lhs, rhs)?;
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_INT_2ADDR
            | opcodes::SUB_INT_2ADDR
            | opcodes::MUL_INT_2ADDR
            | opcodes::DIV_INT_2ADDR
            | opcodes::REM_INT_2ADDR
            | opcodes::AND_INT_2ADDR
            | opcodes::OR_INT_2ADDR
            | opcodes::XOR_INT_2ADDR
            | opcodes::SHL_INT_2ADDR
            | opcodes::SHR_INT_2ADDR
            | opcodes::USHR_INT_2ADDR => {
                let lhs = self.reg(frame_idx, insn.a)?.as_int();
                let rhs = self.reg(frame_idx, insn.b)?.as_int();
                let v = self.int_binop(op - 0x20, lhs, rhs)?;
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::NEG_INT | opcodes::NOT_INT | opcodes::INT_TO_BYTE | opcodes::INT_TO_CHAR
            | opcodes::INT_TO_SHORT => {
                let v = self.reg(frame_idx, insn.b)?.as_int();
                let out = match op {
                    opcodes::NEG_INT => v.wrapping_neg(),
                    opcodes::NOT_INT => !v,
                    opcodes::INT_TO_BYTE => v as i8 as i32,
                    opcodes::INT_TO_CHAR => v as u16 as i32,
                    opcodes::INT_TO_SHORT => v as i16 as i32,
                    _ => v,
                };
                self.set_reg(frame_idx, insn.a, Value::Int(out))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_INT_LIT16
            | opcodes::RSUB_INT
            | opcodes::MUL_INT_LIT16
            | opcodes::DIV_INT_LIT16
            | opcodes::REM_INT_LIT16
            | opcodes::AND_INT_LIT16
            | opcodes::OR_INT_LIT16
            | opcodes::XOR_INT_LIT16 => {
                // 22s: literal is the right operand, except rsub which swaps.
                let src = self.reg(frame_idx, insn.b)?.as_int();
                let lit = insn.c as i32;
                let (op23, lhs, rhs) = if op == opcodes::RSUB_INT {
                    (opcodes::SUB_INT, lit, src)
                } else {
                    (op - 0x40, src, lit)
                };
                let v = self.int_binop(op23, lhs, rhs)?;
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_INT_LIT8
            | opcodes::RSUB_INT_LIT8
            | opcodes::MUL_INT_LIT8
            | opcodes::DIV_INT_LIT8
            | opcodes::REM_INT_LIT8
            | opcodes::AND_INT_LIT8
            | opcodes::OR_INT_LIT8
            | opcodes::XOR_INT_LIT8
            | opcodes::SHL_INT_LIT8
            | opcodes::SHR_INT_LIT8
            | opcodes::USHR_INT_LIT8 => {
                // 22b: literal is the right operand, except rsub which swaps.
                let src = self.reg(frame_idx, insn.b)?.as_int();
                let lit = insn.c as i32;
                let (op23, lhs, rhs) = if op == opcodes::RSUB_INT_LIT8 {
                    (opcodes::SUB_INT, lit, src)
                } else {
                    (op - 0x48, src, lit)
                };
                let v = self.int_binop(op23, lhs, rhs)?;
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::IGET
            | opcodes::IGET_BOOLEAN
            | opcodes::IGET_OBJECT
            | opcodes::IGET_BYTE
            | opcodes::IGET_CHAR
            | opcodes::IGET_SHORT => {
                let obj = self.reg(frame_idx, insn.b)?;
                let v = self.host.get_field(obj, insn.c);
                self.set_reg(frame_idx, insn.a, narrow_field_value(op, v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::IPUT
            | opcodes::IPUT_BOOLEAN
            | opcodes::IPUT_OBJECT
            | opcodes::IPUT_BYTE
            | opcodes::IPUT_CHAR
            | opcodes::IPUT_SHORT => {
                let val = self.reg(frame_idx, insn.a)?;
                let obj = self.reg(frame_idx, insn.b)?;
                self.host.set_field(obj, insn.c, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SGET
            | opcodes::SGET_BOOLEAN
            | opcodes::SGET_OBJECT
            | opcodes::SGET_BYTE
            | opcodes::SGET_CHAR
            | opcodes::SGET_SHORT => {
                let v = if op == opcodes::SGET_OBJECT && self.is_system_out(insn.b) {
                    // System.out has no <clinit> here; hand out a PrintStream.
                    self.host.alloc_instance("Ljava/io/PrintStream;".into())
                } else {
                    narrow_field_value(op, self.host.get_static(insn.b))
                };
                self.set_reg(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SPUT
            | opcodes::SPUT_BOOLEAN
            | opcodes::SPUT_OBJECT
            | opcodes::SPUT_BYTE
            | opcodes::SPUT_CHAR
            | opcodes::SPUT_SHORT => {
                let val = self.reg(frame_idx, insn.a)?;
                self.host.set_static(insn.b, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::INVOKE_VIRTUAL
            | opcodes::INVOKE_SUPER
            | opcodes::INVOKE_DIRECT
            | opcodes::INVOKE_STATIC
            | opcodes::INVOKE_INTERFACE => {
                self.do_invoke(frame_idx, &insn)?;
            }
            _ => {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "unimplemented opcode 0x{op:02x} at pc={}",
                    self.stack[frame_idx].pc
                ));
                return Err(AndroidError::UnimplementedOpcode {
                    op,
                    pc: self.stack[frame_idx].pc as u32,
                });
            }
        }
        Ok(())
    }

    /// Integer binary operation shared by the 23x / 12x / 22s / 22b forms.
    /// `op` is always the 23x opcode (0x90–0x9a). Division or remainder by
    /// zero halts the VM, mirroring an uncaught ArithmeticException.
    fn int_binop(&mut self, op: u8, lhs: i32, rhs: i32) -> Result<i32> {
        let v = match op {
            opcodes::ADD_INT => lhs.wrapping_add(rhs),
            opcodes::SUB_INT => lhs.wrapping_sub(rhs),
            opcodes::MUL_INT => lhs.wrapping_mul(rhs),
            opcodes::DIV_INT => {
                if rhs == 0 {
                    return Err(self.arith_fault());
                }
                lhs.wrapping_div(rhs)
            }
            opcodes::REM_INT => {
                if rhs == 0 {
                    return Err(self.arith_fault());
                }
                lhs.wrapping_rem(rhs)
            }
            opcodes::AND_INT => lhs & rhs,
            opcodes::OR_INT => lhs | rhs,
            opcodes::XOR_INT => lhs ^ rhs,
            // Dalvik masks shift distances to 5 bits.
            opcodes::SHL_INT => lhs.wrapping_shl((rhs & 0x1f) as u32),
            opcodes::SHR_INT => lhs.wrapping_shr((rhs & 0x1f) as u32),
            opcodes::USHR_INT => ((lhs as u32).wrapping_shr((rhs & 0x1f) as u32)) as i32,
            _ => 0,
        };
        Ok(v)
    }

    fn arith_fault(&mut self) -> AndroidError {
        self.halted = true;
        self.halt_reason = Some("ArithmeticException: / by zero".into());
        AndroidError::Vm("ArithmeticException: / by zero".into())
    }

    /// True when field `idx` is `Ljava/lang/System;->out:Ljava/io/PrintStream;`.
    fn is_system_out(&self, field_idx: u32) -> bool {
        match self.dex.fields.get(field_idx as usize) {
            Some(f) => {
                f.class == "Ljava/lang/System;"
                    && f.name == "out"
                    && f.type_desc == "Ljava/io/PrintStream;"
            }
            None => false,
        }
    }

    fn do_invoke(&mut self, frame_idx: usize, insn: &Insn) -> Result<()> {
        let method = self
            .dex
            .method_id(insn.b)
            .ok_or_else(|| AndroidError::Vm("bad method idx".into()))?
            .clone();

        let arg_regs = collect_arg_regs(insn);
        let mut args = Vec::new();
        for r in arg_regs {
            args.push(self.reg(frame_idx, r)?);
        }

        if let Some(ret) = self.host.try_invoke(&method, &args) {
            self.result = ret;
            self.stack[frame_idx].pc += insn.size;
            return Ok(());
        }

        // Call into DEX method if present.
        if let Some(em) = find_encoded(&self.dex, insn.b) {
            if let Some(code) = em.code.clone() {
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(insn.b, code, &args)?;
                return Ok(());
            }
        }

        // Unknown native/framework: stub success.
        self.result = Value::Int(0);
        self.stack[frame_idx].pc += insn.size;
        Ok(())
    }

    fn reg(&self, frame_idx: usize, idx: u32) -> Result<Value> {
        self.stack
            .get(frame_idx)
            .and_then(|f| f.regs.get(idx as usize).copied())
            .ok_or_else(|| AndroidError::Vm(format!("bad reg v{idx}")))
    }

    fn set_reg(&mut self, frame_idx: usize, idx: u32, v: Value) -> Result<()> {
        let frame = self
            .stack
            .get_mut(frame_idx)
            .ok_or_else(|| AndroidError::Vm("no frame".into()))?;
        let slot = frame
            .regs
            .get_mut(idx as usize)
            .ok_or_else(|| AndroidError::Vm(format!("bad reg v{idx}")))?;
        *slot = v;
        Ok(())
    }
}

fn pc_i32(pc: usize) -> i32 {
    pc as i32
}

/// Apply the load-time narrowing of the sub-int field opcodes: boolean
/// reads mask to 0/1, byte/short sign-extend, char zero-extends. Object and
/// plain int loads pass through unchanged.
fn narrow_field_value(op: u8, v: Value) -> Value {
    let n = v.as_int();
    let out = match op {
        opcodes::IGET_BOOLEAN | opcodes::SGET_BOOLEAN => n & 1,
        opcodes::IGET_BYTE | opcodes::SGET_BYTE => n as i8 as i32,
        opcodes::IGET_CHAR | opcodes::SGET_CHAR => n as u16 as i32,
        opcodes::IGET_SHORT | opcodes::SGET_SHORT => n as i16 as i32,
        _ => return v,
    };
    Value::Int(out)
}

fn collect_arg_regs(insn: &Insn) -> Vec<u32> {
    let n = insn.a as usize;
    let regs = [insn.c, insn.d, insn.e, insn.f, insn.g];
    regs.into_iter().take(n).collect()
}

fn find_encoded(dex: &DexFile, method_idx: u32) -> Option<&EncodedMethod> {
    for c in &dex.classes {
        for m in c.direct_methods.iter().chain(c.virtual_methods.iter()) {
            if m.method_idx == method_idx {
                return Some(m);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android::dex::DexFile;

    fn empty_vm() -> Vm {
        Vm::new(DexFile {
            data: Vec::new(),
            strings: Vec::new(),
            types: Vec::new(),
            protos: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            classes: Vec::new(),
        })
    }

    #[test]
    fn binop_full_int_family() {
        let mut vm = empty_vm();
        assert_eq!(vm.int_binop(opcodes::DIV_INT, 100, 7).unwrap(), 14);
        assert_eq!(vm.int_binop(opcodes::REM_INT, 100, 7).unwrap(), 2);
        assert_eq!(vm.int_binop(opcodes::REM_INT, -100, 7).unwrap(), -2);
        assert_eq!(vm.int_binop(opcodes::AND_INT, 0b1100, 0b1010).unwrap(), 0b1000);
        assert_eq!(vm.int_binop(opcodes::OR_INT, 0b1100, 0b1010).unwrap(), 0b1110);
        assert_eq!(vm.int_binop(opcodes::XOR_INT, 0b1100, 0b1010).unwrap(), 0b0110);
        // JVM/Dalvik overflow edge: MIN / -1 wraps to MIN, MIN % -1 is 0.
        assert_eq!(
            vm.int_binop(opcodes::DIV_INT, i32::MIN, -1).unwrap(),
            i32::MIN
        );
        assert_eq!(vm.int_binop(opcodes::REM_INT, i32::MIN, -1).unwrap(), 0);
    }

    #[test]
    fn binop_shift_distance_is_masked() {
        let mut vm = empty_vm();
        assert_eq!(vm.int_binop(opcodes::SHL_INT, 1, 33).unwrap(), 2);
        assert_eq!(vm.int_binop(opcodes::SHR_INT, -16, 2).unwrap(), -4);
        assert_eq!(vm.int_binop(opcodes::USHR_INT, -16, 2).unwrap(), 0x3fff_fffc);
    }

    #[test]
    fn binop_div_by_zero_halts_vm() {
        let mut vm = empty_vm();
        assert!(vm.int_binop(opcodes::DIV_INT, 1, 0).is_err());
        assert!(vm.halted);
        assert!(vm.halt_reason.as_deref().unwrap().contains("zero"));
        let mut vm = empty_vm();
        assert!(vm.int_binop(opcodes::REM_INT, 1, 0).is_err());
        assert!(vm.halted);
    }

    #[test]
    fn narrow_field_value_variants() {
        assert_eq!(
            narrow_field_value(opcodes::IGET_BYTE, Value::Int(0x1ff)),
            Value::Int(-1)
        );
        assert_eq!(
            narrow_field_value(opcodes::IGET_CHAR, Value::Int(0x1_ffff)),
            Value::Int(0xffff)
        );
        assert_eq!(
            narrow_field_value(opcodes::SGET_SHORT, Value::Int(0x8000)),
            Value::Int(-32768)
        );
        assert_eq!(
            narrow_field_value(opcodes::SGET_BOOLEAN, Value::Int(7)),
            Value::Int(1)
        );
        assert_eq!(
            narrow_field_value(opcodes::IGET, Value::Int(0x1ff)),
            Value::Int(0x1ff)
        );
        assert_eq!(
            narrow_field_value(opcodes::IGET_OBJECT, Value::Obj(3)),
            Value::Obj(3)
        );
    }
}
