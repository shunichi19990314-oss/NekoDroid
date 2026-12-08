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
        // Ins are placed at the end of the register file. A wide argument
        // occupies two slots (its `ins_size` counts both), so walk a slot
        // cursor instead of one slot per argument — the old one-per-slot
        // layout misaligned every parameter after a `long`/`double`.
        let start = code
            .registers_size
            .saturating_sub(code.ins_size) as usize;
        let mut slot = start;
        for a in args {
            match a {
                Value::Wide(w) => {
                    if slot < regs.len() {
                        regs[slot] = Value::Wide(*w);
                    }
                    if slot + 1 < regs.len() {
                        regs[slot + 1] = Value::Int(0);
                    }
                    slot += 2;
                }
                v => {
                    if slot < regs.len() {
                        regs[slot] = *v;
                    }
                    slot += 1;
                }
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
            | opcodes::MOVE_OBJECT_FROM16
            | opcodes::MOVE_OBJECT_16 => {
                let src = self.reg(frame_idx, insn.b)?;
                self.set_reg(frame_idx, insn.a, src)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MOVE_WIDE | opcodes::MOVE_WIDE_FROM16 | opcodes::MOVE_WIDE_16 => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                self.set_reg_wide(frame_idx, insn.a, w)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MOVE_RESULT | opcodes::MOVE_RESULT_OBJECT => {
                let v = self.result;
                self.set_reg(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MOVE_RESULT_WIDE => {
                let w = self.result.as_wide();
                self.set_reg_wide(frame_idx, insn.a, w)?;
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
            opcodes::RETURN_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                self.result = Value::Wide(w);
                self.stack.pop();
                if self.stack.is_empty() {
                    self.halted = true;
                }
            }
            opcodes::CONST_WIDE_16 | opcodes::CONST_WIDE_32 | opcodes::CONST_WIDE => {
                self.set_reg_wide(frame_idx, insn.a, insn.wide)?;
                self.stack[frame_idx].pc += insn.size;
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
                // Reference-component arrays start null-filled so an
                // unset element reads as a null ref, not the integer 0.
                let fill = if self.is_ref_array(insn.c) {
                    Value::Obj(0)
                } else {
                    Value::Int(0)
                };
                let arr = self.host.alloc_array_with(len, fill);
                self.set_reg(frame_idx, insn.a, arr)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FILLED_NEW_ARRAY => {
                let regs = collect_arg_regs(&insn);
                let arr = self.build_filled_array(frame_idx, insn.b, &regs)?;
                self.result = arr;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FILLED_NEW_ARRAY_RANGE => {
                let first = insn.c;
                let regs: Vec<u32> = (0..insn.a).map(|i| first + i).collect();
                let arr = self.build_filled_array(frame_idx, insn.b, &regs)?;
                self.result = arr;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FILL_ARRAY_DATA => {
                self.exec_fill_array_data(frame_idx, &insn)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ARRAY_LENGTH => {
                let arr = self.reg(frame_idx, insn.b)?;
                let len = self.host.array_len(arr).unwrap_or(0);
                self.set_reg(frame_idx, insn.a, Value::Int(len))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::AGET
            | opcodes::AGET_OBJECT
            | opcodes::AGET_BOOLEAN
            | opcodes::AGET_BYTE
            | opcodes::AGET_CHAR
            | opcodes::AGET_SHORT => {
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let v = self.host.array_get(arr, idx).unwrap_or(Value::Int(0));
                self.set_reg(frame_idx, insn.a, narrow_array_value(op, v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::AGET_WIDE => {
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let w = self.host.array_get(arr, idx).map(|v| v.as_wide()).unwrap_or(0);
                self.set_reg_wide(frame_idx, insn.a, w)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::APUT
            | opcodes::APUT_OBJECT
            | opcodes::APUT_BOOLEAN
            | opcodes::APUT_BYTE
            | opcodes::APUT_CHAR
            | opcodes::APUT_SHORT => {
                let val = self.reg(frame_idx, insn.a)?;
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let _ = self.host.array_set(arr, idx, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::APUT_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                let _ = self.host.array_set(arr, idx, Value::Wide(w));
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
            opcodes::ADD_LONG
            | opcodes::SUB_LONG
            | opcodes::MUL_LONG
            | opcodes::DIV_LONG
            | opcodes::REM_LONG
            | opcodes::AND_LONG
            | opcodes::OR_LONG
            | opcodes::XOR_LONG => {
                let lhs = self.reg_wide(frame_idx, insn.b)?;
                let rhs = self.reg_wide(frame_idx, insn.c)?;
                let v = self.long_binop(op, lhs, rhs, 0)?;
                self.set_reg_wide(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SHL_LONG | opcodes::SHR_LONG | opcodes::USHR_LONG => {
                // The shift distance is a plain int register, not a pair.
                let lhs = self.reg_wide(frame_idx, insn.b)?;
                let dist = self.reg(frame_idx, insn.c)?.as_int();
                let v = self.long_binop(op, lhs, 0, dist)?;
                self.set_reg_wide(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_LONG_2ADDR
            | opcodes::SUB_LONG_2ADDR
            | opcodes::MUL_LONG_2ADDR
            | opcodes::DIV_LONG_2ADDR
            | opcodes::REM_LONG_2ADDR
            | opcodes::AND_LONG_2ADDR
            | opcodes::OR_LONG_2ADDR
            | opcodes::XOR_LONG_2ADDR => {
                let lhs = self.reg_wide(frame_idx, insn.a)?;
                let rhs = self.reg_wide(frame_idx, insn.b)?;
                let v = self.long_binop(op - 0x20, lhs, rhs, 0)?;
                self.set_reg_wide(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SHL_LONG_2ADDR | opcodes::SHR_LONG_2ADDR | opcodes::USHR_LONG_2ADDR => {
                let lhs = self.reg_wide(frame_idx, insn.a)?;
                let dist = self.reg(frame_idx, insn.b)?.as_int();
                let v = self.long_binop(op - 0x20, lhs, 0, dist)?;
                self.set_reg_wide(frame_idx, insn.a, v)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CMP_LONG => {
                let lhs = self.reg_wide(frame_idx, insn.b)?;
                let rhs = self.reg_wide(frame_idx, insn.c)?;
                let v = if lhs < rhs {
                    -1
                } else if lhs > rhs {
                    1
                } else {
                    0
                };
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
            opcodes::NEG_LONG | opcodes::NOT_LONG => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                let out = if op == opcodes::NEG_LONG {
                    w.wrapping_neg()
                } else {
                    !w
                };
                self.set_reg_wide(frame_idx, insn.a, out)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::NEG_FLOAT => {
                let bits = self.reg(frame_idx, insn.b)?.as_int() as u32;
                self.set_reg(frame_idx, insn.a, Value::Int((bits ^ 0x8000_0000) as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::NEG_DOUBLE => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                self.set_reg_wide(frame_idx, insn.a, w ^ (1i64 << 63))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::INT_TO_LONG => {
                let v = self.reg(frame_idx, insn.b)?.as_int();
                self.set_reg_wide(frame_idx, insn.a, v as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::LONG_TO_INT => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                self.set_reg(frame_idx, insn.a, Value::Int(w as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::INT_TO_FLOAT => {
                let v = self.reg(frame_idx, insn.b)?.as_int();
                let bits = (v as f32).to_bits();
                self.set_reg(frame_idx, insn.a, Value::Int(bits as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::INT_TO_DOUBLE => {
                let v = self.reg(frame_idx, insn.b)?.as_int();
                let bits = (v as f64).to_bits();
                self.set_reg_wide(frame_idx, insn.a, bits as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::LONG_TO_FLOAT => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                let bits = (w as f32).to_bits();
                self.set_reg(frame_idx, insn.a, Value::Int(bits as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::LONG_TO_DOUBLE => {
                let w = self.reg_wide(frame_idx, insn.b)?;
                let bits = (w as f64).to_bits();
                self.set_reg_wide(frame_idx, insn.a, bits as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FLOAT_TO_INT => {
                // Rust `as` saturates and maps NaN to 0, matching the JVM.
                let f = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                self.set_reg(frame_idx, insn.a, Value::Int(f as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FLOAT_TO_LONG => {
                let f = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                self.set_reg_wide(frame_idx, insn.a, f as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::FLOAT_TO_DOUBLE => {
                let f = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                let bits = (f as f64).to_bits();
                self.set_reg_wide(frame_idx, insn.a, bits as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::DOUBLE_TO_INT => {
                let d = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                self.set_reg(frame_idx, insn.a, Value::Int(d as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::DOUBLE_TO_LONG => {
                let d = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                self.set_reg_wide(frame_idx, insn.a, d as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::DOUBLE_TO_FLOAT => {
                let d = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                let bits = (d as f32).to_bits();
                self.set_reg(frame_idx, insn.a, Value::Int(bits as i32))?;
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
            opcodes::IGET_WIDE => {
                let obj = self.reg(frame_idx, insn.b)?;
                let w = self.host.get_field(obj, insn.c).as_wide();
                self.set_reg_wide(frame_idx, insn.a, w)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::IPUT_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                let obj = self.reg(frame_idx, insn.b)?;
                self.host.set_field(obj, insn.c, Value::Wide(w));
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SGET_WIDE => {
                let w = self.host.get_static(insn.b).as_wide();
                self.set_reg_wide(frame_idx, insn.a, w)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SPUT_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                self.host.set_static(insn.b, Value::Wide(w));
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

    /// Long binary operation shared by the 23x / 12x forms. `op` is
    /// always the 23x opcode (0x9b–0xa5). Shift forms take the distance
    /// from a single int register, masked to 6 bits. Division or
    /// remainder by zero halts the VM like an `ArithmeticException`.
    fn long_binop(&mut self, op: u8, lhs: i64, rhs: i64, shift_dist: i32) -> Result<i64> {
        let v = match op {
            opcodes::ADD_LONG => lhs.wrapping_add(rhs),
            opcodes::SUB_LONG => lhs.wrapping_sub(rhs),
            opcodes::MUL_LONG => lhs.wrapping_mul(rhs),
            opcodes::DIV_LONG => {
                if rhs == 0 {
                    return Err(self.arith_fault());
                }
                lhs.wrapping_div(rhs)
            }
            opcodes::REM_LONG => {
                if rhs == 0 {
                    return Err(self.arith_fault());
                }
                lhs.wrapping_rem(rhs)
            }
            opcodes::AND_LONG => lhs & rhs,
            opcodes::OR_LONG => lhs | rhs,
            opcodes::XOR_LONG => lhs ^ rhs,
            // Dalvik masks long shift distances to 6 bits.
            opcodes::SHL_LONG => lhs.wrapping_shl((shift_dist & 0x3f) as u32),
            opcodes::SHR_LONG => lhs.wrapping_shr((shift_dist & 0x3f) as u32),
            opcodes::USHR_LONG => ((lhs as u64).wrapping_shr((shift_dist & 0x3f) as u32)) as i64,
            _ => 0,
        };
        Ok(v)
    }

    fn arith_fault(&mut self) -> AndroidError {
        self.halted = true;
        self.halt_reason = Some("ArithmeticException: / by zero".into());
        AndroidError::Vm("ArithmeticException: / by zero".into())
    }

    /// True when the array type at `type_idx` has a reference component
    /// (`[L...;` or a nested array), so its elements are object refs.
    fn is_ref_array(&self, type_idx: u32) -> bool {
        match self.dex.types.get(type_idx as usize) {
            Some(d) => d.starts_with("[L") || d.starts_with("[["),
            None => false,
        }
    }

    /// True when the array type at `type_idx` has wide elements
    /// (`[J` or `[D`), so each element occupies a register pair.
    fn is_wide_array(&self, type_idx: u32) -> bool {
        match self.dex.types.get(type_idx as usize) {
            Some(d) => d == &"[J" || d == &"[D",
            None => false,
        }
    }

    /// Build the array for `filled-new-array` / `filled-new-array/range`
    /// from the listed source registers (both forms share this; the
    /// range form expands to consecutive registers before calling).
    fn build_filled_array(
        &mut self,
        frame_idx: usize,
        type_idx: u32,
        regs: &[u32],
    ) -> Result<Value> {
        let mut elems = Vec::new();
        if self.is_wide_array(type_idx) {
            let mut i = 0;
            while i < regs.len() {
                elems.push(Value::Wide(self.reg_wide(frame_idx, regs[i])?));
                i += 2;
            }
        } else {
            for r in regs {
                elems.push(self.reg(frame_idx, *r)?);
            }
        }
        Ok(self.host.alloc_array_elems(elems))
    }

    /// Execute `fill-array-data`: copy the payload at `pc + offset` into
    /// the target array. Payload layout (in code units): ident 0x0300,
    /// element width (u16), element count (u32), then little-endian
    /// element bytes. Raw bits are stored per element — sub-int widths
    /// are narrowed by the matching `aget-*` on load, wide elements
    /// become `Value::Wide`.
    fn exec_fill_array_data(&mut self, frame_idx: usize, insn: &Insn) -> Result<()> {
        let arr = self.reg(frame_idx, insn.a)?;
        let pc = self.stack[frame_idx].pc;
        let target = (pc as i32 + insn.b as i32) as usize;
        let insns = self.stack[frame_idx].code.insns.clone();
        let at = |i: usize| -> Result<u16> {
            insns
                .get(target + i)
                .copied()
                .ok_or_else(|| AndroidError::Vm("fill-array-data payload out of range".into()))
        };
        if at(0)? != 0x0300 {
            return Err(AndroidError::Vm(
                "fill-array-data: bad payload ident".into(),
            ));
        }
        let width = at(1)? as usize;
        if !matches!(width, 1 | 2 | 4 | 8) {
            return Err(AndroidError::Vm(format!(
                "fill-array-data: bad element width {width}"
            )));
        }
        let count = (at(2)? as u32) | ((at(3)? as u32) << 16);
        let byte_at = |i: usize| -> Result<u8> {
            let unit = at(4 + i / 2)?;
            Ok(if i % 2 == 0 {
                (unit & 0xff) as u8
            } else {
                (unit >> 8) as u8
            })
        };
        for e in 0..count as usize {
            let mut bits: u64 = 0;
            for k in 0..width {
                bits |= (byte_at(e * width + k)? as u64) << (8 * k);
            }
            let v = if width == 8 {
                Value::Wide(bits as i64)
            } else {
                Value::Int(bits as u32 as i32)
            };
            let _ = self.host.array_set(arr, e as i32, v);
        }
        Ok(())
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

        // Collect logical arguments: a wide value sits in a register
        // pair whose two registers are both listed in the 35c encoding,
        // so after a `Value::Wide` skip the pair's high register.
        let arg_regs = collect_arg_regs(insn);
        let mut args = Vec::new();
        let mut i = 0;
        while i < arg_regs.len() {
            let v = self.reg(frame_idx, arg_regs[i])?;
            let wide = matches!(v, Value::Wide(_));
            args.push(v);
            i += if wide { 2 } else { 1 };
        }

        // The HLE boundary speaks raw register words (milestone 2):
        // expand each wide argument back into its (lo, hi) pair so the
        // existing HLE overload formatting keeps working unchanged.
        let mut hle_args = Vec::with_capacity(args.len());
        for a in &args {
            match a {
                Value::Wide(w) => {
                    hle_args.push(Value::Int(*w as i32));
                    hle_args.push(Value::Int((*w >> 32) as i32));
                }
                v => hle_args.push(*v),
            }
        }

        if let Some(ret) = self.host.try_invoke(&method, &hle_args) {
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

    /// Read the wide value whose pair starts at register `idx`. The
    /// canonical form is a `Value::Wide` in the low register; as a
    /// fallback (values that arrived as raw register words) reassemble
    /// the (lo, hi) pair from two consecutive registers.
    fn reg_wide(&self, frame_idx: usize, idx: u32) -> Result<i64> {
        match self.reg(frame_idx, idx)? {
            Value::Wide(w) => Ok(w),
            v => {
                let lo = v.as_int();
                let hi = self.reg(frame_idx, idx + 1).map(|h| h.as_int()).unwrap_or(0);
                Ok(((hi as i64) << 32) | (lo as u32 as i64))
            }
        }
    }

    /// Write a wide value as a register pair: `Value::Wide` in the low
    /// register, placeholder `Int(0)` in the high register.
    fn set_reg_wide(&mut self, frame_idx: usize, idx: u32, w: i64) -> Result<()> {
        self.set_reg(frame_idx, idx, Value::Wide(w))?;
        if (idx as usize) + 1 < self.stack[frame_idx].regs.len() {
            self.set_reg(frame_idx, idx + 1, Value::Int(0))?;
        }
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

/// Load-time narrowing for the sub-int `aget-*` forms, mirroring
/// `narrow_field_value`: boolean masks to 0/1, byte/short sign-extend,
/// char zero-extends. Elements are stored as raw bits by
/// `fill-array-data` / `aput-*`, so the narrowing belongs here.
fn narrow_array_value(op: u8, v: Value) -> Value {
    let n = v.as_int();
    let out = match op {
        opcodes::AGET_BOOLEAN => n & 1,
        opcodes::AGET_BYTE => n as i8 as i32,
        opcodes::AGET_CHAR => n as u16 as i32,
        opcodes::AGET_SHORT => n as i16 as i32,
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
    fn long_binop_family() {
        let mut vm = empty_vm();
        assert_eq!(
            vm.long_binop(opcodes::ADD_LONG, 5_000_000_000, 7, 0).unwrap(),
            5_000_000_007
        );
        assert_eq!(
            vm.long_binop(opcodes::MUL_LONG, 5_000_000_007, 3, 0).unwrap(),
            15_000_000_021
        );
        assert_eq!(vm.long_binop(opcodes::DIV_LONG, -100, 7, 0).unwrap(), -14);
        assert_eq!(vm.long_binop(opcodes::REM_LONG, -100, 7, 0).unwrap(), -2);
        // JVM/Dalvik overflow edge: MIN / -1 wraps to MIN, MIN % -1 is 0.
        assert_eq!(
            vm.long_binop(opcodes::DIV_LONG, i64::MIN, -1, 0).unwrap(),
            i64::MIN
        );
        assert_eq!(vm.long_binop(opcodes::REM_LONG, i64::MIN, -1, 0).unwrap(), 0);
        assert_eq!(
            vm.long_binop(opcodes::AND_LONG, 0b1100, 0b1010, 0).unwrap(),
            0b1000
        );
        assert_eq!(
            vm.long_binop(opcodes::XOR_LONG, 0b1100, 0b1010, 0).unwrap(),
            0b0110
        );
    }

    #[test]
    fn long_binop_shift_distance_is_masked_to_6_bits() {
        let mut vm = empty_vm();
        // Distance comes from an int register; 65 & 0x3f == 1.
        assert_eq!(vm.long_binop(opcodes::SHL_LONG, 1, 0, 65).unwrap(), 2);
        assert_eq!(vm.long_binop(opcodes::SHR_LONG, -16, 0, 2).unwrap(), -4);
        assert_eq!(
            vm.long_binop(opcodes::USHR_LONG, -16, 0, 2).unwrap(),
            0x3fff_ffff_ffff_fffc
        );
    }

    #[test]
    fn long_binop_div_by_zero_halts_vm() {
        let mut vm = empty_vm();
        assert!(vm.long_binop(opcodes::DIV_LONG, 1, 0, 0).is_err());
        assert!(vm.halted);
        let mut vm = empty_vm();
        assert!(vm.long_binop(opcodes::REM_LONG, 1, 0, 0).is_err());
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
