//! Minimal DEX parser (in-memory), DEX 035 through 039 tables,
//! including the 038+ call-site / method-handle tables.

use crate::android::decode;
use crate::android::error::{AndroidError, Result};
use crate::android::opcodes;

#[derive(Debug, Clone)]
pub struct DexFile {
    pub data: Vec<u8>,
    pub strings: Vec<String>,
    pub types: Vec<String>,
    pub protos: Vec<ProtoId>,
    pub fields: Vec<FieldId>,
    pub methods: Vec<MethodId>,
    pub classes: Vec<ClassDef>,
    /// `method_handle_ids` (DEX 038+; empty for older files). Indices
    /// into this table are what `CallSite::bootstrap` and
    /// `CallSiteArg::MethodHandle` refer to (fork milestone 8).
    pub method_handles: Vec<MethodHandle>,
    /// `call_site_ids` (DEX 038+; empty for older files), the targets
    /// of `invoke-custom` / `invoke-custom/range` (fork milestone 8).
    pub call_sites: Vec<CallSite>,
    /// Access flags from each member class's own
    /// `dalvik.annotation.InnerClass` annotation, keyed by class
    /// descriptor (fork milestone 18). A member class's real
    /// modifiers (notably `static`) live there, *not* in the
    /// class def's `access_flags` — ART's `Class.getModifiers()`
    /// reads them from the annotation, and so does this map.
    /// Filled eagerly at parse time (annotation offsets are
    /// per-file and would not survive a merge).
    pub inner_class_flags: std::collections::HashMap<String, u32>,
    /// Annotation element defaults (fork milestone 19): for each
    /// annotation type, the elements of its
    /// `dalvik.annotation.AnnotationDefault` class annotation —
    /// what an element method returns when a use site does not
    /// set the element (`@Column`'s `name` defaults to `""`,
    /// and uhabits' `Repository` branches on exactly that).
    /// Keyed by the annotation type's descriptor.
    pub annotation_defaults:
        std::collections::HashMap<String, Vec<(String, AnnValue)>>,
    /// Class-level annotations per class (fork milestone 19),
    /// for `Class.getAnnotations()` — uhabits' models carry
    /// `@Table(name=...)` on the class, and its `Repository`
    /// reads the table name reflectively. Keyed by the class's
    /// descriptor; parsed eagerly like the field annotations.
    pub class_annotations:
        std::collections::HashMap<String, Vec<AnnotationData>>,
}

/// A parsed DEX `encoded_value`. Indices are into the owning DEX's
/// tables; `DexFile::merge` remaps them when DEXes are combined.
#[derive(Debug, Clone, PartialEq)]
pub enum EncodedValue {
    Byte(i8),
    Short(i16),
    Char(u16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    /// proto_ids index.
    MethodType(u32),
    /// method_handle_ids index.
    MethodHandle(u32),
    /// string_ids index.
    Str(u32),
    /// type_ids index.
    Type(u32),
    /// field_ids index.
    Field(u32),
    /// method_ids index.
    Method(u32),
    /// field_ids index (enum constants are fields).
    Enum(u32),
    Array(Vec<EncodedValue>),
    Null,
    Boolean(bool),
}

/// The kind of a `method_handle_id_item` (DEX spec values 0x00–0x08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleKind {
    StaticPut,
    StaticGet,
    InstancePut,
    InstanceGet,
    InvokeStatic,
    InvokeInstance,
    InvokeConstructor,
    InvokeDirect,
    InvokeInterface,
    Unknown(u16),
}

impl HandleKind {
    pub fn from_u16(v: u16) -> Self {
        match v {
            0 => HandleKind::StaticPut,
            1 => HandleKind::StaticGet,
            2 => HandleKind::InstancePut,
            3 => HandleKind::InstanceGet,
            4 => HandleKind::InvokeStatic,
            5 => HandleKind::InvokeInstance,
            6 => HandleKind::InvokeConstructor,
            7 => HandleKind::InvokeDirect,
            8 => HandleKind::InvokeInterface,
            other => HandleKind::Unknown(other),
        }
    }

    /// True for the field-access kinds (0x00–0x03), whose index names
    /// a field; false for the invoke kinds, whose index names a method.
    pub fn is_field(self) -> bool {
        matches!(
            self,
            HandleKind::StaticPut
                | HandleKind::StaticGet
                | HandleKind::InstancePut
                | HandleKind::InstanceGet
        )
    }
}

/// One `method_handle_id_item`: a kind plus a field or method index
/// (into the owning DEX's tables), depending on the kind.
#[derive(Debug, Clone)]
pub struct MethodHandle {
    pub kind: HandleKind,
    pub field_or_method_idx: u32,
}

/// One bootstrap argument of a call site, with the string and proto
/// payloads already resolved against the owning DEX (so a merged DEX
/// only has to remap the raw indices that remain: method handles,
/// methods, fields). Produced from `EncodedValue` at parse time.
#[derive(Debug, Clone, PartialEq)]
pub enum CallSiteArg {
    MethodHandle(u32),
    MethodType(ProtoId),
    Str(String),
    Type(String),
    Byte(i8),
    Short(i16),
    Char(u16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Method(u32),
    Field(u32),
    Null,
    Boolean(bool),
    Array(Vec<CallSiteArg>),
    /// Anything else (annotations, enums): kept raw, unused by the
    /// bootstrap implementations.
    Other(EncodedValue),
}

/// One `call_site_id_item`, decoded: the bootstrap method handle, the
/// name and invoked signature shared by all bootstraps, and the
/// bootstrap-specific arguments that follow them (for
/// LambdaMetafactory: SAM proto, impl handle, specialized proto; for
/// StringConcatFactory: the recipe string, then the constants).
#[derive(Debug, Clone)]
pub struct CallSite {
    /// Index into `DexFile::method_handles`.
    pub bootstrap: u32,
    pub name: String,
    /// The invoked signature: parameters are the values the
    /// `invoke-custom` instruction itself passes, the return type is
    /// what it produces.
    pub proto: ProtoId,
    pub args: Vec<CallSiteArg>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProtoId {
    pub shorty: String,
    pub return_type: String,
    pub parameters: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FieldId {
    pub class: String,
    pub type_desc: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct MethodId {
    pub class: String,
    pub name: String,
    pub proto: ProtoId,
}

#[derive(Debug, Clone)]
pub struct ClassDef {
    pub descriptor: String,
    pub access_flags: u32,
    pub superclass: Option<String>,
    /// Interfaces declared by this class (from the class def's
    /// `interfaces_off` type_list), as type descriptors. Milestone 5.
    pub interfaces: Vec<String>,
    pub class_data_off: u32,
    /// Field indices of the class's static fields, in `class_data`
    /// order — the keys `static_values` lines up against (milestone 8).
    pub static_fields: Vec<u32>,
    /// All declared fields with access flags (fork milestone
    /// 19): statics parallel to `static_fields`, plus the
    /// instance fields `parse_class_data` used to discard.
    /// Backs field reflection.
    pub static_field_defs: Vec<FieldDef>,
    pub instance_fields: Vec<FieldDef>,
    /// Runtime-visible annotations on declared fields (fork
    /// milestone 19), keyed by field index: what
    /// `Field.getAnnotations()` reports.
    pub field_annotations: std::collections::HashMap<u32, Vec<AnnotationData>>,
    /// The class def's `static_values` encoded array: compile-time
    /// constant initializers for the static fields (may be shorter
    /// than `static_fields`; trailing fields default to zero/null).
    /// Applied by the VM before `<clinit>` runs (milestone 8).
    pub static_values: Vec<EncodedValue>,
    pub direct_methods: Vec<EncodedMethod>,
    pub virtual_methods: Vec<EncodedMethod>,
}

#[derive(Debug, Clone)]
pub struct EncodedMethod {
    pub method_idx: u32,
    pub access_flags: u32,
    pub code: Option<CodeItem>,
}

#[derive(Debug, Clone)]
pub struct CodeItem {
    pub registers_size: u16,
    pub ins_size: u16,
    pub outs_size: u16,
    pub insns: Vec<u16>,
    /// Try/catch table (`try_item[]`); empty when the method has none.
    pub tries: Vec<TryItem>,
    /// Catch handler lists referenced by `TryItem::handler`.
    pub handlers: Vec<CatchHandler>,
}

/// One `try_item`: the handler list at `handlers[handler]` covers the
/// code-unit range `[start_addr, start_addr + insn_count)`.
#[derive(Debug, Clone)]
pub struct TryItem {
    pub start_addr: u32,
    pub insn_count: u16,
    /// Index into `CodeItem::handlers`.
    pub handler: usize,
}

/// One `encoded_catch_handler`: typed handlers in declaration order,
/// plus an optional catch-all address.
#[derive(Debug, Clone)]
pub struct CatchHandler {
    /// `(type_idx into DexFile::types, handler address in code units)`.
    pub typed: Vec<(u32, u32)>,
    pub catch_all: Option<u32>,
}

impl DexFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 0x70 {
            return Err(AndroidError::Dex("file too small".into()));
        }
        if &data[0..4] != b"dex\n" {
            return Err(AndroidError::Dex("bad magic".into()));
        }
        let endian = read_u32(data, 40)?;
        if endian != 0x1234_5678 {
            return Err(AndroidError::Dex("unsupported endian".into()));
        }

        let string_ids_size = read_u32(data, 56)? as usize;
        let string_ids_off = read_u32(data, 60)? as usize;
        let type_ids_size = read_u32(data, 64)? as usize;
        let type_ids_off = read_u32(data, 68)? as usize;
        let proto_ids_size = read_u32(data, 72)? as usize;
        let proto_ids_off = read_u32(data, 76)? as usize;
        let field_ids_size = read_u32(data, 80)? as usize;
        let field_ids_off = read_u32(data, 84)? as usize;
        let method_ids_size = read_u32(data, 88)? as usize;
        let method_ids_off = read_u32(data, 92)? as usize;
        let class_defs_size = read_u32(data, 96)? as usize;
        let class_defs_off = read_u32(data, 100)? as usize;

        let mut strings = Vec::with_capacity(string_ids_size);
        for i in 0..string_ids_size {
            let off = read_u32(data, string_ids_off + i * 4)? as usize;
            strings.push(read_mutf8_string(data, off)?);
        }

        let mut types = Vec::with_capacity(type_ids_size);
        for i in 0..type_ids_size {
            let idx = read_u32(data, type_ids_off + i * 4)? as usize;
            types.push(
                strings
                    .get(idx)
                    .cloned()
                    .ok_or_else(|| AndroidError::Dex("bad type string idx".into()))?,
            );
        }

        let mut protos = Vec::with_capacity(proto_ids_size);
        for i in 0..proto_ids_size {
            let base = proto_ids_off + i * 12;
            let shorty_idx = read_u32(data, base)? as usize;
            let return_idx = read_u32(data, base + 4)? as usize;
            let params_off = read_u32(data, base + 8)? as usize;
            let shorty = strings
                .get(shorty_idx)
                .cloned()
                .ok_or_else(|| AndroidError::Dex("bad proto shorty".into()))?;
            let return_type = types
                .get(return_idx)
                .cloned()
                .ok_or_else(|| AndroidError::Dex("bad proto return".into()))?;
            let mut parameters = Vec::new();
            if params_off != 0 {
                let size = read_u32(data, params_off)? as usize;
                for p in 0..size {
                    let tidx = read_u16(data, params_off + 4 + p * 2)? as usize;
                    parameters.push(
                        types
                            .get(tidx)
                            .cloned()
                            .ok_or_else(|| AndroidError::Dex("bad proto param".into()))?,
                    );
                }
            }
            protos.push(ProtoId {
                shorty,
                return_type,
                parameters,
            });
        }

        let mut fields = Vec::with_capacity(field_ids_size);
        for i in 0..field_ids_size {
            let base = field_ids_off + i * 8;
            let class_idx = read_u16(data, base)? as usize;
            let type_idx = read_u16(data, base + 2)? as usize;
            let name_idx = read_u32(data, base + 4)? as usize;
            fields.push(FieldId {
                class: types.get(class_idx).cloned().unwrap_or_default(),
                type_desc: types.get(type_idx).cloned().unwrap_or_default(),
                name: strings.get(name_idx).cloned().unwrap_or_default(),
            });
        }

        let mut methods = Vec::with_capacity(method_ids_size);
        for i in 0..method_ids_size {
            let base = method_ids_off + i * 8;
            let class_idx = read_u16(data, base)? as usize;
            let proto_idx = read_u16(data, base + 2)? as usize;
            let name_idx = read_u32(data, base + 4)? as usize;
            methods.push(MethodId {
                class: types.get(class_idx).cloned().unwrap_or_default(),
                name: strings.get(name_idx).cloned().unwrap_or_default(),
                proto: protos.get(proto_idx).cloned().ok_or_else(|| {
                    AndroidError::Dex("bad method proto".into())
                })?,
            });
        }

        let mut classes = Vec::with_capacity(class_defs_size);
        // InnerClasses annotation flags per class descriptor
        // (fork milestone 18); see `DexFile::inner_class_flags`.
        let mut inner_class_flags: std::collections::HashMap<String, u32> =
            std::collections::HashMap::new();
        let mut annotation_defaults: std::collections::HashMap<
            String,
            Vec<(String, AnnValue)>,
        > = std::collections::HashMap::new();
        let mut class_annotations: std::collections::HashMap<
            String,
            Vec<AnnotationData>,
        > = std::collections::HashMap::new();
        for i in 0..class_defs_size {
            let base = class_defs_off + i * 32;
            let class_idx = read_u32(data, base)? as usize;
            let access_flags = read_u32(data, base + 4)?;
            let superclass_idx = read_u32(data, base + 8)?;
            let interfaces_off = read_u32(data, base + 12)?;
            let annotations_off = read_u32(data, base + 20)?;
            let class_data_off = read_u32(data, base + 24)?;
            let static_values_off = read_u32(data, base + 28)?;
            let descriptor = types
                .get(class_idx)
                .cloned()
                .ok_or_else(|| AndroidError::Dex("bad class def".into()))?;
            let superclass = if superclass_idx == 0xffff_ffff {
                None
            } else {
                types.get(superclass_idx as usize).cloned()
            };

            let (
                static_fields,
                static_field_defs,
                instance_fields,
                direct_methods,
                virtual_methods,
            ) = if class_data_off == 0 {
                (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new())
            } else {
                parse_class_data(data, class_data_off as usize)?
            };

            // Field annotations from the class's annotations
            // directory (fork milestone 19), for reflection.
            let field_annotations = if annotations_off != 0 {
                parse_field_annotations(
                    data,
                    &strings,
                    &types,
                    annotations_off as usize,
                )
                .unwrap_or_default()
            } else {
                std::collections::HashMap::new()
            };

            // static_values is an encoded_array parallel to the
            // class_data static fields (milestone 8). A malformed one
            // degrades to "no constant initializers" rather than
            // failing the whole DEX.
            let static_values = if static_values_off == 0 {
                Vec::new()
            } else {
                parse_encoded_array(data, static_values_off as usize).unwrap_or_default()
            };

            // interfaces_off points at a type_list: u32 size followed by
            // that many u16 type indices (milestone 5).
            let mut interfaces = Vec::new();
            if interfaces_off != 0 {
                let ioff = interfaces_off as usize;
                let count = read_u32(data, ioff)? as usize;
                for k in 0..count {
                    let tidx = read_u16(data, ioff + 4 + k * 2)? as usize;
                    interfaces.push(
                        types
                            .get(tidx)
                            .cloned()
                            .unwrap_or_else(|| format!("<type@{tidx}>")),
                    );
                }
            }
            // The `dalvik.annotation.InnerClass` annotation
            // (fork milestone 18): a member class carries it on
            // *itself*, and its `accessFlags` element is the
            // class's real modifier set — including `static`,
            // which the class def's own flags omit.
            if annotations_off != 0 {
                if let Some(flags) = parse_inner_class_flags(
                    data,
                    &strings,
                    &types,
                    annotations_off as usize,
                ) {
                    inner_class_flags.insert(descriptor.clone(), flags as u32);
                }
                if let Some(defaults) = parse_annotation_defaults(
                    data,
                    &strings,
                    &types,
                    annotations_off as usize,
                ) {
                    annotation_defaults.insert(descriptor.clone(), defaults);
                }
                let anns = parse_class_annotations(
                    data,
                    &strings,
                    &types,
                    annotations_off as usize,
                );
                if !anns.is_empty() {
                    class_annotations.insert(descriptor.clone(), anns);
                }
            }
            classes.push(ClassDef {
                descriptor,
                access_flags,
                superclass,
                interfaces,
                class_data_off,
                static_fields,
                static_field_defs,
                instance_fields,
                field_annotations,
                static_values,
                direct_methods,
                virtual_methods,
            });
        }

        // Method handles and call sites (DEX 038+). Their locations
        // come from the map_list, which every real DEX carries and
        // whose section types are version-independent; hand-built
        // DEX 035 fixtures have map_off == 0 and simply get none.
        let (method_handles, call_sites) = parse_handles_and_call_sites(
            data, &strings, &types, &protos,
        )?;

        Ok(DexFile {
            data: data.to_vec(),
            strings,
            types,
            protos,
            fields,
            methods,
            classes,
            method_handles,
            call_sites,
            inner_class_flags,
            annotation_defaults,
            class_annotations,
        })
    }

    /// Look up a class definition by type descriptor (milestone 5).
    pub fn class_def(&self, descriptor: &str) -> Option<&ClassDef> {
        self.classes.iter().find(|c| c.descriptor == descriptor)
    }

    /// Search one class's direct + virtual methods for a (name, proto)
    /// match. Used by the milestone-5 hierarchy-aware method resolution:
    /// an override in a subclass is a *different* method_idx than the
    /// base class's, so dispatch matches on name + prototype instead.
    pub fn find_declared_method(
        &self,
        class: &ClassDef,
        name: &str,
        proto: &ProtoId,
    ) -> Option<EncodedMethod> {
        let matches = |em: &EncodedMethod| {
            self.methods.get(em.method_idx as usize).is_some_and(|id| {
                id.name == name
                    && id.proto.return_type == proto.return_type
                    && id.proto.parameters == proto.parameters
            })
        };
        class
            .direct_methods
            .iter()
            .chain(class.virtual_methods.iter())
            .find(|em| matches(em))
            .cloned()
    }

    pub fn find_method(&self, class: &str, name: &str) -> Option<&EncodedMethod> {
        let c = self.classes.iter().find(|c| c.descriptor == class)?;
        c.direct_methods
            .iter()
            .chain(c.virtual_methods.iter())
            .find(|m| {
                self.methods
                    .get(m.method_idx as usize)
                    .map(|id| id.name == name)
                    .unwrap_or(false)
            })
    }

    pub fn method_id(&self, idx: u32) -> Option<&MethodId> {
        self.methods.get(idx as usize)
    }

    pub fn string(&self, idx: u32) -> Option<&str> {
        self.strings.get(idx as usize).map(|s| s.as_str())
    }

    /// Merge another DEX (a `classes2.dex`, `classes3.dex`, …) into
    /// this one, producing the single unified table space the VM
    /// executes against (fork milestone 8, multidex).
    ///
    /// Tables are unified by value: strings and types deduplicate by
    /// content, protos/fields/methods by their resolved identity, so
    /// a member *defined* in one DEX and *referenced* from another
    /// lands on one index — exactly the property cross-DEX calls rely
    /// on. Method handles and call sites are appended (their indices
    /// are only reached through call sites, which are remapped).
    /// Every merged class's code is rewritten in place: method/field/
    /// type/string/call-site operands in its instructions, the type
    /// indices in its try/catch tables, and its `static_values` all
    /// move to the unified indices. Duplicate class definitions keep
    /// the first DEX's copy (Android's first-dex-wins rule); the
    /// loser's code is dropped.
    ///
    /// Note the DEX operand-width limit this inherits: instruction
    /// operands are u16, so a merged table can address at most 65536
    /// entries per kind from instruction operands — ample for the
    /// APK sizes this VM targets.
    pub fn merge(&mut self, other: DexFile) {
        use std::collections::HashMap;

        // --- index remaps for other's tables -------------------------
        let mut str_map: HashMap<String, u32> = self
            .strings
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u32))
            .collect();
        let str_remap: Vec<u32> = other
            .strings
            .iter()
            .map(|s| match str_map.get(s) {
                Some(&i) => i,
                None => {
                    let i = self.strings.len() as u32;
                    self.strings.push(s.clone());
                    str_map.insert(s.clone(), i);
                    i
                }
            })
            .collect();

        let mut type_map: HashMap<String, u32> = self
            .types
            .iter()
            .enumerate()
            .map(|(i, s)| (s.clone(), i as u32))
            .collect();
        let type_remap: Vec<u32> = other
            .types
            .iter()
            .map(|s| match type_map.get(s) {
                Some(&i) => i,
                None => {
                    let i = self.types.len() as u32;
                    self.types.push(s.clone());
                    type_map.insert(s.clone(), i);
                    i
                }
            })
            .collect();

        let proto_key = |p: &ProtoId| {
            let mut k = p.shorty.clone();
            k.push('\u{1}');
            k.push_str(&p.return_type);
            for param in &p.parameters {
                k.push('\u{1}');
                k.push_str(param);
            }
            k
        };
        let mut proto_map: HashMap<String, u32> = self
            .protos
            .iter()
            .enumerate()
            .map(|(i, p)| (proto_key(p), i as u32))
            .collect();
        let proto_remap: Vec<u32> = other
            .protos
            .iter()
            .map(|p| match proto_map.get(&proto_key(p)) {
                Some(&i) => i,
                None => {
                    let i = self.protos.len() as u32;
                    self.protos.push(p.clone());
                    proto_map.insert(proto_key(p), i);
                    i
                }
            })
            .collect();

        let mut field_map: HashMap<(String, String, String), u32> = self
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                (
                    (f.class.clone(), f.type_desc.clone(), f.name.clone()),
                    i as u32,
                )
            })
            .collect();
        let field_remap: Vec<u32> = other
            .fields
            .iter()
            .map(|f| {
                let key = (f.class.clone(), f.type_desc.clone(), f.name.clone());
                match field_map.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = self.fields.len() as u32;
                        self.fields.push(f.clone());
                        field_map.insert(key, i);
                        i
                    }
                }
            })
            .collect();

        let mut method_map: HashMap<(String, String, String), u32> = self
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| {
                (
                    (m.class.clone(), m.name.clone(), proto_key(&m.proto)),
                    i as u32,
                )
            })
            .collect();
        let method_remap: Vec<u32> = other
            .methods
            .iter()
            .map(|m| {
                let key = (m.class.clone(), m.name.clone(), proto_key(&m.proto));
                match method_map.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = self.methods.len() as u32;
                        self.methods.push(m.clone());
                        method_map.insert(key, i);
                        i
                    }
                }
            })
            .collect();

        // --- method handles: appended, indices remapped by kind -----
        let handle_base = self.method_handles.len() as u32;
        let handle_remap: Vec<u32> = other
            .method_handles
            .iter()
            .map(|h| {
                let idx = if h.kind.is_field() {
                    field_remap
                        .get(h.field_or_method_idx as usize)
                        .copied()
                        .unwrap_or(h.field_or_method_idx)
                } else {
                    method_remap
                        .get(h.field_or_method_idx as usize)
                        .copied()
                        .unwrap_or(h.field_or_method_idx)
                };
                let i = self.method_handles.len() as u32;
                self.method_handles.push(MethodHandle {
                    kind: h.kind,
                    field_or_method_idx: idx,
                });
                i
            })
            .collect();
        let _ = handle_base;

        // --- call sites: appended, bootstrap/arg indices remapped ---
        let site_remap: Vec<u32> = other
            .call_sites
            .iter()
            .map(|site| {
                let i = self.call_sites.len() as u32;
                self.call_sites.push(CallSite {
                    bootstrap: handle_remap
                        .get(site.bootstrap as usize)
                        .copied()
                        .unwrap_or(site.bootstrap),
                    name: site.name.clone(),
                    proto: site.proto.clone(),
                    args: site
                        .args
                        .iter()
                        .map(|a| {
                            remap_call_site_arg(
                                a,
                                &handle_remap,
                                &method_remap,
                                &field_remap,
                            )
                        })
                        .collect(),
                });
                i
            })
            .collect();

        // --- classes: remap code, first-dex-wins on duplicates ------
        let maps = Remap {
            strings: &str_remap,
            types: &type_remap,
            fields: &field_remap,
            methods: &method_remap,
            protos: &proto_remap,
            handles: &handle_remap,
            sites: &site_remap,
        };
        for mut class in other.classes {
            if self.class_def(&class.descriptor).is_some() {
                continue;
            }
            class.static_fields = class
                .static_fields
                .iter()
                .map(|&f| field_remap.get(f as usize).copied().unwrap_or(f))
                .collect();
            // Field reflection data (fork milestone 19): the
            // declared-field lists and annotation keys carry
            // field indices, remapped like `static_fields`; the
            // annotation values carry table indices of their
            // own, remapped by `remap_ann_value`.
            for def in class
                .static_field_defs
                .iter_mut()
                .chain(class.instance_fields.iter_mut())
            {
                def.field_idx = field_remap
                    .get(def.field_idx as usize)
                    .copied()
                    .unwrap_or(def.field_idx);
            }
            class.field_annotations = class
                .field_annotations
                .into_iter()
                .map(|(idx, anns)| {
                    let idx = field_remap.get(idx as usize).copied().unwrap_or(idx);
                    let anns = anns
                        .into_iter()
                        .map(|a| AnnotationData {
                            type_desc: a.type_desc,
                            elements: a
                                .elements
                                .into_iter()
                                .map(|(n, v)| (n, remap_ann_value(&v, &maps)))
                                .collect(),
                        })
                        .collect();
                    (idx, anns)
                })
                .collect();
            class.static_values = class
                .static_values
                .iter()
                .map(|v| remap_encoded_value(v, &maps))
                .collect();
            for em in class
                .direct_methods
                .iter_mut()
                .chain(class.virtual_methods.iter_mut())
            {
                em.method_idx = method_remap
                    .get(em.method_idx as usize)
                    .copied()
                    .unwrap_or(em.method_idx);
                if let Some(code) = &mut em.code {
                    for h in &mut code.handlers {
                        h.typed = h
                            .typed
                            .iter()
                            .map(|&(t, a)| {
                                (
                                    type_remap.get(t as usize).copied().unwrap_or(t),
                                    a,
                                )
                            })
                            .collect();
                    }
                    remap_insns(&mut code.insns, &maps);
                }
            }
            self.classes.push(class);
        }
        // InnerClasses flags are keyed by descriptor (fork
        // milestone 18): no index remap applies.
        for (desc, flags) in other.inner_class_flags {
            self.inner_class_flags.entry(desc).or_insert(flags);
        }
        // Annotation defaults are keyed by the annotation
        // type's descriptor; their values carry table indices.
        for (desc, elems) in other.annotation_defaults {
            let elems = elems
                .into_iter()
                .map(|(n, v)| (n, remap_ann_value(&v, &maps)))
                .collect();
            self.annotation_defaults.entry(desc).or_insert(elems);
        }
        for (desc, anns) in other.class_annotations {
            let anns = anns
                .into_iter()
                .map(|a| AnnotationData {
                    type_desc: a.type_desc,
                    elements: a
                        .elements
                        .into_iter()
                        .map(|(n, v)| (n, remap_ann_value(&v, &maps)))
                        .collect(),
                })
                .collect();
            self.class_annotations.entry(desc).or_insert(anns);
        }
    }
}

/// Index remap tables used while merging one DEX into another.
struct Remap<'a> {
    strings: &'a [u32],
    types: &'a [u32],
    fields: &'a [u32],
    methods: &'a [u32],
    protos: &'a [u32],
    handles: &'a [u32],
    sites: &'a [u32],
}

impl Remap<'_> {
    fn get(&self, table: &[u32], idx: u32) -> u32 {
        table.get(idx as usize).copied().unwrap_or(idx)
    }
}

/// Remap the table indices inside an annotation value (fork
/// milestone 19), the `AnnValue` counterpart of
/// `remap_encoded_value`.
fn remap_ann_value(v: &AnnValue, maps: &Remap) -> AnnValue {
    match v {
        AnnValue::Simple(ev) => AnnValue::Simple(remap_encoded_value(ev, maps)),
        AnnValue::Array(vals) => AnnValue::Array(
            vals.iter().map(|x| remap_ann_value(x, maps)).collect(),
        ),
        AnnValue::Annotation(type_desc, elems) => AnnValue::Annotation(
            type_desc.clone(),
            elems
                .iter()
                .map(|(n, x)| (n.clone(), remap_ann_value(x, maps)))
                .collect(),
        ),
    }
}

fn remap_encoded_value(v: &EncodedValue, maps: &Remap) -> EncodedValue {
    match v {
        EncodedValue::MethodType(i) => EncodedValue::MethodType(maps.get(maps.protos, *i)),
        EncodedValue::MethodHandle(i) => EncodedValue::MethodHandle(maps.get(maps.handles, *i)),
        EncodedValue::Str(i) => EncodedValue::Str(maps.get(maps.strings, *i)),
        EncodedValue::Type(i) => EncodedValue::Type(maps.get(maps.types, *i)),
        EncodedValue::Field(i) => EncodedValue::Field(maps.get(maps.fields, *i)),
        EncodedValue::Method(i) => EncodedValue::Method(maps.get(maps.methods, *i)),
        EncodedValue::Enum(i) => EncodedValue::Enum(maps.get(maps.fields, *i)),
        EncodedValue::Array(items) => EncodedValue::Array(
            items.iter().map(|x| remap_encoded_value(x, maps)).collect(),
        ),
        other => other.clone(),
    }
}

fn remap_call_site_arg(
    a: &CallSiteArg,
    handles: &[u32],
    methods: &[u32],
    fields: &[u32],
) -> CallSiteArg {
    let get = |t: &[u32], i: u32| t.get(i as usize).copied().unwrap_or(i);
    match a {
        CallSiteArg::MethodHandle(i) => CallSiteArg::MethodHandle(get(handles, *i)),
        CallSiteArg::Method(i) => CallSiteArg::Method(get(methods, *i)),
        CallSiteArg::Field(i) => CallSiteArg::Field(get(fields, *i)),
        CallSiteArg::Array(items) => CallSiteArg::Array(
            items
                .iter()
                .map(|x| remap_call_site_arg(x, handles, methods, fields))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Rewrite the index operands of one method's instructions from a
/// merged-away DEX's tables into the unified tables. The walk decodes
/// linearly with the interpreter's own decoder; `fill-array-data` /
/// switch payloads (reached by offset, never by fall-through) are
/// recorded when their instruction is seen and skipped when the walk
/// reaches them, so payload bytes are never mistaken for code.
fn remap_insns(insns: &mut [u16], maps: &Remap) {
    use std::collections::BTreeMap;
    let mut payloads: BTreeMap<usize, usize> = BTreeMap::new(); // start -> end
    let mut pc = 0usize;
    while pc < insns.len() {
        if let Some(&end) = payloads.get(&pc) {
            pc = end;
            continue;
        }
        let Some(insn) = decode::decode(insns, pc) else {
            break;
        };
        let size = insn.size.max(1);
        match insn.op {
            opcodes::PACKED_SWITCH | opcodes::SPARSE_SWITCH | opcodes::FILL_ARRAY_DATA => {
                let start = (pc as i32 + insn.b as i32) as usize;
                if let Some(len) = payload_len(insns, start, insn.op) {
                    payloads.insert(start, start + len);
                }
            }
            _ => {}
        }
        // const-string/jumbo carries a 32-bit index across two units;
        // handle it before taking the single-unit borrow below.
        if insn.op == opcodes::CONST_STRING_JUMBO && pc + 2 < insns.len() {
            let idx = (insns[pc + 1] as u32) | ((insns[pc + 2] as u32) << 16);
            let idx = maps.get(maps.strings, idx);
            insns[pc + 1] = (idx & 0xffff) as u16;
            insns[pc + 2] = (idx >> 16) as u16;
        }
        if pc + 1 < insns.len() {
            let w = &mut insns[pc + 1];
            match insn.op {
                opcodes::CONST_STRING => *w = maps.get(maps.strings, *w as u32) as u16,
                // 21c type operands.
                opcodes::NEW_INSTANCE | opcodes::CHECK_CAST | opcodes::CONST_CLASS => {
                    *w = maps.get(maps.types, *w as u32) as u16
                }
                // 21c field operands (static field access).
                opcodes::SGET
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
                | opcodes::SPUT_SHORT => *w = maps.get(maps.fields, *w as u32) as u16,
                // 22c: type operand (instance-of, new-array) or field
                // operand (instance field access) in the second unit.
                opcodes::INSTANCE_OF | opcodes::NEW_ARRAY => {
                    *w = maps.get(maps.types, *w as u32) as u16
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
                | opcodes::IPUT_SHORT => *w = maps.get(maps.fields, *w as u32) as u16,
                // 35c type operand.
                opcodes::FILLED_NEW_ARRAY => *w = maps.get(maps.types, *w as u32) as u16,
                // 35c / 3rc method operands.
                opcodes::INVOKE_VIRTUAL
                | opcodes::INVOKE_SUPER
                | opcodes::INVOKE_DIRECT
                | opcodes::INVOKE_STATIC
                | opcodes::INVOKE_INTERFACE
                | opcodes::INVOKE_VIRTUAL_RANGE
                | opcodes::INVOKE_SUPER_RANGE
                | opcodes::INVOKE_DIRECT_RANGE
                | opcodes::INVOKE_STATIC_RANGE
                | opcodes::INVOKE_INTERFACE_RANGE
                | opcodes::INVOKE_POLYMORPHIC
                | opcodes::INVOKE_POLYMORPHIC_RANGE => {
                    *w = maps.get(maps.methods, *w as u32) as u16
                }
                // 45cc / 4rcc call-site operands.
                opcodes::INVOKE_CUSTOM | opcodes::INVOKE_CUSTOM_RANGE => {
                    *w = maps.get(maps.sites, *w as u32) as u16
                }
                opcodes::CONST_METHOD_HANDLE => {
                    *w = maps.get(maps.handles, *w as u32) as u16
                }
                opcodes::CONST_METHOD_TYPE => *w = maps.get(maps.protos, *w as u32) as u16,
                _ => {}
            }
        }
        // invoke-polymorphic (45cc/4rcc) carries its call-site proto
        // index in the fourth unit (fork milestone 13).
        if matches!(
            insn.op,
            opcodes::INVOKE_POLYMORPHIC | opcodes::INVOKE_POLYMORPHIC_RANGE
        ) && pc + 3 < insns.len()
        {
            let w = &mut insns[pc + 3];
            *w = maps.get(maps.protos, *w as u32) as u16;
        }
        pc += size;
    }
}

/// Length in code units of the payload at `start` for a 31t
/// instruction of the given opcode, or `None` when the payload ident
/// does not match (not actually a payload).
fn payload_len(insns: &[u16], start: usize, op: u8) -> Option<usize> {
    let at = |i: usize| insns.get(start + i).copied();
    match op {
        opcodes::FILL_ARRAY_DATA => {
            if at(0)? != 0x0300 {
                return None;
            }
            let width = at(1)? as usize;
            let count = (at(2)? as u32) | ((at(3)? as u32) << 16);
            Some(4 + (width * count as usize + 1) / 2)
        }
        opcodes::PACKED_SWITCH => {
            if at(0)? != 0x0100 {
                return None;
            }
            let size = at(1)? as usize;
            Some(4 + 2 * size)
        }
        opcodes::SPARSE_SWITCH => {
            if at(0)? != 0x0200 {
                return None;
            }
            let size = at(1)? as usize;
            Some(2 + 4 * size)
        }
        _ => None,
    }
}

fn parse_class_data(
    data: &[u8],
    mut off: usize,
) -> Result<(
    Vec<u32>,
    Vec<FieldDef>,
    Vec<FieldDef>,
    Vec<EncodedMethod>,
    Vec<EncodedMethod>,
)> {
    let (static_fields_size, n1) = read_uleb128(data, off)?;
    off += n1;
    let (instance_fields_size, n2) = read_uleb128(data, off)?;
    off += n2;
    let (direct_methods_size, n3) = read_uleb128(data, off)?;
    off += n3;
    let (virtual_methods_size, n4) = read_uleb128(data, off)?;
    off += n4;

    // Encoded fields are (field_idx_diff, access_flags) pairs with
    // cumulative indices. The static ones are recorded: the class
    // def's `static_values` array lines up against them by position
    // (milestone 8). Since milestone 19 the instance fields and
    // both lists' access flags are kept too (field reflection).
    let mut static_fields = Vec::with_capacity(static_fields_size as usize);
    let mut static_field_defs = Vec::with_capacity(static_fields_size as usize);
    let mut instance_fields = Vec::with_capacity(instance_fields_size as usize);
    let mut field_idx = 0u32;
    for i in 0..(static_fields_size + instance_fields_size) {
        let (diff, a) = read_uleb128(data, off)?;
        off += a;
        let (flags, b) = read_uleb128(data, off)?;
        off += b;
        field_idx = field_idx.wrapping_add(diff);
        if i < static_fields_size {
            static_fields.push(field_idx);
            static_field_defs.push(FieldDef {
                field_idx,
                access_flags: flags,
            });
        } else {
            instance_fields.push(FieldDef {
                field_idx,
                access_flags: flags,
            });
        }
    }

    let mut direct = Vec::new();
    let mut method_idx = 0u32;
    for _ in 0..direct_methods_size {
        let (diff, a) = read_uleb128(data, off)?;
        off += a;
        let (access, b) = read_uleb128(data, off)?;
        off += b;
        let (code_off, c) = read_uleb128(data, off)?;
        off += c;
        method_idx = method_idx.wrapping_add(diff);
        let code = if code_off == 0 {
            None
        } else {
            Some(parse_code_item(data, code_off as usize)?)
        };
        direct.push(EncodedMethod {
            method_idx,
            access_flags: access,
            code,
        });
    }

    let mut virtuals = Vec::new();
    method_idx = 0;
    for _ in 0..virtual_methods_size {
        let (diff, a) = read_uleb128(data, off)?;
        off += a;
        let (access, b) = read_uleb128(data, off)?;
        off += b;
        let (code_off, c) = read_uleb128(data, off)?;
        off += c;
        method_idx = method_idx.wrapping_add(diff);
        let code = if code_off == 0 {
            None
        } else {
            Some(parse_code_item(data, code_off as usize)?)
        };
        virtuals.push(EncodedMethod {
            method_idx,
            access_flags: access,
            code,
        });
    }

    Ok((static_fields, static_field_defs, instance_fields, direct, virtuals))
}

fn parse_code_item(data: &[u8], off: usize) -> Result<CodeItem> {
    let registers_size = read_u16(data, off)?;
    let ins_size = read_u16(data, off + 2)?;
    let outs_size = read_u16(data, off + 4)?;
    let tries_size = read_u16(data, off + 6)? as usize;
    let _debug_info = read_u32(data, off + 8)?;
    let insns_size = read_u32(data, off + 12)? as usize;
    let mut insns = Vec::with_capacity(insns_size);
    for i in 0..insns_size {
        insns.push(read_u16(data, off + 16 + i * 2)?);
    }

    // Try/catch tables follow the insns: a padding u16 when insns_size
    // is odd (so try items stay 4-byte aligned), then tries_size
    // try_items (8 bytes each), then the encoded_catch_handler_list.
    // handler_off in a try_item is relative to the start of that list.
    let mut tries = Vec::new();
    let mut handlers = Vec::new();
    if tries_size > 0 {
        let mut pos = off + 16 + insns_size * 2;
        if insns_size % 2 == 1 {
            pos += 2;
        }
        let list_start = pos + tries_size * 8;

        let mut p = list_start;
        let (count, n) = read_uleb128(data, p)?;
        p += n;
        let mut offset_to_index = std::collections::HashMap::new();
        for _ in 0..count {
            offset_to_index.insert(p - list_start, handlers.len());
            let (size_s, n) = read_sleb128(data, p)?;
            p += n;
            let mut typed = Vec::new();
            for _ in 0..size_s.unsigned_abs() {
                let (type_idx, n1) = read_uleb128(data, p)?;
                p += n1;
                let (addr, n2) = read_uleb128(data, p)?;
                p += n2;
                typed.push((type_idx, addr));
            }
            let catch_all = if size_s <= 0 {
                let (addr, n3) = read_uleb128(data, p)?;
                p += n3;
                Some(addr)
            } else {
                None
            };
            handlers.push(CatchHandler { typed, catch_all });
        }

        for i in 0..tries_size {
            let base = pos + i * 8;
            let start_addr = read_u32(data, base)?;
            let insn_count = read_u16(data, base + 4)?;
            let handler_off = read_u16(data, base + 6)? as usize;
            let handler = *offset_to_index.get(&handler_off).ok_or_else(|| {
                AndroidError::Dex("try_item handler_off not in catch list".into())
            })?;
            tries.push(TryItem {
                start_addr,
                insn_count,
                handler,
            });
        }
    }

    Ok(CodeItem {
        registers_size,
        ins_size,
        outs_size,
        insns,
        tries,
        handlers,
    })
}

/// Parse one `encoded_value` at `off`, returning the value and the
/// offset just past it. Type codes follow the DEX spec: the low 5
/// bits of the first byte are the type, the high 3 bits are
/// `value_arg` (byte count − 1 for sized payloads, the value itself
/// for boolean). Float/double payloads are *left-aligned*: the bytes
/// present are the most significant bytes of the IEEE bit pattern and
/// the missing low bytes are zero.
fn parse_encoded_value(data: &[u8], off: usize) -> Result<(EncodedValue, usize)> {
    let b = *data
        .get(off)
        .ok_or_else(|| AndroidError::Dex("encoded_value OOB".into()))?;
    let value_type = b & 0x1f;
    let value_arg = (b >> 5) as usize;
    let pos = off + 1;
    // Sized payloads are `value_arg + 1` little-endian bytes at `pos`.
    let sized = |signed: bool| read_sized_raw(data, pos, value_arg, signed);
    let (v, end) = match value_type {
        0x00 => sized(true).map(|(x, e)| (EncodedValue::Byte(x as i8), e))?,
        0x02 => sized(true).map(|(x, e)| (EncodedValue::Short(x as i16), e))?,
        0x03 => sized(false).map(|(x, e)| (EncodedValue::Char(x as u16), e))?,
        0x04 => sized(true).map(|(x, e)| (EncodedValue::Int(x as i32), e))?,
        0x05 => sized(true).map(|(x, e)| (EncodedValue::Long(x), e))?,
        0x06 => {
            let n = value_arg + 1;
            if n > 4 {
                return Err(AndroidError::Dex("encoded float too wide".into()));
            }
            sized(false)
                .map(|(x, e)| (EncodedValue::Float(f32::from_bits((x as u32) << ((4 - n) * 8))), e))?
        }
        0x07 => {
            let n = value_arg + 1;
            if n > 8 {
                return Err(AndroidError::Dex("encoded double too wide".into()));
            }
            sized(false).map(|(x, e)| {
                (
                    EncodedValue::Double(f64::from_bits((x as u64) << ((8 - n) * 8))),
                    e,
                )
            })?
        }
        0x15 => sized(false).map(|(x, e)| (EncodedValue::MethodType(x as u32), e))?,
        0x16 => sized(false).map(|(x, e)| (EncodedValue::MethodHandle(x as u32), e))?,
        0x17 => sized(false).map(|(x, e)| (EncodedValue::Str(x as u32), e))?,
        0x18 => sized(false).map(|(x, e)| (EncodedValue::Type(x as u32), e))?,
        0x19 => sized(false).map(|(x, e)| (EncodedValue::Field(x as u32), e))?,
        0x1a => sized(false).map(|(x, e)| (EncodedValue::Method(x as u32), e))?,
        0x1b => sized(false).map(|(x, e)| (EncodedValue::Enum(x as u32), e))?,
        0x1c => {
            let vals = parse_encoded_array(data, pos)?;
            // Advance past the array by re-walking it (arrays in call
            // sites and static values are tiny).
            let mut p = pos;
            let (count, n) = read_uleb128(data, p)?;
            p += n;
            for _ in 0..count {
                let (_, np) = parse_encoded_value(data, p)?;
                p = np;
            }
            (EncodedValue::Array(vals), p)
        }
        0x1e => (EncodedValue::Null, pos),
        0x1f => (EncodedValue::Boolean(value_arg != 0), pos),
        other => {
            return Err(AndroidError::Dex(format!(
                "unsupported encoded_value type 0x{other:02x}"
            )))
        }
    };
    Ok((v, end))
}

/// An encoded annotation value (fork milestone 18): the shapes
/// `encoded_value` takes inside annotations — plain values,
/// arrays, and sub-annotations as (element name, value) pairs.
/// `parse_encoded_value` covers the leaves but rejects the
/// annotation type (0x1d) itself, hence this parallel walker.
#[derive(Debug, Clone, PartialEq)]
pub enum AnnValue {
    Simple(EncodedValue),
    Array(Vec<AnnValue>),
    /// A sub-annotation: its type descriptor and elements.
    Annotation(String, Vec<(String, AnnValue)>),
}

/// One annotation on a class member (fork milestone 19): its
/// type descriptor and its element values, as written in the
/// DEX. Backs `Field.getAnnotations()` reflection — uhabits'
/// `Repository` maps model fields to database columns through
/// exactly this data.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationData {
    pub type_desc: String,
    pub elements: Vec<(String, AnnValue)>,
}

/// A field declared by a class (fork milestone 19): its index
/// into the DEX field table plus its access flags. The class
/// def's `static_fields` predates this and stays the VM's
/// static-initialisation key list; these defs (static and
/// instance) back `Class.getDeclaredFields()` reflection.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDef {
    pub field_idx: u32,
    pub access_flags: u32,
}

fn parse_ann_value(
    data: &[u8],
    off: usize,
    strings: &[String],
    types: &[String],
) -> Option<(AnnValue, usize)> {
    let b = *data.get(off)?;
    match b & 0x1f {
        0x1c => {
            let (count, n) = read_uleb128(data, off + 1).ok()?;
            let mut pos = off + 1 + n;
            let mut vals = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let (v, np) = parse_ann_value(data, pos, strings, types)?;
                vals.push(v);
                pos = np;
            }
            Some((AnnValue::Array(vals), pos))
        }
        0x1d => {
            // Sub-annotation: a type index, then the element
            // list. The type is kept (milestone 19) so nested
            // annotations can be materialised by reflection.
            let (type_idx, n) = read_uleb128(data, off + 1).ok()?;
            let type_desc = types.get(type_idx as usize).cloned()?;
            let (elems, end) = parse_annotation_body(data, off + 1 + n, strings, types)?;
            Some((AnnValue::Annotation(type_desc, elems), end))
        }
        _ => {
            let (v, end) = parse_encoded_value(data, off).ok()?;
            Some((AnnValue::Simple(v), end))
        }
    }
}

/// Parse the element list of an `encoded_annotation` (the part
/// after the type index): a uleb128 element count, then
/// (name index, value) pairs, with names resolved through
/// `strings`.
fn parse_annotation_body(
    data: &[u8],
    off: usize,
    strings: &[String],
    types: &[String],
) -> Option<(Vec<(String, AnnValue)>, usize)> {
    let (count, n) = read_uleb128(data, off).ok()?;
    let mut pos = off + n;
    let mut elems = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (name_idx, n) = read_uleb128(data, pos).ok()?;
        pos += n;
        let (v, np) = parse_ann_value(data, pos, strings, types)?;
        pos = np;
        let name = strings.get(name_idx as usize).cloned()?;
        elems.push((name, v));
    }
    Some((elems, pos))
}

/// Extract the `accessFlags` of a class's own
/// `dalvik.annotation.InnerClass` annotation (fork milestone
/// 18): the modifier set ART's `Class.getModifiers()` reports
/// for a member class. Walks the class's annotations directory
/// → annotation set → annotation items looking for that one
/// annotation type. Any structural surprise yields `None` —
/// the annotation is advisory metadata, never worth failing a
/// load over.
fn parse_inner_class_flags(
    data: &[u8],
    strings: &[String],
    types: &[String],
    annotations_off: usize,
) -> Option<i32> {
    let set_off = read_u32(data, annotations_off).ok()?;
    if set_off == 0 {
        return None;
    }
    let set_off = set_off as usize;
    let count = read_u32(data, set_off).ok()?;
    for i in 0..count as usize {
        let item_off = read_u32(data, set_off + 4 + i * 4).ok()?;
        // annotation_item: one visibility byte, then the
        // encoded_annotation (type index, then elements).
        let start = item_off as usize + 1;
        let (type_idx, n) = read_uleb128(data, start).ok()?;
        if types.get(type_idx as usize).map(|s| s.as_str())
            != Some("Ldalvik/annotation/InnerClass;")
        {
            continue;
        }
        let (elems, _) = parse_annotation_body(data, start + n, strings, types)?;
        for (ename, val) in &elems {
            if ename == "accessFlags" {
                if let AnnValue::Simple(EncodedValue::Int(f)) = val {
                    return Some(*f);
                }
            }
        }
    }
    None
}

/// Extract an annotation type's element defaults from its
/// class annotations (fork milestone 19): the
/// `dalvik.annotation.AnnotationDefault` annotation's `value`
/// element is a sub-annotation of the type itself whose
/// elements are the defaults. Same walking pattern as
/// `parse_inner_class_flags`.
fn parse_annotation_defaults(
    data: &[u8],
    strings: &[String],
    types: &[String],
    annotations_off: usize,
) -> Option<Vec<(String, AnnValue)>> {
    let set_off = read_u32(data, annotations_off).ok()?;
    if set_off == 0 {
        return None;
    }
    let set_off = set_off as usize;
    let count = read_u32(data, set_off).ok()?;
    for i in 0..count as usize {
        let item_off = read_u32(data, set_off + 4 + i * 4).ok()?;
        let start = item_off as usize + 1;
        let (type_idx, n) = read_uleb128(data, start).ok()?;
        if types.get(type_idx as usize).map(|s| s.as_str())
            != Some("Ldalvik/annotation/AnnotationDefault;")
        {
            continue;
        }
        let (elems, _) = parse_annotation_body(data, start + n, strings, types)?;
        for (ename, val) in elems {
            if ename == "value" {
                if let AnnValue::Annotation(_, defaults) = val {
                    return Some(defaults);
                }
            }
        }
    }
    None
}

/// Parse one class's own annotations from its annotations
/// directory (fork milestone 19): the directory's first word
/// is the class annotation set, whose items are a visibility
/// byte plus an encoded annotation each. Malformed entries
/// are skipped, as with the field annotations.
fn parse_class_annotations(
    data: &[u8],
    strings: &[String],
    types: &[String],
    annotations_off: usize,
) -> Vec<AnnotationData> {
    let mut out = Vec::new();
    let Ok(set_off) = read_u32(data, annotations_off) else {
        return out;
    };
    if set_off == 0 {
        return out;
    }
    let set_off = set_off as usize;
    let Ok(count) = read_u32(data, set_off) else {
        return out;
    };
    for i in 0..count as usize {
        let Ok(item_off) = read_u32(data, set_off + 4 + i * 4) else {
            continue;
        };
        let start = item_off as usize + 1;
        let Ok((type_idx, n)) = read_uleb128(data, start) else {
            continue;
        };
        let Some(type_desc) = types.get(type_idx as usize) else {
            continue;
        };
        let Some((elements, _)) =
            parse_annotation_body(data, start + n, strings, types)
        else {
            continue;
        };
        out.push(AnnotationData {
            type_desc: type_desc.clone(),
            elements,
        });
    }
    out
}

/// Parse the field annotations of one class from its
/// annotations directory (fork milestone 19): the directory's
/// field list pairs each annotated field index with an
/// annotation set; each set item is a visibility byte plus an
/// encoded annotation. Malformed entries are skipped — the
/// data is advisory metadata for reflection, never worth
/// failing a load over.
fn parse_field_annotations(
    data: &[u8],
    strings: &[String],
    types: &[String],
    annotations_off: usize,
) -> Option<std::collections::HashMap<u32, Vec<AnnotationData>>> {
    let fields_size = read_u32(data, annotations_off + 4).ok()? as usize;
    let mut out: std::collections::HashMap<u32, Vec<AnnotationData>> =
        std::collections::HashMap::new();
    for i in 0..fields_size {
        let base = annotations_off + 16 + i * 8;
        let (Ok(field_idx), Ok(set_off)) = (read_u32(data, base), read_u32(data, base + 4))
        else {
            continue;
        };
        if set_off == 0 {
            continue;
        }
        let set_off = set_off as usize;
        let Ok(count) = read_u32(data, set_off) else {
            continue;
        };
        let mut anns = Vec::new();
        for j in 0..count as usize {
            let Ok(item_off) = read_u32(data, set_off + 4 + j * 4) else {
                continue;
            };
            // annotation_item: one visibility byte, then the
            // encoded_annotation (type index, then elements).
            let start = item_off as usize + 1;
            let Some((type_idx, n)) = read_uleb128(data, start).ok() else {
                continue;
            };
            let Some(type_desc) = types.get(type_idx as usize) else {
                continue;
            };
            let Some((elems, _)) = parse_annotation_body(data, start + n, strings, types)
            else {
                continue;
            };
            anns.push(AnnotationData {
                type_desc: type_desc.clone(),
                elements: elems,
            });
        }
        if !anns.is_empty() {
            out.insert(field_idx, anns);
        }
    }
    Some(out)
}

/// Read an encoded_value sized payload: `value_arg + 1` little-endian
/// bytes at `pos`, optionally sign-extended. Returns the value and
/// the offset just past the payload.
fn read_sized_raw(data: &[u8], pos: usize, value_arg: usize, signed: bool) -> Result<(i64, usize)> {
    let n = value_arg + 1;
    let mut raw: u64 = 0;
    for i in 0..n {
        let byte = *data
            .get(pos + i)
            .ok_or_else(|| AndroidError::Dex("encoded_value payload OOB".into()))?;
        raw |= (byte as u64) << (8 * i);
    }
    let v = if signed && n < 8 && (raw >> (8 * n - 1)) & 1 == 1 {
        (raw as i64) | (-1i64 << (8 * n))
    } else {
        raw as i64
    };
    Ok((v, pos + n))
}

/// Parse an `encoded_array`: a uleb128 count followed by that many
/// encoded values.
fn parse_encoded_array(data: &[u8], off: usize) -> Result<Vec<EncodedValue>> {
    let (count, n) = read_uleb128(data, off)?;
    let mut pos = off + n;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let (v, np) = parse_encoded_value(data, pos)?;
        out.push(v);
        pos = np;
    }
    Ok(out)
}

/// Locate the `method_handle_ids` (map type 0x0008) and
/// `call_site_ids` (map type 0x0007) sections through the DEX
/// map_list and decode them. Files without a map (hand-built
/// fixtures, DEX 035) yield empty tables. A malformed call site is
/// kept as a stub entry whose name marks it, so executing it reports
/// an unsupported bootstrap instead of failing the whole load.
fn parse_handles_and_call_sites(
    data: &[u8],
    strings: &[String],
    types: &[String],
    protos: &[ProtoId],
) -> Result<(Vec<MethodHandle>, Vec<CallSite>)> {
    let mut handles = Vec::new();
    let mut sites = Vec::new();
    if data.len() < 56 {
        return Ok((handles, sites));
    }
    let map_off = read_u32(data, 52)? as usize;
    if map_off == 0 {
        return Ok((handles, sites));
    }
    let count = read_u32(data, map_off)? as usize;
    let mut handles_sec: Option<(usize, usize)> = None;
    let mut sites_sec: Option<(usize, usize)> = None;
    for i in 0..count {
        let base = map_off + 4 + i * 12;
        let ty = read_u16(data, base)? as u32;
        let size = read_u32(data, base + 4)? as usize;
        let off = read_u32(data, base + 8)? as usize;
        match ty {
            0x0007 => sites_sec = Some((size, off)),
            0x0008 => handles_sec = Some((size, off)),
            _ => {}
        }
    }

    if let Some((size, off)) = handles_sec {
        for i in 0..size {
            let base = off + i * 8;
            let kind = HandleKind::from_u16(read_u16(data, base)?);
            let idx = read_u32(data, base + 4)?;
            handles.push(MethodHandle {
                kind,
                field_or_method_idx: idx,
            });
        }
    }

    if let Some((size, off)) = sites_sec {
        for i in 0..size {
            let site_off = read_u32(data, off + i * 4)? as usize;
            match parse_encoded_array(data, site_off) {
                Ok(vals) => sites.push(decode_call_site(vals, strings, types, protos)),
                Err(_) => sites.push(CallSite {
                    bootstrap: u32::MAX,
                    name: "<malformed call site>".into(),
                    proto: ProtoId {
                        shorty: String::new(),
                        return_type: "V".into(),
                        parameters: Vec::new(),
                    },
                    args: Vec::new(),
                }),
            }
        }
    }
    Ok((handles, sites))
}

/// Convert a call site's encoded array — `[bootstrap handle, name,
/// invoked proto, bootstrap args…]` — into a `CallSite`, resolving
/// string and proto payloads against the DEX tables.
fn decode_call_site(
    vals: Vec<EncodedValue>,
    strings: &[String],
    types: &[String],
    protos: &[ProtoId],
) -> CallSite {
    let mut it = vals.into_iter();
    let bootstrap = match it.next() {
        Some(EncodedValue::MethodHandle(h)) => h,
        _ => u32::MAX,
    };
    let name = match it.next() {
        Some(EncodedValue::Str(s)) => strings.get(s as usize).cloned().unwrap_or_default(),
        _ => String::new(),
    };
    let proto = match it.next() {
        Some(EncodedValue::MethodType(p)) => protos.get(p as usize).cloned().unwrap_or(ProtoId {
            shorty: String::new(),
            return_type: "V".into(),
            parameters: Vec::new(),
        }),
        _ => ProtoId {
            shorty: String::new(),
            return_type: "V".into(),
            parameters: Vec::new(),
        },
    };
    let args = it
        .map(|v| resolve_call_site_arg(v, strings, types, protos))
        .collect();
    CallSite {
        bootstrap,
        name,
        proto,
        args,
    }
}

fn resolve_call_site_arg(
    v: EncodedValue,
    strings: &[String],
    types: &[String],
    protos: &[ProtoId],
) -> CallSiteArg {
    match v {
        EncodedValue::MethodHandle(h) => CallSiteArg::MethodHandle(h),
        EncodedValue::MethodType(p) => match protos.get(p as usize) {
            Some(proto) => CallSiteArg::MethodType(proto.clone()),
            None => CallSiteArg::Other(v),
        },
        EncodedValue::Str(s) => match strings.get(s as usize) {
            Some(s) => CallSiteArg::Str(s.clone()),
            None => CallSiteArg::Other(v),
        },
        EncodedValue::Type(t) => match types.get(t as usize) {
            Some(t) => CallSiteArg::Type(t.clone()),
            None => CallSiteArg::Other(v),
        },
        EncodedValue::Byte(x) => CallSiteArg::Byte(x),
        EncodedValue::Short(x) => CallSiteArg::Short(x),
        EncodedValue::Char(x) => CallSiteArg::Char(x),
        EncodedValue::Int(x) => CallSiteArg::Int(x),
        EncodedValue::Long(x) => CallSiteArg::Long(x),
        EncodedValue::Float(x) => CallSiteArg::Float(x),
        EncodedValue::Double(x) => CallSiteArg::Double(x),
        EncodedValue::Method(m) => CallSiteArg::Method(m),
        EncodedValue::Field(f) => CallSiteArg::Field(f),
        EncodedValue::Enum(f) => CallSiteArg::Field(f),
        EncodedValue::Null => CallSiteArg::Null,
        EncodedValue::Boolean(b) => CallSiteArg::Boolean(b),
        EncodedValue::Array(items) => CallSiteArg::Array(
            items
                .into_iter()
                .map(|x| resolve_call_site_arg(x, strings, types, protos))
                .collect(),
        ),
    }
}

fn read_u16(data: &[u8], off: usize) -> Result<u16> {
    data.get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| AndroidError::Dex("u16 OOB".into()))
}

fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    data.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| AndroidError::Dex("u32 OOB".into()))
}

fn read_uleb128(data: &[u8], off: usize) -> Result<(u32, usize)> {
    let mut result = 0u32;
    let mut shift = 0;
    let mut i = 0;
    loop {
        let b = *data
            .get(off + i)
            .ok_or_else(|| AndroidError::Dex("uleb OOB".into()))? as u32;
        result |= (b & 0x7f) << shift;
        i += 1;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(AndroidError::Dex("uleb overflow".into()));
        }
    }
    Ok((result, i))
}

fn read_sleb128(data: &[u8], off: usize) -> Result<(i32, usize)> {
    let mut result: i32 = 0;
    let mut shift = 0;
    let mut i = 0;
    loop {
        let b = *data
            .get(off + i)
            .ok_or_else(|| AndroidError::Dex("sleb OOB".into()))? as i32;
        result |= (b & 0x7f) << shift;
        i += 1;
        if b & 0x80 == 0 {
            // Sign-extend from the last byte's sign bit.
            if shift + 7 < 32 && (b & 0x40) != 0 {
                result |= -1i32 << (shift + 7);
            }
            break;
        }
        shift += 7;
        if shift > 28 {
            return Err(AndroidError::Dex("sleb overflow".into()));
        }
    }
    Ok((result, i))
}

fn read_mutf8_string(data: &[u8], off: usize) -> Result<String> {
    let (_utf16_len, n) = read_uleb128(data, off)?;
    let start = off + n;
    let mut end = start;
    while end < data.len() && data[end] != 0 {
        end += 1;
    }
    let bytes = data
        .get(start..end)
        .ok_or_else(|| AndroidError::Dex("string OOB".into()))?;
    // MUTF-8 is close enough to UTF-8 for ASCII fixtures.
    Ok(String::from_utf8_lossy(bytes).into_owned())
}
