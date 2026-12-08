//! Decode one Dalvik instruction into a structured form.

use crate::android::opcodes;

#[derive(Debug, Clone)]
pub struct Insn {
    pub op: u8,
    pub size: usize, // in code units (u16)
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub d: u32,
    pub e: u32,
    pub f: u32,
    pub g: u32,
    /// Proto index of an `invoke-polymorphic` (45cc/4rcc) call site
    /// signature (fork milestone 13); 0 for every other format.
    pub h: u32,
    pub raw0: u16,
    /// 64-bit literal for the `const-wide` family (0 otherwise).
    pub wide: i64,
}

pub fn decode(insns: &[u16], pc: usize) -> Option<Insn> {
    let raw0 = *insns.get(pc)?;
    let op = (raw0 & 0xff) as u8;
    let mut insn = Insn {
        op,
        size: 1,
        a: 0,
        b: 0,
        c: 0,
        d: 0,
        e: 0,
        f: 0,
        g: 0,
        h: 0,
        raw0,
        wide: 0,
    };

    match op {
        opcodes::NOP | opcodes::RETURN_VOID => {}
        opcodes::MOVE | opcodes::MOVE_OBJECT => {
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
        }
        opcodes::MOVE_FROM16 | opcodes::MOVE_OBJECT_FROM16 | opcodes::MOVE_WIDE_FROM16 => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::MOVE_16 | opcodes::MOVE_WIDE_16 | opcodes::MOVE_OBJECT_16 => {
            insn.a = *insns.get(pc + 1)? as u32;
            insn.b = *insns.get(pc + 2)? as u32;
            insn.size = 3;
        }
        opcodes::MOVE_RESULT
        | opcodes::MOVE_RESULT_WIDE
        | opcodes::MOVE_RESULT_OBJECT
        | opcodes::MOVE_EXCEPTION
        | opcodes::RETURN
        | opcodes::RETURN_WIDE
        | opcodes::RETURN_OBJECT
        | opcodes::MONITOR_ENTER
        | opcodes::MONITOR_EXIT
        | opcodes::THROW => {
            // 11x family: AA|op
            insn.a = ((raw0 >> 8) & 0xff) as u32;
        }
        opcodes::MOVE_WIDE => {
            // 12x: B|A|op — pair move, same nibble layout as move.
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
        }
        opcodes::CONST_WIDE_16 => {
            // 21s: AA|op BBBB — signed 16-bit literal, sign-extended.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.wide = (*insns.get(pc + 1)? as i16) as i64;
            insn.size = 2;
        }
        opcodes::CONST_WIDE_HIGH16 => {
            // 21h: AA|op BBBB — the signed 16-bit literal forms the
            // TOP 16 bits of the 64-bit value (low 48 bits are zero).
            // d8 emits this for long/double constants of that shape
            // (e.g. Long.MIN_VALUE, 1.0). Added in milestone 14; the
            // opcode previously fell through to the unknown arm.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.wide = ((*insns.get(pc + 1)? as i16) as i64) << 48;
            insn.size = 2;
        }
        opcodes::CONST_WIDE_32 => {
            // 31i: AA|op BBBBlo BBBBhi — signed 32-bit literal.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let lo = *insns.get(pc + 1)? as u32;
            let hi = *insns.get(pc + 2)? as u32;
            insn.wide = ((lo | (hi << 16)) as i32) as i64;
            insn.size = 3;
        }
        opcodes::CONST_WIDE => {
            // 51l: AA|op + 4 code units, little-endian 64-bit literal.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let mut bits: u64 = 0;
            for i in 0..4 {
                bits |= (*insns.get(pc + 1 + i)? as u64) << (16 * i);
            }
            insn.wide = bits as i64;
            insn.size = 5;
        }
        opcodes::CONST_4 => {
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            let n = ((raw0 >> 12) & 0xf) as i32;
            insn.b = ((n << 28) >> 28) as u32; // sign extend 4-bit
        }
        opcodes::CONST_16 | opcodes::CONST_HIGH16 => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::CONST => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let lo = *insns.get(pc + 1)? as u32;
            let hi = *insns.get(pc + 2)? as u32;
            insn.b = lo | (hi << 16);
            insn.size = 3;
        }
        opcodes::CONST_STRING => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::CONST_STRING_JUMBO => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let lo = *insns.get(pc + 1)? as u32;
            let hi = *insns.get(pc + 2)? as u32;
            insn.b = lo | (hi << 16);
            insn.size = 3;
        }
        opcodes::NEW_INSTANCE
        | opcodes::SGET
        | opcodes::SGET_WIDE
        | opcodes::SGET_BOOLEAN
        | opcodes::SGET_OBJECT
        | opcodes::SGET_BYTE
        | opcodes::SGET_CHAR
        | opcodes::SGET_SHORT
        | opcodes::SPUT
        | opcodes::SPUT_WIDE
        | opcodes::SPUT_BOOLEAN
        | opcodes::SPUT_OBJECT
        | opcodes::SPUT_BYTE
        | opcodes::SPUT_CHAR
        | opcodes::SPUT_SHORT => {
            // 21c: AA|op BBBB — vAA, field@BBBB
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::GOTO => {
            let off = ((raw0 >> 8) as i8) as i32;
            insn.b = off as u32;
        }
        opcodes::GOTO_16 => {
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::GOTO_32 => {
            // 30t: op +AAAAAAAAlow +AAAAAAAAhigh — signed 32-bit offset in b
            let lo = *insns.get(pc + 1)? as u32;
            let hi = *insns.get(pc + 2)? as u32;
            insn.b = lo | (hi << 16);
            insn.size = 3;
        }
        opcodes::IF_EQZ
        | opcodes::IF_NEZ
        | opcodes::IF_LTZ
        | opcodes::IF_GEZ
        | opcodes::IF_GTZ
        | opcodes::IF_LEZ => {
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u16 as i16 as i32 as u32;
            insn.size = 2;
        }
        opcodes::IF_EQ | opcodes::IF_NE | opcodes::IF_LT | opcodes::IF_GE | opcodes::IF_GT | opcodes::IF_LE => {
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
            insn.c = *insns.get(pc + 1)? as u16 as i16 as i32 as u32;
            insn.size = 2;
        }
        opcodes::CHECK_CAST => {
            // 21c: AA|op BBBB
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::NEW_ARRAY | opcodes::INSTANCE_OF => {
            // 22c: B|A|op CCCC — NEW_ARRAY: vA = dest, vB = size, CCCC = type.
            // INSTANCE_OF shares the layout: vA = dest, vB = object, CCCC = type.
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
            insn.c = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        opcodes::AGET
        | opcodes::AGET_WIDE
        | opcodes::AGET_OBJECT
        | opcodes::AGET_BOOLEAN
        | opcodes::AGET_BYTE
        | opcodes::AGET_CHAR
        | opcodes::AGET_SHORT
        | opcodes::APUT
        | opcodes::APUT_WIDE
        | opcodes::APUT_OBJECT
        | opcodes::APUT_BOOLEAN
        | opcodes::APUT_BYTE
        | opcodes::APUT_CHAR
        | opcodes::APUT_SHORT => {
            // 23x: AA|op BBCC — two code units; the second packs the
            // array register (low byte) and the index register (high
            // byte). vAA is the value (aget dest / aput source).
            // (This decoder previously read three units with BB and
            // CC in separate units — a form no real DEX uses; the
            // hand-built fixtures matched it, so only real d8 output
            // exposed the bug, in milestone 11.)
            let packed = *insns.get(pc + 1)?;
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = (packed & 0xff) as u32;
            insn.c = ((packed >> 8) & 0xff) as u32;
            insn.size = 2;
        }
        opcodes::FILLED_NEW_ARRAY => {
            // 35c: A|G|op BBBB F|E|D|C — same layout as invoke, but
            // BBBB is a type index instead of a method index.
            let a = ((raw0 >> 12) & 0xf) as u32; // element count
            let g = ((raw0 >> 8) & 0xf) as u32;
            let type_idx = *insns.get(pc + 1)? as u32;
            let rest = *insns.get(pc + 2)?;
            insn.a = a;
            insn.b = type_idx;
            insn.c = (rest & 0xf) as u32;
            insn.d = ((rest >> 4) & 0xf) as u32;
            insn.e = ((rest >> 8) & 0xf) as u32;
            insn.f = ((rest >> 12) & 0xf) as u32;
            insn.g = g;
            insn.size = 3;
        }
        opcodes::FILLED_NEW_ARRAY_RANGE => {
            // 3rc: AA|op BBBB CCCC — AA count, BBBB type, CCCC first reg
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.c = *insns.get(pc + 2)? as u32;
            insn.size = 3;
        }
        opcodes::FILL_ARRAY_DATA | opcodes::PACKED_SWITCH | opcodes::SPARSE_SWITCH => {
            // 31t: AA|op +32-bit signed offset to the payload, kept in b
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let lo = *insns.get(pc + 1)? as u32;
            let hi = *insns.get(pc + 2)? as u32;
            insn.b = lo | (hi << 16);
            insn.size = 3;
        }
        opcodes::ARRAY_LENGTH => {
            // 12x: B|A|op
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
        }
        opcodes::IGET
        | opcodes::IGET_WIDE
        | opcodes::IGET_BOOLEAN
        | opcodes::IGET_OBJECT
        | opcodes::IGET_BYTE
        | opcodes::IGET_CHAR
        | opcodes::IGET_SHORT
        | opcodes::IPUT
        | opcodes::IPUT_WIDE
        | opcodes::IPUT_BOOLEAN
        | opcodes::IPUT_OBJECT
        | opcodes::IPUT_BYTE
        | opcodes::IPUT_CHAR
        | opcodes::IPUT_SHORT => {
            // 22c: B|A|op CCCC — vA value, vB object, field@CCCC
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
            insn.c = *insns.get(pc + 1)? as u32;
            insn.size = 2;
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
        | opcodes::USHR_INT
        | opcodes::ADD_LONG
        | opcodes::SUB_LONG
        | opcodes::MUL_LONG
        | opcodes::DIV_LONG
        | opcodes::REM_LONG
        | opcodes::AND_LONG
        | opcodes::OR_LONG
        | opcodes::XOR_LONG
        | opcodes::SHL_LONG
        | opcodes::SHR_LONG
        | opcodes::USHR_LONG
        | opcodes::CMP_LONG
        | opcodes::CMPL_FLOAT
        | opcodes::CMPG_FLOAT
        | opcodes::CMPL_DOUBLE
        | opcodes::CMPG_DOUBLE
        | opcodes::ADD_FLOAT
        | opcodes::SUB_FLOAT
        | opcodes::MUL_FLOAT
        | opcodes::DIV_FLOAT
        | opcodes::REM_FLOAT
        | opcodes::ADD_DOUBLE
        | opcodes::SUB_DOUBLE
        | opcodes::MUL_DOUBLE
        | opcodes::DIV_DOUBLE
        | opcodes::REM_DOUBLE => {
            // 23x: AA|op BB|CC — two code units; the second packs the
            // first source register (low byte) and the second source
            // register (high byte). vAA is the destination.
            // (This decoder previously read three units with BB and
            // CC in separate units — a form no real DEX uses; the
            // hand-built fixtures matched it, so only real d8 output
            // exposed the bug, in milestone 14. Same class of bug as
            // the aget/aput fix in milestone 11.)
            let packed = *insns.get(pc + 1)?;
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = (packed & 0xff) as u32;
            insn.c = ((packed >> 8) & 0xff) as u32;
            insn.size = 2;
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
        | opcodes::USHR_INT_2ADDR
        | opcodes::ADD_LONG_2ADDR
        | opcodes::SUB_LONG_2ADDR
        | opcodes::MUL_LONG_2ADDR
        | opcodes::DIV_LONG_2ADDR
        | opcodes::REM_LONG_2ADDR
        | opcodes::AND_LONG_2ADDR
        | opcodes::OR_LONG_2ADDR
        | opcodes::XOR_LONG_2ADDR
        | opcodes::SHL_LONG_2ADDR
        | opcodes::SHR_LONG_2ADDR
        | opcodes::USHR_LONG_2ADDR
        | opcodes::ADD_FLOAT_2ADDR
        | opcodes::SUB_FLOAT_2ADDR
        | opcodes::MUL_FLOAT_2ADDR
        | opcodes::DIV_FLOAT_2ADDR
        | opcodes::REM_FLOAT_2ADDR
        | opcodes::ADD_DOUBLE_2ADDR
        | opcodes::SUB_DOUBLE_2ADDR
        | opcodes::MUL_DOUBLE_2ADDR
        | opcodes::DIV_DOUBLE_2ADDR
        | opcodes::REM_DOUBLE_2ADDR
        | opcodes::NEG_INT
        | opcodes::NOT_INT
        | opcodes::NEG_LONG
        | opcodes::NOT_LONG
        | opcodes::NEG_FLOAT
        | opcodes::NEG_DOUBLE
        | opcodes::INT_TO_LONG
        | opcodes::INT_TO_FLOAT
        | opcodes::INT_TO_DOUBLE
        | opcodes::LONG_TO_INT
        | opcodes::LONG_TO_FLOAT
        | opcodes::LONG_TO_DOUBLE
        | opcodes::FLOAT_TO_INT
        | opcodes::FLOAT_TO_LONG
        | opcodes::FLOAT_TO_DOUBLE
        | opcodes::DOUBLE_TO_INT
        | opcodes::DOUBLE_TO_LONG
        | opcodes::DOUBLE_TO_FLOAT
        | opcodes::INT_TO_BYTE
        | opcodes::INT_TO_CHAR
        | opcodes::INT_TO_SHORT => {
            // 12x: B|A|op
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
        }
        opcodes::ADD_INT_LIT16
        | opcodes::RSUB_INT
        | opcodes::MUL_INT_LIT16
        | opcodes::DIV_INT_LIT16
        | opcodes::REM_INT_LIT16
        | opcodes::AND_INT_LIT16
        | opcodes::OR_INT_LIT16
        | opcodes::XOR_INT_LIT16 => {
            // 22s: B|A|op CCCC — two code units; vA (dest) and vB
            // (source) are the nibbles of the first unit, #CCCC is
            // the signed 16-bit literal in the second unit.
            // (This decoder previously read A as a full byte, the
            // source register from the second unit and the literal
            // from a third — a form no real DEX uses; the one
            // hand-built fixture matched it. Fixed in milestone 14,
            // same audit as the 23x binop fix.)
            insn.a = ((raw0 >> 8) & 0xf) as u32;
            insn.b = ((raw0 >> 12) & 0xf) as u32;
            insn.c = *insns.get(pc + 1)? as u16 as i16 as i32 as u32;
            insn.size = 2;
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
            // 22b: AA|op BB|CC — vAA dest, vBB source, #CC literal
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            let w = *insns.get(pc + 1)?;
            insn.b = (w & 0xff) as u32;
            insn.c = ((w >> 8) as u8 as i8 as i32) as u32;
            insn.size = 2;
        }
        opcodes::INVOKE_VIRTUAL
        | opcodes::INVOKE_SUPER
        | opcodes::INVOKE_DIRECT
        | opcodes::INVOKE_STATIC
        | opcodes::INVOKE_INTERFACE => {
            // 35c
            let a = ((raw0 >> 12) & 0xf) as u32; // arg count
            let g = ((raw0 >> 8) & 0xf) as u32;
            let method_idx = *insns.get(pc + 1)? as u32;
            let rest = *insns.get(pc + 2)?;
            insn.a = a;
            insn.b = method_idx;
            insn.c = (rest & 0xf) as u32;
            insn.d = ((rest >> 4) & 0xf) as u32;
            insn.e = ((rest >> 8) & 0xf) as u32;
            insn.f = ((rest >> 12) & 0xf) as u32;
            insn.g = g;
            insn.size = 3;
        }
        opcodes::INVOKE_VIRTUAL_RANGE
        | opcodes::INVOKE_SUPER_RANGE
        | opcodes::INVOKE_DIRECT_RANGE
        | opcodes::INVOKE_STATIC_RANGE
        | opcodes::INVOKE_INTERFACE_RANGE => {
            // 3rc: AA|op BBBB CCCC — AA word count, BBBB method,
            // CCCC first register of the consecutive range.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.c = *insns.get(pc + 2)? as u32;
            insn.size = 3;
        }
        opcodes::INVOKE_CUSTOM => {
            // 45cc: identical register layout to 35c, but BBBB is a
            // call-site index instead of a method index (verified
            // against d8 output: `fc10 0000 0100` is
            // invoke-custom {v1}, call_site@0000).
            let a = ((raw0 >> 12) & 0xf) as u32; // arg count
            let g = ((raw0 >> 8) & 0xf) as u32;
            let site_idx = *insns.get(pc + 1)? as u32;
            let rest = *insns.get(pc + 2)?;
            insn.a = a;
            insn.b = site_idx;
            insn.c = (rest & 0xf) as u32;
            insn.d = ((rest >> 4) & 0xf) as u32;
            insn.e = ((rest >> 8) & 0xf) as u32;
            insn.f = ((rest >> 12) & 0xf) as u32;
            insn.g = g;
            insn.size = 3;
        }
        opcodes::INVOKE_CUSTOM_RANGE => {
            // 4rcc: AA|op BBBB CCCC — AA word count, BBBB call site,
            // CCCC first register of the consecutive range.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.c = *insns.get(pc + 2)? as u32;
            insn.size = 3;
        }
        opcodes::INVOKE_POLYMORPHIC => {
            // 45cc: AAAA|op BBBB CCCC HHHH — like 35c (A = argument
            // word count, G + the CCCC nibbles are the registers,
            // BBBB is the method index) plus a fourth unit HHHH
            // carrying the call-site proto index (fork milestone 13).
            let a = ((raw0 >> 12) & 0xf) as u32;
            let g = ((raw0 >> 8) & 0xf) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            let rest = *insns.get(pc + 2)?;
            insn.h = *insns.get(pc + 3)? as u32;
            insn.a = a;
            insn.c = (rest & 0xf) as u32;
            insn.d = ((rest >> 4) & 0xf) as u32;
            insn.e = ((rest >> 8) & 0xf) as u32;
            insn.f = ((rest >> 12) & 0xf) as u32;
            insn.g = g;
            insn.size = 4;
        }
        opcodes::INVOKE_POLYMORPHIC_RANGE => {
            // 4rcc: AA|op BBBB CCCC HHHH — AA argument words, BBBB
            // method index, CCCC first register, HHHH proto index.
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.c = *insns.get(pc + 2)? as u32;
            insn.h = *insns.get(pc + 3)? as u32;
            insn.size = 4;
        }
        opcodes::CONST_METHOD_HANDLE | opcodes::CONST_METHOD_TYPE | opcodes::CONST_CLASS => {
            // 21c: AA|op BBBB — vAA, index@BBBB (decoded for the
            // multidex index remap; execution is not implemented).
            insn.a = ((raw0 >> 8) & 0xff) as u32;
            insn.b = *insns.get(pc + 1)? as u32;
            insn.size = 2;
        }
        _ => {
            // Unknown: consume 1 unit; interp will halt.
        }
    }
    Some(insn)
}
