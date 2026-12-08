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
    /// Pc of the invoke instruction that created this frame. When an
    /// exception propagates out of this frame, the caller's handler
    /// lookup runs at this address (the caller frame's own pc was
    /// already advanced past the invoke).
    invoke_pc: usize,
    /// The exception object a handler in this frame should pick up
    /// with `move-exception`; set by exception dispatch.
    pending_exc: Option<Value>,
    /// When set, popping this frame installs this value as the call
    /// result instead of whatever the frame's return instruction
    /// produced. Used by constructor method references (`Foo::new`
    /// lambdas): the `<init>` frame returns void, but the SAM call
    /// must yield the constructed instance (milestone 8).
    return_override: Option<Value>,
}

/// The outcome of a host-driven framework callback (fork
/// milestone 16, see `Vm::call_callback`): the callback is not
/// implemented in DEX at all, it ran and returned a value, or it
/// faulted — with the halt reason preserved for the caller's log
/// even though the halt state itself is cleared.
#[derive(Debug, Clone, PartialEq)]
pub enum CallbackOutcome {
    NotOverridden,
    Returned(Value),
    Faulted(String),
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
    /// Classes whose `<clinit>` has completed (milestone 8). Classes
    /// absent from the DEX (framework classes) are never entered
    /// here — they have no DEX initializer to run.
    initialized: std::collections::HashSet<String>,
    /// Classes whose `<clinit>` is currently running on this (single)
    /// thread. A recursive initialization request for one of these
    /// returns immediately, which is ART's same-thread rule.
    initializing: std::collections::HashSet<String>,
    /// Re-entrancy guard for `drain_view_inits` (fork milestone
    /// 17): a widget constructor that itself inflates a layout
    /// queues more inits; the outer drain loop picks them up.
    draining_view_inits: bool,
    /// Re-entrancy guard for `drain_sync_inits` (fork milestone
    /// 17), the ServiceLoader provider-constructor drain.
    draining_sync_inits: bool,
    /// Re-entrancy guard for `drain_db_callbacks` (fork
    /// milestone 19), the SQLiteOpenHelper lifecycle drain.
    draining_db_callbacks: bool,
}

/// Resolve a DEX annotation value into the host's
/// index-free form (fork milestone 19): strings, types and
/// enum constants become the values reflection hands out.
fn dex_ann_value(
    dex: &DexFile,
    v: &crate::android::dex::AnnValue,
) -> crate::android::hle::DexAnnValue {
    use crate::android::dex::AnnValue;
    use crate::android::hle::DexAnnValue;
    match v {
        AnnValue::Simple(ev) => dex_ann_simple(dex, ev),
        AnnValue::Array(vals) => DexAnnValue::Array(
            vals.iter().map(|x| dex_ann_value(dex, x)).collect(),
        ),
        AnnValue::Annotation(type_desc, elems) => {
            DexAnnValue::Annotation(crate::android::hle::DexAnnotation {
                type_desc: type_desc.clone(),
                elements: elems
                    .iter()
                    .map(|(n, x)| (n.clone(), dex_ann_value(dex, x)))
                    .collect(),
            })
        }
    }
}

fn dex_ann_simple(
    dex: &DexFile,
    ev: &crate::android::dex::EncodedValue,
) -> crate::android::hle::DexAnnValue {
    use crate::android::dex::EncodedValue;
    use crate::android::hle::DexAnnValue;
    match ev {
        EncodedValue::Str(i) => DexAnnValue::Str(
            dex.strings.get(*i as usize).cloned().unwrap_or_default(),
        ),
        EncodedValue::Byte(b) => DexAnnValue::Int(*b as i64),
        EncodedValue::Short(s) => DexAnnValue::Int(*s as i64),
        EncodedValue::Char(c) => DexAnnValue::Int(*c as i64),
        EncodedValue::Int(i) => DexAnnValue::Int(*i as i64),
        EncodedValue::Long(l) => DexAnnValue::Int(*l),
        EncodedValue::Float(f) => DexAnnValue::Float(*f),
        EncodedValue::Double(d) => DexAnnValue::Double(*d),
        EncodedValue::Boolean(b) => DexAnnValue::Bool(*b),
        EncodedValue::Type(t) => DexAnnValue::Class(
            dex.types.get(*t as usize).cloned().unwrap_or_default(),
        ),
        EncodedValue::Enum(f) | EncodedValue::Field(f) => {
            match dex.fields.get(*f as usize) {
                Some(fid) => {
                    DexAnnValue::Enum(fid.class.clone(), fid.name.clone())
                }
                None => DexAnnValue::Null,
            }
        }
        EncodedValue::Array(vals) => DexAnnValue::Array(
            vals.iter().map(|x| dex_ann_simple(dex, x)).collect(),
        ),
        EncodedValue::Null => DexAnnValue::Null,
        _ => DexAnnValue::Null,
    }
}

impl Vm {
    pub fn new(dex: DexFile) -> Self {
        // The host answers `Class.forName` / `ClassLoader.loadClass`
        // honestly (fork milestone 16), which requires knowing which
        // classes the DEX itself defines.
        let mut host = HleHost::default();
        host.dex_classes = dex
            .classes
            .iter()
            .map(|c| c.descriptor.clone())
            .collect();
        // `Class.getModifiers()` answers (fork milestone 18):
        // the InnerClasses annotation's flags win over the class
        // def's — that is where a member class's `static` bit
        // lives, and AndroidX's fragment-recreation check reads
        // exactly that bit.
        host.dex_modifiers = dex
            .classes
            .iter()
            .map(|c| {
                let flags = dex
                    .inner_class_flags
                    .get(&c.descriptor)
                    .copied()
                    .unwrap_or(c.access_flags);
                (c.descriptor.clone(), flags)
            })
            .collect();
        // The DEX's declared constructors (fork milestone 18),
        // backing `Class.getConstructor` reflection: parameter
        // descriptors + the public flag (access flag 0x1) per
        // `<init>` in each class's direct methods.
        for class in &dex.classes {
            if is_boot_classpath(&class.descriptor) {
                continue; // shadow def; framework constructors are HLE-side
            }
            let ctors: Vec<(Vec<String>, bool)> = class
                .direct_methods
                .iter()
                .filter_map(|em| {
                    let mid = dex.methods.get(em.method_idx as usize)?;
                    if mid.name != "<init>" {
                        return None;
                    }
                    Some((
                        mid.proto.parameters.clone(),
                        em.access_flags & 0x1 != 0,
                    ))
                })
                .collect();
            if !ctors.is_empty() {
                host.dex_constructors.insert(class.descriptor.clone(), ctors);
            }
        }
        // Declared fields and their annotations (fork milestone
        // 19), backing `Class.getDeclaredFields()` reflection:
        // names/types resolve through the field table, annotation
        // element values through the string/type/field tables.
        for class in &dex.classes {
            if is_boot_classpath(&class.descriptor) {
                continue; // shadow def; framework fields are HLE-side
            }
            if let Some(sup) = &class.superclass {
                host.dex_parents
                    .insert(class.descriptor.clone(), sup.clone());
            }
            let mut infos = Vec::new();
            for (defs, is_static) in [
                (&class.static_field_defs, true),
                (&class.instance_fields, false),
            ] {
                for def in defs {
                    let Some(fid) = dex.fields.get(def.field_idx as usize) else {
                        continue;
                    };
                    let annotations = class
                        .field_annotations
                        .get(&def.field_idx)
                        .map(|anns| {
                            anns.iter()
                                .map(|a| crate::android::hle::DexAnnotation {
                                    type_desc: a.type_desc.clone(),
                                    elements: a
                                        .elements
                                        .iter()
                                        .map(|(n, v)| {
                                            (n.clone(), dex_ann_value(&dex, v))
                                        })
                                        .collect(),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    infos.push(crate::android::hle::DexFieldInfo {
                        field_idx: def.field_idx,
                        name: fid.name.clone(),
                        type_desc: fid.type_desc.clone(),
                        access_flags: def.access_flags,
                        is_static,
                        annotations,
                    });
                }
            }
            if !infos.is_empty() {
                host.dex_fields.insert(class.descriptor.clone(), infos);
            }
        }
        // Declared methods per class (fork milestone 19),
        // backing `Class.getDeclaredMethod(s)` reflection.
        for class in &dex.classes {
            if is_boot_classpath(&class.descriptor) {
                continue;
            }
            let mut infos = Vec::new();
            for em in class.direct_methods.iter().chain(class.virtual_methods.iter())
            {
                let Some(mid) = dex.methods.get(em.method_idx as usize) else {
                    continue;
                };
                infos.push(crate::android::hle::DexMethodInfo {
                    method_idx: em.method_idx,
                    name: mid.name.clone(),
                    params: mid.proto.parameters.clone(),
                    ret: mid.proto.return_type.clone(),
                    access_flags: em.access_flags,
                });
            }
            if !infos.is_empty() {
                host.dex_methods.insert(class.descriptor.clone(), infos);
            }
        }
        // Annotation element defaults (fork milestone 19).
        for (type_desc, elems) in &dex.annotation_defaults {
            host.annotation_defaults.insert(
                type_desc.clone(),
                elems
                    .iter()
                    .map(|(n, v)| (n.clone(), dex_ann_value(&dex, v)))
                    .collect(),
            );
        }
        // Class-level annotations (fork milestone 19).
        for (desc, anns) in &dex.class_annotations {
            host.class_annotations.insert(
                desc.clone(),
                anns.iter()
                    .map(|a| crate::android::hle::DexAnnotation {
                        type_desc: a.type_desc.clone(),
                        elements: a
                            .elements
                            .iter()
                            .map(|(n, v)| (n.clone(), dex_ann_value(&dex, v)))
                            .collect(),
                    })
                    .collect(),
            );
        }
        Self {
            dex,
            host,
            stack: Vec::new(),
            result: Value::Int(0),
            halted: false,
            halt_reason: None,
            steps: 0,
            initialized: std::collections::HashSet::new(),
            initializing: std::collections::HashSet::new(),
            draining_view_inits: false,
            draining_sync_inits: false,
            draining_db_callbacks: false,
        }
    }

    pub fn call_method(&mut self, class: &str, name: &str, args: &[Value]) -> Result<()> {
        // Entering a class's code from the host is an active use:
        // run its <clinit> first (milestone 8).
        self.ensure_initialized(class)?;
        if self.halted {
            return Ok(());
        }
        let method = self
            .dex
            .find_method(class, name)
            .ok_or_else(|| AndroidError::Vm(format!("method not found: {class}->{name}")))?;
        let method_idx = method.method_idx;
        let code = method
            .code
            .clone()
            .ok_or_else(|| AndroidError::Vm(format!("no code for {class}->{name}")))?;
        self.push_frame(method_idx, code, args, 0)?;
        self.halted = false;
        self.halt_reason = None;
        Ok(())
    }

    /// Run `class`'s static initializer exactly once, on first
    /// active use (milestone 8): `new-instance`, a static method
    /// call, a static field access, or a host entry point (Activity
    /// launch, `call_method`). Superclasses initialize first, as in
    /// ART. The class def's `static_values` (compile-time constant
    /// initializers) are applied before `<clinit>` runs, matching
    /// the DEX model where both describe the class's initial state.
    ///
    /// Re-entrancy follows ART's same-thread rule: a class whose
    /// initializer is already running further up the stack is treated
    /// as initialized for the nested request, so a `<clinit>` that
    /// touches its own class's statics proceeds instead of
    /// deadlocking or re-running. Framework classes (not in the DEX)
    /// have nothing to run. A fault inside `<clinit>` halts the VM
    /// with the reason recorded (ART would surface
    /// `ExceptionInInitializerError`; the halt report keeps the
    /// underlying cause visible).
    pub fn ensure_initialized(&mut self, class: &str) -> Result<()> {
        if self.initialized.contains(class) || self.initializing.contains(class) {
            return Ok(());
        }
        // Boot-classpath classes are born initialised; an APK may
        // bundle a synthetic shadow def for one (fork milestone
        // 18), whose <clinit> must never run — see
        // `is_boot_classpath`.
        if is_boot_classpath(class) {
            return Ok(());
        }
        let Some(def) = self.dex.class_def(class).cloned() else {
            return Ok(());
        };
        if let Some(sup) = def.superclass.clone() {
            self.ensure_initialized(&sup)?;
            if self.halted {
                return Ok(());
            }
        }
        self.initializing.insert(class.to_string());

        // Constant initializers first (they describe fields <clinit>
        // code may then overwrite).
        for (i, val) in def.static_values.iter().enumerate() {
            if let Some(&fidx) = def.static_fields.get(i) {
                if let Some(v) = self.encoded_static_value(val) {
                    self.host.set_static(fidx, v);
                }
            }
        }

        let clinit = def.direct_methods.iter().find(|m| {
            self.dex
                .methods
                .get(m.method_idx as usize)
                .is_some_and(|id| id.name == "<clinit>")
        });
        if let Some(em) = clinit.cloned() {
            if let Some(code) = em.code.clone() {
                let depth = self.stack.len();
                self.push_frame(em.method_idx, code, &[], 0)?;
                // If a fault escapes <clinit>, the handler lookup in
                // the frame below must run at the instruction that
                // triggered initialization — that frame's pc still
                // points at it (it has not advanced yet).
                if self.stack.len() >= 2 {
                    let caller_pc = self.stack[self.stack.len() - 2].pc;
                    if let Some(top) = self.stack.last_mut() {
                        top.invoke_pc = caller_pc;
                    }
                }
                let mut budget: u64 = 0;
                while self.stack.len() > depth && !self.halted {
                    match self.step() {
                        Ok(_) => {}
                        Err(e) => {
                            self.halted = true;
                            if self.halt_reason.is_none() {
                                self.halt_reason = Some(format!(
                                    "<clinit> of {} failed: {e}",
                                    crate::android::hle::dotted_name(class)
                                ));
                            }
                            break;
                        }
                    }
                    budget += 1;
                    if budget > 1_000_000 {
                        self.halted = true;
                        self.halt_reason = Some(format!(
                            "<clinit> of {} did not terminate",
                            crate::android::hle::dotted_name(class)
                        ));
                        break;
                    }
                }
                // Milestone 15 (found launching a third-party APK): a
                // <clinit> that runs to completion on an otherwise
                // empty stack leaves `halted` set by pop_frame's
                // empty-stack stop, with no halt reason. That benign
                // stop is not a failure — clear it, or callers that
                // check `halted` after initialization (the activity
                // launcher, the superclass chain above) would abandon
                // the launch / skip the subclass initializer.
                if self.halt_reason.is_none() && self.stack.len() == depth {
                    self.halted = false;
                }
            }
        }
        self.initializing.remove(class);
        self.initialized.insert(class.to_string());
        Ok(())
    }

    /// Run the queued inflation constructors (fork milestone 17).
    ///
    /// When the host inflates a compiled layout, views whose
    /// class the app's DEX defines are queued in
    /// `host.pending_view_inits` — on a real device,
    /// `LayoutInflater` runs each widget's
    /// `(Context, AttributeSet)` constructor reflectively during
    /// inflation, and the class's own methods rely on the fields
    /// it initialises. The drain runs synchronously at the invoke
    /// boundary where inflation happened (the caller continues on
    /// the same stack right after), executing each constructor
    /// re-entrantly the way `ensure_initialized` runs `<clinit>`.
    /// A constructor that faults halts the VM with the fault —
    /// the same outcome as a crashing widget constructor on a
    /// device, unless the app's own code catches it on the way
    /// out (the handler search sees the real stack).
    fn drain_view_inits(&mut self) {
        if self.draining_view_inits || self.host.pending_view_inits.is_empty() {
            return;
        }
        self.draining_view_inits = true;
        while !self.host.pending_view_inits.is_empty() && !self.halted {
            let batch = std::mem::take(&mut self.host.pending_view_inits);
            for (view, set) in batch {
                if self.halted {
                    break;
                }
                self.run_view_init(view, set);
            }
        }
        self.draining_view_inits = false;
    }

    /// Execute one inflated view's constructor (see
    /// `drain_view_inits`). Constructor selection mirrors
    /// `LayoutInflater`: `(Context, AttributeSet)` first, then
    /// the three-argument form with a zero default style, then
    /// `(Context)`. Views whose class has no such constructor
    /// (or is not in the DEX at all) are skipped — the host's
    /// model of the widget stands.
    fn run_view_init(&mut self, view: Value, set: Value) {
        let Some(class) = self.host.class_of(view) else {
            return;
        };
        if self.dex.class_def(&class).is_none() {
            return;
        }
        const FORMS: [&[&str]; 3] = [
            &["Landroid/content/Context;", "Landroid/util/AttributeSet;"],
            &[
                "Landroid/content/Context;",
                "Landroid/util/AttributeSet;",
                "I",
            ],
            &["Landroid/content/Context;"],
        ];
        let mut found: Option<(u32, usize)> = None;
        for (form, params) in FORMS.iter().enumerate() {
            for (i, m) in self.dex.methods.iter().enumerate() {
                if m.class == class
                    && m.name == "<init>"
                    && m.proto.parameters.iter().map(|s| s.as_str()).collect::<Vec<_>>()
                        == *params
                {
                    found = Some((i as u32, form));
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        let Some((midx, form)) = found else { return };
        let Some(code) = find_encoded(&self.dex, midx).and_then(|em| em.code.clone())
        else {
            return;
        };
        let _ = self.ensure_initialized(&class);
        if self.halted {
            return;
        }
        let ctx = self
            .host
            .activity_stack
            .last()
            .map(|s| s.activity)
            .or(self.host.application)
            .unwrap_or(Value::Obj(0));
        if ctx == Value::Obj(0) {
            return;
        }
        let mut args = vec![view, ctx];
        if form != 2 {
            args.push(set);
        }
        if form == 1 {
            args.push(Value::Int(0));
        }
        let depth = self.stack.len();
        if self.push_frame(midx, code, &args, 0).is_err() {
            return;
        }
        let mut budget: u64 = 0;
        while self.stack.len() > depth && !self.halted {
            match self.step() {
                Ok(_) => {}
                Err(e) => {
                    self.halted = true;
                    if self.halt_reason.is_none() {
                        self.halt_reason = Some(format!(
                            "inflation constructor of {} failed: {e}",
                            crate::android::hle::dotted_name(&class)
                        ));
                    }
                    break;
                }
            }
            budget += 1;
            if budget > 1_000_000 {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "inflation constructor of {} did not terminate",
                    crate::android::hle::dotted_name(&class)
                ));
                break;
            }
        }
        // The benign empty-stack stop (see `ensure_initialized`):
        // a constructor that ran to completion is not a failure.
        if self.halt_reason.is_none() && self.stack.len() == depth {
            self.halted = false;
        }
    }

    /// Run the constructors queued by host factories (fork
    /// milestone 17, generalised in 18): the host allocates each
    /// instance and queues `(class, instance, params, args)` in
    /// `pending_sync_inits`; the matching constructor must have
    /// run before the caller uses the instance — that is both
    /// `ServiceLoader`'s contract for its providers and
    /// `Constructor.newInstance`'s for reflective construction
    /// (AndroidX's `PreferenceInflater` above all). Same
    /// re-entrant pattern as `drain_view_inits`. A class with no
    /// DEX constructor of the queued signature is skipped (its
    /// instance stands as allocated).
    fn drain_sync_inits(&mut self) {
        if self.draining_sync_inits || self.host.pending_sync_inits.is_empty() {
            return;
        }
        self.draining_sync_inits = true;
        while let Some((class, instance, params, args)) =
            self.host.pending_sync_inits.pop_front()
        {
            if self.halted {
                break;
            }
            self.run_sync_init(&class, instance, &params, &args);
        }
        self.draining_sync_inits = false;
    }

    /// Execute one queued `<init>` (see `drain_sync_inits`).
    /// `params` selects the overload by exact descriptor match;
    /// `args` are the constructor's arguments after `this`
    /// (reflection passes only reference values — primitives are
    /// boxed at that boundary — so no wide-pair handling is
    /// needed here).
    fn run_sync_init(
        &mut self,
        class: &str,
        instance: Value,
        params: &[String],
        args: &[Value],
    ) {
        let mut found: Option<u32> = None;
        for (i, m) in self.dex.methods.iter().enumerate() {
            if m.class == class && m.name == "<init>" && m.proto.parameters == params {
                found = Some(i as u32);
                break;
            }
        }
        let Some(midx) = found else { return };
        let Some(code) = find_encoded(&self.dex, midx).and_then(|em| em.code.clone())
        else {
            return;
        };
        let _ = self.ensure_initialized(class);
        if self.halted {
            return;
        }
        let depth = self.stack.len();
        let mut frame_args = Vec::with_capacity(args.len() + 1);
        frame_args.push(instance);
        frame_args.extend_from_slice(args);
        if self.push_frame(midx, code, &frame_args, 0).is_err() {
            return;
        }
        let mut budget: u64 = 0;
        while self.stack.len() > depth && !self.halted {
            match self.step() {
                Ok(_) => {}
                Err(e) => {
                    self.halted = true;
                    if self.halt_reason.is_none() {
                        self.halt_reason = Some(format!(
                            "queued constructor of {} failed: {e}",
                            crate::android::hle::dotted_name(class)
                        ));
                    }
                    break;
                }
            }
            budget += 1;
            if budget > 1_000_000 {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "queued constructor of {} did not terminate",
                    crate::android::hle::dotted_name(class)
                ));
                break;
            }
        }
        if self.halt_reason.is_none() && self.stack.len() == depth {
            self.halted = false;
        }
    }

    /// Run the `SQLiteOpenHelper` lifecycle callbacks queued by
    /// the HLE `getWritableDatabase` (fork milestone 19): the
    /// same bounded pattern as `drain_sync_inits` — each callback
    /// is a DEX method on the app's helper subclass, pushed above
    /// the current stack and stepped to completion, so the
    /// database the caller is about to use has really been
    /// created/upgraded/opened. A callback that faults leaves the
    /// halt in place: on a real device an exception escaping
    /// `onCreate` crashes the app the same way.
    fn drain_db_callbacks(&mut self) {
        if self.draining_db_callbacks || self.host.pending_db_callbacks.is_empty() {
            return;
        }
        self.draining_db_callbacks = true;
        while let Some(cb) = self.host.pending_db_callbacks.pop_front() {
            if self.halted {
                break;
            }
            self.run_db_callback(&cb);
        }
        self.draining_db_callbacks = false;
    }

    fn run_db_callback(&mut self, cb: &crate::android::hle::DbCallback) {
        use crate::android::hle::DbCallbackKind;
        const DB_CLASS: &str = "Landroid/database/sqlite/SQLiteDatabase;";
        let (name, params, args): (&str, &[&str], Vec<Value>) = match cb.kind {
            DbCallbackKind::Configure => {
                ("onConfigure", &[DB_CLASS][..], vec![cb.helper, cb.db])
            }
            DbCallbackKind::Create => {
                ("onCreate", &[DB_CLASS][..], vec![cb.helper, cb.db])
            }
            DbCallbackKind::Upgrade(old, new) => (
                "onUpgrade",
                &[DB_CLASS, "I", "I"][..],
                vec![cb.helper, cb.db, Value::Int(old), Value::Int(new)],
            ),
            DbCallbackKind::Downgrade(old, new) => (
                "onDowngrade",
                &[DB_CLASS, "I", "I"][..],
                vec![cb.helper, cb.db, Value::Int(old), Value::Int(new)],
            ),
            DbCallbackKind::Open => {
                ("onOpen", &[DB_CLASS][..], vec![cb.helper, cb.db])
            }
        };
        let Some((midx, code)) = self.dex_body_for(cb.helper, name, params, "V") else {
            // No DEX body: onConfigure/onOpen default to no-ops in
            // the framework, which a skip matches. onCreate is
            // abstract and onUpgrade's framework default throws —
            // a helper reaching here without one is an app bug
            // Android would surface, so surface it.
            if matches!(
                cb.kind,
                DbCallbackKind::Create
                    | DbCallbackKind::Upgrade(..)
                    | DbCallbackKind::Downgrade(..)
            ) {
                self.halted = true;
                if self.halt_reason.is_none() {
                    self.halt_reason = Some(format!(
                        "SQLiteOpenHelper.{name} is not implemented by {}",
                        crate::android::hle::dotted_name(
                            &self.host.class_of(cb.helper).unwrap_or_default()
                        )
                    ));
                }
            }
            return;
        };
        let depth = self.stack.len();
        if self.push_frame(midx, code, &args, 0).is_err() {
            return;
        }
        let mut budget: u64 = 0;
        while self.stack.len() > depth && !self.halted {
            match self.step() {
                Ok(_) => {}
                Err(e) => {
                    self.halted = true;
                    if self.halt_reason.is_none() {
                        self.halt_reason = Some(format!(
                            "SQLiteOpenHelper.{name} failed: {e}"
                        ));
                    }
                    break;
                }
            }
            budget += 1;
            if budget > 1_000_000 {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "SQLiteOpenHelper.{name} did not terminate"
                ));
                break;
            }
        }
        // The benign empty-stack stop (see `ensure_initialized`).
        if self.halt_reason.is_none() && self.stack.len() == depth {
            self.halted = false;
        }
        // Android stamps the helper's version onto the database
        // once a version callback has completed (and only then —
        // the callback itself may setVersion() an intermediate
        // base version and migrate upward on its own, as
        // uhabits' opener does).
        if self.halt_reason.is_none()
            && matches!(
                cb.kind,
                DbCallbackKind::Create
                    | DbCallbackKind::Upgrade(..)
                    | DbCallbackKind::Downgrade(..)
            )
        {
            if let (Some(name), Some(version)) = (
                self.host.database_name_of(cb.db),
                self.host.helper_version_of(cb.helper),
            ) {
                if let Some(store) = self.host.databases.get_mut(&name) {
                    store.version = version;
                }
            }
        }
    }

    /// Convert a `static_values` entry into a runtime value. Only
    /// the constant kinds a static field initializer can hold are
    /// materialized; type/method/array constants are skipped (they
    /// have no field representation here).
    fn encoded_static_value(&mut self, val: &crate::android::dex::EncodedValue) -> Option<Value> {
        use crate::android::dex::EncodedValue as EV;
        Some(match val {
            EV::Str(idx) => {
                let s = self.dex.string(*idx)?.to_string();
                self.host.alloc_string(s)
            }
            EV::Int(i) => Value::Int(*i),
            EV::Long(l) => Value::Wide(*l),
            EV::Byte(b) => Value::Int(*b as i32),
            EV::Short(s) => Value::Int(*s as i32),
            EV::Char(c) => Value::Int(*c as i32),
            EV::Boolean(b) => Value::Int(if *b { 1 } else { 0 }),
            EV::Float(f) => Value::Int(f.to_bits() as i32),
            EV::Double(d) => Value::Wide(d.to_bits() as i64),
            EV::Null => Value::Obj(0),
            _ => return None,
        })
    }

    /// Trigger class initialization from inside `execute` (frame
    /// `frame_idx` is about to touch `class`). Returns false when
    /// the instruction must NOT proceed: the VM halted inside
    /// `<clinit>`, or an exception from `<clinit>` was dispatched
    /// into this very frame (its pc no longer points at the
    /// instruction, it points at the handler).
    fn init_class_for(&mut self, frame_idx: usize, class: &str) -> Result<bool> {
        if self.initialized.contains(class) || self.initializing.contains(class) {
            return Ok(true);
        }
        if self.dex.class_def(class).is_none() {
            return Ok(true);
        }
        let pc_before = self.stack[frame_idx].pc;
        self.ensure_initialized(class)?;
        if self.halted {
            return Ok(false);
        }
        match self.stack.get(frame_idx) {
            Some(f) => Ok(f.pc == pc_before),
            None => Ok(false),
        }
    }

    fn push_frame(
        &mut self,
        method_idx: u32,
        code: CodeItem,
        args: &[Value],
        invoke_pc: usize,
    ) -> Result<()> {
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
            invoke_pc,
            pending_exc: None,
            return_override: None,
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
        match self.execute(frame_idx, insn) {
            Ok(()) => Ok(!self.halted && !self.stack.is_empty()),
            // A DEX exception raised by the instruction: materialize
            // the exception object and run it through the try/catch
            // tables. The faulting frame's pc still points at the
            // faulting instruction, which is exactly the address the
            // handler lookup needs.
            Err(AndroidError::Throw { class, message }) => {
                let exc = self.host.alloc_exception(&class, Some(message));
                Ok(self.dispatch_exception(exc))
            }
            Err(e) => Err(e),
        }
    }

    /// Pop the top frame, applying its `return_override` (if any) to
    /// the call result, and halt when the stack empties.
    fn pop_frame(&mut self) {
        if let Some(frame) = self.stack.pop() {
            if let Some(v) = frame.return_override {
                self.result = v;
            }
        }
        if self.stack.is_empty() {
            self.halted = true;
        }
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
        // Class-initialization triggers (milestone 8): the first
        // active use of a DEX class — instantiation or a static field
        // access — runs its <clinit> before the instruction itself
        // executes. (Static *method* calls trigger in
        // `do_invoke_with_regs`.) When initialization diverts control
        // (halt, or an exception dispatched into this frame's
        // handler), the instruction does not proceed.
        match op {
            opcodes::NEW_INSTANCE => {
                let ty = self
                    .dex
                    .types
                    .get(insn.b as usize)
                    .cloned()
                    .unwrap_or_default();
                if !self.init_class_for(frame_idx, &ty)? {
                    return Ok(());
                }
            }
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
            | opcodes::SPUT_SHORT => {
                if let Some(f) = self.dex.fields.get(insn.b as usize) {
                    let class = f.class.clone();
                    if !self.init_class_for(frame_idx, &class)? {
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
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
            opcodes::MOVE_EXCEPTION => {
                // The exception dispatch deposited the caught object in
                // the frame; reading it does not clear it (matching
                // ART, where the pending exception stays current until
                // the next throw).
                let exc = self
                    .stack
                    .get(frame_idx)
                    .and_then(|f| f.pending_exc)
                    .unwrap_or(Value::Obj(0));
                self.set_reg(frame_idx, insn.a, exc)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::MONITOR_ENTER | opcodes::MONITOR_EXIT => {
                // Single-threaded VM (fork milestone 10): there is
                // no contention to model, so acquiring/releasing a
                // monitor is a no-op — but the operand is still
                // validated, because ART throws NullPointerException
                // for `synchronized (null)` and for a monitor-exit
                // without a matching enter on a null reference. This
                // is what makes `synchronized` blocks and methods in
                // ordinary code run instead of halting on an
                // unimplemented opcode.
                let v = self.reg(frame_idx, insn.a)?;
                if is_null(v) {
                    return Err(npe_throw("monitor operation on a null reference"));
                }
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::THROW => {
                let exc = self.reg(frame_idx, insn.a)?;
                if is_null(exc) {
                    return Err(npe_throw("throw with null exception"));
                }
                // Dispatch sets the pc (handler) or halts (uncaught);
                // do not advance past the throw either way.
                self.dispatch_exception(exc);
            }
            opcodes::PACKED_SWITCH | opcodes::SPARSE_SWITCH => {
                self.exec_switch(frame_idx, &insn)?;
            }
            opcodes::RETURN_VOID => {
                self.pop_frame();
            }
            opcodes::RETURN | opcodes::RETURN_OBJECT => {
                self.result = self.reg(frame_idx, insn.a)?;
                self.pop_frame();
            }
            opcodes::RETURN_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                self.result = Value::Wide(w);
                self.pop_frame();
            }
            opcodes::CONST_WIDE_16
            | opcodes::CONST_WIDE_32
            | opcodes::CONST_WIDE
            | opcodes::CONST_WIDE_HIGH16 => {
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
            opcodes::CONST_CLASS => {
                // format 21c: vA = the Class object for type@BBBB.
                // A class literal does not initialize the class (the
                // JVM/ART rule), so no <clinit> trigger here — but
                // ordinary code passes the result straight into
                // `new Intent(ctx, Foo.class)` / `setClass`, which
                // read the descriptor back off the object (milestone
                // 9). Before this arm existed, const-class halted the
                // VM as an unimplemented opcode.
                let ty = self
                    .dex
                    .types
                    .get(insn.b as usize)
                    .cloned()
                    .unwrap_or_default();
                let obj = self.host.alloc_class(ty);
                self.set_reg(frame_idx, insn.a, obj)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CONST_METHOD_HANDLE => {
                // format 21c: vA = a MethodHandle object for
                // method_handle@BBBB (fork milestone 13). The object
                // records the handle kind and its field/method index;
                // `invoke-polymorphic` dispatches through it.
                let Some(handle) = self.dex.method_handles.get(insn.b as usize) else {
                    return Err(AndroidError::Vm(format!(
                        "bad method handle idx {}",
                        insn.b
                    )));
                };
                let (kind, target) = (handle.kind, handle.field_or_method_idx);
                let obj = self.host.alloc_method_handle(kind, target);
                self.set_reg(frame_idx, insn.a, obj)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CONST_METHOD_TYPE => {
                // format 21c: vA = a MethodType object for
                // proto@BBBB (fork milestone 13).
                let Some(proto) = self.dex.protos.get(insn.b as usize).cloned() else {
                    return Err(AndroidError::Vm(format!(
                        "bad proto idx {}",
                        insn.b
                    )));
                };
                let obj = self.host.alloc_method_type(proto);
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
                // format 21c: vA = object, BBBB = type idx. Null passes;
                // a failed check raises a catchable ClassCastException
                // through the milestone-4 machinery (milestone 5).
                let v = self.reg(frame_idx, insn.a)?;
                if !is_null(v) {
                    let target = self
                        .dex
                        .types
                        .get(insn.b as usize)
                        .cloned()
                        .unwrap_or_default();
                    if !self.value_is_instance(v, &target) {
                        // The source renders as its runtime type —
                        // for an array with a recorded component, the
                        // real array type (milestone 13), not the
                        // generic "array" of earlier milestones.
                        let src = if self.host.is_array_ref(v) {
                            match self.host.array_component(v) {
                                Some(comp) => java_type_name(&format!("[{comp}")),
                                None => "array".to_string(),
                            }
                        } else {
                            crate::android::hle::dotted_name(
                                &self.host.class_of(v).unwrap_or_default(),
                            )
                        };
                        return Err(AndroidError::Throw {
                            class: "Ljava/lang/ClassCastException;".into(),
                            message: format!(
                                "{src} cannot be cast to {}",
                                java_type_name(&target)
                            ),
                        });
                    }
                }
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::INSTANCE_OF => {
                // format 22c: vA = dest, vB = object, CCCC = type idx.
                let v = self.reg(frame_idx, insn.b)?;
                let target = self
                    .dex
                    .types
                    .get(insn.c as usize)
                    .cloned()
                    .unwrap_or_default();
                let hit = self.value_is_instance(v, &target);
                if std::env::var_os("NEKO_TRACE_REFL").is_some()
                    && target.contains("database/Column")
                {
                    eprintln!(
                        "[refl-trace] instance-of {target}: value class = {:?} -> {hit}",
                        self.host.class_of(v)
                    );
                }
                self.set_reg(frame_idx, insn.a, Value::Int(if hit { 1 } else { 0 }))?;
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
                // Record the component type (milestone 13): the
                // type operand is the array descriptor; stripping
                // one '[' leaves the component.
                let component = self
                    .dex
                    .types
                    .get(insn.c as usize)
                    .and_then(|d| d.strip_prefix('[').map(str::to_string));
                let arr = self.host.alloc_array_typed(len, fill, component);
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
                if is_null(arr) {
                    return Err(npe_throw("array length of a null reference"));
                }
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
                self.check_array_access(arr, idx)?;
                let v = self.host.array_get(arr, idx).unwrap_or(Value::Int(0));
                self.set_reg(frame_idx, insn.a, narrow_array_value(op, v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::AGET_WIDE => {
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                self.check_array_access(arr, idx)?;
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
                self.check_array_access(arr, idx)?;
                // `aput-object` into an array with a recorded
                // reference component performs the runtime store
                // check (milestone 13): a value that is not an
                // instance of the component type raises a catchable
                // ArrayStoreException, as ART does. Untracked arrays
                // and primitive components (impossible for
                // aput-object in verified code) skip the check.
                if op == opcodes::APUT_OBJECT && !is_null(val) {
                    if let Some(comp) = self.host.array_component(arr) {
                        if !is_primitive_desc(&comp) && !self.value_is_instance(val, &comp) {
                            let src = match self.host.class_of(val) {
                                Some(c) => java_type_name(&c),
                                None if self.host.is_array_ref(val) => self
                                    .host
                                    .array_component(val)
                                    .map(|c| java_type_name(&format!("[{c}")))
                                    .unwrap_or_else(|| "array".to_string()),
                                None => "java.lang.Object".to_string(),
                            };
                            return Err(AndroidError::Throw {
                                class: "Ljava/lang/ArrayStoreException;".into(),
                                message: format!(
                                    "{src} cannot be stored in an array of type {}",
                                    java_type_name(&format!("[{comp}"))
                                ),
                            });
                        }
                    }
                }
                let _ = self.host.array_set(arr, idx, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::APUT_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                let arr = self.reg(frame_idx, insn.b)?;
                let idx = self.reg(frame_idx, insn.c)?.as_int();
                self.check_array_access(arr, idx)?;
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
            opcodes::ADD_FLOAT
            | opcodes::SUB_FLOAT
            | opcodes::MUL_FLOAT
            | opcodes::DIV_FLOAT
            | opcodes::REM_FLOAT => {
                // Floats live in single registers as raw IEEE bits.
                // Division by zero yields ±Infinity/NaN, never a throw.
                let lhs = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                let rhs = f32::from_bits(self.reg(frame_idx, insn.c)?.as_int() as u32);
                let v = float_binop(op, lhs, rhs);
                self.set_reg(frame_idx, insn.a, Value::Int(v.to_bits() as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_FLOAT_2ADDR
            | opcodes::SUB_FLOAT_2ADDR
            | opcodes::MUL_FLOAT_2ADDR
            | opcodes::DIV_FLOAT_2ADDR
            | opcodes::REM_FLOAT_2ADDR => {
                let lhs = f32::from_bits(self.reg(frame_idx, insn.a)?.as_int() as u32);
                let rhs = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                let v = float_binop(op - 0x20, lhs, rhs);
                self.set_reg(frame_idx, insn.a, Value::Int(v.to_bits() as i32))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_DOUBLE
            | opcodes::SUB_DOUBLE
            | opcodes::MUL_DOUBLE
            | opcodes::DIV_DOUBLE
            | opcodes::REM_DOUBLE => {
                // Doubles are wide values: the register pair holds the
                // raw IEEE 754 bit pattern.
                let lhs = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                let rhs = f64::from_bits(self.reg_wide(frame_idx, insn.c)? as u64);
                let v = double_binop(op, lhs, rhs);
                self.set_reg_wide(frame_idx, insn.a, v.to_bits() as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::ADD_DOUBLE_2ADDR
            | opcodes::SUB_DOUBLE_2ADDR
            | opcodes::MUL_DOUBLE_2ADDR
            | opcodes::DIV_DOUBLE_2ADDR
            | opcodes::REM_DOUBLE_2ADDR => {
                let lhs = f64::from_bits(self.reg_wide(frame_idx, insn.a)? as u64);
                let rhs = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                let v = double_binop(op - 0x20, lhs, rhs);
                self.set_reg_wide(frame_idx, insn.a, v.to_bits() as i64)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CMPL_FLOAT | opcodes::CMPG_FLOAT => {
                let lhs = f32::from_bits(self.reg(frame_idx, insn.b)?.as_int() as u32);
                let rhs = f32::from_bits(self.reg(frame_idx, insn.c)?.as_int() as u32);
                let v = fcmp(lhs as f64, rhs as f64, op == opcodes::CMPG_FLOAT);
                self.set_reg(frame_idx, insn.a, Value::Int(v))?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::CMPL_DOUBLE | opcodes::CMPG_DOUBLE => {
                let lhs = f64::from_bits(self.reg_wide(frame_idx, insn.b)? as u64);
                let rhs = f64::from_bits(self.reg_wide(frame_idx, insn.c)? as u64);
                let v = fcmp(lhs, rhs, op == opcodes::CMPG_DOUBLE);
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
                if is_null(obj) {
                    return Err(npe_throw("field read on a null reference"));
                }
                // Framework value objects (Configuration, milestone
                // 15) carry host-defined field values; the field
                // index resolves through this DEX's field table.
                let v = match self.dex.fields.get(insn.c as usize) {
                    Some(fid) => self
                        .host
                        .framework_field_value(obj, &fid.class, &fid.name)
                        .unwrap_or_else(|| self.host.get_field(obj, insn.c)),
                    None => self.host.get_field(obj, insn.c),
                };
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
                if is_null(obj) {
                    return Err(npe_throw("field write on a null reference"));
                }
                self.host.set_field(obj, insn.c, val);
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::SGET
            | opcodes::SGET_BOOLEAN
            | opcodes::SGET_OBJECT
            | opcodes::SGET_BYTE
            | opcodes::SGET_CHAR
            | opcodes::SGET_SHORT => {
                let static_obj = if op == opcodes::SGET_OBJECT {
                    self.dex.fields.get(insn.b as usize).and_then(|f| {
                        let (c, n) = (f.class.clone(), f.name.clone());
                        self.host.framework_static_object(&c, &n)
                    })
                } else {
                    None
                };
                let v = if op == opcodes::SGET_OBJECT && self.is_system_out(insn.b) {
                    // System.out has no <clinit> here; hand out a PrintStream.
                    self.host.alloc_instance("Ljava/io/PrintStream;".into())
                } else if let Some(o) = static_obj {
                    // A framework singleton served by the host
                    // (WindowInsets.CONSUMED, fork milestone 17).
                    o
                } else if let Some(c) = self.framework_static_int(insn.b) {
                    // A framework class's compile-time constant
                    // (Activity.RESULT_OK, Toast.LENGTH_SHORT, …):
                    // framework classes have no DEX storage here.
                    Value::Int(c)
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
                if is_null(obj) {
                    return Err(npe_throw("field read on a null reference"));
                }
                let w = self.host.get_field(obj, insn.c).as_wide();
                self.set_reg_wide(frame_idx, insn.a, w)?;
                self.stack[frame_idx].pc += insn.size;
            }
            opcodes::IPUT_WIDE => {
                let w = self.reg_wide(frame_idx, insn.a)?;
                let obj = self.reg(frame_idx, insn.b)?;
                if is_null(obj) {
                    return Err(npe_throw("field write on a null reference"));
                }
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
            opcodes::INVOKE_VIRTUAL_RANGE
            | opcodes::INVOKE_SUPER_RANGE
            | opcodes::INVOKE_DIRECT_RANGE
            | opcodes::INVOKE_STATIC_RANGE
            | opcodes::INVOKE_INTERFACE_RANGE => {
                self.do_invoke_range(frame_idx, &insn)?;
            }
            opcodes::INVOKE_CUSTOM => {
                self.exec_invoke_custom(frame_idx, &insn, false)?;
            }
            opcodes::INVOKE_CUSTOM_RANGE => {
                self.exec_invoke_custom(frame_idx, &insn, true)?;
            }
            opcodes::INVOKE_POLYMORPHIC => {
                self.exec_invoke_polymorphic(frame_idx, &insn, false)?;
            }
            opcodes::INVOKE_POLYMORPHIC_RANGE => {
                self.exec_invoke_polymorphic(frame_idx, &insn, true)?;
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
    /// `op` is always the 23x opcode (0x90–0x9a). Division or remainder
    /// by zero raises an `ArithmeticException` (see `AndroidError::Throw`);
    /// whether it is caught or halts the VM is the dispatch's decision.
    fn int_binop(&mut self, op: u8, lhs: i32, rhs: i32) -> Result<i32> {
        let v = match op {
            opcodes::ADD_INT => lhs.wrapping_add(rhs),
            opcodes::SUB_INT => lhs.wrapping_sub(rhs),
            opcodes::MUL_INT => lhs.wrapping_mul(rhs),
            opcodes::DIV_INT => {
                if rhs == 0 {
                    return Err(arith_throw());
                }
                lhs.wrapping_div(rhs)
            }
            opcodes::REM_INT => {
                if rhs == 0 {
                    return Err(arith_throw());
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
    /// remainder by zero raises an `ArithmeticException`.
    fn long_binop(&mut self, op: u8, lhs: i64, rhs: i64, shift_dist: i32) -> Result<i64> {
        let v = match op {
            opcodes::ADD_LONG => lhs.wrapping_add(rhs),
            opcodes::SUB_LONG => lhs.wrapping_sub(rhs),
            opcodes::MUL_LONG => lhs.wrapping_mul(rhs),
            opcodes::DIV_LONG => {
                if rhs == 0 {
                    return Err(arith_throw());
                }
                lhs.wrapping_div(rhs)
            }
            opcodes::REM_LONG => {
                if rhs == 0 {
                    return Err(arith_throw());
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

    /// Validate an array element access: a null array raises
    /// `NullPointerException`, an out-of-range index on a real array
    /// raises `ArrayIndexOutOfBoundsException`. Non-array values keep
    /// the historic lenient behaviour (reads yield 0, writes drop).
    fn check_array_access(&self, arr: Value, idx: i32) -> Result<()> {
        if is_null(arr) {
            return Err(npe_throw("array access on a null reference"));
        }
        if let Some(len) = self.host.array_len(arr) {
            if idx < 0 || idx >= len {
                return Err(aioobe_throw(len, idx));
            }
        }
        Ok(())
    }

    /// Dispatch an exception object through the call stack.
    ///
    /// Searches the top frame's try table for a handler covering
    /// `origin_pc` whose type is the exception's class or one of its
    /// ancestors (see `class_is_a`), falling back to the catch-all
    /// handler. On a match the frame's pc jumps to the handler and the
    /// exception is deposited for `move-exception`. On a miss the
    /// frame is popped and the search retries in the caller at the
    /// popped frame's invoke pc. If no frame handles it, the VM halts
    /// with an `Uncaught exception: <class>: <message>` report.
    ///
    /// Returns whether the VM is still running afterwards.
    fn dispatch_exception(&mut self, exc: Value) -> bool {
        let exc_class = self
            .host
            .exception_class(exc)
            .unwrap_or_else(|| "Ljava/lang/Throwable;".to_string());
        // Debug aid (fork milestone 16): with NEKO_TRACE_EXC set,
        // print the throw-site stack before handler search pops
        // the frames — third-party halt diagnosis needs it.
        if std::env::var_os("NEKO_TRACE_EXC").is_some() {
            eprintln!(
                "[exc-trace] throw {}: {:?}",
                crate::android::hle::dotted_name(&exc_class),
                self.host.exception_message(exc)
            );
            for f in self.stack.iter().rev() {
                if let Some(m) = self.dex.methods.get(f.method_idx as usize) {
                    eprintln!(
                        "[exc-trace]   at {}.{} (pc {})",
                        crate::android::hle::dotted_name(&m.class),
                        m.name,
                        f.pc
                    );
                }
            }
        }
        let mut origin_pc = self.stack.last().map(|f| f.pc).unwrap_or(0);
        loop {
            let Some(top_idx) = self.stack.len().checked_sub(1) else {
                break;
            };
            if let Some(addr) = self.find_handler(top_idx, origin_pc, &exc_class) {
                let top = &mut self.stack[top_idx];
                top.pc = addr;
                top.pending_exc = Some(exc);
                return true;
            }
            let popped = self.stack.pop().expect("frame checked above");
            origin_pc = popped.invoke_pc;
        }
        let dotted = crate::android::hle::dotted_name(&exc_class);
        self.halted = true;
        self.halt_reason = Some(match self.host.exception_message(exc) {
            Some(m) if !m.is_empty() => format!("Uncaught exception: {dotted}: {m}"),
            _ => format!("Uncaught exception: {dotted}"),
        });
        false
    }

    /// Find a handler for an exception of class `exc_class` raised at
    /// `pc` in frame `frame_idx`. The first try item covering `pc`
    /// wins; within its handler list, typed handlers are tried in
    /// declaration order, then the catch-all.
    fn find_handler(&self, frame_idx: usize, pc: usize, exc_class: &str) -> Option<usize> {
        let code = &self.stack.get(frame_idx)?.code;
        for t in &code.tries {
            let start = t.start_addr as usize;
            let end = start + t.insn_count as usize;
            if pc < start || pc >= end {
                continue;
            }
            let handler = code.handlers.get(t.handler)?;
            for (type_idx, addr) in &handler.typed {
                if let Some(want) = self.dex.types.get(*type_idx as usize) {
                    if self.class_is_a(exc_class, want) {
                        return Some(*addr as usize);
                    }
                }
            }
            if let Some(addr) = handler.catch_all {
                return Some(addr as usize);
            }
            // This try item covers pc but has no matching handler; per
            // the DEX spec no other try item is consulted.
            return None;
        }
        None
    }

    /// Is `sub` assignable to `sup`? Walks the superclass chain —
    /// DEX `super_class_idx` for classes defined in this DEX plus the
    /// built-in parent table for framework classes — and, when `sup`
    /// is an interface, the interface closure of every class on that
    /// chain (DEX-declared `interfaces_off` type lists plus the
    /// built-in interface table). Used by exception-handler matching,
    /// `instance-of`, and `check-cast` (milestone 5).
    pub(crate) fn class_is_a(&self, sub: &str, sup: &str) -> bool {
        // Every reference type is an Object.
        if sup == "Ljava/lang/Object;" {
            return true;
        }
        if self.super_chain_contains(sub, sup) {
            return true;
        }
        // Check the interfaces of `sub` and of each superclass.
        // This walk used to be gated on `sup` being a *known*
        // interface, which silently failed casts to framework
        // interfaces the builtin table does not list (fork
        // milestone 19: `android.view.Window$Callback`, reached
        // through AppCompat's `WindowCallbackWrapper`). The
        // walk itself is exact — it compares descriptors — so
        // an ordinary class target simply never matches an
        // interface entry.
        let mut cur = Some(sub.to_string());
        for _ in 0..128 {
            let Some(c) = cur else { break };
            for iface in self.interfaces_of(&c) {
                if self.interface_is_a(&iface, sup, 0) {
                    return true;
                }
            }
            cur = self.parent_of(&c);
        }
        false
    }

    /// Superclass-chain membership only (no interface logic).
    fn super_chain_contains(&self, sub: &str, sup: &str) -> bool {
        let mut cur = sub.to_string();
        for _ in 0..128 {
            if cur == sup {
                return true;
            }
            match self.parent_of(&cur) {
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    }

    /// Is `iface` the same interface as `target` or a subinterface of
    /// it? An interface's own "superclass" slot in the DEX names
    /// `java.lang.Object`, so subinterface relations come from the
    /// interface's own declared interface list.
    fn interface_is_a(&self, iface: &str, target: &str, depth: usize) -> bool {
        if iface == target {
            return true;
        }
        if depth > 16 {
            return false;
        }
        self.interfaces_of(iface)
            .iter()
            .any(|parent| self.interface_is_a(parent, target, depth + 1))
    }

    /// Interfaces directly declared by a class: the DEX class def's
    /// interface list when the class is in this DEX, plus the built-in
    /// table for well-known classes.
    fn interfaces_of(&self, class: &str) -> Vec<String> {
        let mut out: Vec<String> = builtin_interfaces(class)
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(def) = self.dex.class_def(class) {
            for i in &def.interfaces {
                if !out.contains(i) {
                    out.push(i.clone());
                }
            }
        }
        out
    }

    fn parent_of(&self, class: &str) -> Option<String> {
        // A boot-classpath class's parent comes from the builtin
        // framework table, never from an APK-bundled shadow def
        // (fork milestone 18).
        if !is_boot_classpath(class) {
            if let Some(c) = self.dex.classes.iter().find(|c| c.descriptor == class) {
                if let Some(s) = &c.superclass {
                    return Some(s.clone());
                }
            }
        }
        builtin_parent(class).map(|s| s.to_string())
    }

    /// Milestone-5 virtual method resolution: starting at
    /// `start_class`, walk the superclass chain and return the first
    /// declared method matching the reference's name + prototype.
    /// This is how an override in a subclass wins over the base
    /// implementation, and how a method defined only on a base class
    /// is found for a subclass receiver. Returns the encoded method
    /// (whose own method_idx identifies the resolved implementation).
    fn resolve_virtual(
        &self,
        start_class: &str,
        method: &crate::android::dex::MethodId,
    ) -> Option<EncodedMethod> {
        let mut cur = Some(start_class.to_string());
        for _ in 0..128 {
            let c = cur?;
            // Boot-classpath classes have no DEX bodies — an
            // APK-bundled shadow def for one is skipped, and the
            // walk continues along the builtin framework chain
            // (fork milestone 18).
            if !is_boot_classpath(&c) {
                if let Some(def) = self.dex.class_def(&c) {
                    if let Some(em) =
                        self.dex.find_declared_method(def, &method.name, &method.proto)
                    {
                        return Some(em);
                    }
                }
            }
            cur = self.parent_of(&c);
        }
        None
    }

    /// Full virtual/interface dispatch (fork milestone 10): the
    /// class-chain resolution of milestone 5 first — but only a
    /// *concrete* hit ends the search. When the chain yields nothing,
    /// or only an abstract declaration (a class may re-declare an
    /// interface method abstract), the receiver's interface closure
    /// is searched for a *default method*: a concrete method declared
    /// by an interface. This is ART's selection order, and it is what
    /// makes app-defined interfaces with default methods (a Java 8
    /// staple) actually run instead of falling through to the
    /// stub-success path.
    fn resolve_dispatch(
        &self,
        runtime_class: &str,
        method: &crate::android::dex::MethodId,
    ) -> Option<EncodedMethod> {
        let class_hit = self.resolve_virtual(runtime_class, method);
        if let Some(em) = &class_hit {
            if em.code.is_some() && em.access_flags & 0x0400 == 0 {
                return class_hit;
            }
        }
        self.resolve_interface_default(runtime_class, method)
            .or(class_hit)
    }

    /// The receiver's interface closure in search order: walk the
    /// superclass chain from the runtime class upward; at each class,
    /// depth-first over its directly declared interfaces in
    /// declaration order, each interface followed by its own
    /// superinterfaces. Duplicates are dropped (first visit wins).
    fn interface_closure(&self, class: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut cur = Some(class.to_string());
        for _ in 0..128 {
            let Some(c) = cur else { break };
            for iface in self.interfaces_of(&c) {
                self.push_interface(&iface, &mut out, 0);
            }
            cur = self.parent_of(&c);
        }
        out
    }

    fn push_interface(&self, iface: &str, out: &mut Vec<String>, depth: usize) {
        if depth > 32 || out.iter().any(|i| i == iface) {
            return;
        }
        out.push(iface.to_string());
        for parent in self.interfaces_of(iface) {
            self.push_interface(&parent, out, depth + 1);
        }
    }

    /// Search the interface closure for a default (concrete,
    /// non-static) implementation of `method` (fork milestone 10).
    ///
    /// Selection rule (the JVMS "maximally specific superinterface"
    /// rule): a candidate declared by interface I is shadowed by a
    /// candidate declared by interface J when J is a subinterface of
    /// I — the subinterface's redeclaration wins. Among the
    /// unshadowed candidates the first in closure order wins; two
    /// unrelated maximally-specific defaults cannot occur in code
    /// javac accepts (the implementing class must override), so the
    /// tie-break is unreachable for compiled-from-source APKs.
    fn resolve_interface_default(
        &self,
        runtime_class: &str,
        method: &crate::android::dex::MethodId,
    ) -> Option<EncodedMethod> {
        let mut candidates: Vec<(String, EncodedMethod)> = Vec::new();
        for iface in self.interface_closure(runtime_class) {
            if is_boot_classpath(&iface) {
                continue; // shadow def; framework defaults are HLE-side
            }
            let Some(def) = self.dex.class_def(&iface) else {
                continue;
            };
            if let Some(em) = self.dex.find_declared_method(def, &method.name, &method.proto)
            {
                // Only a concrete instance method of the interface is
                // a default; abstract declarations and statics (both
                // can share the name + prototype) don't qualify.
                if em.code.is_some()
                    && em.access_flags & 0x0400 == 0
                    && em.access_flags & 0x0008 == 0
                {
                    candidates.push((iface, em));
                }
            }
        }
        candidates
            .iter()
            .find(|(iface, _)| {
                !candidates
                    .iter()
                    .any(|(other, _)| other != iface && self.interface_is_a(other, iface, 0))
            })
            .map(|(_, em)| em.clone())
    }

    /// `instance-of` semantics for a reference value against a target
    /// type descriptor (milestone 5). Null is never an instance.
    ///
    /// Arrays (fork milestone 13): an array whose component type was
    /// recorded at creation answers by the real Java rules — an
    /// array is an instance of `Object`, `Cloneable`, and
    /// `Serializable`, and of an array type `[T` exactly when its
    /// component type is assignable to `T` (reference components
    /// covariantly, primitive components only identically, nested
    /// arrays recursively). Arrays whose creation path recorded no
    /// component keep the milestone-5 answers (the three supertypes
    /// are true, array targets false). Non-array objects against an
    /// array target are false.
    fn value_is_instance(&self, v: Value, target: &str) -> bool {
        if is_null(v) {
            return false;
        }
        if self.host.is_array_ref(v) {
            return match self.host.array_component(v) {
                Some(component) => self.array_type_is_a(&component, target),
                None => matches!(
                    target,
                    "Ljava/lang/Object;" | "Ljava/lang/Cloneable;" | "Ljava/io/Serializable;"
                ),
            };
        }
        if target.starts_with('[') {
            return false;
        }
        match self.host.class_of(v) {
            Some(rc) => self.class_is_a(&rc, target),
            None => false,
        }
    }

    /// Is an array with component descriptor `component` an instance
    /// of `target`? (fork milestone 13; see `value_is_instance`).
    fn array_type_is_a(&self, component: &str, target: &str) -> bool {
        match target {
            "Ljava/lang/Object;" | "Ljava/lang/Cloneable;" | "Ljava/io/Serializable;" => {
                true
            }
            _ if target.starts_with('[') => {
                self.component_is_a(component, &target[1..])
            }
            _ => false,
        }
    }

    /// Component-to-component assignability between two type
    /// descriptors (fork milestone 13): primitives only to
    /// themselves, a primitive never to or from a reference, and
    /// reference descriptors (classes or arrays) by
    /// `type_desc_is_a`.
    fn component_is_a(&self, src: &str, dst: &str) -> bool {
        let src_prim = is_primitive_desc(src);
        let dst_prim = is_primitive_desc(dst);
        match (src_prim, dst_prim) {
            (true, true) => src == dst,
            (false, false) => self.type_desc_is_a(src, dst),
            _ => false,
        }
    }

    /// Assignability between two reference type descriptors, either
    /// of which may be an array descriptor (fork milestone 13).
    fn type_desc_is_a(&self, src: &str, dst: &str) -> bool {
        if src == dst {
            return true;
        }
        if let Some(src_comp) = src.strip_prefix('[') {
            // The source is an array type.
            if let Some(dst_comp) = dst.strip_prefix('[') {
                return self.component_is_a(src_comp, dst_comp);
            }
            return matches!(
                dst,
                "Ljava/lang/Object;" | "Ljava/lang/Cloneable;" | "Ljava/io/Serializable;"
            );
        }
        if dst.starts_with('[') {
            return false;
        }
        self.class_is_a(src, dst)
    }

    /// Call a method resolved through the hierarchy starting at
    /// `start_class` (name + prototype match, walking superclasses).
    /// Used by the runtime's Activity launch path to reach an
    /// `onCreate` override (milestone 5).
    pub fn call_resolved(
        &mut self,
        start_class: &str,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> Result<()> {
        let proto = crate::android::dex::ProtoId {
            shorty: String::new(),
            return_type: ret.to_string(),
            parameters: params.iter().map(|s| s.to_string()).collect(),
        };
        let probe = crate::android::dex::MethodId {
            class: start_class.to_string(),
            proto,
            name: name.to_string(),
        };
        let em = self
            .resolve_virtual(start_class, &probe)
            .ok_or_else(|| {
                AndroidError::Vm(format!("method not found: {start_class}->{name}"))
            })?;
        let code = em
            .code
            .clone()
            .ok_or_else(|| AndroidError::Vm(format!("no code for {start_class}->{name}")))?;
        self.push_frame(em.method_idx, code, args, 0)?;
        self.halted = false;
        self.halt_reason = None;
        Ok(())
    }

    /// Execute `packed-switch` / `sparse-switch`. Payload layouts
    /// (code units, at `pc + insn.b`):
    /// packed: ident 0x0100, size, first_key (i32), then size i32
    /// targets relative to the switch pc; key k uses target k-first_key.
    /// sparse: ident 0x0200, size, size i32 keys (sorted), then size
    /// i32 targets relative to the switch pc.
    /// No matching case falls through to the next instruction.
    fn exec_switch(&mut self, frame_idx: usize, insn: &Insn) -> Result<()> {
        let key = self.reg(frame_idx, insn.a)?.as_int();
        let pc = self.stack[frame_idx].pc;
        let base = (pc as i32 + insn.b as i32) as usize;
        let insns = self.stack[frame_idx].code.insns.clone();
        let rd = |i: usize| -> Result<u16> {
            insns
                .get(base + i)
                .copied()
                .ok_or_else(|| AndroidError::Vm("switch payload out of range".into()))
        };
        let rd32 = |i: usize| -> Result<i32> {
            Ok((rd(i)? as u32 | ((rd(i + 1)? as u32) << 16)) as i32)
        };
        let ident = rd(0)?;
        let size = rd(1)? as usize;
        let mut target: Option<i32> = None;
        match insn.op {
            opcodes::PACKED_SWITCH => {
                if ident != 0x0100 {
                    return Err(AndroidError::Vm("packed-switch: bad payload ident".into()));
                }
                let first_key = rd32(2)?;
                let idx = key as i64 - first_key as i64;
                if idx >= 0 && (idx as usize) < size {
                    target = Some(rd32(4 + idx as usize * 2)?);
                }
            }
            opcodes::SPARSE_SWITCH => {
                if ident != 0x0200 {
                    return Err(AndroidError::Vm("sparse-switch: bad payload ident".into()));
                }
                // Keys are sorted ascending; a linear scan is fine at
                // the sizes this VM targets.
                for i in 0..size {
                    if rd32(2 + i * 2)? == key {
                        target = Some(rd32(2 + size * 2 + i * 2)?);
                        break;
                    }
                }
            }
            _ => unreachable!(),
        }
        match target {
            Some(off) => {
                self.stack[frame_idx].pc = (pc as i32 + off) as usize;
            }
            None => {
                self.stack[frame_idx].pc += insn.size;
            }
        }
        Ok(())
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
        // Record the component type (milestone 13), as in new-array.
        let component = self
            .dex
            .types
            .get(type_idx as usize)
            .and_then(|d| d.strip_prefix('[').map(str::to_string));
        Ok(self.host.alloc_array_elems_typed(elems, component))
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

    /// Compile-time constants of framework classes (fork milestone
    /// 10). Framework classes have no DEX class def here, so their
    /// `static final` fields have no storage — but `sget` on them
    /// does occur (javac inlines a constant only within the class
    /// being compiled; reads from other classes and all
    /// library-compiled code keep the sget). Answer the well-known
    /// ones honestly. `Activity.RESULT_OK` (-1) is the load-bearing
    /// entry: `onActivityResult` handlers compare against it.
    fn framework_static_int(&self, field_idx: u32) -> Option<i32> {
        let f = self.dex.fields.get(field_idx as usize)?;
        Some(match (f.class.as_str(), f.name.as_str()) {
            ("Landroid/app/Activity;", "RESULT_OK") => -1,
            ("Landroid/app/Activity;", "RESULT_CANCELED") => 0,
            ("Landroid/app/Activity;", "RESULT_FIRST_USER") => 1,
            ("Landroid/widget/Toast;", "LENGTH_SHORT") => 0,
            ("Landroid/widget/Toast;", "LENGTH_LONG") => 1,
            ("Landroid/content/Context;", "MODE_PRIVATE") => 0,
            // DialogInterface button codes (milestone 12): dialog
            // listeners switch on these, and `click_dialog` delivers
            // them, so they must read as the real constants.
            ("Landroid/content/DialogInterface;", "BUTTON_POSITIVE") => -1,
            ("Landroid/content/DialogInterface;", "BUTTON_NEGATIVE") => -2,
            ("Landroid/content/DialogInterface;", "BUTTON_NEUTRAL") => -3,
            ("Landroid/app/AlertDialog;", "BUTTON_POSITIVE") => -1,
            ("Landroid/app/AlertDialog;", "BUTTON_NEGATIVE") => -2,
            ("Landroid/app/AlertDialog;", "BUTTON_NEUTRAL") => -3,
            ("Landroid/R$layout;", "simple_list_item_1") => 0x0109_000a,
            ("Landroid/view/View;", "VISIBLE") => 0,
            ("Landroid/view/View;", "INVISIBLE") => 4,
            ("Landroid/view/View;", "GONE") => 8,
            ("Landroid/view/View;", "NO_ID") => -1,
            // The emulated device's API level (fork milestone
            // 16): the runtime models the android-35 platform it
            // builds test APKs against. Every `SDK_INT >= N` gate
            // in AndroidX/Kotlin code reads this; at 0 they all
            // silently took legacy branches (e.g. the pre-29
            // ReportFragment path), so this value steers a lot of
            // third-party control flow.
            ("Landroid/os/Build$VERSION;", "SDK_INT") => 35,
            _ => return None,
        })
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
        let arg_regs = collect_arg_regs(insn);
        self.do_invoke_with_regs(frame_idx, insn, &arg_regs)
    }

    /// `invoke-*/range` (3rc): the argument words are the consecutive
    /// registers `insn.c .. insn.c + insn.a`, wide pairs included.
    fn do_invoke_range(&mut self, frame_idx: usize, insn: &Insn) -> Result<()> {
        let arg_regs: Vec<u32> = (0..insn.a).map(|i| insn.c + i).collect();
        self.do_invoke_with_regs(frame_idx, insn, &arg_regs)
    }

    fn do_invoke_with_regs(
        &mut self,
        frame_idx: usize,
        insn: &Insn,
        arg_regs: &[u32],
    ) -> Result<()> {
        let method = self
            .dex
            .method_id(insn.b)
            .ok_or_else(|| AndroidError::Vm("bad method idx".into()))?
            .clone();

        // A static call is an active use of the method's class: run
        // its <clinit> first (milestone 8). Framework classes are not
        // in the DEX, so their statics (String.valueOf, …) skip this.
        if insn.op == opcodes::INVOKE_STATIC || insn.op == opcodes::INVOKE_STATIC_RANGE {
            if !self.init_class_for(frame_idx, &method.class)? {
                return Ok(());
            }
        }

        // Collect logical arguments: a wide value sits in a register
        // pair whose two registers are both listed in the encoding, so
        // after a `Value::Wide` skip the pair's high register.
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

        // DEX-defined constructors run in the VM (milestone 6). The
        // HLE host stubs *every* `<init>` (Object, Activity, view and
        // string constructors are host objects), which used to swallow
        // constructors of classes defined in the APK itself — field
        // initializers of app and bundled-library classes silently
        // never ran. Framework classes are never in an app DEX, so an
        // exact DEX hit for an invoke-direct `<init>` is always an app
        // constructor and must execute; everything else keeps falling
        // through to the HLE stub below.
        if (insn.op == opcodes::INVOKE_DIRECT || insn.op == opcodes::INVOKE_DIRECT_RANGE)
            && method.name == "<init>"
        {
            if let Some(em) = find_encoded(&self.dex, insn.b).cloned() {
                if let Some(code) = em.code.clone() {
                    let invoke_pc = self.stack[frame_idx].pc;
                    self.stack[frame_idx].pc += insn.size;
                    self.push_frame(em.method_idx, code, &args, invoke_pc)?;
                    return Ok(());
                }
            }
        }

        // Activity entry points that library activities override
        // in DEX code (fork milestone 17): `AppCompatActivity`
        // implements `setContentView` / `findViewById` by
        // delegating to its AppCompat delegate — the sub-decor is
        // only built, and the view only lands in the sub-decor's
        // content parent, if that DEX code runs. The host's
        // generic Activity handling would claim the call first
        // and the delegate would never see it (Coffee's content
        // view never reached its ContentFrameLayout). So for
        // these two names, a concrete DEX implementation on the
        // receiver's own hierarchy wins over the HLE; plain
        // framework activities have none and keep the HLE path.
        // (invoke-super is excluded: it must start resolution at
        // the caller's superclass, which is the normal path's
        // business.)
        if matches!(
            insn.op,
            opcodes::INVOKE_VIRTUAL
                | opcodes::INVOKE_VIRTUAL_RANGE
                | opcodes::INVOKE_INTERFACE
                | opcodes::INVOKE_INTERFACE_RANGE
        ) && (method.name == "setContentView" || method.name == "findViewById")
        {
            let recv = args.first().copied().unwrap_or(Value::Obj(0));
            if !is_null(recv) {
                if let Some(rc) = self.host.class_of(recv) {
                    if let Some(em) = self.resolve_dispatch(&rc, &method) {
                        if let Some(code) = em.code.clone() {
                            let invoke_pc = self.stack[frame_idx].pc;
                            self.stack[frame_idx].pc += insn.size;
                            self.push_frame(em.method_idx, code, &args, invoke_pc)?;
                            return Ok(());
                        }
                    }
                }
            }
        }

        // DEX-defined static methods run in the VM (fork
        // milestone 18). The HLE dispatch below keys several
        // handlers on the first argument's host-object kind —
        // right for virtual calls on host objects, wrong for
        // statics, whose first parameter is not a receiver:
        // `androidx.core.content.res.TypedArrayUtils.getString(
        // TypedArray, int, int)` was answered as if it were
        // `TypedArray.getString(int)`, silently dropping the
        // fallback-index logic (the app-namespace index first,
        // the `android:` index second) that AndroidX preference
        // inflation relies on — every preference in Coffee read
        // a null key/title and `findPreference` found nothing.
        // An exact DEX hit for a non-boot class is always the
        // app's own method and must execute; framework statics
        // have no DEX definition (or are boot-shadowed) and keep
        // the HLE path.
        if matches!(
            insn.op,
            opcodes::INVOKE_STATIC | opcodes::INVOKE_STATIC_RANGE
        ) && !is_boot_classpath(&method.class)
        {
            if let Some(em) = find_encoded(&self.dex, insn.b).cloned() {
                if let Some(code) = em.code.clone() {
                    let invoke_pc = self.stack[frame_idx].pc;
                    self.stack[frame_idx].pc += insn.size;
                    self.push_frame(em.method_idx, code, &args, invoke_pc)?;
                    return Ok(());
                }
            }
        }

        if let Some(ret) = self.host.try_invoke(&method, &hle_args) {
            // An HLE method may have raised (e.g. String.charAt out of
            // range): dispatch before the caller advances, with the
            // caller frame's pc still on the invoke instruction so a
            // surrounding try range matches.
            if let Some(exc) = self.host.pending_throw.take() {
                self.dispatch_exception(exc);
                return Ok(());
            }
            // Stream terminal operations (fork milestone 19):
            // the HLE recorded one that needs real DEX function
            // calls; execute it now, still inside the invoke,
            // and substitute its result for the placeholder.
            let ret = if self.host.pending_stream_terminal.is_some() {
                self.exec_pending_stream_terminal().unwrap_or(ret)
            } else if self.host.pending_reflect_invoke.is_some() {
                self.exec_pending_reflect_invoke().unwrap_or(ret)
            } else {
                ret
            };
            self.result = ret;
            self.stack[frame_idx].pc += insn.size;
            // Inflation constructors (fork milestone 17): if the
            // HLE call just inflated views of DEX-defined widget
            // classes, their constructors run now, before the
            // caller continues — LayoutInflater runs them during
            // inflation on a real device. The constructors' own
            // execution overwrites `self.result`, so the invoke's
            // result is restored afterwards for the caller's
            // move-result.
            let saved_result = self.result;
            self.drain_view_inits();
            // ServiceLoader provider constructors (fork milestone
            // 17): an HLE `next()` may have queued provider
            // instances whose constructors must run before the
            // caller uses them.
            self.drain_sync_inits();
            // SQLiteOpenHelper lifecycle callbacks (fork
            // milestone 19): an HLE `getWritableDatabase` may have
            // queued `onCreate` & friends, which must complete
            // before the caller touches the database.
            self.drain_db_callbacks();
            self.result = saved_result;
            return Ok(());
        }

        // Call into DEX code (milestone-5 dispatch):
        // - invoke-virtual / invoke-interface resolve against the
        //   receiver's *runtime* class, walking the superclass chain,
        //   so overrides win and base-class methods are found on
        //   subclass instances. A null receiver raises NPE, as ART
        //   does. When the class chain has no concrete implementation,
        //   interface *default* methods are considered next
        //   (`resolve_dispatch`, milestone 10) — ART's order.
        // - invoke-super starts resolution at the superclass of the
        //   calling class. The frame's method class is the resolved
        //   defining class of the executing method, which is the
        //   correct anchor when the method was itself resolved; for
        //   frames entered by exact reference it equals the reference
        //   class — the documented approximation.
        // - invoke-direct / invoke-static keep exact method-idx
        //   resolution (constructors and privates are not virtual).
        let resolved: Option<EncodedMethod> = match insn.op {
            opcodes::INVOKE_VIRTUAL
            | opcodes::INVOKE_INTERFACE
            | opcodes::INVOKE_VIRTUAL_RANGE
            | opcodes::INVOKE_INTERFACE_RANGE => {
                let recv = args.first().copied().unwrap_or(Value::Obj(0));
                if is_null(recv) {
                    return Err(npe_throw(&format!(
                        "invoke on null receiver: {}->{}",
                        method.class, method.name
                    )));
                }
                // A lambda object (milestone 8) answers its SAM by
                // dispatching to the implementation method the
                // LambdaMetafactory call site recorded — there is no
                // DEX class behind it to resolve against.
                if let Some(lam) = self.host.lambda_info(recv) {
                    if lam.sam_name == method.name
                        && lam.sam_params == method.proto.parameters
                    {
                        return self.dispatch_lambda(frame_idx, insn, &lam, &args[1..]);
                    }
                }
                match self.host.class_of(recv) {
                    Some(rc) => self.resolve_dispatch(&rc, &method),
                    None => None,
                }
            }
            opcodes::INVOKE_SUPER | opcodes::INVOKE_SUPER_RANGE => {
                let frame_class = self
                    .dex
                    .method_id(self.stack[frame_idx].method_idx)
                    .map(|m| m.class.clone())
                    .unwrap_or_else(|| method.class.clone());
                match self.parent_of(&frame_class) {
                    Some(start) => self.resolve_virtual(&start, &method),
                    None => None,
                }
            }
            opcodes::INVOKE_STATIC | opcodes::INVOKE_STATIC_RANGE => {
                // JVMS §5.4.3.3 method resolution (fork milestone
                // 16): when the named class declares no matching
                // method, resolution continues in its superclasses.
                // Kotlin's @JvmMultifileClass facades depend on
                // exactly this — `kotlin.collections.CollectionsKt`
                // declares nothing and *extends* the part class
                // holding the real statics, so every stdlib facade
                // call (listOf, emptyList, …) resolves one level
                // up. Exact lookup first keeps the common case
                // unchanged.
                find_encoded(&self.dex, insn.b)
                    .cloned()
                    .or_else(|| self.resolve_virtual(&method.class, &method))
            }
            _ => find_encoded(&self.dex, insn.b).cloned(),
        };
        if let Some(em) = resolved {
            if let Some(code) = em.code.clone() {
                let invoke_pc = self.stack[frame_idx].pc;
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(em.method_idx, code, &args, invoke_pc)?;
                return Ok(());
            }
        }

        // Framework collection bases (fork milestone 18): a DEX
        // class that extends a *framework* collection base —
        // Kotlin's `kotlin.collections.ArrayDeque` extends
        // `java.util.AbstractList` — inherits `iterator()` from
        // the framework, where it has no DEX body; resolution
        // above therefore found nothing and the stub below would
        // hand back null (which is exactly what NPE'd
        // `OnBackPressedDispatcher.updateEnabledCallbacks` when
        // Coffee navigated). The framework iterator's contract is
        // defined over the list's own `size()`/`get(int)`, which
        // *are* DEX methods here, so the interpreter materialises
        // it as a snapshot: both are called synchronously (the
        // bounded pattern of `ensure_initialized`), the elements
        // are copied into a host list, and a host iterator over
        // that snapshot is returned. Structural changes the app
        // makes to the real list afterwards are not reflected,
        // and the iterator's `remove()` edits the snapshot, not
        // the list — both documented simplifications; read-only
        // traversals (the dispatcher case, most UI code) are
        // exact.
        if matches!(
            insn.op,
            opcodes::INVOKE_VIRTUAL
                | opcodes::INVOKE_VIRTUAL_RANGE
                | opcodes::INVOKE_INTERFACE
                | opcodes::INVOKE_INTERFACE_RANGE
        ) {
            if let Some(it) = self.snapshot_iterator_for_dex_list(&method, &args) {
                self.result = it;
                self.stack[frame_idx].pc += insn.size;
                return Ok(());
            }
            if self.halt_reason.is_some() {
                // The snapshot's size()/get() calls faulted; the
                // halt state already carries the exception.
                return Ok(());
            }
        }

        // Unknown native/framework: stub success.
        if std::env::var_os("NEKO_TRACE_STUB").is_some() {
            let ret = &method.proto.return_type;
            if ret.starts_with('L') || ret.starts_with('[') {
                eprintln!(
                    "[stub-trace] {}.{} -> {} (object return stubbed to 0)",
                    crate::android::hle::dotted_name(&method.class),
                    method.name,
                    ret
                );
            }
        }
        self.result = Value::Int(0);
        self.stack[frame_idx].pc += insn.size;
        Ok(())
    }

    /// Execute `invoke-custom` / `invoke-custom/range` (milestone 8).
    ///
    /// The call site names a bootstrap method handle. Two bootstrap
    /// families are implemented — the ones default-built APKs emit:
    ///
    /// - `LambdaMetafactory.metafactory`: creates a lambda object
    ///   (see `HleObject::Lambda`) implementing the call site's
    ///   return-type interface; the instruction's own arguments are
    ///   the captured values. `altMetafactory` is rejected.
    /// - `StringConcatFactory.makeConcatWithConstants` /
    ///   `makeConcat`: evaluates the concatenation immediately and
    ///   produces the resulting String object.
    ///
    /// Any other bootstrap halts the VM with a report naming it —
    /// never a silent wrong result.
    fn exec_invoke_custom(&mut self, frame_idx: usize, insn: &Insn, range: bool) -> Result<()> {
        use crate::android::dex::CallSiteArg;
        let site = self
            .dex
            .call_sites
            .get(insn.b as usize)
            .cloned()
            .ok_or_else(|| AndroidError::Vm(format!("bad call site idx {}", insn.b)))?;

        // The instruction's arguments, as logical values (wide pairs
        // collapse, exactly as in `do_invoke_with_regs`).
        let arg_regs: Vec<u32> = if range {
            (0..insn.a).map(|i| insn.c + i).collect()
        } else {
            collect_arg_regs(insn)
        };
        let mut args = Vec::new();
        let mut i = 0;
        while i < arg_regs.len() {
            let v = self.reg(frame_idx, arg_regs[i])?;
            let wide = matches!(v, Value::Wide(_));
            args.push(v);
            i += if wide { 2 } else { 1 };
        }

        let bootstrap = self
            .dex
            .method_handles
            .get(site.bootstrap as usize)
            .and_then(|h| self.dex.methods.get(h.field_or_method_idx as usize))
            .cloned();
        let Some(bs) = bootstrap else {
            return self.unsupported_custom(frame_idx, insn, "<unresolvable bootstrap handle>");
        };

        match (bs.class.as_str(), bs.name.as_str()) {
            ("Ljava/lang/invoke/LambdaMetafactory;", "metafactory") => {
                // Bootstrap args: SAM proto, impl handle, specialized
                // proto. The specialized signature is what invokes on
                // the lambda must match; fall back to the SAM proto
                // when it is absent.
                let (sam, impl_idx, spec) = match (
                    site.args.first(),
                    site.args.get(1),
                    site.args.get(2),
                ) {
                    (
                        Some(CallSiteArg::MethodType(sam)),
                        Some(CallSiteArg::MethodHandle(h)),
                        spec,
                    ) => (sam.clone(), *h, spec),
                    _ => {
                        return self.unsupported_custom(
                            frame_idx,
                            insn,
                            "LambdaMetafactory with malformed bootstrap arguments",
                        )
                    }
                };
                let spec_params = match spec {
                    Some(CallSiteArg::MethodType(p)) => p.parameters.clone(),
                    _ => sam.parameters.clone(),
                };
                let Some(handle) = self
                    .dex
                    .method_handles
                    .get(impl_idx as usize)
                    .cloned()
                else {
                    return self.unsupported_custom(
                        frame_idx,
                        insn,
                        "LambdaMetafactory with an unresolvable impl handle",
                    );
                };
                let info = crate::android::hle::LambdaInfo {
                    iface: site.proto.return_type.clone(),
                    sam_name: site.name.clone(),
                    sam_params: spec_params,
                    impl_kind: handle.kind,
                    impl_method: handle.field_or_method_idx,
                    captured: args,
                };
                self.result = self.host.alloc_lambda(info);
                self.stack[frame_idx].pc += insn.size;
                Ok(())
            }
            ("Ljava/lang/invoke/StringConcatFactory;", "makeConcatWithConstants") => {
                let Some(CallSiteArg::Str(recipe)) = site.args.first() else {
                    return self.unsupported_custom(
                        frame_idx,
                        insn,
                        "StringConcatFactory without a recipe string",
                    );
                };
                let recipe = recipe.clone();
                let constants = &site.args[1..];
                let mut out = String::new();
                let mut dyn_i = 0usize;
                let mut const_i = 0usize;
                for ch in recipe.chars() {
                    match ch {
                        // \u0001: next dynamic argument, formatted
                        // by its type in the invoked signature.
                        '\u{1}' => {
                            if let (Some(v), Some(ty)) = (
                                args.get(dyn_i),
                                site.proto.parameters.get(dyn_i),
                            ) {
                                out.push_str(&self.concat_value_string(*v, ty));
                            }
                            dyn_i += 1;
                        }
                        // \u0002: next bootstrap constant.
                        '\u{2}' => {
                            if let Some(c) = constants.get(const_i) {
                                out.push_str(&concat_const_string(c));
                            }
                            const_i += 1;
                        }
                        _ => out.push(ch),
                    }
                }
                self.result = self.host.alloc_string(out);
                self.stack[frame_idx].pc += insn.size;
                Ok(())
            }
            ("Ljava/lang/invoke/StringConcatFactory;", "makeConcat") => {
                let mut out = String::new();
                for (v, ty) in args.iter().zip(site.proto.parameters.iter()) {
                    out.push_str(&self.concat_value_string(*v, ty));
                }
                self.result = self.host.alloc_string(out);
                self.stack[frame_idx].pc += insn.size;
                Ok(())
            }
            _ => self.unsupported_custom(
                frame_idx,
                insn,
                &format!(
                    "{}->{}",
                    crate::android::hle::dotted_name(&bs.class),
                    bs.name
                ),
            ),
        }
    }

    /// Halt with a report naming an `invoke-custom` bootstrap this VM
    /// does not implement (milestone 8). Mirrors the unimplemented-
    /// opcode path: the halt reason carries the specifics.
    fn unsupported_custom(&mut self, frame_idx: usize, insn: &Insn, what: &str) -> Result<()> {
        self.halted = true;
        self.halt_reason = Some(format!(
            "unsupported invoke-custom bootstrap: {what} (call site at pc={})",
            self.stack[frame_idx].pc
        ));
        Err(AndroidError::UnimplementedOpcode {
            op: insn.op,
            pc: self.stack[frame_idx].pc as u32,
        })
    }

    /// Halt with a report naming an `invoke-polymorphic` shape this
    /// VM does not implement (fork milestone 13), in the
    /// `unsupported_custom` style: the halt reason carries the
    /// specifics, never a silent wrong result.
    fn unsupported_polymorphic(
        &mut self,
        frame_idx: usize,
        insn: &Insn,
        what: &str,
    ) -> Result<()> {
        self.halted = true;
        self.halt_reason = Some(format!(
            "unsupported invoke-polymorphic: {what} (at pc={})",
            self.stack[frame_idx].pc
        ));
        Err(AndroidError::UnimplementedOpcode {
            op: insn.op,
            pc: self.stack[frame_idx].pc as u32,
        })
    }

    /// Execute `invoke-polymorphic` / `invoke-polymorphic/range`
    /// (fork milestone 13).
    ///
    /// The referenced method must be
    /// `java.lang.invoke.MethodHandle.invoke` or `invokeExact` —
    /// the only signature-polymorphic methods DEX code calls this
    /// way (VarHandle operations name a different class and halt
    /// with a named report). The receiver must be a `MethodHandle`
    /// object created by `const-method-handle` in this VM; handles
    /// obtained any other way (a `MethodHandles.Lookup` result, say)
    /// are not modelled and halt with a named report.
    ///
    /// Coverage: the *exact-signature* path, which is what
    /// `invokeExact` means and what `invoke` reduces to when the
    /// call-site signature already matches the handle's target —
    /// invoke-static / invoke-instance / invoke-interface /
    /// invoke-direct / invoke-constructor method handles dispatched
    /// like the corresponding ordinary invokes (virtual resolution
    /// for instance handles, exact for direct and private ones,
    /// constructor handles yielding the new instance), and the four
    /// field-access handle kinds (static/instance get/put) served
    /// from the host field stores. Anything needing type adaptation
    /// (boxing, widening, arity spreading — `asVarargsCollector`
    /// shapes) mismatches the target signature and halts with a
    /// named report instead of guessing.
    fn exec_invoke_polymorphic(
        &mut self,
        frame_idx: usize,
        insn: &Insn,
        range: bool,
    ) -> Result<()> {
        use crate::android::dex::HandleKind;
        let Some(method) = self.dex.method_id(insn.b).cloned() else {
            return Err(AndroidError::Vm(format!("bad method idx {}", insn.b)));
        };
        if method.class != "Ljava/lang/invoke/MethodHandle;"
            || !matches!(method.name.as_str(), "invoke" | "invokeExact")
        {
            return self.unsupported_polymorphic(
                frame_idx,
                insn,
                &format!(
                    "{}->{} is not a MethodHandle invoke",
                    crate::android::hle::dotted_name(&method.class),
                    method.name
                ),
            );
        }
        let Some(site_proto) = self.dex.protos.get(insn.h as usize).cloned() else {
            return Err(AndroidError::Vm(format!("bad proto idx {}", insn.h)));
        };

        // The instruction's arguments as logical values (the handle
        // first, then the call arguments), wide pairs collapsed as
        // in `do_invoke_with_regs`.
        let arg_regs: Vec<u32> = if range {
            (0..insn.a).map(|i| insn.c + i).collect()
        } else {
            collect_arg_regs(insn)
        };
        let mut args = Vec::new();
        let mut i = 0;
        while i < arg_regs.len() {
            let v = self.reg(frame_idx, arg_regs[i])?;
            let wide = matches!(v, Value::Wide(_));
            args.push(v);
            i += if wide { 2 } else { 1 };
        }
        let Some(recv) = args.first().copied() else {
            return Err(AndroidError::Vm(
                "invoke-polymorphic without a receiver".into(),
            ));
        };
        if is_null(recv) {
            return Err(npe_throw("invoke on a null MethodHandle"));
        }
        let Some((kind, target_idx)) = self.host.method_handle(recv) else {
            return self.unsupported_polymorphic(
                frame_idx,
                insn,
                "the receiver is not a MethodHandle created by const-method-handle",
            );
        };
        let call_args = &args[1..];

        // ---- field-access handle kinds ----------------------------
        if kind.is_field() {
            let Some(field) = self.dex.fields.get(target_idx as usize).cloned() else {
                return Err(AndroidError::Vm(format!(
                    "bad field idx {target_idx}"
                )));
            };
            let arity_ok = match kind {
                HandleKind::StaticGet => {
                    call_args.is_empty() && site_proto.return_type == field.type_desc
                }
                HandleKind::StaticPut => {
                    call_args.len() == 1
                        && site_proto.parameters.len() == 1
                        && site_proto.parameters[0] == field.type_desc
                }
                HandleKind::InstanceGet => {
                    call_args.len() == 1 && site_proto.return_type == field.type_desc
                }
                HandleKind::InstancePut => {
                    call_args.len() == 2
                        && site_proto.parameters.len() == 2
                        && site_proto.parameters[1] == field.type_desc
                }
                _ => false,
            };
            if !arity_ok {
                return self.unsupported_polymorphic(
                    frame_idx,
                    insn,
                    &format!(
                        "field handle {} {} does not match the call-site signature",
                        crate::android::hle::dotted_name(&field.class),
                        field.name
                    ),
                );
            }
            match kind {
                HandleKind::StaticGet => {
                    if !self.init_class_for(frame_idx, &field.class)? {
                        return Ok(());
                    }
                    self.result = self.host.get_static(target_idx);
                }
                HandleKind::StaticPut => {
                    if !self.init_class_for(frame_idx, &field.class)? {
                        return Ok(());
                    }
                    self.host.set_static(target_idx, call_args[0]);
                }
                HandleKind::InstanceGet => {
                    let obj = call_args[0];
                    if is_null(obj) {
                        return Err(npe_throw("field read on a null reference"));
                    }
                    self.result = self.host.get_field(obj, target_idx);
                }
                HandleKind::InstancePut => {
                    let obj = call_args[0];
                    if is_null(obj) {
                        return Err(npe_throw("field write on a null reference"));
                    }
                    self.host.set_field(obj, target_idx, call_args[1]);
                }
                _ => unreachable!("field kinds checked above"),
            }
            self.stack[frame_idx].pc += insn.size;
            return Ok(());
        }

        // ---- method handle kinds ----------------------------------
        let Some(target) = self.dex.methods.get(target_idx as usize).cloned() else {
            return Err(AndroidError::Vm(format!(
                "bad method idx {target_idx}"
            )));
        };
        // The signature the call site must present exactly: for
        // instance kinds the receiver leads (its declared type at
        // the call site may be the method's class or any supertype —
        // only its position is checked); a constructor handle yields
        // the constructed class.
        let (expected_params, expected_ret): (Vec<String>, &str) = match kind {
            HandleKind::InvokeStatic | HandleKind::InvokeConstructor => {
                let ret = if kind == HandleKind::InvokeConstructor {
                    target.class.as_str()
                } else {
                    target.proto.return_type.as_str()
                };
                (target.proto.parameters.clone(), ret)
            }
            HandleKind::InvokeInstance
            | HandleKind::InvokeInterface
            | HandleKind::InvokeDirect => {
                let mut p = vec![target.class.clone()];
                p.extend(target.proto.parameters.iter().cloned());
                (p, target.proto.return_type.as_str())
            }
            _ => {
                return self.unsupported_polymorphic(
                    frame_idx,
                    insn,
                    &format!("handle kind {kind:?}"),
                )
            }
        };
        let signature_ok = site_proto.return_type == expected_ret
            && site_proto.parameters.len() == expected_params.len()
            && site_proto
                .parameters
                .iter()
                .zip(expected_params.iter())
                .enumerate()
                .all(|(i, (got, want))| {
                    // The leading receiver slot of an instance handle
                    // accepts any reference type (the call site names
                    // the static receiver type; dispatch checks the
                    // object itself).
                    if i == 0
                        && matches!(
                            kind,
                            HandleKind::InvokeInstance
                                | HandleKind::InvokeInterface
                                | HandleKind::InvokeDirect
                        )
                    {
                        !is_primitive_desc(got)
                    } else {
                        got == want
                    }
                });
        if !signature_ok {
            return self.unsupported_polymorphic(
                frame_idx,
                insn,
                &format!(
                    "signature adaptation for {}->{} (call site ({} ){} vs handle ({} ){})",
                    crate::android::hle::dotted_name(&target.class),
                    target.name,
                    site_proto.parameters.join(""),
                    site_proto.return_type,
                    expected_params.join(""),
                    expected_ret
                ),
            );
        }

        let invoke_pc = self.stack[frame_idx].pc;
        match kind {
            HandleKind::InvokeStatic => {
                if !self.init_class_for(frame_idx, &target.class)? {
                    return Ok(());
                }
                let Some(em) = find_encoded(&self.dex, target_idx).cloned() else {
                    return self.unsupported_polymorphic(
                        frame_idx,
                        insn,
                        &format!(
                            "static target {}->{} has no DEX body",
                            crate::android::hle::dotted_name(&target.class),
                            target.name
                        ),
                    );
                };
                let Some(code) = em.code.clone() else {
                    return self.unsupported_polymorphic(frame_idx, insn, "abstract static target");
                };
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(em.method_idx, code, call_args, invoke_pc)?;
                Ok(())
            }
            HandleKind::InvokeInstance | HandleKind::InvokeInterface => {
                let obj = call_args.first().copied().unwrap_or(Value::Obj(0));
                if is_null(obj) {
                    return Err(npe_throw("invoke on a null receiver"));
                }
                let exact = find_encoded(&self.dex, target_idx).cloned();
                let is_private = exact
                    .as_ref()
                    .is_some_and(|em| em.access_flags & 0x0002 != 0);
                let resolved = if is_private {
                    exact.clone()
                } else {
                    self.host
                        .class_of(obj)
                        .and_then(|rc| self.resolve_dispatch(&rc, &target))
                        .or(exact)
                };
                let Some(em) = resolved.filter(|em| em.code.is_some()) else {
                    return self.unsupported_polymorphic(
                        frame_idx,
                        insn,
                        &format!(
                            "instance target {}->{} has no DEX body",
                            crate::android::hle::dotted_name(&target.class),
                            target.name
                        ),
                    );
                };
                let code = em.code.clone().expect("checked above");
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(em.method_idx, code, call_args, invoke_pc)?;
                Ok(())
            }
            HandleKind::InvokeDirect => {
                let Some(em) = find_encoded(&self.dex, target_idx).cloned() else {
                    return self.unsupported_polymorphic(
                        frame_idx,
                        insn,
                        &format!(
                            "direct target {}->{} has no DEX body",
                            crate::android::hle::dotted_name(&target.class),
                            target.name
                        ),
                    );
                };
                let Some(code) = em.code.clone() else {
                    return self.unsupported_polymorphic(frame_idx, insn, "abstract direct target");
                };
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(em.method_idx, code, call_args, invoke_pc)?;
                Ok(())
            }
            HandleKind::InvokeConstructor => {
                // Constructing a class is an active use: run its
                // <clinit> first, as `new-instance` does.
                if !self.init_class_for(frame_idx, &target.class)? {
                    return Ok(());
                }
                let Some(em) = find_encoded(&self.dex, target_idx).cloned() else {
                    return self.unsupported_polymorphic(
                        frame_idx,
                        insn,
                        &format!(
                            "constructor target {}->{} has no DEX body",
                            crate::android::hle::dotted_name(&target.class),
                            target.name
                        ),
                    );
                };
                let Some(code) = em.code.clone() else {
                    return self.unsupported_polymorphic(frame_idx, insn, "abstract constructor target");
                };
                // Like a constructor method reference (milestone 8):
                // build the instance, run <init>, and yield the
                // instance through the frame's return override.
                let obj = self.host.alloc_instance(target.class.clone());
                let mut full_args = vec![obj];
                full_args.extend_from_slice(call_args);
                self.stack[frame_idx].pc += insn.size;
                self.push_frame(em.method_idx, code, &full_args, invoke_pc)?;
                if let Some(top) = self.stack.last_mut() {
                    top.return_override = Some(obj);
                }
                Ok(())
            }
            _ => unreachable!("handle kinds dispatched above"),
        }
    }

    /// Format one dynamic argument of a string concatenation the way
    /// `StringConcatFactory` would: primitives by their own value,
    /// objects through `String.valueOf` semantics (the host's
    /// `value_of_string`), null as `"null"`.
    fn concat_value_string(&self, v: Value, ty: &str) -> String {
        match ty {
            "Z" => {
                if v.as_int() != 0 {
                    "true".into()
                } else {
                    "false".into()
                }
            }
            "C" => char::from_u32(v.as_int() as u16 as u32)
                .unwrap_or('\u{fffd}')
                .to_string(),
            "B" | "S" | "I" => v.as_int().to_string(),
            "J" => v.as_wide().to_string(),
            "F" => f32::from_bits(v.as_int() as u32).to_string(),
            "D" => f64::from_bits(v.as_wide() as u64).to_string(),
            _ => self.host.value_of_string(v),
        }
    }

    /// Resolve a lambda invocation to the frame to run: the encoded
    /// implementation method, the full argument list (captured values
    /// first, SAM arguments after — with the receiver first for
    /// instance handles), and an optional result override (constructor
    /// handles yield the constructed instance even though `<init>`
    /// returns void). Returns `Ok(None)` after halting the VM when
    /// the handle kind is not one a lambda can dispatch through.
    fn lambda_target(
        &mut self,
        lam: &crate::android::hle::LambdaInfo,
        sam_args: &[Value],
    ) -> Result<Option<(EncodedMethod, Vec<Value>, Option<Value>)>> {
        use crate::android::dex::HandleKind;
        let impl_id = self
            .dex
            .method_id(lam.impl_method)
            .cloned()
            .ok_or_else(|| {
                AndroidError::Vm(format!("bad lambda impl method idx {}", lam.impl_method))
            })?;
        // An impl method with no DEX body behind it (a framework
        // method referenced by handle) cannot be dispatched; halt
        // with the reason rather than silently dropping the call.
        let unresolvable = |vm: &mut Self| -> Option<(EncodedMethod, Vec<Value>, Option<Value>)> {
            vm.halted = true;
            vm.halt_reason = Some(format!(
                "lambda impl method has no DEX body: {}->{}",
                crate::android::hle::dotted_name(&impl_id.class),
                impl_id.name
            ));
            None
        };
        match lam.impl_kind {
            HandleKind::InvokeStatic => {
                let Some(em) = find_encoded(&self.dex, lam.impl_method).cloned() else {
                    return Ok(unresolvable(self));
                };
                let mut args = lam.captured.clone();
                args.extend_from_slice(sam_args);
                Ok(Some((em, args, None)))
            }
            HandleKind::InvokeConstructor
            | HandleKind::InvokeDirect
                if impl_id.name == "<init>" =>
            {
                // A constructor method reference (`Foo::new`): build
                // the instance, run <init> on it with the captured +
                // SAM arguments, and yield the instance as the SAM
                // result via the frame's return override.
                let Some(em) = find_encoded(&self.dex, lam.impl_method).cloned() else {
                    return Ok(unresolvable(self));
                };
                let obj = self.host.alloc_instance(impl_id.class.clone());
                let mut args = vec![obj];
                args.extend_from_slice(&lam.captured);
                args.extend_from_slice(sam_args);
                Ok(Some((em, args, Some(obj))))
            }
            HandleKind::InvokeDirect => {
                // A private instance method (javac's shape for a
                // lambda that only touches `this`): the first captured
                // value is the receiver, dispatch is exact.
                let Some(em) = find_encoded(&self.dex, lam.impl_method).cloned() else {
                    return Ok(unresolvable(self));
                };
                let mut args = lam.captured.clone();
                args.extend_from_slice(sam_args);
                Ok(Some((em, args, None)))
            }
            HandleKind::InvokeInstance | HandleKind::InvokeInterface => {
                // The first captured value is the receiver. Private
                // implementations dispatch exactly; everything else
                // goes through virtual resolution on the receiver's
                // runtime class, like a real invoke-virtual.
                let Some(em) = find_encoded(&self.dex, lam.impl_method).cloned() else {
                    return Ok(unresolvable(self));
                };
                let is_private = em.access_flags & 0x0002 != 0;
                let resolved = if is_private {
                    Some(em)
                } else {
                    lam.captured
                        .first()
                        .and_then(|recv| self.host.class_of(*recv))
                        .and_then(|rc| self.resolve_virtual(&rc, &impl_id))
                        .or(Some(em))
                };
                let Some(em) = resolved else {
                    return Ok(unresolvable(self));
                };
                let mut args = lam.captured.clone();
                args.extend_from_slice(sam_args);
                Ok(Some((em, args, None)))
            }
            kind => {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "unsupported lambda impl handle kind: {kind:?} for {}->{}",
                    crate::android::hle::dotted_name(&impl_id.class),
                    impl_id.name
                ));
                Ok(None)
            }
        }
    }

    /// Dispatch an invoke on a lambda object to its implementation
    /// (milestone 8), from inside a running frame: the caller
    /// advances past the invoke and the implementation runs as a
    /// normal callee frame, its return value landing in
    /// `self.result` like any other call.
    fn dispatch_lambda(
        &mut self,
        frame_idx: usize,
        insn: &Insn,
        lam: &crate::android::hle::LambdaInfo,
        sam_args: &[Value],
    ) -> Result<()> {
        let Some((em, args, ov)) = self.lambda_target(lam, sam_args)? else {
            return Ok(()); // unsupported kind; VM halted with a reason
        };
        let Some(code) = em.code.clone() else {
            // An abstract implementation (interface default we do not
            // model): stub success, like the invoke path.
            self.result = Value::Int(0);
            self.stack[frame_idx].pc += insn.size;
            return Ok(());
        };
        let invoke_pc = self.stack[frame_idx].pc;
        self.stack[frame_idx].pc += insn.size;
        self.push_frame(em.method_idx, code, &args, invoke_pc)?;
        if let Some(ov) = ov {
            if let Some(top) = self.stack.last_mut() {
                top.return_override = Some(ov);
            }
        }
        Ok(())
    }

    /// Call a method on a specific object from the host (milestone
    /// 8): when the object is a lambda and the requested method is
    /// its SAM, dispatch to the lambda's implementation; otherwise
    /// resolve through the object's class hierarchy exactly like
    /// `call_resolved`. `args` includes the receiver first, matching
    /// `call_resolved`'s convention. Used by the runtime's click
    /// delivery, whose listener may be a lambda.
    pub fn call_object_method(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> Result<()> {
        if let Some(lam) = self.host.lambda_info(recv) {
            let sam_match = lam.sam_name == name
                && lam.sam_params.len() == params.len()
                && lam
                    .sam_params
                    .iter()
                    .zip(params.iter())
                    .all(|(a, b)| a.as_str() == *b);
            if sam_match {
                let sam_args: Vec<Value> = args.iter().skip(1).copied().collect();
                if let Some((em, call_args, ov)) = self.lambda_target(&lam, &sam_args)? {
                    if let Some(code) = em.code.clone() {
                        self.push_frame(em.method_idx, code, &call_args, 0)?;
                        if let Some(ov) = ov {
                            if let Some(top) = self.stack.last_mut() {
                                top.return_override = Some(ov);
                            }
                        }
                        self.halted = false;
                        self.halt_reason = None;
                    }
                    return Ok(());
                }
                if self.halted {
                    return Ok(()); // unsupported kind; reason recorded
                }
            }
        }
        let class = self.host.class_of(recv).ok_or_else(|| {
            AndroidError::Vm("call_object_method: receiver has no runtime class".into())
        })?;
        self.call_resolved(&class, name, params, ret, args)
    }

    /// Call an instance method on `recv` from the host *only when the
    /// receiver's class actually overrides it in the DEX* (fork
    /// milestone 10): the activity lifecycle callbacks (`onPause`,
    /// `onResume`, `onActivityResult`). Framework classes are not in
    /// the DEX, so an un-overridden callback resolves to nothing and
    /// this returns false without touching the VM — the runtime then
    /// skips the run_batch a real dispatch would need. Returns true
    /// when a frame was pushed (the caller runs the batch). `args`
    /// includes the receiver first, matching `call_resolved`.
    pub fn call_if_overridden(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> bool {
        let Some(class) = self.host.class_of(recv) else {
            return false;
        };
        let proto = crate::android::dex::ProtoId {
            shorty: String::new(),
            return_type: ret.to_string(),
            parameters: params.iter().map(|s| s.to_string()).collect(),
        };
        let probe = crate::android::dex::MethodId {
            class: class.clone(),
            proto,
            name: name.to_string(),
        };
        let Some(em) = self.resolve_virtual(&class, &probe) else {
            return false;
        };
        if em.code.is_none() || em.access_flags & 0x0400 != 0 {
            return false;
        }
        let code = em.code.clone().expect("checked above");
        if self.push_frame(em.method_idx, code, args, 0).is_err() {
            return false;
        }
        self.halted = false;
        self.halt_reason = None;
        true
    }

    /// Resolve a method on `recv` to a concrete DEX body through
    /// the milestone-5/10 dispatch (class chain, then interface
    /// defaults), returning its method index and code. `None` when
    /// no DEX body implements it — framework methods and abstract
    /// declarations included. Shared by the between-batches host
    /// callers (`call_to_string`, the adapter snapshot).
    fn dex_body_for(
        &self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
    ) -> Option<(u32, CodeItem)> {
        let class = self.host.class_of(recv)?;
        let probe = crate::android::dex::MethodId {
            class: class.clone(),
            proto: crate::android::dex::ProtoId {
                shorty: String::new(),
                return_type: ret.to_string(),
                parameters: params.iter().map(|s| s.to_string()).collect(),
            },
            name: name.to_string(),
        };
        let em = self.resolve_dispatch(&class, &probe)?;
        if em.access_flags & 0x0400 != 0 {
            return None; // abstract declaration only
        }
        let code = em.code.clone()?;
        Some((em.method_idx, code))
    }

    /// Call a DEX-implemented method on `recv` from the host,
    /// between batches, and return its result (fork milestone 13).
    /// `args` includes the receiver first. Returns `None` when the
    /// method has no DEX body or the call faults — a fault is
    /// swallowed the way `call_to_string` swallows a throwing
    /// `toString` (the halt state is cleared), because these calls
    /// serve rendering and must never take the app down.
    pub fn call_dex_method_result(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> Option<Value> {
        let (method_idx, code) = self.dex_body_for(recv, name, params, ret)?;
        if self.push_frame(method_idx, code, args, 0).is_err() {
            return None;
        }
        self.halted = false;
        self.halt_reason = None;
        let _ = self.run_batch(100_000);
        if self.halt_reason.is_some() {
            self.halt_reason = None;
            self.halted = true;
            return None;
        }
        Some(self.result)
    }

    /// The DEX field index of `class.field`, scanned from the
    /// field table (fork milestone 20). Framework classes are not
    /// defined in the DEX, but their fields are *referenced* from
    /// it (every `iget`/`iput` on a framework object names one),
    /// so the index exists whenever app code touches the field.
    /// The host needs this to read/write framework-object fields
    /// whose storage is the DEX-indexed instance field map (the
    /// `Message.callback` / `Message.what` pair behind Handler
    /// message delivery).
    pub fn field_index_of(&self, class: &str, name: &str) -> Option<u32> {
        self.dex
            .fields
            .iter()
            .position(|f| f.class == class && f.name == name)
            .map(|i| i as u32)
    }

    /// The `Runnable` a `Message` carries, if any (fork milestone
    /// 20): `Message.callback`, read through the DEX-indexed
    /// field store. `None` when the field was never referenced by
    /// the app's DEX (so nothing could have set it) or is null.
    pub fn message_callback(&self, msg: Value) -> Option<Value> {
        let idx = self.field_index_of("Landroid/os/Message;", "callback")?;
        let cb = self.host.get_field(msg, idx);
        if cb == Value::Obj(0) || cb == Value::Int(0) {
            None
        } else {
            Some(cb)
        }
    }

    /// Materialise a `Message` for a queued `sendEmptyMessage`
    /// (fork milestone 20): a fresh instance with its `what`
    /// field set, exactly what `Handler.obtainMessage(what)`
    /// would hand the delivery path.
    pub fn new_empty_message(&mut self, what: i32) -> Value {
        let msg = self
            .host
            .alloc_instance("Landroid/os/Message;".to_string());
        if let Some(idx) = self.field_index_of("Landroid/os/Message;", "what") {
            self.host.set_field(msg, idx, Value::Int(what));
        }
        msg
    }

    /// Call a framework callback the host drives (fork milestone
    /// 16: the options-menu lifecycle — `onCreateOptionsMenu`,
    /// `onPrepareOptionsMenu`, `onOptionsItemSelected`) and report
    /// exactly what happened, unlike `call_dex_method_result`,
    /// which folds "not overridden" and "faulted" into the same
    /// `None`. A fault is *contained* the same way (the halt state
    /// is cleared so the session survives — an app whose menu
    /// callback throws should not brick the whole runtime), but
    /// the reason travels back in `CallbackOutcome::Faulted` so
    /// the caller can log it. `args` includes the receiver first.
    pub fn call_callback(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> CallbackOutcome {
        let Some((method_idx, code)) = self.dex_body_for(recv, name, params, ret) else {
            return CallbackOutcome::NotOverridden;
        };
        if let Err(e) = self.push_frame(method_idx, code, args, 0) {
            return CallbackOutcome::Faulted(format!("{e}"));
        }
        self.halted = false;
        self.halt_reason = None;
        let _ = self.run_batch(100_000);
        if let Some(reason) = self.halt_reason.take() {
            self.halted = true;
            return CallbackOutcome::Faulted(reason);
        }
        CallbackOutcome::Returned(self.result)
    }

    /// Call a DEX method on `recv` synchronously from inside an
    /// invoke (fork milestone 18): push its frame above the
    /// current stack and step until the stack returns to its
    /// previous depth — the bounded pattern `ensure_initialized`
    /// uses for `<clinit>`. Returns the call's result, or `None`
    /// when the method has no DEX body or the call faulted (an
    /// uncaught exception then sits in the halt state, as if the
    /// calling instruction itself had thrown).
    fn call_dex_bounded(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> Option<Value> {
        let (midx, code) = self.dex_body_for(recv, name, params, ret)?;
        let depth = self.stack.len();
        if self.push_frame(midx, code, args, 0).is_err() {
            return None;
        }
        let mut budget: u64 = 0;
        while self.stack.len() > depth && !self.halted {
            match self.step() {
                Ok(_) => {}
                Err(e) => {
                    self.halted = true;
                    if self.halt_reason.is_none() {
                        self.halt_reason = Some(format!(
                            "synchronous DEX call to {name} failed: {e}"
                        ));
                    }
                    break;
                }
            }
            budget += 1;
            if budget > 1_000_000 {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "synchronous DEX call to {name} did not terminate"
                ));
                break;
            }
        }
        if self.halt_reason.is_some() || self.stack.len() != depth {
            return None;
        }
        Some(self.result)
    }

    /// Call a `java.util.function` object synchronously from
    /// inside an invoke (fork milestone 19): host lambda objects
    /// dispatch through the LambdaMetafactory machinery, DEX
    /// classes through `call_dex_bounded`. Used by the stream
    /// terminal executor below.
    fn call_function_bounded(
        &mut self,
        recv: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) -> Option<Value> {
        if let Some(lam) = self.host.lambda_info(recv) {
            if lam.sam_name == name && lam.sam_params.len() == params.len() {
                let sam_args: Vec<Value> = args.iter().skip(1).copied().collect();
                let (em, call_args, ov) = self.lambda_target(&lam, &sam_args).ok()??;
                let code = em.code.clone()?;
                let depth = self.stack.len();
                if self.push_frame(em.method_idx, code, &call_args, 0).is_err() {
                    return None;
                }
                if let Some(ov) = ov {
                    if let Some(top) = self.stack.last_mut() {
                        top.return_override = Some(ov);
                    }
                }
                let mut budget: u64 = 0;
                while self.stack.len() > depth && !self.halted {
                    match self.step() {
                        Ok(_) => {}
                        Err(e) => {
                            self.halted = true;
                            if self.halt_reason.is_none() {
                                self.halt_reason = Some(format!(
                                    "stream function call to {name} failed: {e}"
                                ));
                            }
                            break;
                        }
                    }
                    budget += 1;
                    if budget > 1_000_000 {
                        self.halted = true;
                        self.halt_reason = Some(format!(
                            "stream function call to {name} did not terminate"
                        ));
                        break;
                    }
                }
                if self.halt_reason.is_some() || self.stack.len() != depth {
                    return None;
                }
                return Some(self.result);
            }
        }
        self.call_dex_bounded(recv, name, params, ret, args)
    }

    /// Apply a stream pipeline's stages, calling DEX function
    /// objects where a stage carries one (fork milestone 19).
    fn apply_stream_ops_vm(
        &mut self,
        elems: Vec<Value>,
        ops: &[crate::android::hle::StreamOp],
    ) -> Option<Vec<Value>> {
        use crate::android::hle::StreamOp;
        const OBJ: &str = "Ljava/lang/Object;";
        let mut out = elems;
        for op in ops {
            match op {
                StreamOp::Map(f) => {
                    let f = *f;
                    let mut next = Vec::with_capacity(out.len());
                    for e in out {
                        next.push(self.call_function_bounded(
                            f,
                            "apply",
                            &[OBJ],
                            OBJ,
                            &[f, e],
                        )?);
                    }
                    out = next;
                }
                StreamOp::Filter(p) => {
                    let p = *p;
                    let mut next = Vec::new();
                    for e in out {
                        let keep = self.call_function_bounded(
                            p,
                            "test",
                            &[OBJ],
                            "Z",
                            &[p, e],
                        )?;
                        if keep.as_int() != 0 {
                            next.push(e);
                        }
                    }
                    out = next;
                }
                StreamOp::Peek(c) => {
                    let c = *c;
                    for e in &out {
                        self.call_function_bounded(
                            c,
                            "accept",
                            &[OBJ],
                            "V",
                            &[c, *e],
                        )?;
                    }
                }
                StreamOp::FlatMap(f) => {
                    let f = *f;
                    let mut next = Vec::new();
                    for e in out {
                        let sub = self.call_function_bounded(
                            f,
                            "apply",
                            &[OBJ],
                            "Ljava/util/stream/Stream;",
                            &[f, e],
                        )?;
                        if sub == Value::Obj(0) {
                            continue;
                        }
                        let (sub_elems, sub_ops) = self.host.stream_parts(sub)?;
                        let applied = self.apply_stream_ops_vm(sub_elems, &sub_ops)?;
                        next.extend(applied);
                    }
                    out = next;
                }
                StreamOp::Sorted(Some(cmp)) => {
                    let cmp = *cmp;
                    // Insertion sort: pipelines are short, and a
                    // comparator call per comparison keeps the
                    // borrow story simple.
                    for i in 1..out.len() {
                        let mut j = i;
                        while j > 0 {
                            let c = self.call_function_bounded(
                                cmp,
                                "compare",
                                &[OBJ, OBJ],
                                "I",
                                &[cmp, out[j - 1], out[j]],
                            )?;
                            if c.as_int() > 0 {
                                out.swap(j - 1, j);
                                j -= 1;
                            } else {
                                break;
                            }
                        }
                    }
                }
                host_op => {
                    out = self
                        .host
                        .apply_host_stream_ops(out, std::slice::from_ref(host_op))?;
                }
            }
        }
        Some(out)
    }

    /// Execute a stream terminal operation the HLE recorded in
    /// `pending_stream_terminal` (fork milestone 19): apply the
    /// pipeline with real DEX function calls, then run the
    /// terminal action. Returns the value the invoke should
    /// answer, or `None` to keep the HLE's placeholder (a
    /// degraded but non-fatal outcome; a hard fault halts the
    /// VM with its reason, as a throwing terminal would).
    fn exec_pending_stream_terminal(&mut self) -> Option<Value> {
        use crate::android::hle::StreamTerminal;
        const OBJ: &str = "Ljava/lang/Object;";
        let term = self.host.pending_stream_terminal.take()?;
        match term {
            StreamTerminal::OptionalIfPresent { value, consumer } => {
                self.call_function_bounded(
                    consumer,
                    "accept",
                    &[OBJ],
                    "V",
                    &[consumer, value],
                )?;
                None
            }
            StreamTerminal::OptionalOrElseGet { supplier } => self
                .call_function_bounded(supplier, "get", &[], OBJ, &[supplier]),
            StreamTerminal::Collect { stream, collector } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                if let Some(hc) = self.host.is_host_collector(collector) {
                    return self.host.finish_host_collect(&hc, applied);
                }
                // The Collector protocol, driven for real:
                // supplier → accumulator per element → finisher.
                let supplier = self.call_function_bounded(
                    collector,
                    "supplier",
                    &[],
                    "Ljava/util/function/Supplier;",
                    &[collector],
                )?;
                let container = self.call_function_bounded(
                    supplier,
                    "get",
                    &[],
                    OBJ,
                    &[supplier],
                )?;
                let accumulator = self.call_function_bounded(
                    collector,
                    "accumulator",
                    &[],
                    "Ljava/util/function/BiConsumer;",
                    &[collector],
                )?;
                for e in applied {
                    self.call_function_bounded(
                        accumulator,
                        "accept",
                        &[OBJ, OBJ],
                        "V",
                        &[accumulator, container, e],
                    )?;
                }
                let finisher = self.call_function_bounded(
                    collector,
                    "finisher",
                    &[],
                    "Ljava/util/function/Function;",
                    &[collector],
                )?;
                self.call_function_bounded(
                    finisher,
                    "apply",
                    &[OBJ],
                    OBJ,
                    &[finisher, container],
                )
            }
            StreamTerminal::ForEach { stream, consumer } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                for e in applied {
                    self.call_function_bounded(
                        consumer,
                        "accept",
                        &[OBJ],
                        "V",
                        &[consumer, e],
                    )?;
                }
                Some(Value::Int(0))
            }
            StreamTerminal::AnyMatch { stream, predicate }
            | StreamTerminal::AllMatch { stream, predicate }
            | StreamTerminal::NoneMatch { stream, predicate } => {
                enum MatchKind {
                    Any,
                    All,
                    None,
                }
                let kind = match &term {
                    StreamTerminal::AnyMatch { .. } => MatchKind::Any,
                    StreamTerminal::AllMatch { .. } => MatchKind::All,
                    _ => MatchKind::None,
                };
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                let mut any_hit = false;
                let mut all_hit = true;
                for e in applied {
                    let hit = self.call_function_bounded(
                        predicate,
                        "test",
                        &[OBJ],
                        "Z",
                        &[predicate, e],
                    )?;
                    if hit.as_int() != 0 {
                        any_hit = true;
                        if matches!(kind, MatchKind::Any | MatchKind::None) {
                            break;
                        }
                    } else {
                        all_hit = false;
                        if matches!(kind, MatchKind::All) {
                            break;
                        }
                    }
                }
                let result = match kind {
                    MatchKind::Any => any_hit,
                    MatchKind::All => all_hit,
                    MatchKind::None => !any_hit,
                };
                Some(Value::Int(result as i32))
            }
            StreamTerminal::Reduce {
                stream,
                identity,
                op,
                wrap_optional,
            } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                let mut iter = applied.into_iter();
                let mut acc = match identity {
                    Some(id) => id,
                    None => match iter.next() {
                        Some(first) => first,
                        None => return Some(self.host.alloc_optional(None)),
                    },
                };
                for e in iter {
                    acc = self.call_function_bounded(
                        op,
                        "apply",
                        &[OBJ, OBJ],
                        OBJ,
                        &[op, acc, e],
                    )?;
                }
                if wrap_optional {
                    Some(self.host.alloc_optional(Some(acc)))
                } else {
                    Some(acc)
                }
            }
            StreamTerminal::Min { stream, comparator }
            | StreamTerminal::Max { stream, comparator } => {
                let want_max = matches!(term, StreamTerminal::Max { .. });
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                let mut best: Option<Value> = None;
                for e in applied {
                    best = Some(match best {
                        None => e,
                        Some(b) => {
                            let c = self
                                .call_function_bounded(
                                    comparator,
                                    "compare",
                                    &[OBJ, OBJ],
                                    "I",
                                    &[comparator, b, e],
                                )
                                .map(|v| v.as_int())
                                .unwrap_or_else(|| {
                                    self.host.natural_cmp(b, e) as i32
                                });
                            if (want_max && c < 0) || (!want_max && c > 0) {
                                e
                            } else {
                                b
                            }
                        }
                    });
                }
                Some(self.host.alloc_optional(best))
            }
            StreamTerminal::Iterator { stream } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                let list = self.host.alloc_list_snapshot(applied);
                Some(self.host.alloc_iterator(
                    crate::android::hle::IterSource::ListOf(list),
                ))
            }
            StreamTerminal::ToArray { stream } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                Some(self.host.alloc_array_elems_typed(
                    applied,
                    Some("Ljava/lang/Object;".to_string()),
                ))
            }
            StreamTerminal::Count { stream } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                Some(Value::Wide(applied.len() as i64))
            }
            StreamTerminal::First { stream } => {
                let (elems, ops) = self.host.stream_parts(stream)?;
                let applied = self.apply_stream_ops_vm(elems, &ops)?;
                Some(self.host.alloc_optional(applied.into_iter().next()))
            }
        }
    }

    /// Execute a reflective invocation the HLE recorded in
    /// `pending_reflect_invoke` (fork milestone 19): push the
    /// target method's frame by index and step until it returns
    /// — the bounded pattern of `call_dex_bounded`, keyed by
    /// method index because reflection already resolved it.
    /// Primitive results are boxed, as `Method.invoke` requires.
    fn exec_pending_reflect_invoke(&mut self) -> Option<Value> {
        use crate::android::hle::ReflectInvoke;
        let ri = self.host.pending_reflect_invoke.take()?;
        match ri {
            ReflectInvoke::Method {
                method_idx,
                ret,
                args,
            } => {
                let em = find_encoded(&self.dex, method_idx)?;
                let code = em.code.clone()?;
                let depth = self.stack.len();
                if self.push_frame(method_idx, code, &args, 0).is_err() {
                    return None;
                }
                let mut budget: u64 = 0;
                while self.stack.len() > depth && !self.halted {
                    match self.step() {
                        Ok(_) => {}
                        Err(e) => {
                            self.halted = true;
                            if self.halt_reason.is_none() {
                                self.halt_reason = Some(format!(
                                    "reflective invoke failed: {e}"
                                ));
                            }
                            break;
                        }
                    }
                    budget += 1;
                    if budget > 1_000_000 {
                        self.halted = true;
                        self.halt_reason =
                            Some("reflective invoke did not terminate".into());
                        break;
                    }
                }
                if self.halt_reason.is_some() || self.stack.len() != depth {
                    return None;
                }
                let raw = self.result;
                match ret.as_str() {
                    "V" => Some(Value::Obj(0)),
                    "Z" | "B" | "C" | "S" | "I" | "J" | "F" | "D" => {
                        Some(self.host.box_for_type(&ret, raw))
                    }
                    _ => Some(raw),
                }
            }
            // Constructors keep the milestone-18 mechanism
            // (`pending_sync_inits`); nothing records this
            // variant today.
            ReflectInvoke::Constructor { .. } => None,
        }
    }

    /// Materialise `iterator()` / `listIterator()` for a
    /// DEX-implemented list whose iterator is inherited from a
    /// framework collection base (fork milestone 18; see the
    /// call-site comment in `do_invoke_with_regs`). Returns the
    /// host iterator over a snapshot of the list's current
    /// elements, or `None` when the receiver is not such a list
    /// (no DEX `size()`/`get(int)` pair) — the caller then falls
    /// through to the ordinary stub.
    fn snapshot_iterator_for_dex_list(
        &mut self,
        method: &crate::android::dex::MethodId,
        args: &[Value],
    ) -> Option<Value> {
        use crate::android::hle::IterSource;
        let is_iterator = method.name == "iterator"
            && method.proto.parameters.is_empty()
            && method.proto.return_type == "Ljava/util/Iterator;";
        let is_list_iterator = method.name == "listIterator"
            && method.proto.return_type == "Ljava/util/ListIterator;"
            && (method.proto.parameters.is_empty()
                || method.proto.parameters == ["I"]);
        if !is_iterator && !is_list_iterator {
            return None;
        }
        let recv = *args.first()?;
        if is_null(recv) {
            return None;
        }
        // The list's own accessors must be DEX code; a host
        // collection would have been claimed by the HLE long
        // before resolution failed.
        if self.dex_body_for(recv, "size", &[], "I").is_none()
            || self
                .dex_body_for(recv, "get", &["I"], "Ljava/lang/Object;")
                .is_none()
        {
            return None;
        }
        let size = self.call_dex_bounded(recv, "size", &[], "I", &[recv])?.as_int();
        if !(0..=1_000_000).contains(&size) {
            return None;
        }
        let mut elems = Vec::with_capacity(size as usize);
        for i in 0..size {
            let item = self.call_dex_bounded(
                recv,
                "get",
                &["I"],
                "Ljava/lang/Object;",
                &[recv, Value::Int(i)],
            )?;
            elems.push(item);
        }
        let snapshot = self.host.alloc_list_snapshot(elems);
        let it = self.host.alloc_iterator(IterSource::ListOf(snapshot));
        if is_list_iterator && method.proto.parameters.len() == 1 {
            let idx = args.get(1)?.as_int();
            self.host.set_iterator_cursor(it, idx.max(0) as usize);
        }
        Some(it)
    }

    /// Snapshot the rows of a `ListView` adapter implemented in DEX
    /// code (fork milestone 13): invoke the adapter's real
    /// `getCount()` and `getItem(int)` through the VM, plus its
    /// `getItemId(int)` when the adapter's hierarchy actually
    /// overrides it with a DEX body (otherwise the ids are the
    /// positions, `BaseAdapter`'s default). Returns `None` when the
    /// adapter does not implement the count/item pair in DEX — the
    /// caller then renders no rows for it. `getView` is *not*
    /// called: rows are materialised as text from the item, exactly
    /// the milestone-12 approximation (see MILESTONE.md).
    pub fn call_adapter_snapshot(
        &mut self,
        adapter: Value,
    ) -> Option<(Vec<Value>, Vec<i64>)> {
        let count = self
            .call_dex_method_result(adapter, "getCount", &[], "I", &[adapter])?
            .as_int();
        if !(0..=100_000).contains(&count) {
            return None;
        }
        let mut items = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item = self.call_dex_method_result(
                adapter,
                "getItem",
                &["I"],
                "Ljava/lang/Object;",
                &[adapter, Value::Int(i)],
            )?;
            items.push(item);
        }
        let has_ids = self
            .dex_body_for(adapter, "getItemId", &["I"], "J")
            .is_some();
        let mut ids = Vec::with_capacity(count as usize);
        for i in 0..count {
            let id = if has_ids {
                self.call_dex_method_result(
                    adapter,
                    "getItemId",
                    &["I"],
                    "J",
                    &[adapter, Value::Int(i)],
                )
                .map(|v| v.as_wide())
                .unwrap_or(i as i64)
            } else {
                i as i64
            };
            ids.push(id);
        }
        Some((items, ids))
    }

    /// Snapshot the rows of an AndroidX preference screen (fork
    /// milestone 18): the screen's `RecyclerView` is driven by a
    /// `PreferenceGroupAdapter` whose `getItem(int)` returns the
    /// flattened `Preference` rows (categories included). Each
    /// row's display text is read through the preference's own
    /// DEX getters — `getTitle()`, `getSummary()` (a
    /// `ListPreference`'s simple summary provider resolves to
    /// the current entry), and `isChecked()` for
    /// `TwoStatePreference` rows, rendered with a `[x]`/`[ ]`
    /// marker. Returns the item values paired with their row
    /// texts, or `None` when the adapter does not have the
    /// preference-adapter shape.
    pub fn call_preference_snapshot(
        &mut self,
        adapter: Value,
    ) -> Option<Vec<(Value, String)>> {
        let count = self
            .call_dex_method_result(adapter, "getItemCount", &[], "I", &[adapter])?
            .as_int();
        if !(0..=10_000).contains(&count) {
            return None;
        }
        let mut rows = Vec::with_capacity(count as usize);
        for i in 0..count {
            let item = self.call_dex_method_result(
                adapter,
                "getItem",
                &["I"],
                "Landroidx/preference/Preference;",
                &[adapter, Value::Int(i)],
            )?;
            if matches!(item, Value::Obj(0)) {
                continue;
            }
            let text = self.preference_row_text(item);
            rows.push((item, text));
        }
        Some(rows)
    }

    /// One preference row's display text, read through the
    /// preference's own getters (see `call_preference_snapshot`).
    fn preference_row_text(&mut self, item: Value) -> String {
        let title = self
            .call_dex_method_result(
                item,
                "getTitle",
                &[],
                "Ljava/lang/CharSequence;",
                &[item],
            )
            .and_then(|v| self.host.string_content(v))
            .unwrap_or_default();
        let summary = self
            .call_dex_method_result(
                item,
                "getSummary",
                &[],
                "Ljava/lang/CharSequence;",
                &[item],
            )
            .and_then(|v| self.host.string_content(v))
            .unwrap_or_default();
        // Only TwoStatePreference has a DEX `isChecked` body;
        // for every other row the probe simply finds none.
        let checked = self
            .call_dex_method_result(item, "isChecked", &[], "Z", &[item])
            .map(|v| v.as_int() != 0);
        let mut line = String::new();
        if let Some(c) = checked {
            line.push_str(if c { "[x] " } else { "[ ] " });
        }
        line.push_str(&title);
        if !summary.is_empty() && summary != title {
            line.push_str(": ");
            line.push_str(&summary);
        }
        line
    }

    /// Call `toString()` on `recv` from the host and return the
    /// resulting string — but only when a DEX class in the receiver's
    /// hierarchy actually overrides it (fork milestone 12). Used by
    /// the runtime to render `ListView` rows for app-defined item
    /// types: HLE code cannot run DEX synchronously, so the
    /// resolution happens here, between batches, and the result is
    /// cached on the host (`HleHost::row_texts`). Returns `None`
    /// when the class does not override `toString` (the caller then
    /// uses the default `Class@hash` rendering), when the receiver
    /// has no DEX class, or when the override throws — a throwing
    /// `toString` would crash a real render pass; here it degrades
    /// to the default rendering and the halt state is cleared, so
    /// row resolution can never take the app down.
    pub fn call_to_string(&mut self, recv: Value) -> Option<String> {
        let class = self.host.class_of(recv)?;
        let probe = crate::android::dex::MethodId {
            class: class.clone(),
            proto: crate::android::dex::ProtoId {
                shorty: "L".to_string(),
                return_type: "Ljava/lang/String;".to_string(),
                parameters: Vec::new(),
            },
            name: "toString".to_string(),
        };
        let em = self.resolve_dispatch(&class, &probe)?;
        let code = em.code.clone()?;
        if em.access_flags & 0x0400 != 0 {
            return None; // abstract declaration only — no override body
        }
        // The defining class must be a DEX class of the app (any
        // framework toString is HLE territory, already covered by
        // the host's value_of_string).
        let defining = self.dex.methods.get(em.method_idx as usize)?.class.clone();
        if defining == "Ljava/lang/Object;" {
            return None;
        }
        if self.push_frame(em.method_idx, code, &[recv], 0).is_err() {
            return None;
        }
        self.halted = false;
        self.halt_reason = None;
        let _ = self.run_batch(100_000);
        if self.halt_reason.is_some() {
            // The override threw (or hit an unsupported op): swallow
            // it — rendering must not crash — and restore the idle
            // halted state the caller expects between batches.
            self.halt_reason = None;
            self.halted = true;
            return None;
        }
        let result = self.result;
        self.host.string_content(result)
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

/// A register value counts as a null reference both as `Obj(0)` and as
/// the integer 0 a `const/4 vX, #0` leaves behind — DEX code uses the
/// latter for null literals.
fn is_null(v: Value) -> bool {
    matches!(v, Value::Obj(0) | Value::Int(0))
}

/// True for a single-letter primitive type descriptor (`Z B C D F I
/// J S`); class descriptors start with `L` and array descriptors
/// with `[`, and both are longer than one character.
fn is_primitive_desc(desc: &str) -> bool {
    desc.len() == 1 && "ZBCDFIJS".contains(desc)
}

/// A Java-source-style rendering of a type descriptor for exception
/// messages (fork milestone 13): `Ljava/lang/String;` →
/// `java.lang.String`, `[Ljava/lang/String;` → `java.lang.String[]`,
/// `[[I` → `int[][]`, `J` → `long`.
fn java_type_name(desc: &str) -> String {
    let mut dims = 0;
    let mut rest = desc;
    while let Some(r) = rest.strip_prefix('[') {
        dims += 1;
        rest = r;
    }
    let base = match rest {
        "Z" => "boolean".to_string(),
        "B" => "byte".to_string(),
        "C" => "char".to_string(),
        "D" => "double".to_string(),
        "F" => "float".to_string(),
        "I" => "int".to_string(),
        "J" => "long".to_string(),
        "S" => "short".to_string(),
        _ => crate::android::hle::dotted_name(rest),
    };
    let mut out = base;
    for _ in 0..dims {
        out.push_str("[]");
    }
    out
}

/// `ArithmeticException: / by zero`, the message ART uses for integer
/// and long division/remainder by zero.
fn arith_throw() -> AndroidError {
    AndroidError::Throw {
        class: "Ljava/lang/ArithmeticException;".into(),
        message: "/ by zero".into(),
    }
}

fn npe_throw(message: &str) -> AndroidError {
    AndroidError::Throw {
        class: "Ljava/lang/NullPointerException;".into(),
        message: message.into(),
    }
}

fn aioobe_throw(len: i32, idx: i32) -> AndroidError {
    AndroidError::Throw {
        class: "Ljava/lang/ArrayIndexOutOfBoundsException;".into(),
        message: format!("length={len}; index={idx}"),
    }
}

/// Format one `StringConcatFactory` bootstrap constant (the values
/// a `\u{2}` recipe slot consumes): strings verbatim, primitives by
/// value, method types in descriptor form.
fn concat_const_string(c: &crate::android::dex::CallSiteArg) -> String {
    use crate::android::dex::CallSiteArg as A;
    match c {
        A::Str(s) => s.clone(),
        A::Int(i) => i.to_string(),
        A::Long(l) => l.to_string(),
        A::Byte(b) => b.to_string(),
        A::Short(s) => s.to_string(),
        A::Char(ch) => char::from_u32(*ch as u32)
            .unwrap_or('\u{fffd}')
            .to_string(),
        A::Float(f) => f.to_string(),
        A::Double(d) => d.to_string(),
        A::Boolean(b) => {
            if *b {
                "true".into()
            } else {
                "false".into()
            }
        }
        A::Null => "null".into(),
        A::MethodType(p) => {
            let mut s = String::from("(");
            for param in &p.parameters {
                s.push_str(param);
            }
            s.push(')');
            s.push_str(&p.return_type);
            s
        }
        A::Type(t) => crate::android::hle::dotted_name(t),
        _ => String::new(),
    }
}

/// Float binary operation (`op` is the 23x opcode 0xa6–0xaa). Rust's
/// `f32` operators match Java semantics, including the truncating
/// remainder and ±Infinity/NaN on division by zero.
fn float_binop(op: u8, lhs: f32, rhs: f32) -> f32 {
    match op {
        opcodes::ADD_FLOAT => lhs + rhs,
        opcodes::SUB_FLOAT => lhs - rhs,
        opcodes::MUL_FLOAT => lhs * rhs,
        opcodes::DIV_FLOAT => lhs / rhs,
        opcodes::REM_FLOAT => lhs % rhs,
        _ => 0.0,
    }
}

/// Double binary operation (`op` is the 23x opcode 0xab–0xaf).
fn double_binop(op: u8, lhs: f64, rhs: f64) -> f64 {
    match op {
        opcodes::ADD_DOUBLE => lhs + rhs,
        opcodes::SUB_DOUBLE => lhs - rhs,
        opcodes::MUL_DOUBLE => lhs * rhs,
        opcodes::DIV_DOUBLE => lhs / rhs,
        opcodes::REM_DOUBLE => lhs % rhs,
        _ => 0.0,
    }
}

/// Shared `cmpg`/`cmpl` comparison: NaN compares greater for `cmpg`
/// (result 1 when either operand is NaN) and less for `cmpl` (-1).
fn fcmp(x: f64, y: f64, nan_is_greater: bool) -> i32 {
    if x > y {
        1
    } else if x == y {
        0
    } else if x < y {
        -1
    } else if nan_is_greater {
        1
    } else {
        -1
    }
}

/// Superclass of the well-known `java.lang` / framework classes.
/// The framework classes are not in the DEX, so their part of the
/// hierarchy is tabulated here; classes defined in the DEX use their
/// own `super_class_idx` instead (see `Vm::parent_of`).
fn builtin_parent(class: &str) -> Option<&'static str> {
    Some(match class {
        // Platform drawable classes (fork milestone 17): the
        // host's Drawable handles report these as their class —
        // the class AOSP's `Resources.getDrawable` inflation
        // would have produced for the resource — so the whole
        // family must resolve to `Drawable` for instanceof and
        // dispatch. (AnimatedVectorDrawable extends VectorDrawable
        // on the platform.)
        "Landroid/graphics/drawable/VectorDrawable;" => {
            "Landroid/graphics/drawable/Drawable;"
        }
        "Landroid/graphics/drawable/AnimatedVectorDrawable;" => {
            "Landroid/graphics/drawable/VectorDrawable;"
        }
        "Landroid/graphics/drawable/GradientDrawable;"
        | "Landroid/graphics/drawable/StateListDrawable;"
        | "Landroid/graphics/drawable/LayerDrawable;"
        | "Landroid/graphics/drawable/BitmapDrawable;"
        | "Landroid/graphics/drawable/RippleDrawable;"
        | "Landroid/graphics/drawable/InsetDrawable;"
        | "Landroid/graphics/drawable/ClipDrawable;"
        | "Landroid/graphics/drawable/RotateDrawable;"
        | "Landroid/graphics/drawable/ScaleDrawable;"
        | "Landroid/graphics/drawable/TransitionDrawable;"
        | "Landroid/graphics/drawable/ColorDrawable;" => {
            "Landroid/graphics/drawable/Drawable;"
        }
        "Ljava/lang/Throwable;" => "Ljava/lang/Object;",
        "Ljava/lang/Error;" => "Ljava/lang/Throwable;",
        "Ljava/lang/Exception;" => "Ljava/lang/Throwable;",
        "Ljava/lang/RuntimeException;" => "Ljava/lang/Exception;",
        "Ljava/lang/ArithmeticException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/NullPointerException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/IndexOutOfBoundsException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/ArrayIndexOutOfBoundsException;" => "Ljava/lang/IndexOutOfBoundsException;",
        "Ljava/lang/StringIndexOutOfBoundsException;" => "Ljava/lang/IndexOutOfBoundsException;",
        "Ljava/lang/ClassCastException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/ArrayStoreException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/IllegalArgumentException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/NumberFormatException;" => "Ljava/lang/IllegalArgumentException;",
        "Ljava/lang/IllegalStateException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/UnsupportedOperationException;" => "Ljava/lang/RuntimeException;",
        "Ljava/util/NoSuchElementException;" => "Ljava/lang/RuntimeException;",
        // Database family (fork milestone 19): the SQLite
        // exception chain (so catch (SQLException) and catch
        // (RuntimeException) both see engine failures) and the
        // framework classes the HLE database surface reports.
        "Landroid/database/SQLException;" => "Ljava/lang/RuntimeException;",
        "Landroid/database/sqlite/SQLiteException;" => {
            "Landroid/database/SQLException;"
        }
        "Landroid/database/sqlite/SQLiteConstraintException;" => {
            "Landroid/database/sqlite/SQLiteException;"
        }
        "Landroid/database/sqlite/SQLiteDoneException;" => {
            "Landroid/database/sqlite/SQLiteException;"
        }
        "Landroid/database/sqlite/SQLiteCantOpenDatabaseException;" => {
            "Landroid/database/sqlite/SQLiteException;"
        }
        "Landroid/database/CursorIndexOutOfBoundsException;" => {
            "Ljava/lang/IndexOutOfBoundsException;"
        }
        // Reflection family (fork milestone 19).
        "Ljava/lang/NoSuchFieldException;" => "Ljava/lang/Exception;",
        "Ljava/lang/NoSuchMethodException;" => {
            "Ljava/lang/ReflectiveOperationException;"
        }
        "Ljava/lang/ReflectiveOperationException;" => "Ljava/lang/Exception;",
        "Ljava/lang/reflect/Field;" => "Ljava/lang/reflect/AccessibleObject;",
        "Ljava/lang/reflect/Method;" => "Ljava/lang/reflect/AccessibleObject;",
        "Ljava/lang/reflect/Constructor;" => "Ljava/lang/reflect/AccessibleObject;",
        "Ljava/lang/reflect/AccessibleObject;" => "Ljava/lang/Object;",
        "Landroid/database/sqlite/SQLiteOpenHelper;" => "Ljava/lang/Object;",
        "Landroid/database/sqlite/SQLiteDatabase;" => "Ljava/lang/Object;",
        "Landroid/database/sqlite/SQLiteClosable;" => "Ljava/lang/Object;",
        "Landroid/database/sqlite/SQLiteProgram;" => {
            "Landroid/database/sqlite/SQLiteClosable;"
        }
        "Landroid/database/sqlite/SQLiteStatement;" => {
            "Landroid/database/sqlite/SQLiteProgram;"
        }
        "Landroid/database/sqlite/SQLiteCursor;" => {
            "Landroid/database/AbstractCursor;"
        }
        "Landroid/database/AbstractCursor;" => "Ljava/lang/Object;",
        "Landroid/content/ContentValues;" => "Ljava/lang/Object;",
        "Ljava/util/InputMismatchException;" => "Ljava/util/NoSuchElementException;",
        "Ljava/util/IllegalFormatException;" => "Ljava/lang/IllegalArgumentException;",
        "Ljava/nio/charset/UnsupportedCharsetException;" => {
            "Ljava/lang/IllegalArgumentException;"
        }
        "Ljava/nio/charset/IllegalCharsetNameException;" => {
            "Ljava/lang/IllegalArgumentException;"
        }
        "Ljava/lang/ClassNotFoundException;" => "Ljava/lang/Exception;",
        "Ljava/io/IOException;" => "Ljava/lang/Exception;",
        // The io exception family (fork milestone 17): without
        // FileNotFoundException's link, `catch (Exception)` in
        // app code could not match the exception a missing diary
        // entry file raises — it escaped as uncaught.
        "Ljava/io/FileNotFoundException;" => "Ljava/io/IOException;",
        "Ljava/io/EOFException;" => "Ljava/io/IOException;",
        "Ljava/io/InterruptedIOException;" => "Ljava/io/IOException;",
        "Ljava/io/UnsupportedEncodingException;" => "Ljava/io/IOException;",
        "Ljava/lang/SecurityException;" => "Ljava/lang/RuntimeException;",
        "Ljava/lang/NegativeArraySizeException;" => {
            "Ljava/lang/RuntimeException;"
        }
        "Ljava/lang/LinkageError;" => "Ljava/lang/Error;",
        "Ljava/lang/NoClassDefFoundError;" => "Ljava/lang/LinkageError;",
        "Ljava/lang/ExceptionInInitializerError;" => {
            "Ljava/lang/LinkageError;"
        }
        // Core library chain (milestone 11): wrappers, collections.
        "Ljava/lang/Number;" => "Ljava/lang/Object;",
        "Ljava/lang/Integer;" => "Ljava/lang/Number;",
        "Ljava/lang/Long;" => "Ljava/lang/Number;",
        "Ljava/lang/Double;" => "Ljava/lang/Number;",
        "Ljava/lang/Float;" => "Ljava/lang/Number;",
        "Ljava/lang/Byte;" => "Ljava/lang/Number;",
        "Ljava/lang/Short;" => "Ljava/lang/Number;",
        "Ljava/lang/Boolean;" => "Ljava/lang/Object;",
        "Ljava/lang/Character;" => "Ljava/lang/Object;",
        "Ljava/util/AbstractCollection;" => "Ljava/lang/Object;",
        "Ljava/util/AbstractList;" => "Ljava/util/AbstractCollection;",
        "Ljava/util/AbstractSet;" => "Ljava/util/AbstractCollection;",
        "Ljava/util/ArrayList;" => "Ljava/util/AbstractList;",
        "Ljava/util/Arrays$ArrayList;" => "Ljava/util/AbstractList;",
        "Ljava/util/concurrent/ThreadPoolExecutor;" => {
            "Ljava/util/concurrent/AbstractExecutorService;"
        }
        "Ljava/util/concurrent/AbstractExecutorService;" => "Ljava/lang/Object;",
        "Ljava/util/concurrent/FutureTask;" => "Ljava/lang/Object;",
        "Landroid/app/ActionBar;" => "Ljava/lang/Object;",
        "Landroid/text/SpannableStringBuilder;" => "Ljava/lang/Object;",
        "Ljava/util/regex/Pattern;" => "Ljava/lang/Object;",
        "Ljava/util/regex/Matcher;" => "Ljava/lang/Object;",
        "Ljava/util/HashSet;" => "Ljava/util/AbstractSet;",
        "Ljava/util/LinkedHashSet;" => "Ljava/util/HashSet;",
        "Ljava/util/AbstractMap;" => "Ljava/lang/Object;",
        "Ljava/util/HashMap;" => "Ljava/util/AbstractMap;",
        "Ljava/util/LinkedHashMap;" => "Ljava/util/HashMap;",
        "Ljava/util/HashMap$KeySet;" => "Ljava/util/AbstractSet;",
        "Ljava/util/HashMap$Values;" => "Ljava/util/AbstractCollection;",
        "Ljava/util/HashMap$EntrySet;" => "Ljava/util/AbstractSet;",
        "Ljava/util/HashMap$Node;" => "Ljava/lang/Object;",
        "Ljava/util/ArrayList$Itr;" => "Ljava/lang/Object;",
        "Ljava/util/HashMap$KeyIterator;" => "Ljava/lang/Object;",
        "Ljava/util/HashMap$ValueIterator;" => "Ljava/lang/Object;",
        "Ljava/util/HashMap$EntryIterator;" => "Ljava/lang/Object;",
        "Ljava/util/Formatter;" => "Ljava/lang/Object;",
        "Ljava/util/Calendar;" => "Ljava/lang/Object;",
        "Ljava/util/GregorianCalendar;" => "Ljava/util/Calendar;",
        "Ljava/io/File;" => "Ljava/lang/Object;",
        "Ljava/text/Format;" => "Ljava/lang/Object;",
        "Ljava/text/DateFormat;" => "Ljava/text/Format;",
        "Ljava/text/SimpleDateFormat;" => "Ljava/text/DateFormat;",
        "Ljava/util/Date;" => "Ljava/lang/Object;",
        "Ljava/sql/Date;" => "Ljava/util/Date;",
        "Ljava/util/TimeZone;" => "Ljava/lang/Object;",
        "Ljava/lang/String;" => "Ljava/lang/Object;",
        "Ljava/lang/StringBuilder;" => "Ljava/lang/Object;",
        "Ljava/lang/StringBuffer;" => "Ljava/lang/Object;",
        // Android framework chain used by the milestone-5 launch path.
        "Landroid/app/Activity;" => "Landroid/content/ContextThemeWrapper;",
        "Landroid/content/ContextThemeWrapper;" => "Landroid/content/ContextWrapper;",
        "Landroid/content/ContextWrapper;" => "Landroid/content/Context;",
        // Application and Service are ContextWrappers too (fork
        // milestone 19): without these, an app casting its own
        // Application subclass to Context — Dagger modules do
        // exactly that — failed check-cast.
        "Landroid/app/Application;" => "Landroid/content/ContextWrapper;",
        "Landroid/app/Service;" => "Landroid/content/ContextWrapper;",
        "Landroid/content/Context;" => "Ljava/lang/Object;",
        "Landroid/view/View;" => "Ljava/lang/Object;",
        "Landroid/view/ViewGroup;" => "Landroid/view/View;",
        "Landroid/widget/TextView;" => "Landroid/view/View;",
        "Landroid/widget/Button;" => "Landroid/widget/TextView;",
        "Landroid/widget/EditText;" => "Landroid/widget/TextView;",
        "Landroid/widget/LinearLayout;" => "Landroid/view/ViewGroup;",
        "Landroid/widget/FrameLayout;" => "Landroid/view/ViewGroup;",
        // The rest of the framework view family (fork milestone
        // 17): `instanceof ViewGroup` / `instanceof TextView`
        // checks by library code (ViewBinding's
        // findChildViewById above all) need the real chains —
        // without ScrollView's, a ScrollView root read as a leaf
        // and every child lookup missed.
        "Landroid/widget/ScrollView;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/HorizontalScrollView;" => {
            "Landroid/widget/FrameLayout;"
        }
        "Landroid/widget/RelativeLayout;" => "Landroid/view/ViewGroup;",
        "Landroid/widget/GridLayout;" => "Landroid/view/ViewGroup;",
        "Landroid/widget/TableLayout;" => "Landroid/widget/LinearLayout;",
        "Landroid/widget/TableRow;" => "Landroid/widget/LinearLayout;",
        "Landroid/widget/RadioGroup;" => "Landroid/widget/LinearLayout;",
        "Landroid/widget/NumberPicker;" => "Landroid/widget/LinearLayout;",
        "Landroid/widget/SearchView;" => "Landroid/widget/LinearLayout;",
        "Landroid/widget/DatePicker;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/TimePicker;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/CalendarView;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/MediaController;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/ViewAnimator;" => "Landroid/widget/FrameLayout;",
        "Landroid/widget/ViewSwitcher;" => "Landroid/widget/ViewAnimator;",
        "Landroid/widget/ViewFlipper;" => "Landroid/widget/ViewAnimator;",
        "Landroid/widget/ImageSwitcher;" => "Landroid/widget/ViewSwitcher;",
        "Landroid/widget/TextSwitcher;" => "Landroid/widget/ViewSwitcher;",
        "Landroid/widget/AbsoluteLayout;" => "Landroid/view/ViewGroup;",
        "Landroid/webkit/WebView;" => "Landroid/widget/AbsoluteLayout;",
        "Landroid/widget/Toolbar;" => "Landroid/view/ViewGroup;",
        "Landroid/widget/ImageView;" => "Landroid/view/View;",
        "Landroid/widget/ImageButton;" => "Landroid/widget/ImageView;",
        "Landroid/widget/CompoundButton;" => "Landroid/widget/Button;",
        "Landroid/widget/CheckBox;" => "Landroid/widget/CompoundButton;",
        "Landroid/widget/RadioButton;" => "Landroid/widget/CompoundButton;",
        "Landroid/widget/Switch;" => "Landroid/widget/CompoundButton;",
        "Landroid/widget/ToggleButton;" => "Landroid/widget/CompoundButton;",
        "Landroid/widget/AutoCompleteTextView;" => "Landroid/widget/EditText;",
        "Landroid/widget/MultiAutoCompleteTextView;" => {
            "Landroid/widget/AutoCompleteTextView;"
        }
        "Landroid/widget/CheckedTextView;" => "Landroid/widget/TextView;",
        "Landroid/widget/Chronometer;" => "Landroid/widget/TextView;",
        "Landroid/widget/TextClock;" => "Landroid/widget/TextView;",
        "Landroid/widget/ProgressBar;" => "Landroid/view/View;",
        "Landroid/widget/AbsSeekBar;" => "Landroid/widget/ProgressBar;",
        "Landroid/widget/SeekBar;" => "Landroid/widget/AbsSeekBar;",
        "Landroid/widget/RatingBar;" => "Landroid/widget/AbsSeekBar;",
        "Landroid/widget/AbsSpinner;" => "Landroid/widget/AdapterView;",
        "Landroid/widget/Spinner;" => "Landroid/widget/AbsSpinner;",
        "Landroid/widget/GridView;" => "Landroid/widget/AbsListView;",
        "Landroid/widget/ExpandableListView;" => "Landroid/widget/ListView;",
        "Landroid/widget/Space;" => "Landroid/view/View;",
        "Landroid/view/ViewStub;" => "Landroid/view/View;",
        "Landroid/view/SurfaceView;" => "Landroid/view/View;",
        "Landroid/widget/VideoView;" => "Landroid/view/SurfaceView;",
        "Landroid/content/res/AssetManager$AssetInputStream;" => {
            "Ljava/io/InputStream;"
        }
        // List widget chain (milestone 12): setAdapter lives on
        // AbsListView, so hierarchy walks from a ListView receiver
        // must pass through it and AdapterView to ViewGroup.
        "Landroid/widget/ListView;" => "Landroid/widget/AbsListView;",
        "Landroid/widget/AbsListView;" => "Landroid/widget/AdapterView;",
        "Landroid/widget/AdapterView;" => "Landroid/view/ViewGroup;",
        "Landroid/widget/ArrayAdapter;" => "Landroid/widget/BaseAdapter;",
        "Landroid/widget/BaseAdapter;" => "Ljava/lang/Object;",
        "Landroid/app/AlertDialog;" => "Landroid/app/Dialog;",
        "Landroid/app/Dialog;" => "Ljava/lang/Object;",
        "Landroid/app/AlertDialog$Builder;" => "Ljava/lang/Object;",
        "Landroid/os/Bundle;" => "Ljava/lang/Object;",
        _ => return None,
    })
}

/// Interfaces implemented by the well-known classes (milestone 5).
/// Only the ones a hello-world-scale program can observe through
/// `instance-of` / `check-cast` / catch matching are tabulated.
fn builtin_interfaces(class: &str) -> &'static [&'static str] {
    match class {
        // The host's parser objects ARE XmlResourceParsers, and
        // XmlResourceParser extends XmlPullParser (fork
        // milestone 17) — AppCompat checks `instanceof
        // XmlPullParser` on the objects `Resources.getXml` hands
        // out.
        "Landroid/content/res/XmlResourceParser;" => {
            &["Lorg/xmlpull/v1/XmlPullParser;"]
        }
        "Ljava/lang/String;" => &[
            "Ljava/lang/CharSequence;",
            "Ljava/io/Serializable;",
            "Ljava/lang/Comparable;",
        ],
        "Ljava/lang/StringBuilder;" | "Ljava/lang/StringBuffer;" => {
            &["Ljava/lang/CharSequence;", "Ljava/io/Serializable;"]
        }
        "Ljava/lang/Integer;"
        | "Ljava/lang/Long;"
        | "Ljava/lang/Double;"
        | "Ljava/lang/Float;"
        | "Ljava/lang/Byte;"
        | "Ljava/lang/Short;" => {
            &["Ljava/lang/Comparable;", "Ljava/io/Serializable;"]
        }
        "Ljava/lang/Boolean;" | "Ljava/lang/Character;" => {
            &["Ljava/lang/Comparable;", "Ljava/io/Serializable;"]
        }
        "Ljava/util/ArrayList;" => &[
            "Ljava/util/List;",
            "Ljava/util/RandomAccess;",
            "Ljava/lang/Cloneable;",
            "Ljava/io/Serializable;",
        ],
        "Ljava/util/Arrays$ArrayList;" => &[
            "Ljava/util/List;",
            "Ljava/util/RandomAccess;",
            "Ljava/io/Serializable;",
        ],
        "Ljava/util/concurrent/ThreadPoolExecutor;" => {
            &["Ljava/util/concurrent/ExecutorService;"]
        }
        "Ljava/util/concurrent/ExecutorService;" => {
            &["Ljava/util/concurrent/Executor;"]
        }
        "Ljava/util/concurrent/FutureTask;" => {
            &["Ljava/util/concurrent/RunnableFuture;"]
        }
        "Ljava/util/concurrent/RunnableFuture;" => &[
            "Ljava/util/concurrent/Future;",
            "Ljava/lang/Runnable;",
        ],
        "Landroid/text/SpannableStringBuilder;" => &[
            "Landroid/text/Editable;",
            "Ljava/lang/CharSequence;",
        ],
        "Landroid/text/Editable;" => &["Ljava/lang/CharSequence;"],
        "Ljava/util/HashMap;" => &[
            "Ljava/util/Map;",
            "Ljava/lang/Cloneable;",
            "Ljava/io/Serializable;",
        ],
        "Ljava/util/HashSet;" | "Ljava/util/LinkedHashSet;" => &[
            "Ljava/util/Set;",
            "Ljava/lang/Cloneable;",
            "Ljava/io/Serializable;",
        ],
        "Ljava/util/HashMap$KeySet;" | "Ljava/util/HashMap$EntrySet;" => {
            &["Ljava/util/Set;", "Ljava/io/Serializable;"]
        }
        "Ljava/util/HashMap$Values;" => {
            &["Ljava/util/Collection;", "Ljava/io/Serializable;"]
        }
        "Ljava/util/HashMap$Node;" => &["Ljava/util/Map$Entry;"],
        "Ljava/util/ArrayList$Itr;" => &["Ljava/util/ListIterator;"],
        "Ljava/util/HashMap$KeyIterator;"
        | "Ljava/util/HashMap$ValueIterator;"
        | "Ljava/util/HashMap$EntryIterator;" => &["Ljava/util/Iterator;"],
        // The collection interfaces' own superinterfaces, so
        // `instanceof Collection` resolves through List/Set.
        "Ljava/util/List;" => &["Ljava/util/Collection;"],
        "Ljava/util/Set;" => &["Ljava/util/Collection;"],
        "Ljava/util/Collection;" => &["Ljava/util/Iterable;"],
        "Ljava/util/ListIterator;" => &["Ljava/util/Iterator;"],
        "Ljava/util/AbstractList;" => &["Ljava/util/List;"],
        "Ljava/util/AbstractCollection;" => &["Ljava/util/Collection;"],
        "Ljava/util/AbstractSet;" => &["Ljava/util/Set;"],
        "Ljava/util/AbstractMap;" => &["Ljava/util/Map;"],
        // Widget adapter/dialog types (milestone 12).
        "Landroid/widget/ArrayAdapter;" => &[
            "Landroid/widget/ListAdapter;",
            "Landroid/widget/SpinnerAdapter;",
            "Landroid/widget/Filterable;",
        ],
        "Landroid/widget/BaseAdapter;" => &[
            "Landroid/widget/ListAdapter;",
            "Landroid/widget/SpinnerAdapter;",
        ],
        "Landroid/widget/ListAdapter;" => &["Landroid/widget/Adapter;"],
        "Landroid/widget/SpinnerAdapter;" => &["Landroid/widget/Adapter;"],
        // Database cursor family (fork milestone 19).
        "Landroid/database/sqlite/SQLiteCursor;" => &["Landroid/database/Cursor;"],
        "Landroid/database/AbstractCursor;" => &["Landroid/database/Cursor;"],
        "Landroid/app/AlertDialog;" => &["Landroid/content/DialogInterface;"],
        "Landroid/app/Dialog;" => &["Landroid/content/DialogInterface;"],
        _ => &[],
    }
}

/// Is this descriptor a well-known interface type (not present in the
/// DEX, so `class_is_a` cannot learn it from a class def)?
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

/// Whether `descriptor` names a boot-classpath class (fork
/// milestone 18). ART loads `android.*`, `java.*`, `javax.*` and
/// `dalvik.*` from the boot classpath with parent-first
/// delegation, so a class def an APK happens to bundle under one
/// of those packages is a *shadow*: R8 emits synthetic ones for
/// its API-model outlines whose `<clinit>` is literally
/// `throw new NoClassDefFoundError` (Coffee bundles seven,
/// including `android.service.quicksettings.TileService`, whose
/// poison `<clinit>` aborted its service-status observer loop).
/// A shadow must never be initialised or dispatched into — the
/// framework class it names is modelled by the HLE and the
/// builtin hierarchy table instead. `android/support/**` is the
/// exception: that is the real support library, ordinary app
/// code that happens to live under `android.*`.
pub(crate) fn is_boot_classpath(descriptor: &str) -> bool {
    (descriptor.starts_with("Landroid/")
        && !descriptor.starts_with("Landroid/support/"))
        || descriptor.starts_with("Ljava/")
        || descriptor.starts_with("Ljavax/")
        || descriptor.starts_with("Ldalvik/")
}

fn find_encoded(dex: &DexFile, method_idx: u32) -> Option<&EncodedMethod> {
    for c in &dex.classes {
        if is_boot_classpath(&c.descriptor) {
            continue; // boot-classpath shadow: never a DEX body
        }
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
            method_handles: Vec::new(),
            call_sites: Vec::new(),
            inner_class_flags: Default::default(),
            annotation_defaults: Default::default(),
            class_annotations: Default::default(),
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
    fn binop_div_by_zero_raises_arithmetic_exception() {
        let mut vm = empty_vm();
        for op in [opcodes::DIV_INT, opcodes::REM_INT] {
            match vm.int_binop(op, 1, 0) {
                Err(AndroidError::Throw { class, message }) => {
                    assert_eq!(class, "Ljava/lang/ArithmeticException;");
                    assert_eq!(message, "/ by zero");
                }
                other => panic!("expected Throw, got {other:?}"),
            }
        }
        // Raising is not halting: the dispatch decides that.
        assert!(!vm.halted);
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
    fn long_binop_div_by_zero_raises_arithmetic_exception() {
        let mut vm = empty_vm();
        for op in [opcodes::DIV_LONG, opcodes::REM_LONG] {
            match vm.long_binop(op, 1, 0, 0) {
                Err(AndroidError::Throw { class, message }) => {
                    assert_eq!(class, "Ljava/lang/ArithmeticException;");
                    assert_eq!(message, "/ by zero");
                }
                other => panic!("expected Throw, got {other:?}"),
            }
        }
        assert!(!vm.halted);
    }

    #[test]
    fn float_and_double_binops() {
        assert_eq!(float_binop(opcodes::ADD_FLOAT, 1.5, 2.25), 3.75);
        assert_eq!(float_binop(opcodes::REM_FLOAT, -5.5, 2.0), -1.5);
        // Division by zero is not an exception for floats.
        assert_eq!(
            float_binop(opcodes::DIV_FLOAT, 1.0, 0.0),
            f32::INFINITY
        );
        assert!(float_binop(opcodes::DIV_FLOAT, 0.0, 0.0).is_nan());
        assert_eq!(double_binop(opcodes::MUL_DOUBLE, 1.5, 4.0), 6.0);
        assert_eq!(double_binop(opcodes::DIV_DOUBLE, 7.0, 2.0), 3.5);
        assert_eq!(
            double_binop(opcodes::REM_DOUBLE, 5.5, -2.0),
            1.5,
            "double remainder takes the dividend's sign"
        );
    }

    #[test]
    fn fcmp_nan_semantics() {
        assert_eq!(fcmp(2.0, 1.0, true), 1);
        assert_eq!(fcmp(1.0, 2.0, false), -1);
        assert_eq!(fcmp(1.5, 1.5, true), 0);
        // NaN: cmpg reports greater, cmpl reports less.
        assert_eq!(fcmp(f64::NAN, 1.0, true), 1);
        assert_eq!(fcmp(f64::NAN, 1.0, false), -1);
        assert_eq!(fcmp(1.0, f64::NAN, true), 1);
        assert_eq!(fcmp(1.0, f64::NAN, false), -1);
    }

    #[test]
    fn class_hierarchy_walks_builtin_parents() {
        let vm = empty_vm();
        assert!(vm.class_is_a(
            "Ljava/lang/ArithmeticException;",
            "Ljava/lang/ArithmeticException;"
        ));
        assert!(vm.class_is_a(
            "Ljava/lang/ArithmeticException;",
            "Ljava/lang/RuntimeException;"
        ));
        assert!(vm.class_is_a(
            "Ljava/lang/ArrayIndexOutOfBoundsException;",
            "Ljava/lang/IndexOutOfBoundsException;"
        ));
        assert!(vm.class_is_a(
            "Ljava/lang/NumberFormatException;",
            "Ljava/lang/IllegalArgumentException;"
        ));
        assert!(vm.class_is_a(
            "Ljava/lang/StringIndexOutOfBoundsException;",
            "Ljava/lang/Throwable;"
        ));
        assert!(!vm.class_is_a(
            "Ljava/lang/ArithmeticException;",
            "Ljava/lang/NullPointerException;"
        ));
        assert!(!vm.class_is_a(
            "Ljava/lang/RuntimeException;",
            "Ljava/lang/ArithmeticException;"
        ));
    }

    #[test]
    fn array_instance_of_uses_component_types() {
        // Milestone 13: arrays with a recorded component type answer
        // instance-of by the real Java rules.
        let mut vm = empty_vm();
        let strings = vm
            .host
            .alloc_array_typed(2, Value::Obj(0), Some("Ljava/lang/String;".into()));
        // Covariance: String[] is an Object[], a CharSequence[] (via
        // String's interfaces), an Object, Cloneable, Serializable.
        assert!(vm.value_is_instance(strings, "[Ljava/lang/Object;"));
        assert!(vm.value_is_instance(strings, "[Ljava/lang/CharSequence;"));
        assert!(vm.value_is_instance(strings, "Ljava/lang/Object;"));
        assert!(vm.value_is_instance(strings, "Ljava/lang/Cloneable;"));
        assert!(vm.value_is_instance(strings, "Ljava/io/Serializable;"));
        // But not a String, not an Integer[], not a Number[].
        assert!(!vm.value_is_instance(strings, "Ljava/lang/String;"));
        assert!(!vm.value_is_instance(strings, "[Ljava/lang/Integer;"));
        assert!(!vm.value_is_instance(strings, "[Ljava/lang/Number;"));

        // Primitive components are invariant: int[] is only int[]
        // (plus the three supertypes) — never long[] or Object[].
        let ints = vm.host.alloc_array_typed(3, Value::Int(0), Some("I".into()));
        assert!(vm.value_is_instance(ints, "[I"));
        assert!(vm.value_is_instance(ints, "Ljava/lang/Object;"));
        assert!(!vm.value_is_instance(ints, "[J"));
        assert!(!vm.value_is_instance(ints, "[Ljava/lang/Object;"));

        // Nested arrays recurse: String[][] is an Object[] (its
        // component is an array, a reference type) and an Object[][].
        let nested = vm
            .host
            .alloc_array_typed(1, Value::Obj(0), Some("[Ljava/lang/String;".into()));
        assert!(vm.value_is_instance(nested, "[[Ljava/lang/String;"));
        assert!(vm.value_is_instance(nested, "[Ljava/lang/Object;"));
        assert!(vm.value_is_instance(nested, "[[Ljava/lang/Object;"));
        assert!(!vm.value_is_instance(nested, "[Ljava/lang/String;"));
        assert!(!vm.value_is_instance(nested, "[[I"));

        // Untracked arrays keep the milestone-5 answers.
        let plain = vm.host.alloc_array(1);
        assert!(vm.value_is_instance(plain, "Ljava/lang/Object;"));
        assert!(!vm.value_is_instance(plain, "[Ljava/lang/Object;"));

        // A non-array is never an instance of an array type.
        let s = vm.host.alloc_string("x".into());
        assert!(!vm.value_is_instance(s, "[Ljava/lang/String;"));
        assert!(vm.value_is_instance(s, "Ljava/lang/String;"));
    }

    /// A hand-built DEX exercising `const-method-handle`,
    /// `const-method-type`, and `invoke-polymorphic` (milestone 13)
    /// without going through d8: a static `(I)I` method invoked
    /// through a handle, a constructor handle that builds a Widget
    /// (whose `<init>` sets a field), a method-type load, and a
    /// signature-mismatched invoke that must halt with a named
    /// report.
    fn handles_dex() -> DexFile {
        use crate::android::dex::{
            ClassDef, CodeItem, EncodedMethod, FieldId, HandleKind, MethodHandle, MethodId,
            ProtoId,
        };
        let proto = |ret: &str, params: &[&str]| ProtoId {
            shorty: String::new(),
            return_type: ret.to_string(),
            parameters: params.iter().map(|s| s.to_string()).collect(),
        };
        let code = |regs: u16, ins: u16, insns: Vec<u16>| {
            Some(CodeItem {
                registers_size: regs,
                ins_size: ins,
                outs_size: 2,
                insns,
                tries: Vec::new(),
                handlers: Vec::new(),
            })
        };
        DexFile {
            data: Vec::new(),
            strings: Vec::new(),
            types: vec![
                "Ljava/lang/Object;".into(),
                "Ljava/lang/invoke/MethodHandle;".into(),
                "Ltest/Handles;".into(),
                "Ltest/Widget;".into(),
            ],
            protos: vec![
                proto("I", &["I"]),               // 0: (I)I
                proto("V", &[]),                  // 1: ()V
                proto("Ltest/Widget;", &[]),      // 2: ()Ltest/Widget;
                proto("I", &[]),                  // 3: ()I
                proto("J", &["I"]),               // 4: (I)J
                proto("Ljava/lang/Object;", &[]), // 5: ()Ljava/lang/Object;
            ],
            fields: vec![FieldId {
                class: "Ltest/Widget;".into(),
                type_desc: "I".into(),
                name: "size".into(),
            }],
            methods: vec![
                MethodId {
                    class: "Ltest/Handles;".into(),
                    name: "twice".into(),
                    proto: proto("I", &["I"]),
                }, // 0
                MethodId {
                    class: "Ljava/lang/invoke/MethodHandle;".into(),
                    name: "invokeExact".into(),
                    proto: proto("I", &["I"]),
                }, // 1
                MethodId {
                    class: "Ltest/Handles;".into(),
                    name: "main".into(),
                    proto: proto("I", &[]),
                }, // 2
                MethodId {
                    class: "Ltest/Widget;".into(),
                    name: "<init>".into(),
                    proto: proto("V", &[]),
                }, // 3
                MethodId {
                    class: "Ltest/Handles;".into(),
                    name: "makeWidget".into(),
                    proto: proto("Ltest/Widget;", &[]),
                }, // 4
                MethodId {
                    class: "Ltest/Handles;".into(),
                    name: "badCall".into(),
                    proto: proto("I", &[]),
                }, // 5
                MethodId {
                    class: "Ltest/Handles;".into(),
                    name: "loadType".into(),
                    proto: proto("Ljava/lang/Object;", &[]),
                }, // 6
            ],
            classes: vec![
                ClassDef {
                    descriptor: "Ltest/Handles;".into(),
                    access_flags: 0x1,
                    superclass: Some("Ljava/lang/Object;".into()),
                    interfaces: Vec::new(),
                    class_data_off: 0,
                    static_fields: Vec::new(),
                    static_field_defs: Vec::new(),
                    instance_fields: Vec::new(),
                    field_annotations: std::collections::HashMap::new(),
                    static_values: Vec::new(),
                    direct_methods: vec![
                        // twice(v1) = v1 + v1 via add-int/2addr
                        // (12x); the arg lands in v1. (The 23x
                        // binop family is not used here: this
                        // codebase's decoder gives it a three-unit
                        // fixture encoding — a pre-existing quirk
                        // the hand-built fixtures share; real d8
                        // output reaches the same ops through the
                        // lit8/2addr forms.)
                        EncodedMethod {
                            method_idx: 0,
                            access_flags: 0x9,
                            code: code(2, 1, vec![0x11b0, 0x010f]),
                        },
                        // main: const/16 v0, 21; const-method-handle
                        // v1, @0; invoke-polymorphic {v1, v0},
                        // invokeExact@1, proto@0; move-result v2;
                        // return v2.
                        EncodedMethod {
                            method_idx: 2,
                            access_flags: 0x9,
                            code: code(
                                3,
                                0,
                                vec![
                                    0x0013, 0x0015, 0x01fe, 0x0000, 0x20fa, 0x0001, 0x0001,
                                    0x0000, 0x020a, 0x020f,
                                ],
                            ),
                        },
                        // makeWidget: const-method-handle v0, @1;
                        // invoke-polymorphic {v0}, invokeExact@1,
                        // proto@2; move-result-object v1; return v1.
                        EncodedMethod {
                            method_idx: 4,
                            access_flags: 0x9,
                            code: code(
                                2,
                                0,
                                vec![
                                    0x00fe, 0x0001, 0x10fa, 0x0001, 0x0000, 0x0002, 0x010c,
                                    0x0111,
                                ],
                            ),
                        },
                        // badCall: like main, but the call-site proto
                        // is (I)J while the handle target is (I)I.
                        EncodedMethod {
                            method_idx: 5,
                            access_flags: 0x9,
                            code: code(
                                3,
                                0,
                                vec![
                                    0x0013, 0x0005, 0x01fe, 0x0000, 0x20fa, 0x0001, 0x0001,
                                    0x0004, 0x000f,
                                ],
                            ),
                        },
                        // loadType: const-method-type v0, proto@0;
                        // return-object v0.
                        EncodedMethod {
                            method_idx: 6,
                            access_flags: 0x9,
                            code: code(1, 0, vec![0x00ff, 0x0000, 0x0011]),
                        },
                    ],
                    virtual_methods: Vec::new(),
                },
                ClassDef {
                    descriptor: "Ltest/Widget;".into(),
                    access_flags: 0x1,
                    superclass: Some("Ljava/lang/Object;".into()),
                    interfaces: Vec::new(),
                    class_data_off: 0,
                    static_fields: Vec::new(),
                    static_field_defs: Vec::new(),
                    instance_fields: Vec::new(),
                    field_annotations: std::collections::HashMap::new(),
                    static_values: Vec::new(),
                    direct_methods: vec![
                        // <init>: const/4 v0, 7; iput v0, v1(this),
                        // field@0; return-void.
                        EncodedMethod {
                            method_idx: 3,
                            access_flags: 0x10001,
                            code: code(2, 1, vec![0x7012, 0x105b, 0x0000, 0x000e]),
                        },
                    ],
                    virtual_methods: Vec::new(),
                },
            ],
            method_handles: vec![
                MethodHandle {
                    kind: HandleKind::InvokeStatic,
                    field_or_method_idx: 0,
                },
                MethodHandle {
                    kind: HandleKind::InvokeConstructor,
                    field_or_method_idx: 3,
                },
            ],
            call_sites: Vec::new(),
            inner_class_flags: Default::default(),
            annotation_defaults: Default::default(),
            class_annotations: Default::default(),
        }
    }

    #[test]
    fn invoke_polymorphic_static_handle_runs_target() {
        let mut vm = Vm::new(handles_dex());
        vm.call_method("Ltest/Handles;", "main", &[]).expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert_eq!(vm.halt_reason, None);
        // twice(21) through the handle.
        assert_eq!(vm.result, Value::Int(42));
    }

    #[test]
    fn invoke_polymorphic_constructor_handle_builds_instance() {
        let mut vm = Vm::new(handles_dex());
        vm.call_method("Ltest/Handles;", "makeWidget", &[])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert_eq!(vm.halt_reason, None);
        let widget = vm.result;
        assert_eq!(
            vm.host.class_of(widget).as_deref(),
            Some("Ltest/Widget;")
        );
        // The <init> the handle dispatched to set size = 7.
        assert_eq!(vm.host.get_field(widget, 0), Value::Int(7));
    }

    #[test]
    fn const_method_type_loads_a_method_type_object() {
        let mut vm = Vm::new(handles_dex());
        vm.call_method("Ltest/Handles;", "loadType", &[])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert_eq!(vm.halt_reason, None);
        assert_eq!(
            vm.host.class_of(vm.result).as_deref(),
            Some("Ljava/lang/invoke/MethodType;")
        );
        let proto = vm.host.method_type(vm.result).expect("method type");
        assert_eq!(proto.return_type, "I");
        assert_eq!(proto.parameters, vec!["I".to_string()]);
    }

    #[test]
    fn invoke_polymorphic_signature_mismatch_halts_with_a_named_report() {
        let mut vm = Vm::new(handles_dex());
        vm.call_method("Ltest/Handles;", "badCall", &[]).expect("call");
        // The named halt surfaces as an Err from the batch; the
        // halt reason is the assertion target.
        let _ = vm.run_batch(10_000);
        let reason = vm.halt_reason.clone().unwrap_or_default();
        assert!(
            reason.contains("unsupported invoke-polymorphic")
                && reason.contains("signature adaptation"),
            "halt reason: {reason}"
        );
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
