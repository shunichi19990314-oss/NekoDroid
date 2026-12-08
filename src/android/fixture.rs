//! Build minimal hello DEX + APK fixtures (no external smali required).

use std::collections::BTreeMap;
use std::io::Write;

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

use crate::android::error::Result;

/// Build a minimal DEX with:
/// `Lcom/nekodroid/Hello;.main([Ljava/lang/String;)V` that const-strings and
/// invoke-statics `Lnekodroid/Hle;.println(Ljava/lang/String;)V`.
pub fn build_hello_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_hello = b.string("Hello from NekoDroid");
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_println = b.string("println");
    let s_v = b.string("V");
    let s_shorty_v = b.string("V");
    let s_shorty_l = b.string("VL");
    let s_shorty_va = b.string("V[L");

    let t_hello = b.type_of("Lcom/nekodroid/Hello;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_void = b.type_of("V");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_println = b.proto(s_shorty_l, t_void, &[t_string]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);

    let m_println = b.method(t_hle, p_println, s_println);
    let m_main = b.method(t_hello, p_main, s_main);
    let m_init = b.method(t_hello, p_void, s_init);

    // main code: const-string v0, hello; invoke-static {v0}, println; return-void
    // regs: 2 (v0 + unused), ins=1 (args array in v1)
    let mut insns = Vec::new();
    insns.push(0x001a); // const-string v0, ...
    insns.push(s_hello as u16);
    // invoke-static {v0}, meth@m_println  (A=1,G=0,C=0)
    insns.push(0x1071);
    insns.push(m_println as u16);
    insns.push(0x0000);
    insns.push(0x000e); // return-void

    let code_main = CodeBlob {
        registers_size: 2,
        ins_size: 1,
        outs_size: 1,
        insns,
    };

    // trivial <init>: return-void only, regs=1 ins=1
    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class(
        t_hello,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001, // public constructor
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009, // public static
                code: Some(code_main),
            },
        ],
    );

    Ok(b.finish())
}

/// Build a DEX that computes 2+3 via add-int/2addr and prints `5` via HLE.
pub fn build_arith_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_print_int = b.string("printInt");
    let s_shorty_v = b.string("V");
    let s_shorty_i = b.string("VI");
    let s_shorty_va = b.string("V[L");

    let t_arith = b.type_of("Lcom/nekodroid/Arith;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_print_int = b.proto(s_shorty_i, t_void, &[t_int]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);

    let m_print_int = b.method(t_hle, p_print_int, s_print_int);
    let m_main = b.method(t_arith, p_main, s_main);
    let m_init = b.method(t_arith, p_void, s_init);

    // const/4 v0,#2; const/4 v1,#3; add-int/2addr v0,v1; invoke-static {v0}, printInt; return-void
    let insns = vec![
        0x2012, // const/4 v0, #2
        0x3112, // const/4 v1, #3
        0x10b0, // add-int/2addr v0, v1
        0x1071, // invoke-static {v0}, printInt
        m_print_int as u16,
        0x0000,
        0x000e, // return-void
    ];

    let code_main = CodeBlob {
        registers_size: 2,
        ins_size: 1,
        outs_size: 1,
        insns,
    };
    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class(
        t_arith,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001,
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009,
                code: Some(code_main),
            },
        ],
    );

    Ok(b.finish())
}

/// Build a DEX exercising the milestone-1 opcode batch: int/lit arithmetic,
/// real instance/static fields, and a counted loop. `main` prints, in order:
/// `164` (lit8 add/div/shl chain), `78` (iput/iget round-trip + lit8),
/// `15` (sput/sget round-trip + lit16 mul), `10` (loop sum 1..=4).
pub fn build_ops_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_print_int = b.string("printInt");
    let s_counter = b.string("counter");
    let s_value = b.string("value");
    let s_shorty_v = b.string("V");
    let s_shorty_i = b.string("VI");
    let s_shorty_va = b.string("V[L");

    let t_ops = b.type_of("Lcom/nekodroid/Ops;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_print_int = b.proto(s_shorty_i, t_void, &[t_int]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);

    let f_counter = b.field(t_ops, t_int, s_counter);
    let f_value = b.field(t_ops, t_int, s_value);

    let m_print_int = b.method(t_hle, p_print_int, s_print_int);
    let m_main = b.method(t_ops, p_main, s_main);
    let m_init = b.method(t_ops, p_void, s_init);

    let insns = vec![
        0x0013, 100, // const/16 v0, #100
        0x00d8, 0x1700, // add-int/lit8 v0, v0, #23   -> 123
        0x00db, 0x0300, // div-int/lit8 v0, v0, #3    -> 41
        0x00e0, 0x0200, // shl-int/lit8 v0, v0, #2    -> 164
        0x1071, m_print_int as u16, 0x0000, // printInt(v0)
        0x0122, t_ops as u16, // new-instance v1, Ops
        0x1070, m_init as u16, 0x0001, // invoke-direct {v1}, <init>
        0x0213, 77, // const/16 v2, #77
        0x1259, f_value as u16, // iput v2, v1, value
        0x1352, f_value as u16, // iget v3, v1, value
        0x03d8, 0x0103, // add-int/lit8 v3, v3, #1    -> 78
        0x1359, f_value as u16, // iput v3, v1, value
        0x1452, f_value as u16, // iget v4, v1, value
        0x1071, m_print_int as u16, 0x0004, // printInt(v4)
        0x5512, // const/4 v5, #5
        0x0567, f_counter as u16, // sput v5, counter
        0x0660, f_counter as u16, // sget v6, counter
        0x66d2, 3, // mul-int/lit16 v6, v6, #3     -> 15 (22s: B|A|op CCCC)
        0x1071, m_print_int as u16, 0x0006, // printInt(v6)
        0x0012, // const/4 v0, #0  (sum)
        0x1112, // const/4 v1, #1  (i)
        0x10b0, // loop: add-int/2addr v0, v1
        0x01d8, 0x0101, // add-int/lit8 v1, v1, #1
        0x5212, // const/4 v2, #5
        0x2134, 0xfffc, // if-lt v1, v2, loop (-4)
        0x1071, m_print_int as u16, 0x0000, // printInt(v0)
        0x000e, // return-void
    ];

    let code_main = CodeBlob {
        registers_size: 8,
        ins_size: 1,
        outs_size: 1,
        insns,
    };
    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class_with_fields(
        t_ops,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001,
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009,
                code: Some(code_main),
            },
        ],
        vec![f_counter],
        vec![f_value],
    );

    Ok(b.finish())
}

/// Build a DEX exercising the milestone-2 java.lang string HLE:
/// `Lcom/nekodroid/Strings;.main` builds `"Hello, count=42"` with a
/// `StringBuilder` append chain (String + int appends), prints it, then
/// prints the results of `String.equals` (`1`), `String.length` (`15`),
/// `String.substring(0, 5)` (`Hello`), and `String.valueOf(7)` (`7`).
pub fn build_strings_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_println = b.string("println");
    let s_print_int = b.string("printInt");
    let s_append = b.string("append");
    let s_to_string = b.string("toString");
    let s_equals = b.string("equals");
    let s_length = b.string("length");
    let s_substring = b.string("substring");
    let s_value_of = b.string("valueOf");
    let s_hello = b.string("Hello");
    let s_count = b.string(", count=");
    let s_expected = b.string("Hello, count=42");
    let s_shorty_v = b.string("V");
    let s_shorty_vl = b.string("VL");
    let s_shorty_vi = b.string("VI");
    let s_shorty_va = b.string("V[L");
    let s_shorty_l = b.string("L");
    let s_shorty_ll = b.string("LL");
    let s_shorty_li = b.string("LI");
    let s_shorty_zl = b.string("ZL");
    let s_shorty_i = b.string("I");
    let s_shorty_lii = b.string("LII");

    let t_strings = b.type_of("Lcom/nekodroid/Strings;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_sb = b.type_of("Ljava/lang/StringBuilder;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");
    let t_bool = b.type_of("Z");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_println = b.proto(s_shorty_vl, t_void, &[t_string]);
    let p_print_int = b.proto(s_shorty_vi, t_void, &[t_int]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);
    let p_append_s = b.proto(s_shorty_ll, t_sb, &[t_string]);
    let p_append_i = b.proto(s_shorty_li, t_sb, &[t_int]);
    let p_to_string = b.proto(s_shorty_l, t_string, &[]);
    let p_equals = b.proto(s_shorty_zl, t_bool, &[t_object]);
    let p_length = b.proto(s_shorty_i, t_int, &[]);
    let p_substring = b.proto(s_shorty_lii, t_string, &[t_int, t_int]);
    let p_value_of_i = b.proto(s_shorty_li, t_string, &[t_int]);

    let m_sb_init = b.method(t_sb, p_void, s_init);
    let m_append_s = b.method(t_sb, p_append_s, s_append);
    let m_append_i = b.method(t_sb, p_append_i, s_append);
    let m_to_string = b.method(t_sb, p_to_string, s_to_string);
    let m_equals = b.method(t_string, p_equals, s_equals);
    let m_length = b.method(t_string, p_length, s_length);
    let m_substring = b.method(t_string, p_substring, s_substring);
    let m_value_of = b.method(t_string, p_value_of_i, s_value_of);
    let m_println = b.method(t_hle, p_println, s_println);
    let m_print_int = b.method(t_hle, p_print_int, s_print_int);
    let m_main = b.method(t_strings, p_main, s_main);
    let m_init = b.method(t_strings, p_void, s_init);

    // v0 = StringBuilder, v1 = built String, v2/v3 = scratch, v5 = args.
    let insns = vec![
        0x0022, t_sb as u16, // new-instance v0, StringBuilder
        0x1070, m_sb_init as u16, 0x0000, // invoke-direct {v0}, <init>
        0x011a, s_hello as u16, // const-string v1, "Hello"
        0x206e, m_append_s as u16, 0x0010, // append {v0, v1}
        0x011a, s_count as u16, // const-string v1, ", count="
        0x206e, m_append_s as u16, 0x0010, // append {v0, v1}
        0x0113, 42, // const/16 v1, #42
        0x206e, m_append_i as u16, 0x0010, // append(int) {v0, v1}
        0x106e, m_to_string as u16, 0x0000, // toString {v0}
        0x010c, // move-result-object v1
        0x1071, m_println as u16, 0x0001, // println {v1}
        0x021a, s_expected as u16, // const-string v2, "Hello, count=42"
        0x206e, m_equals as u16, 0x0021, // equals {v1, v2}
        0x030a, // move-result v3
        0x1071, m_print_int as u16, 0x0003, // printInt {v3}
        0x106e, m_length as u16, 0x0001, // length {v1}
        0x030a, // move-result v3
        0x1071, m_print_int as u16, 0x0003, // printInt {v3}
        0x0212, // const/4 v2, #0
        0x5312, // const/4 v3, #5
        0x306e, m_substring as u16, 0x0321, // substring {v1, v2, v3}
        0x020c, // move-result-object v2
        0x1071, m_println as u16, 0x0002, // println {v2}
        0x0213, 7, // const/16 v2, #7
        0x1071, m_value_of as u16, 0x0002, // String.valueOf {v2}
        0x020c, // move-result-object v2
        0x1071, m_println as u16, 0x0002, // println {v2}
        0x000e, // return-void
    ];

    let code_main = CodeBlob {
        registers_size: 6,
        ins_size: 1,
        outs_size: 3,
        insns,
    };
    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class(
        t_strings,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001,
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009,
                code: Some(code_main),
            },
        ],
    );

    Ok(b.finish())
}

/// Build a DEX exercising the milestone-3 wide + array batch:
/// `Lcom/nekodroid/Wide;.main` keeps a `long` accumulator above 2^32,
/// converts an int with `int-to-long`, passes the long into the DEX
/// method `bump(J)J` (which multiplies by 3 and subtracts 100 via
/// `mul-long`/`sub-long` and returns it with `return-wide`), fills an
/// `int[]` with `fill-array-data` and sums it in a loop, builds a small
/// `int[]` with `filled-new-array/range`, fills a `long[]` with a wide
/// `fill-array-data` payload and patches one element with `aput-wide`,
/// and builds a `String[]` with `filled-new-array` read back via
/// `aget-object`. `main` prints, in order: `14999999921` (the long
/// round-trip), `150` (array sum), `7` (range array sum),
/// `5000000007` (wide array sum), `beta` (object array element), `2`
/// (object array length).
pub fn build_wide_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_bump = b.string("bump");
    let s_print_long = b.string("printLong");
    let s_print_int = b.string("printInt");
    let s_println = b.string("println");
    let s_alpha = b.string("alpha");
    let s_beta = b.string("beta");
    let s_shorty_v = b.string("V");
    let s_shorty_vi = b.string("VI");
    let s_shorty_vj = b.string("VJ");
    let s_shorty_vl = b.string("VL");
    let s_shorty_va = b.string("V[L");
    let s_shorty_jj = b.string("JJ");

    let t_wide = b.type_of("Lcom/nekodroid/Wide;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_int_arr = b.type_of("[I");
    let t_long_arr = b.type_of("[J");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");
    let t_long = b.type_of("J");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_print_long = b.proto(s_shorty_vj, t_void, &[t_long]);
    let p_print_int = b.proto(s_shorty_vi, t_void, &[t_int]);
    let p_println = b.proto(s_shorty_vl, t_void, &[t_string]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);
    let p_bump = b.proto(s_shorty_jj, t_long, &[t_long]);

    let m_bump = b.method(t_wide, p_bump, s_bump);
    let m_print_long = b.method(t_hle, p_print_long, s_print_long);
    let m_print_int = b.method(t_hle, p_print_int, s_print_int);
    let m_println = b.method(t_hle, p_println, s_println);
    let m_main = b.method(t_wide, p_main, s_main);
    let m_init = b.method(t_wide, p_void, s_init);

    // Register map for main (14 regs, args array in v13):
    //   v0-v1 acc (wide), v2-v3 wide temp, v4 int array, v5 scratch int,
    //   v6 sum/scratch, v7 scratch int, v8-v9 long element (wide),
    //   v10 long array, v11 string array / element, v12 string scratch.
    let mut insns: Vec<u16> = Vec::new();
    // acc = 5_000_000_000 (0x1_2A05_F200, above 2^32)
    insns.extend([0x0018, 0xf200, 0x2a05, 0x0001, 0x0000]); // const-wide v0, #5000000000
    insns.extend([0x0213, 7]); // const/16 v2, #7
    insns.push(0x2281); // int-to-long v2, v2
    insns.extend([0x009b, 0x0200]); // add-long v0, v0, v2 -> 5000000007 (23x packed)
    insns.extend([0x2071, m_bump as u16, 0x0010]); // invoke-static {v0, v1}, bump
    insns.push(0x000b); // move-result-wide v0
    insns.extend([0x2071, m_print_long as u16, 0x0010]); // printLong {v0, v1}
    // int[] a = {10, 20, 30, 40, 50} via fill-array-data
    insns.push(0x5512); // const/4 v5, #5
    insns.extend([0x5423, t_int_arr as u16]); // new-array v4, v5, [I
    let fad1 = insns.len();
    insns.extend([0x0426, 0, 0]); // fill-array-data v4, +off (patched below)
    insns.push(0x0512); // const/4 v5, #0 (i)
    insns.push(0x0612); // const/4 v6, #0 (sum)
    let loop_pc = insns.len();
    insns.extend([0x0744, 0x0504]); // aget v7, v4, v5 (23x: BB|CC packed)
    insns.push(0x76b0); // add-int/2addr v6, v7
    insns.extend([0x05d8, 0x0105]); // add-int/lit8 v5, v5, #1
    insns.push(0x4721); // array-length v7, v4
    let if_pc = insns.len();
    insns.extend([0x7534, (loop_pc as i32 - if_pc as i32) as u16]); // if-lt v5, v7, loop
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 150
    // int[] r = filled-new-array/range {3, 4}; print r[0] + r[1]
    insns.push(0x3512); // const/4 v5, #3
    insns.push(0x4612); // const/4 v6, #4
    insns.extend([0x0225, t_int_arr as u16, 5]); // filled-new-array/range {v5..v6}, [I
    insns.push(0x040c); // move-result-object v4
    insns.push(0x0512); // const/4 v5, #0
    insns.extend([0x0644, 0x0504]); // aget v6, v4, v5 (23x)
    insns.push(0x1512); // const/4 v5, #1
    insns.extend([0x0744, 0x0504]); // aget v7, v4, v5 (23x: BB|CC packed)
    insns.extend([0x0690, 0x0706]); // add-int v6, v6, v7 (23x packed)
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 7
    // long[] la = {5000000000, 100} via wide fill-array-data; la[1] = 7
    insns.push(0x2512); // const/4 v5, #2
    insns.extend([0x5a23, t_long_arr as u16]); // new-array v10, v5, [J
    let fad2 = insns.len();
    insns.extend([0x0a26, 0, 0]); // fill-array-data v10, +off (patched below)
    insns.extend([0x0818, 7, 0, 0, 0]); // const-wide v8, #7
    insns.push(0x1512); // const/4 v5, #1
    insns.extend([0x084c, 0x050a]); // aput-wide v8, v10, v5 (23x)
    insns.push(0x0512); // const/4 v5, #0
    insns.extend([0x0845, 0x050a]); // aget-wide v8, v10, v5 (23x)
    insns.push(0x1512); // const/4 v5, #1
    insns.extend([0x0245, 0x050a]); // aget-wide v2, v10, v5 (23x)
    insns.extend([0x089b, 0x0208]); // add-long v8, v8, v2 (23x packed)
    insns.extend([0x2071, m_print_long as u16, 0x0098]); // printLong {v8, v9}
    // String[] sa = filled-new-array {"alpha", "beta"}
    insns.extend([0x0b1a, s_alpha as u16]); // const-string v11, "alpha"
    insns.extend([0x0c1a, s_beta as u16]); // const-string v12, "beta"
    insns.extend([0x2024, t_string_arr as u16, 0x00cb]); // filled-new-array {v11, v12}
    insns.push(0x0b0c); // move-result-object v11
    insns.push(0x1512); // const/4 v5, #1
    insns.extend([0x0c46, 0x050b]); // aget-object v12, v11, v5 (23x)
    insns.extend([0x1071, m_println as u16, 0x000c]); // println {v12} -> beta
    insns.push(0xb521); // array-length v5, v11
    insns.extend([0x1071, m_print_int as u16, 0x0005]); // printInt {v5} -> 2
    insns.push(0x000e); // return-void
    // Payload 1: fill-array-data for int[] {10, 20, 30, 40, 50}
    let payload1 = insns.len();
    insns.extend([0x0300, 4, 5, 0, 10, 0, 20, 0, 30, 0, 40, 0, 50, 0]);
    // Payload 2: fill-array-data for long[] {5000000000, 100}
    let payload2 = insns.len();
    insns.extend([0x0300, 8, 2, 0, 0xf200, 0x2a05, 0x0001, 0x0000, 100, 0, 0, 0]);
    // Patch the two 31t offsets (relative to the instruction's own pc).
    let off1 = (payload1 - fad1) as u32;
    insns[fad1 + 1] = (off1 & 0xffff) as u16;
    insns[fad1 + 2] = (off1 >> 16) as u16;
    let off2 = (payload2 - fad2) as u32;
    insns[fad2 + 1] = (off2 & 0xffff) as u16;
    insns[fad2 + 2] = (off2 >> 16) as u16;

    let code_main = CodeBlob {
        registers_size: 14,
        ins_size: 1,
        outs_size: 2,
        insns,
    };

    // bump(J)J: return x * 3 - 100. Param pair lands in v4-v5.
    let code_bump = CodeBlob {
        registers_size: 6,
        ins_size: 2,
        outs_size: 0,
        insns: vec![
            0x0018, 3, 0, 0, 0, // const-wide v0, #3
            0x009d, 0x0004, // mul-long v0, v4, v0 (23x packed)
            0x0218, 100, 0, 0, 0, // const-wide v2, #100
            0x009c, 0x0200, // sub-long v0, v0, v2 (23x packed)
            0x0010, // return-wide v0
        ],
    };

    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class(
        t_wide,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001,
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009,
                code: Some(code_main),
            },
            EncodedMeth {
                method_idx: m_bump,
                access_flags: 0x0009,
                code: Some(code_bump),
            },
        ],
    );

    Ok(b.finish())
}

/// Build a DEX exercising the milestone-4 batch: exceptions, switches,
/// invoke-range, and double arithmetic. `Lcom/nekodroid/Exc;.main`:
/// 1. divides by zero inside a try, catches `ArithmeticException`, and
///    prints `e.getMessage()` (`/ by zero`);
/// 2. dispatches a `packed-switch` on 2 and prints the case value `200`;
/// 3. dispatches a `sparse-switch` on 42 and prints `700`;
/// 4. adds the doubles 1.5 + 2.25 and prints `3.75`;
/// 5. calls `sum6(IIIIII)I` via `invoke-static/range` and prints `21`;
/// 6. calls `risky()I` (which divides by zero with no handler of its
///    own) inside a second try, catches the propagated exception, and
///    prints `55`.
/// A separate `boom()V` method divides by zero with no handler anywhere;
/// it is never called from `main` (a test calls it directly to observe
/// the uncaught-exception halt).
pub fn build_exceptions_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_risky = b.string("risky");
    let s_sum6 = b.string("sum6");
    let s_boom = b.string("boom");
    let s_get_message = b.string("getMessage");
    let s_println = b.string("println");
    let s_print_int = b.string("printInt");
    let s_shorty_v = b.string("V");
    let s_shorty_vl = b.string("VL");
    let s_shorty_vd = b.string("VD");
    let s_shorty_vi = b.string("VI");
    let s_shorty_va = b.string("V[L");
    let s_shorty_l = b.string("L");
    let s_shorty_i = b.string("I");
    let s_shorty_sum6 = b.string("IIIIIII");

    let t_exc = b.type_of("Lcom/nekodroid/Exc;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_throwable = b.type_of("Ljava/lang/Throwable;");
    let t_arith_exc = b.type_of("Ljava/lang/ArithmeticException;");
    let t_string_arr = b.type_of("[Ljava/lang/String;");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");
    let t_double = b.type_of("D");

    let p_void = b.proto(s_shorty_v, t_void, &[]);
    let p_main = b.proto(s_shorty_va, t_void, &[t_string_arr]);
    let p_println_s = b.proto(s_shorty_vl, t_void, &[t_string]);
    let p_println_d = b.proto(s_shorty_vd, t_void, &[t_double]);
    let p_print_int = b.proto(s_shorty_vi, t_void, &[t_int]);
    let p_get_message = b.proto(s_shorty_l, t_string, &[]);
    let p_risky = b.proto(s_shorty_i, t_int, &[]);
    let p_sum6 = b.proto(
        s_shorty_sum6,
        t_int,
        &[t_int, t_int, t_int, t_int, t_int, t_int],
    );

    let m_println_s = b.method(t_hle, p_println_s, s_println);
    let m_println_d = b.method(t_hle, p_println_d, s_println);
    let m_print_int = b.method(t_hle, p_print_int, s_print_int);
    let m_get_message = b.method(t_throwable, p_get_message, s_get_message);
    let m_risky = b.method(t_exc, p_risky, s_risky);
    let m_sum6 = b.method(t_exc, p_sum6, s_sum6);
    let m_boom = b.method(t_exc, p_void, s_boom);
    let m_main = b.method(t_exc, p_main, s_main);
    let m_init = b.method(t_exc, p_void, s_init);

    // --- main ------------------------------------------------------------
    // Registers: 16 (v15 = String[] arg). Work regs v0..v8.
    let mut insns: Vec<u16> = Vec::new();
    // (1) try { v2 = 10 / 0 } catch (ArithmeticException e) { println(e.getMessage()) }
    insns.extend([0x0013, 10]); // const/16 v0, #10
    insns.extend([0x0113, 0]); // const/16 v1, #0
    let try1_start = insns.len();
    insns.extend([0x0293, 0x0100]); // div-int v2, v0, v1  -> throws (23x packed)
    insns.extend([0x1071, m_print_int as u16, 0x0002]); // printInt {v2} (skipped)
    let try1_end = insns.len();
    let goto1 = insns.len();
    insns.push(0x28); // goto -> after1 (patched below)
    let handler1 = insns.len();
    insns.push(0x030d); // move-exception v3
    insns.extend([0x106e, m_get_message as u16, 0x0003]); // getMessage {v3}
    insns.push(0x040c); // move-result-object v4
    insns.extend([0x1071, m_println_s as u16, 0x0004]); // println {v4} -> "/ by zero"
    let after1 = insns.len();
    patch_goto(&mut insns, goto1, after1);

    // (2) packed-switch on 2: cases 1..3 print 100/200/300
    insns.extend([0x0513, 2]); // const/16 v5, #2
    let switch1_pc = insns.len();
    let sw1 = insns.len();
    insns.extend([0x052b, 0, 0]); // packed-switch v5, +off (patched below)
    let goto_default1 = insns.len();
    insns.push(0x28); // goto -> after_switch (no case matched)
    let case1 = insns.len();
    insns.extend([0x0613, 100]); // const/16 v6, #100
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6}
    let goto_c1 = insns.len();
    insns.push(0x28);
    let case2 = insns.len();
    insns.extend([0x0613, 200]); // const/16 v6, #200
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 200
    let goto_c2 = insns.len();
    insns.push(0x28);
    let case3 = insns.len();
    insns.extend([0x0613, 300]); // const/16 v6, #300
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6}
    let goto_c3 = insns.len();
    insns.push(0x28);
    let after_switch = insns.len();
    for g in [goto_default1, goto_c1, goto_c2, goto_c3] {
        patch_goto(&mut insns, g, after_switch);
    }

    // (3) sparse-switch on 42 -> prints 700
    insns.extend([0x0513, 42]); // const/16 v5, #42
    let switch2_pc = insns.len();
    let sw2 = insns.len();
    insns.extend([0x052c, 0, 0]); // sparse-switch v5, +off (patched below)
    let goto_default2 = insns.len();
    insns.push(0x28); // goto -> after_sparse
    let sp_case = insns.len();
    insns.extend([0x0613, 700]); // const/16 v6, #700
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 700
    let goto_sp = insns.len();
    insns.push(0x28);
    let after_sparse = insns.len();
    patch_goto(&mut insns, goto_default2, after_sparse);
    patch_goto(&mut insns, goto_sp, after_sparse);

    // (4) double math: 1.5 + 2.25 = 3.75, printed via println(D)V
    insns.extend([0x0618, 0x0000, 0x0000, 0x0000, 0x3ff8]); // const-wide v6, 1.5
    insns.extend([0x0818, 0x0000, 0x0000, 0x0000, 0x4002]); // const-wide v8, 2.25
    insns.extend([0x06ab, 0x0806]); // add-double v6, v6, v8 (23x packed)
    insns.extend([0x2071, m_println_d as u16, 0x0076]); // println {v6, v7} -> "3.75"

    // (5) invoke-static/range: sum6(1, 2, 3, 4, 5, 6) = 21
    insns.push(0x1012); // const/4 v0, #1
    insns.push(0x2112); // const/4 v1, #2
    insns.push(0x3212); // const/4 v2, #3
    insns.push(0x4312); // const/4 v3, #4
    insns.push(0x5412); // const/4 v4, #5
    insns.push(0x6512); // const/4 v5, #6
    insns.extend([0x0677, m_sum6 as u16, 0x0000]); // invoke-static/range {v0..v5}, sum6
    insns.push(0x060a); // move-result v6
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 21

    // (6) try { risky() } catch (ArithmeticException) { printInt(55) }
    let try2_start = insns.len();
    insns.extend([0x0071, m_risky as u16, 0x0000]); // invoke-static {}, risky
    insns.push(0x060a); // move-result v6
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} (skipped)
    let try2_end = insns.len();
    let goto2 = insns.len();
    insns.push(0x28); // goto -> after2
    let handler2 = insns.len();
    insns.push(0x030d); // move-exception v3
    insns.extend([0x0613, 55]); // const/16 v6, #55
    insns.extend([0x1071, m_print_int as u16, 0x0006]); // printInt {v6} -> 55
    let after2 = insns.len();
    patch_goto(&mut insns, goto2, after2);

    insns.push(0x000e); // return-void

    // Switch payloads (never executed; addressed by pc-relative offset).
    let payload1 = insns.len();
    insns.extend([
        0x0100,
        3, // packed-switch: ident, size
        1,
        0, // first_key = 1
        (case1 - switch1_pc) as u16,
        0,
        (case2 - switch1_pc) as u16,
        0,
        (case3 - switch1_pc) as u16,
        0,
    ]);
    let payload2 = insns.len();
    insns.extend([
        0x0200,
        1, // sparse-switch: ident, size
        42,
        0, // keys: [42]
        (sp_case - switch2_pc) as u16,
        0, // targets
    ]);
    let off1 = (payload1 - sw1) as u32;
    insns[sw1 + 1] = (off1 & 0xffff) as u16;
    insns[sw1 + 2] = (off1 >> 16) as u16;
    let off2 = (payload2 - sw2) as u32;
    insns[sw2 + 1] = (off2 & 0xffff) as u16;
    insns[sw2 + 2] = (off2 >> 16) as u16;

    b.set_tries(
        m_main,
        vec![
            TryBlob {
                start_addr: try1_start as u32,
                insn_count: (try1_end - try1_start) as u16,
                typed: vec![(t_arith_exc, handler1 as u32)],
                catch_all: None,
            },
            TryBlob {
                start_addr: try2_start as u32,
                insn_count: (try2_end - try2_start) as u16,
                typed: vec![(t_arith_exc, handler2 as u32)],
                catch_all: None,
            },
        ],
    );

    let code_main = CodeBlob {
        registers_size: 16,
        ins_size: 1,
        outs_size: 6,
        insns,
    };

    // risky()I: 1 / 0 with no handler — the exception must propagate.
    let code_risky = CodeBlob {
        registers_size: 3,
        ins_size: 0,
        outs_size: 0,
        insns: vec![
            0x0013, 1, // const/16 v0, #1
            0x0113, 0, // const/16 v1, #0
            0x0293, 0x0100, // div-int v2, v0, v1 -> throws (23x packed)
            0x020f, // return v2
        ],
    };

    // sum6(IIIIII)I: params land in v2..v7 (registers_size 8, ins 6).
    let code_sum6 = CodeBlob {
        registers_size: 8,
        ins_size: 6,
        outs_size: 0,
        insns: vec![
            0x0090, 0x0302, // add-int v0, v2, v3 (23x packed)
            0x0090, 0x0400, // add-int v0, v0, v4
            0x0090, 0x0500, // add-int v0, v0, v5
            0x0090, 0x0600, // add-int v0, v0, v6
            0x0090, 0x0700, // add-int v0, v0, v7
            0x000f, // return v0
        ],
    };

    // boom()V: 7 / 0 with no handler anywhere (uncaught-path probe).
    let code_boom = CodeBlob {
        registers_size: 2,
        ins_size: 0,
        outs_size: 0,
        insns: vec![
            0x0013, 7, // const/16 v0, #7
            0x0113, 0, // const/16 v1, #0
            0x0093, 0x0100, // div-int v0, v0, v1 -> throws, escapes (23x packed)
            0x000e, // return-void
        ],
    };

    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e],
    };

    b.add_class(
        t_exc,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001,
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_main,
                access_flags: 0x0009,
                code: Some(code_main),
            },
            EncodedMeth {
                method_idx: m_risky,
                access_flags: 0x0009,
                code: Some(code_risky),
            },
            EncodedMeth {
                method_idx: m_sum6,
                access_flags: 0x0009,
                code: Some(code_sum6),
            },
            EncodedMeth {
                method_idx: m_boom,
                access_flags: 0x0009,
                code: Some(code_boom),
            },
        ],
    );

    Ok(b.finish())
}

/// Milestone-5 fixture: a small "ordinary APK" shape.
///
/// - `Lcom/nekodroid/app/BaseActivity;` extends `android.app.Activity`
///   and declares two *virtual* methods: `label()` (only defined here)
///   and `title()` (overridden by the subclass).
/// - `Lcom/nekodroid/app/MainActivity;` extends BaseActivity,
///   overrides `title()` and `onCreate(Bundle)`. onCreate calls
///   `super.onCreate`, composes `"Activity: " + title() + " / " +
///   label()` with a StringBuilder, puts it in a TextView, adds the
///   TextView to a LinearLayout, and calls `setContentView(layout)`.
///   The expected rendered text is therefore
///   `Activity: main-title / from-base` — `main-title` proves the
///   override won, `from-base` proves superclass resolution worked.
/// - `Lcom/nekodroid/app/Greeter;` is an interface;
///   `Lcom/nekodroid/app/Dog;` implements it.
/// - `Lcom/nekodroid/app/CastChecks;.main` prints instance-of results
///   (Activity 1, BaseActivity 1, TextView 0, CharSequence 1,
///   Greeter 1, null 0), then a check-cast to TextView inside a try
///   whose ClassCastException handler prints `cast-caught`, then
///   `done`.
/// Build a DEX with one app class, `Lcom/nekodroid/Note;`, whose
/// `toString()` override composes `"Note: milk"` through a real
/// StringBuilder chain in DEX code (fork milestone 12). Exists to
/// prove the ListView row-text path: the runtime resolves such an
/// override through `Vm::call_to_string` because HLE rendering
/// cannot run DEX code itself.
pub fn build_note_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_init = b.string("<init>");
    let s_tostring = b.string("toString");
    let s_append = b.string("append");
    let s_prefix = b.string("Note: ");
    let s_word = b.string("milk");
    let sh_v = b.string("V");
    let sh_l = b.string("L");
    let sh_ll = b.string("LL");

    let t_note = b.type_of("Lcom/nekodroid/Note;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_sb = b.type_of("Ljava/lang/StringBuilder;");
    let t_void = b.type_of("V");

    let p_void = b.proto(sh_v, t_void, &[]);
    let p_str = b.proto(sh_l, t_string, &[]);
    let p_append = b.proto(sh_ll, t_sb, &[t_string]);

    let m_init = b.method(t_note, p_void, s_init);
    let m_tostring = b.method(t_note, p_str, s_tostring);
    let m_sb_init = b.method(t_sb, p_void, s_init);
    let m_sb_append = b.method(t_sb, p_append, s_append);
    let m_sb_tostring = b.method(t_sb, p_str, s_tostring);

    // toString code (regs=3: v0 builder, v1 scratch, v2 this):
    //   new-instance v0, StringBuilder
    //   invoke-direct {v0}, StringBuilder.<init>
    //   const-string v1, "Note: "
    //   invoke-virtual {v0, v1}, append  ; move-result-object v0
    //   const-string v1, "milk"
    //   invoke-virtual {v0, v1}, append  ; move-result-object v0
    //   invoke-virtual {v0}, toString    ; move-result-object v0
    //   return-object v0
    let insns: Vec<u16> = vec![
        0x0022, t_sb as u16, // new-instance v0, StringBuilder
        0x1070, m_sb_init as u16, 0x0000, // invoke-direct {v0}, <init>
        0x011a, s_prefix as u16, // const-string v1, "Note: "
        0x206e, m_sb_append as u16, 0x0010, // invoke-virtual {v0, v1}, append
        0x000c, // move-result-object v0
        0x011a, s_word as u16, // const-string v1, "milk"
        0x206e, m_sb_append as u16, 0x0010, // invoke-virtual {v0, v1}, append
        0x000c, // move-result-object v0
        0x106e, m_sb_tostring as u16, 0x0000, // invoke-virtual {v0}, toString
        0x000c, // move-result-object v0
        0x0011, // return-object v0
    ];
    let code_tostring = CodeBlob {
        registers_size: 3,
        ins_size: 1,
        outs_size: 2,
        insns,
    };
    let code_init = CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e], // return-void
    };

    b.add_class(
        t_note,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_init,
                access_flags: 0x10001, // public constructor
                code: Some(code_init),
            },
            EncodedMeth {
                method_idx: m_tostring,
                access_flags: 0x0001, // public
                code: Some(code_tostring),
            },
        ],
    );

    Ok(b.finish())
}

pub fn build_activity_dex() -> Result<Vec<u8>> {
    let mut b = DexBuilder::new();
    let s_main = b.string("main");
    let s_init = b.string("<init>");
    let s_oncreate = b.string("onCreate");
    let s_label = b.string("label");
    let s_title = b.string("title");
    let s_append = b.string("append");
    let s_tostring = b.string("toString");
    let s_settext = b.string("setText");
    let s_addview = b.string("addView");
    let s_setcontent = b.string("setContentView");
    let s_println = b.string("println");
    let s_printint = b.string("printInt");
    let s_from_base = b.string("from-base");
    let s_base_title = b.string("base-title");
    let s_main_title = b.string("main-title");
    let s_prefix = b.string("Activity: ");
    let s_sep = b.string(" / ");
    let s_x = b.string("x");
    let s_caught = b.string("cast-caught");
    let s_done = b.string("done");
    let sh_v = b.string("V");
    let sh_vl = b.string("VL");
    let sh_l = b.string("L");
    let sh_ll = b.string("LL");
    let sh_vi = b.string("VI");
    let sh_va = b.string("V[L");

    let t_base = b.type_of("Lcom/nekodroid/app/BaseActivity;");
    let t_main_act = b.type_of("Lcom/nekodroid/app/MainActivity;");
    let t_casts = b.type_of("Lcom/nekodroid/app/CastChecks;");
    let t_greeter = b.type_of("Lcom/nekodroid/app/Greeter;");
    let t_dog = b.type_of("Lcom/nekodroid/app/Dog;");
    let t_activity = b.type_of("Landroid/app/Activity;");
    let t_bundle = b.type_of("Landroid/os/Bundle;");
    let t_context = b.type_of("Landroid/content/Context;");
    let t_view = b.type_of("Landroid/view/View;");
    let t_viewgroup = b.type_of("Landroid/view/ViewGroup;");
    let t_textview = b.type_of("Landroid/widget/TextView;");
    let t_linear = b.type_of("Landroid/widget/LinearLayout;");
    let t_object = b.type_of("Ljava/lang/Object;");
    let t_string = b.type_of("Ljava/lang/String;");
    let t_sb = b.type_of("Ljava/lang/StringBuilder;");
    let t_charseq = b.type_of("Ljava/lang/CharSequence;");
    let t_cce = b.type_of("Ljava/lang/ClassCastException;");
    let t_hle = b.type_of("Lnekodroid/Hle;");
    let t_void = b.type_of("V");
    let t_int = b.type_of("I");
    let t_string_arr = b.type_of("[Ljava/lang/String;");

    let p_void = b.proto(sh_v, t_void, &[]);
    let p_oncreate = b.proto(sh_vl, t_void, &[t_bundle]);
    let p_str = b.proto(sh_l, t_string, &[]);
    let p_append = b.proto(sh_ll, t_sb, &[t_string]);
    let p_ctx_init = b.proto(sh_vl, t_void, &[t_context]);
    let p_settext = b.proto(sh_vl, t_void, &[t_charseq]);
    let p_addview = b.proto(sh_vl, t_void, &[t_view]);
    let p_setcontent = b.proto(sh_vl, t_void, &[t_view]);
    let p_println = b.proto(sh_vl, t_void, &[t_string]);
    let p_printint = b.proto(sh_vi, t_void, &[t_int]);
    let p_main = b.proto(sh_va, t_void, &[t_string_arr]);

    let m_base_init = b.method(t_base, p_void, s_init);
    let m_base_label = b.method(t_base, p_str, s_label);
    let m_base_title = b.method(t_base, p_str, s_title);
    let m_main_init = b.method(t_main_act, p_void, s_init);
    let m_main_title = b.method(t_main_act, p_str, s_title);
    let m_main_oncreate = b.method(t_main_act, p_oncreate, s_oncreate);
    let m_act_oncreate = b.method(t_activity, p_oncreate, s_oncreate);
    let m_sb_init = b.method(t_sb, p_void, s_init);
    let m_sb_append = b.method(t_sb, p_append, s_append);
    let m_sb_tostring = b.method(t_sb, p_str, s_tostring);
    let m_tv_init = b.method(t_textview, p_ctx_init, s_init);
    let m_tv_settext = b.method(t_textview, p_settext, s_settext);
    let m_ll_init = b.method(t_linear, p_ctx_init, s_init);
    let m_vg_addview = b.method(t_viewgroup, p_addview, s_addview);
    let m_act_setcontent = b.method(t_activity, p_setcontent, s_setcontent);
    let m_println = b.method(t_hle, p_println, s_println);
    let m_printint = b.method(t_hle, p_printint, s_printint);
    let m_casts_init = b.method(t_casts, p_void, s_init);
    let m_casts_main = b.method(t_casts, p_main, s_main);
    let m_dog_init = b.method(t_dog, p_void, s_init);

    let init_code = || CodeBlob {
        registers_size: 1,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x000e], // return-void
    };
    let label_code = CodeBlob {
        registers_size: 2,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x001a, s_from_base as u16, 0x0011],
    };
    let base_title_code = CodeBlob {
        registers_size: 2,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x001a, s_base_title as u16, 0x0011],
    };
    let main_title_code = CodeBlob {
        registers_size: 2,
        ins_size: 1,
        outs_size: 0,
        insns: vec![0x001a, s_main_title as u16, 0x0011],
    };

    // MainActivity.onCreate(Bundle): v6 = this, v7 = bundle.
    // v0 = TextView, v1 = StringBuilder, v2 = string temp, v3 = layout.
    let oncreate_code = CodeBlob {
        registers_size: 8,
        ins_size: 2,
        outs_size: 2,
        insns: vec![
            0x206f, m_act_oncreate as u16, 0x0076, // invoke-super {v6, v7}, Activity.onCreate
            0x0022, t_textview as u16, // new-instance v0, TextView
            0x2070, m_tv_init as u16, 0x0060, // invoke-direct {v0, v6}, TextView.<init>(Context)
            0x0122, t_sb as u16, // new-instance v1, StringBuilder
            0x1070, m_sb_init as u16, 0x0001, // invoke-direct {v1}, StringBuilder.<init>
            0x021a, s_prefix as u16, // const-string v2, "Activity: "
            0x206e, m_sb_append as u16, 0x0021, // invoke-virtual {v1, v2}, append
            0x010c, // move-result-object v1
            0x106e, m_main_title as u16, 0x0006, // invoke-virtual {v6}, title()  -> override
            0x020c, // move-result-object v2
            0x206e, m_sb_append as u16, 0x0021, // append {v1, v2}
            0x010c, // move-result-object v1
            0x021a, s_sep as u16, // const-string v2, " / "
            0x206e, m_sb_append as u16, 0x0021, // append {v1, v2}
            0x010c, // move-result-object v1
            0x106e, m_base_label as u16, 0x0006, // invoke-virtual {v6}, label() -> base class
            0x020c, // move-result-object v2
            0x206e, m_sb_append as u16, 0x0021, // append {v1, v2}
            0x010c, // move-result-object v1
            0x106e, m_sb_tostring as u16, 0x0001, // invoke-virtual {v1}, toString
            0x020c, // move-result-object v2
            0x206e, m_tv_settext as u16, 0x0020, // invoke-virtual {v0, v2}, TextView.setText
            0x0322, t_linear as u16, // new-instance v3, LinearLayout
            0x2070, m_ll_init as u16, 0x0063, // invoke-direct {v3, v6}, LinearLayout.<init>(Context)
            0x206e, m_vg_addview as u16, 0x0003, // invoke-virtual {v3, v0}, ViewGroup.addView
            0x206e, m_act_setcontent as u16, 0x0036, // invoke-virtual {v6, v3}, Activity.setContentView
            0x000e, // return-void
        ],
    };

    // CastChecks.main(String[]): v6 = args. v0 = MainActivity,
    // v1 = instance-of result, v2 = scratch ref, v3 = null, v4 = text.
    let mut cins: Vec<u16> = Vec::new();
    cins.extend([0x0022, t_main_act as u16]); // new-instance v0, MainActivity
    cins.extend([0x1070, m_main_init as u16, 0x0000]); // invoke-direct {v0}, <init>
    for ty in [t_activity, t_base, t_textview] {
        cins.extend([0x0120, ty as u16]); // instance-of v1, v0, ty
        cins.extend([0x1071, m_printint as u16, 0x0001]); // printInt {v1}
    }
    cins.extend([0x021a, s_x as u16]); // const-string v2, "x"
    cins.extend([0x2120, t_charseq as u16]); // instance-of v1, v2, CharSequence
    cins.extend([0x1071, m_printint as u16, 0x0001]); // printInt {v1}
    cins.extend([0x0222, t_dog as u16]); // new-instance v2, Dog
    cins.extend([0x1070, m_dog_init as u16, 0x0002]); // invoke-direct {v2}, <init>
    cins.extend([0x2120, t_greeter as u16]); // instance-of v1, v2, Greeter
    cins.extend([0x1071, m_printint as u16, 0x0001]); // printInt {v1}
    cins.extend([0x0312]); // const/4 v3, #0 (null)
    cins.extend([0x3120, t_activity as u16]); // instance-of v1, v3, Activity
    cins.extend([0x1071, m_printint as u16, 0x0001]); // printInt {v1}
    cins.extend([0x001f, t_activity as u16]); // check-cast v0, Activity (ok)
    let try_start = cins.len() as u32;
    cins.extend([0x001f, t_textview as u16]); // check-cast v0, TextView (throws)
    let try_end = cins.len() as u32;
    let goto_after = cins.len();
    cins.push(0x28); // goto -> after (patched below)
    let handler = cins.len() as u32;
    cins.extend([0x040d]); // move-exception v4
    cins.extend([0x041a, s_caught as u16]); // const-string v4, "cast-caught"
    cins.extend([0x1071, m_println as u16, 0x0004]); // println {v4}
    let after = cins.len();
    patch_goto(&mut cins, goto_after, after);
    cins.extend([0x021a, s_x as u16]); // const-string v2, "x"
    cins.extend([0x021f, t_charseq as u16]); // check-cast v2, CharSequence (ok)
    cins.extend([0x041a, s_done as u16]); // const-string v4, "done"
    cins.extend([0x1071, m_println as u16, 0x0004]); // println {v4}
    cins.push(0x000e); // return-void
    let casts_main_code = CodeBlob {
        registers_size: 7,
        ins_size: 1,
        outs_size: 2,
        insns: cins,
    };
    b.set_tries(
        m_casts_main,
        vec![TryBlob {
            start_addr: try_start,
            insn_count: (try_end - try_start) as u16,
            typed: vec![(t_cce, handler)],
            catch_all: None,
        }],
    );

    b.add_class_full(
        t_greeter,
        t_object,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        0x0601, // public | interface | abstract
    );
    b.add_class_full(
        t_dog,
        t_object,
        vec![EncodedMeth {
            method_idx: m_dog_init,
            access_flags: 0x10001,
            code: Some(init_code()),
        }],
        Vec::new(),
        vec![t_greeter],
        0x0001,
    );
    b.add_class_full(
        t_base,
        t_activity,
        vec![EncodedMeth {
            method_idx: m_base_init,
            access_flags: 0x10001,
            code: Some(init_code()),
        }],
        vec![
            EncodedMeth {
                method_idx: m_base_label,
                access_flags: 0x0001,
                code: Some(label_code),
            },
            EncodedMeth {
                method_idx: m_base_title,
                access_flags: 0x0001,
                code: Some(base_title_code),
            },
        ],
        Vec::new(),
        0x0001,
    );
    b.add_class_full(
        t_main_act,
        t_base,
        vec![EncodedMeth {
            method_idx: m_main_init,
            access_flags: 0x10001,
            code: Some(init_code()),
        }],
        vec![
            EncodedMeth {
                method_idx: m_main_title,
                access_flags: 0x0001,
                code: Some(main_title_code),
            },
            EncodedMeth {
                method_idx: m_main_oncreate,
                access_flags: 0x0001,
                code: Some(oncreate_code),
            },
        ],
        Vec::new(),
        0x0001,
    );
    b.add_class_full(
        t_casts,
        t_object,
        vec![
            EncodedMeth {
                method_idx: m_casts_init,
                access_flags: 0x10001,
                code: Some(init_code()),
            },
            EncodedMeth {
                method_idx: m_casts_main,
                access_flags: 0x0009,
                code: Some(casts_main_code),
            },
        ],
        Vec::new(),
        Vec::new(),
        0x0001,
    );

    Ok(b.finish())
}

/// APK wrapper for the milestone-5 activity fixture: the manifest is
/// real binary AXML (see `build_binary_manifest`), like an APK built
/// with the Android SDK would carry.
pub fn build_activity_apk() -> Result<Vec<u8>> {
    let dex = build_activity_dex()?;
    let manifest = build_binary_manifest();
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("classes.dex", opts)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.write_all(&dex)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.start_file("AndroidManifest.xml", opts)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.write_all(&manifest)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.finish()
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

/// Build a minimal but structurally real binary AXML manifest:
/// package `com.nekodroid.app`, one activity `.MainActivity` with a
/// MAIN/LAUNCHER intent-filter. UTF-16 string pool, start/end element
/// chunks, and an android namespace declaration — the same shape
/// aapt2 emits (minus the resource map, which readers don't need).
pub fn build_binary_manifest() -> Vec<u8> {
    // String pool (indices are positional).
    let strings: Vec<&str> = vec![
        "http://schemas.android.com/apk/res/android", // 0
        "manifest",                                   // 1
        "package",                                    // 2
        "com.nekodroid.app",                          // 3
        "application",                                // 4
        "activity",                                   // 5
        "name",                                       // 6
        ".MainActivity",                              // 7
        "intent-filter",                              // 8
        "action",                                     // 9
        "android.intent.action.MAIN",                 // 10
        "category",                                   // 11
        "android.intent.category.LAUNCHER",           // 12
        "android",                                    // 13
    ];
    let mut pool: Vec<u8> = Vec::new();
    let header_size = 28usize;
    let strings_start = header_size + strings.len() * 4;
    let mut offsets: Vec<u32> = Vec::new();
    let mut data: Vec<u8> = Vec::new();
    for s in &strings {
        offsets.push(data.len() as u32);
        let units: Vec<u16> = s.encode_utf16().collect();
        data.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            data.extend_from_slice(&u.to_le_bytes());
        }
        data.extend_from_slice(&0u16.to_le_bytes());
    }
    let pool_size = strings_start + data.len();
    let pool_size = (pool_size + 3) & !3;
    pool.extend_from_slice(&0x0001u16.to_le_bytes()); // RES_STRING_POOL_TYPE
    pool.extend_from_slice(&(header_size as u16).to_le_bytes());
    pool.extend_from_slice(&(pool_size as u32).to_le_bytes());
    pool.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes()); // styleCount
    pool.extend_from_slice(&0u32.to_le_bytes()); // flags: UTF-16
    pool.extend_from_slice(&(strings_start as u32).to_le_bytes());
    pool.extend_from_slice(&0u32.to_le_bytes()); // stylesStart
    for o in &offsets {
        pool.extend_from_slice(&o.to_le_bytes());
    }
    pool.extend_from_slice(&data);
    pool.resize(pool_size, 0);

    const NO_IDX: u32 = 0xffff_ffff;
    fn start_element(name: u32, attrs: &[(u32, u32, u32)]) -> Vec<u8> {
        // (ns, name, rawValue) triples; typed value mirrors rawValue
        // as a TYPE_STRING reference.
        let size = 36 + attrs.len() * 20;
        let mut c = Vec::with_capacity(size);
        c.extend_from_slice(&0x0102u16.to_le_bytes());
        c.extend_from_slice(&16u16.to_le_bytes()); // headerSize
        c.extend_from_slice(&(size as u32).to_le_bytes());
        c.extend_from_slice(&0u32.to_le_bytes()); // lineNumber
        c.extend_from_slice(&NO_IDX.to_le_bytes()); // comment
        c.extend_from_slice(&NO_IDX.to_le_bytes()); // ns
        c.extend_from_slice(&name.to_le_bytes());
        c.extend_from_slice(&20u16.to_le_bytes()); // attributeStart
        c.extend_from_slice(&20u16.to_le_bytes()); // attributeSize
        c.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes()); // idIndex
        c.extend_from_slice(&0u16.to_le_bytes()); // classIndex
        c.extend_from_slice(&0u16.to_le_bytes()); // styleIndex
        for (ns, aname, raw) in attrs {
            c.extend_from_slice(&ns.to_le_bytes());
            c.extend_from_slice(&aname.to_le_bytes());
            c.extend_from_slice(&raw.to_le_bytes());
            c.extend_from_slice(&8u16.to_le_bytes()); // typed value size
            c.push(0); // res0
            c.push(0x03); // TYPE_STRING
            c.extend_from_slice(&raw.to_le_bytes());
        }
        c
    }
    fn end_element(name: u32) -> Vec<u8> {
        let mut c = Vec::with_capacity(24);
        c.extend_from_slice(&0x0103u16.to_le_bytes());
        c.extend_from_slice(&16u16.to_le_bytes());
        c.extend_from_slice(&24u32.to_le_bytes());
        c.extend_from_slice(&0u32.to_le_bytes());
        c.extend_from_slice(&NO_IDX.to_le_bytes());
        c.extend_from_slice(&NO_IDX.to_le_bytes());
        c.extend_from_slice(&name.to_le_bytes());
        c
    }
    fn namespace(chunk_type: u16, prefix: u32, uri: u32) -> Vec<u8> {
        let mut c = Vec::with_capacity(24);
        c.extend_from_slice(&chunk_type.to_le_bytes());
        c.extend_from_slice(&16u16.to_le_bytes());
        c.extend_from_slice(&24u32.to_le_bytes());
        c.extend_from_slice(&0u32.to_le_bytes());
        c.extend_from_slice(&NO_IDX.to_le_bytes());
        c.extend_from_slice(&uri.to_le_bytes());
        c.extend_from_slice(&prefix.to_le_bytes());
        c
    }

    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice(&pool);
    body.extend_from_slice(&namespace(0x0100, 13, 0)); // start namespace android
    body.extend_from_slice(&start_element(1, &[(NO_IDX, 2, 3)])); // <manifest package=...>
    body.extend_from_slice(&start_element(4, &[])); // <application>
    body.extend_from_slice(&start_element(5, &[(0, 6, 7)])); // <activity android:name=".MainActivity">
    body.extend_from_slice(&start_element(8, &[])); // <intent-filter>
    body.extend_from_slice(&start_element(9, &[(0, 6, 10)])); // <action android:name="...MAIN">
    body.extend_from_slice(&end_element(9));
    body.extend_from_slice(&start_element(11, &[(0, 6, 12)])); // <category ...LAUNCHER>
    body.extend_from_slice(&end_element(11));
    body.extend_from_slice(&end_element(8));
    body.extend_from_slice(&end_element(5));
    body.extend_from_slice(&end_element(4));
    body.extend_from_slice(&end_element(1));
    body.extend_from_slice(&namespace(0x0101, 13, 0)); // end namespace

    let total = 8 + body.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&0x0003u16.to_le_bytes()); // RES_XML_TYPE
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Patch a 10x `goto` placeholder at `at` to jump to `target`
/// (both in code units; the offset is relative to the goto itself).
fn patch_goto(insns: &mut [u16], at: usize, target: usize) {
    let off = target as i32 - at as i32;
    insns[at] = 0x28 | (((off as i8 as u8) as u16) << 8);
}

pub fn build_hello_apk() -> Result<Vec<u8>> {
    let dex = build_hello_dex()?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("classes.dex", opts)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.write_all(&dex)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.start_file("AndroidManifest.xml", opts)
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.write_all(
            b"#nekodroid-manifest\npackage=com.nekodroid\nactivity=Lcom/nekodroid/Hello;\n",
        )
        .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
        zip.finish()
            .map_err(|e| crate::android::error::AndroidError::Runtime(e.to_string()))?;
    }
    Ok(cursor.into_inner())
}

struct EncodedMeth {
    method_idx: u32,
    access_flags: u32,
    code: Option<CodeBlob>,
}

struct CodeBlob {
    registers_size: u16,
    ins_size: u16,
    outs_size: u16,
    insns: Vec<u16>,
}

struct DexBuilder {
    strings: Vec<String>,
    string_index: BTreeMap<String, u32>,
    types: Vec<u32>, // string idx
    type_index: BTreeMap<String, u32>,
    protos: Vec<(u32, u32, Vec<u16>)>, // shorty, return, params type idxs
    fields: Vec<(u16, u16, u32)>,      // class type idx, field type idx, name string idx
    field_index: BTreeMap<(u32, u32, u32), u32>,
    methods: Vec<(u16, u16, u32)>, // class, proto, name
    classes: Vec<ClassBuild>,
    /// Try/catch tables per method idx (fork milestone 4).
    tries: BTreeMap<u32, Vec<TryBlob>>,
}

/// One try range + its catch handler list, written into a code item as
/// a `try_item` plus one `encoded_catch_handler`.
struct TryBlob {
    start_addr: u32,
    insn_count: u16,
    /// `(exception type_idx, handler address in code units)`.
    typed: Vec<(u32, u32)>,
    catch_all: Option<u32>,
}

struct ClassBuild {
    class_idx: u32,
    superclass_idx: u32,
    methods: Vec<EncodedMeth>,
    static_fields: Vec<u32>,
    instance_fields: Vec<u32>,
    /// True virtual methods (milestone 5): written into class_data's
    /// virtual_methods section instead of the direct section, so the
    /// DEX looks like compiler output and virtual dispatch is
    /// exercised against real virtual tables.
    virtual_methods: Vec<EncodedMeth>,
    /// Interface type idxs, written as the class def's type_list.
    interfaces: Vec<u32>,
    /// Class access flags (0x1 public by default; interfaces use
    /// 0x0601 public|interface|abstract).
    access_flags: u32,
}

impl DexBuilder {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
            string_index: BTreeMap::new(),
            types: Vec::new(),
            type_index: BTreeMap::new(),
            protos: Vec::new(),
            fields: Vec::new(),
            field_index: BTreeMap::new(),
            methods: Vec::new(),
            classes: Vec::new(),
            tries: BTreeMap::new(),
        }
    }

    /// Attach try/catch tables to a method's code item.
    fn set_tries(&mut self, method_idx: u32, tries: Vec<TryBlob>) {
        self.tries.insert(method_idx, tries);
    }

    fn string(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.string_index.get(s) {
            return i;
        }
        let i = self.strings.len() as u32;
        self.strings.push(s.to_string());
        self.string_index.insert(s.to_string(), i);
        i
    }

    fn type_of(&mut self, desc: &str) -> u32 {
        if let Some(&i) = self.type_index.get(desc) {
            return i;
        }
        let s = self.string(desc);
        let i = self.types.len() as u32;
        self.types.push(s);
        self.type_index.insert(desc.to_string(), i);
        i
    }

    fn proto(&mut self, shorty: u32, ret: u32, params: &[u32]) -> u32 {
        let params_u16: Vec<u16> = params.iter().map(|p| *p as u16).collect();
        let i = self.protos.len() as u32;
        self.protos.push((shorty, ret, params_u16));
        i
    }

    fn method(&mut self, class: u32, proto: u32, name: u32) -> u32 {
        let i = self.methods.len() as u32;
        self.methods.push((class as u16, proto as u16, name));
        i
    }

    fn field(&mut self, class: u32, ty: u32, name: u32) -> u32 {
        let key = (class, ty, name);
        if let Some(&i) = self.field_index.get(&key) {
            return i;
        }
        let i = self.fields.len() as u32;
        self.fields.push((class as u16, ty as u16, name));
        self.field_index.insert(key, i);
        i
    }

    fn add_class(&mut self, class_idx: u32, superclass_idx: u32, methods: Vec<EncodedMeth>) {
        self.add_class_with_fields(class_idx, superclass_idx, methods, Vec::new(), Vec::new());
    }

    fn add_class_with_fields(
        &mut self,
        class_idx: u32,
        superclass_idx: u32,
        methods: Vec<EncodedMeth>,
        static_fields: Vec<u32>,
        instance_fields: Vec<u32>,
    ) {
        self.classes.push(ClassBuild {
            class_idx,
            superclass_idx,
            methods,
            static_fields,
            instance_fields,
            virtual_methods: Vec::new(),
            interfaces: Vec::new(),
            access_flags: 0x0001,
        });
    }

    /// Full form (milestone 5): direct + virtual methods, declared
    /// interfaces, and explicit class access flags.
    #[allow(clippy::too_many_arguments)]
    fn add_class_full(
        &mut self,
        class_idx: u32,
        superclass_idx: u32,
        direct_methods: Vec<EncodedMeth>,
        virtual_methods: Vec<EncodedMeth>,
        interfaces: Vec<u32>,
        access_flags: u32,
    ) {
        self.classes.push(ClassBuild {
            class_idx,
            superclass_idx,
            methods: direct_methods,
            static_fields: Vec::new(),
            instance_fields: Vec::new(),
            virtual_methods,
            interfaces,
            access_flags,
        });
    }

    fn finish(self) -> Vec<u8> {
        // Layout plan (after header 0x70):
        // string_ids, type_ids, proto_ids, field_ids(0), method_ids, class_defs,
        // then data: string_data, proto params, code items, class_data
        let mut data_section = Vec::new();
        let mut string_data_offs = Vec::new();

        for s in &self.strings {
            string_data_offs.push(data_section.len() as u32);
            write_uleb128(&mut data_section, s.chars().count() as u32); // utf16 length approx
            data_section.extend_from_slice(s.as_bytes());
            data_section.push(0);
        }

        let mut proto_param_offs = Vec::new();
        for (_shorty, _ret, params) in &self.protos {
            if params.is_empty() {
                proto_param_offs.push(0u32);
            } else {
                align4(&mut data_section);
                proto_param_offs.push(data_section.len() as u32);
                data_section.extend_from_slice(&(params.len() as u32).to_le_bytes());
                for p in params {
                    data_section.extend_from_slice(&p.to_le_bytes());
                }
            }
        }

        // code items for each method that has code, map method_idx -> code_off (relative to file later)
        // We'll place code items in data_section and remember offsets relative to data_section start;
        // final file offset = data_base + off.
        let mut code_offs: BTreeMap<u32, u32> = BTreeMap::new();
        for c in &self.classes {
            for m in &c.methods {
                if let Some(code) = &m.code {
                    align4(&mut data_section);
                    let off = data_section.len() as u32;
                    code_offs.insert(m.method_idx, off);
                    write_code_item(
                        &mut data_section,
                        code,
                        self.tries.get(&m.method_idx),
                    );
                    align4(&mut data_section);
                }
            }
        }

        // class_data
        let mut class_data_offs = Vec::new();
        for c in &self.classes {
            align4(&mut data_section);
            class_data_offs.push(data_section.len() as u32);
            write_uleb128(&mut data_section, c.static_fields.len() as u32);
            write_uleb128(&mut data_section, c.instance_fields.len() as u32);
            write_uleb128(&mut data_section, c.methods.len() as u32);
            write_uleb128(&mut data_section, 0); // virtual
            write_class_field_entries(&mut data_section, c);
            let mut last = 0u32;
            // sort by method_idx for diff encoding
            let mut methods = c.methods.clone();
            methods.sort_by_key(|m| m.method_idx);
            for m in methods {
                let diff = m.method_idx - last;
                last = m.method_idx;
                write_uleb128(&mut data_section, diff);
                write_uleb128(&mut data_section, m.access_flags);
                let code_off = m
                    .code
                    .as_ref()
                    .and_then(|_| code_offs.get(&m.method_idx).copied())
                    .unwrap_or(0);
                // placeholder; patch after data_base known — store relative for now
                write_uleb128(&mut data_section, code_off); // will add data_base below when writing ids... 
                // Problem: uleb of absolute offset needs data_base. We'll rebuild class_data after knowing data_base.
                let _ = code_off;
            }
        }

        // Recompute sizes for id tables
        let string_ids_size = self.strings.len() as u32;
        let type_ids_size = self.types.len() as u32;
        let proto_ids_size = self.protos.len() as u32;
        let field_ids_size = self.fields.len() as u32;
        let method_ids_size = self.methods.len() as u32;
        let class_defs_size = self.classes.len() as u32;

        let header_size = 0x70u32;
        let string_ids_off = header_size;
        let type_ids_off = string_ids_off + string_ids_size * 4;
        let proto_ids_off = type_ids_off + type_ids_size * 4;
        let field_ids_off = proto_ids_off + proto_ids_size * 12;
        let method_ids_off = field_ids_off + field_ids_size * 8;
        let class_defs_off = method_ids_off + method_ids_size * 8;
        let data_off = class_defs_off + class_defs_size * 32;
        // align data_off to 4
        let data_off = (data_off + 3) & !3;

        // Rebuild data section with absolute code offsets in class_data
        let mut data_section = Vec::new();
        let mut string_data_offs = Vec::new();
        for s in &self.strings {
            string_data_offs.push(data_off + data_section.len() as u32);
            write_uleb128(&mut data_section, s.chars().count() as u32);
            data_section.extend_from_slice(s.as_bytes());
            data_section.push(0);
        }
        let mut proto_param_offs = Vec::new();
        for (_shorty, _ret, params) in &self.protos {
            if params.is_empty() {
                proto_param_offs.push(0u32);
            } else {
                align4(&mut data_section);
                proto_param_offs.push(data_off + data_section.len() as u32);
                data_section.extend_from_slice(&(params.len() as u32).to_le_bytes());
                for p in params {
                    data_section.extend_from_slice(&p.to_le_bytes());
                }
            }
        }
        let mut code_offs: BTreeMap<u32, u32> = BTreeMap::new();
        for c in &self.classes {
            for m in c.methods.iter().chain(c.virtual_methods.iter()) {
                if let Some(code) = &m.code {
                    align4(&mut data_section);
                    let off = data_off + data_section.len() as u32;
                    code_offs.insert(m.method_idx, off);
                    write_code_item(
                        &mut data_section,
                        code,
                        self.tries.get(&m.method_idx),
                    );
                    align4(&mut data_section);
                }
            }
        }
        // Interface type_lists (u32 count + u16 type idxs), one per
        // class that declares interfaces (milestone 5).
        let mut interfaces_offs: Vec<u32> = Vec::new();
        for c in &self.classes {
            if c.interfaces.is_empty() {
                interfaces_offs.push(0);
            } else {
                align4(&mut data_section);
                interfaces_offs.push(data_off + data_section.len() as u32);
                data_section
                    .extend_from_slice(&(c.interfaces.len() as u32).to_le_bytes());
                for t in &c.interfaces {
                    data_section.extend_from_slice(&(*t as u16).to_le_bytes());
                }
            }
        }
        let mut class_data_offs = Vec::new();
        for c in &self.classes {
            align4(&mut data_section);
            class_data_offs.push(data_off + data_section.len() as u32);
            write_uleb128(&mut data_section, c.static_fields.len() as u32);
            write_uleb128(&mut data_section, c.instance_fields.len() as u32);
            write_uleb128(&mut data_section, c.methods.len() as u32);
            write_uleb128(&mut data_section, c.virtual_methods.len() as u32);
            write_class_field_entries(&mut data_section, c);
            let mut methods = c.methods.clone();
            methods.sort_by_key(|m| m.method_idx);
            let mut last = 0u32;
            for m in methods {
                let diff = m.method_idx - last;
                last = m.method_idx;
                write_uleb128(&mut data_section, diff);
                write_uleb128(&mut data_section, m.access_flags);
                let code_off = code_offs.get(&m.method_idx).copied().unwrap_or(0);
                write_uleb128(&mut data_section, code_off);
            }
            // Virtual methods: the diff encoding restarts from 0.
            let mut virtuals = c.virtual_methods.clone();
            virtuals.sort_by_key(|m| m.method_idx);
            let mut last = 0u32;
            for m in virtuals {
                let diff = m.method_idx - last;
                last = m.method_idx;
                write_uleb128(&mut data_section, diff);
                write_uleb128(&mut data_section, m.access_flags);
                let code_off = code_offs.get(&m.method_idx).copied().unwrap_or(0);
                write_uleb128(&mut data_section, code_off);
            }
        }

        let file_size = data_off + data_section.len() as u32;
        let mut out = vec![0u8; file_size as usize];

        // magic
        out[0..8].copy_from_slice(b"dex\n035\0");
        // checksum/signature left 0 for fixtures (parsers typically don't verify in our path)
        write_u32(&mut out, 36, header_size);
        write_u32(&mut out, 40, 0x1234_5678);
        write_u32(&mut out, 44, 0); // link_size
        write_u32(&mut out, 48, 0); // link_off
        write_u32(&mut out, 52, 0); // map_off
        write_u32(&mut out, 56, string_ids_size);
        write_u32(&mut out, 60, string_ids_off);
        write_u32(&mut out, 64, type_ids_size);
        write_u32(&mut out, 68, type_ids_off);
        write_u32(&mut out, 72, proto_ids_size);
        write_u32(&mut out, 76, proto_ids_off);
        write_u32(&mut out, 80, field_ids_size);
        write_u32(&mut out, 84, field_ids_off);
        write_u32(&mut out, 88, method_ids_size);
        write_u32(&mut out, 92, method_ids_off);
        write_u32(&mut out, 96, class_defs_size);
        write_u32(&mut out, 100, class_defs_off);
        write_u32(&mut out, 104, data_section.len() as u32);
        write_u32(&mut out, 108, data_off);
        write_u32(&mut out, 32, file_size);

        for (i, off) in string_data_offs.iter().enumerate() {
            write_u32(&mut out, (string_ids_off as usize) + i * 4, *off);
        }
        for (i, sidx) in self.types.iter().enumerate() {
            write_u32(&mut out, (type_ids_off as usize) + i * 4, *sidx);
        }
        for (i, (shorty, ret, _)) in self.protos.iter().enumerate() {
            let base = proto_ids_off as usize + i * 12;
            write_u32(&mut out, base, *shorty);
            write_u32(&mut out, base + 4, *ret);
            write_u32(&mut out, base + 8, proto_param_offs[i]);
        }
        for (i, (class, ty, name)) in self.fields.iter().enumerate() {
            let base = field_ids_off as usize + i * 8;
            out[base..base + 2].copy_from_slice(&class.to_le_bytes());
            out[base + 2..base + 4].copy_from_slice(&ty.to_le_bytes());
            write_u32(&mut out, base + 4, *name);
        }
        for (i, (class, proto, name)) in self.methods.iter().enumerate() {
            let base = method_ids_off as usize + i * 8;
            out[base..base + 2].copy_from_slice(&class.to_le_bytes());
            out[base + 2..base + 4].copy_from_slice(&proto.to_le_bytes());
            write_u32(&mut out, base + 4, *name);
        }
        for (i, c) in self.classes.iter().enumerate() {
            let base = class_defs_off as usize + i * 32;
            write_u32(&mut out, base, c.class_idx);
            write_u32(&mut out, base + 4, c.access_flags);
            write_u32(&mut out, base + 8, c.superclass_idx);
            write_u32(&mut out, base + 12, interfaces_offs[i]); // interfaces
            write_u32(&mut out, base + 16, 0xffff_ffff); // source file
            write_u32(&mut out, base + 20, 0); // annotations
            write_u32(&mut out, base + 24, class_data_offs[i]);
            write_u32(&mut out, base + 28, 0); // static values
        }

        out[data_off as usize..].copy_from_slice(&data_section);

        // Adler32 checksum of file except magic+checksum field
        let checksum = adler32(&out[12..]);
        write_u32(&mut out, 8, checksum);

        out
    }
}

/// Encode the field entries of a class_data item (the four size counts are
/// written by the caller first, per the DEX layout): static entries, then
/// instance entries, each as (field_idx_diff, access_flags) pairs sorted by
/// field idx.
fn write_class_field_entries(data: &mut Vec<u8>, c: &ClassBuild) {
    for (idxs, access) in [(&c.static_fields, 0x9u32), (&c.instance_fields, 0x1u32)] {
        let mut sorted = idxs.clone();
        sorted.sort_unstable();
        let mut last = 0u32;
        for f in sorted {
            write_uleb128(data, f - last);
            last = f;
            write_uleb128(data, access);
        }
    }
}

fn write_u32(buf: &mut [u8], off: usize, v: u32) {
    buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn write_uleb128(buf: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if v == 0 {
            break;
        }
    }
}

fn write_sleb128(buf: &mut Vec<u8>, mut v: i32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7; // arithmetic shift: sign-preserving
        let sign_set = b & 0x40 != 0;
        let done = (v == 0 && !sign_set) || (v == -1 && sign_set);
        if !done {
            b |= 0x80;
        }
        buf.push(b);
        if done {
            break;
        }
    }
}

/// Write one `code_item`: header, insns, then — when the method has
/// tries — the padding u16 (odd insns_size only), the try items, and
/// the encoded catch handler list, mirroring the DEX layout the
/// parser in `dex.rs` reads.
fn write_code_item(out: &mut Vec<u8>, code: &CodeBlob, tries: Option<&Vec<TryBlob>>) {
    let tries: &[TryBlob] = tries.map(|v| v.as_slice()).unwrap_or(&[]);
    out.extend_from_slice(&code.registers_size.to_le_bytes());
    out.extend_from_slice(&code.ins_size.to_le_bytes());
    out.extend_from_slice(&code.outs_size.to_le_bytes());
    out.extend_from_slice(&(tries.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
    out.extend_from_slice(&(code.insns.len() as u32).to_le_bytes());
    for w in &code.insns {
        out.extend_from_slice(&w.to_le_bytes());
    }
    if tries.is_empty() {
        return;
    }
    if code.insns.len() % 2 == 1 {
        out.extend_from_slice(&0u16.to_le_bytes()); // alignment padding
    }
    // Encode the handler list first so each try item can reference its
    // handler's offset within the list.
    let mut list = Vec::new();
    write_uleb128(&mut list, tries.len() as u32);
    let mut handler_offs = Vec::new();
    for t in tries {
        handler_offs.push(list.len() as u16);
        let n = t.typed.len() as i32;
        // Negative (or zero) size signals a trailing catch-all handler.
        write_sleb128(&mut list, if t.catch_all.is_some() { -n } else { n });
        for (ty, addr) in &t.typed {
            write_uleb128(&mut list, *ty);
            write_uleb128(&mut list, *addr);
        }
        if let Some(addr) = t.catch_all {
            write_uleb128(&mut list, addr);
        }
    }
    for (t, off) in tries.iter().zip(handler_offs) {
        out.extend_from_slice(&t.start_addr.to_le_bytes());
        out.extend_from_slice(&t.insn_count.to_le_bytes());
        out.extend_from_slice(&off.to_le_bytes());
    }
    out.extend_from_slice(&list);
}

fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

// Allow EncodedMeth clone for sort
impl Clone for EncodedMeth {
    fn clone(&self) -> Self {
        Self {
            method_idx: self.method_idx,
            access_flags: self.access_flags,
            code: self.code.as_ref().map(|c| CodeBlob {
                registers_size: c.registers_size,
                ins_size: c.ins_size,
                outs_size: c.outs_size,
                insns: c.insns.clone(),
            }),
        }
    }
}
