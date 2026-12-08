//! Framework HLE stubs.

use crate::android::dex::{HandleKind, MethodId};

#[derive(Debug, Clone, Default)]
pub struct HleHost {
    pub logs: Vec<String>,
    pub canvas_text: String,
    pub objects: Vec<HleObject>,
    /// Static field storage, keyed by DEX field index.
    pub static_fields: std::collections::HashMap<u32, Value>,
    pub touch_x: i32,
    pub touch_y: i32,
    pub touch_down: bool,
    /// An exception raised inside an HLE method (e.g. String.charAt out
    /// of range). HLE methods have no error channel of their own, so
    /// they stash the exception object here; the interpreter checks it
    /// right after every `try_invoke` and dispatches it like a
    /// DEX-raised throw (fork milestone 4).
    pub pending_throw: Option<Value>,
    /// The view tree most recently passed to `Activity.setContentView`
    /// (fork milestone 5). Rendered text goes to `canvas_text`.
    pub content_view: Option<Value>,
    /// The loaded APK's resources (fork milestone 7): resource table
    /// plus compiled layout files, set by `AppRuntime::load`. Layout
    /// inflation (`setContentView(int)`) reads from here; `None` for
    /// dex-only fixtures, where the int overload stays a no-op.
    pub resources: Option<std::rc::Rc<crate::android::res::Resources>>,
}

#[derive(Debug, Clone)]
pub enum HleObject {
    String(String),
    /// Mutable backing buffer of a `java.lang.StringBuilder` /
    /// `java.lang.StringBuffer` (the two are interchangeable at HLE level).
    StringBuilder(String),
    Instance { class: String, fields: Vec<(u32, Value)> },
    Array { len: i32, elems: Vec<Value> },
    /// A throwable object: exception class (a descriptor) plus the
    /// optional detail message. Created by the VM for its own faults
    /// (div-by-zero, null access, ...) and by `new`+`<init>` on the
    /// well-known `java.lang` throwable classes, so `throw`, handler
    /// matching, and `getMessage()`/`toString()` all see a real object
    /// (fork milestone 4).
    Exception { class: String, message: Option<String> },
    /// A widget/view object from the minimal Android view surface
    /// (fork milestone 5): `android.view.View`, `ViewGroup`,
    /// `android.widget.TextView` / `Button` / `LinearLayout`, ….
    /// `text` is the TextView text; `children` are the views added via
    /// `ViewGroup.addView`; `on_click` stores the listener passed to
    /// `setOnClickListener` (since milestone 7 the runtime delivers
    /// clicks to it through `AppRuntime::click`). `id` is the view's
    /// resource ID (`android:id` / `setId`), or -1 (`View.NO_ID`) for
    /// programmatic views that never got one.
    View {
        class: String,
        id: i32,
        text: Option<String>,
        children: Vec<Value>,
        on_click: Option<Value>,
    },
    /// A lambda object created by an `invoke-custom` on
    /// `LambdaMetafactory` (fork milestone 8). The object's runtime
    /// class *is* the functional interface (see `class_of`), so
    /// `instance-of` / `check-cast` and listener registration treat
    /// it like any other implementation of that interface; invoking
    /// the SAM on it is dispatched by the VM to `impl_method` with
    /// `captured` prepended (see `LambdaInfo`).
    Lambda(LambdaInfo),
    Null,
}

/// Everything the VM needs to dispatch a lambda object's single
/// abstract method to its implementation (fork milestone 8).
#[derive(Debug, Clone)]
pub struct LambdaInfo {
    /// The functional interface descriptor the lambda implements.
    pub iface: String,
    /// The single abstract method's name (e.g. `onClick`).
    pub sam_name: String,
    /// Parameter descriptors of the *specialized* SAM signature (the
    /// third LambdaMetafactory bootstrap argument) — what an invoke
    /// on the lambda must match.
    pub sam_params: Vec<String>,
    /// How the implementation method handle invokes its target.
    pub impl_kind: HandleKind,
    /// Method index (unified DEX table) of the implementation.
    pub impl_method: u32,
    /// Values captured by the `invoke-custom` that created the
    /// lambda, in order. For instance-method handles the first
    /// captured value is the receiver.
    pub captured: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Int(i32),
    Obj(u32), // index into HleHost.objects (0 = null)
    /// A 64-bit wide value (`long`, or the bit pattern of a `double`).
    /// Stored in the low register of a Dalvik register pair; the high
    /// register of the pair holds a placeholder `Int(0)` (see
    /// `Vm::set_reg_wide`).
    Wide(i64),
}

impl Value {
    pub fn as_int(self) -> i32 {
        match self {
            Value::Int(v) => v,
            Value::Obj(0) => 0,
            Value::Obj(i) => i as i32,
            // Low half of a wide value (truncation, like long-to-int).
            Value::Wide(w) => w as i32,
        }
    }

    /// Read as a 64-bit wide value: ints sign-extend, object refs widen
    /// to their index, wides pass through.
    pub fn as_wide(self) -> i64 {
        match self {
            Value::Int(v) => v as i64,
            Value::Obj(i) => i as i64,
            Value::Wide(w) => w,
        }
    }
}

impl HleHost {
    pub fn alloc_string(&mut self, s: String) -> Value {
        self.objects.push(HleObject::String(s));
        Value::Obj(self.objects.len() as u32)
    }

    pub fn alloc_instance(&mut self, class: String) -> Value {
        self.objects.push(HleObject::Instance {
            class,
            fields: Vec::new(),
        });
        Value::Obj(self.objects.len() as u32)
    }

    pub fn alloc_array(&mut self, len: i32) -> Value {
        self.alloc_array_with(len, Value::Int(0))
    }

    /// Allocate an array whose elements all start as `fill` (object
    /// arrays pass `Obj(0)` so unset elements read as null, not as the
    /// integer 0).
    pub fn alloc_array_with(&mut self, len: i32, fill: Value) -> Value {
        let n = len.max(0) as usize;
        self.objects.push(HleObject::Array {
            len,
            elems: vec![fill; n],
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// Allocate a throwable object of the given exception class (a
    /// descriptor) with an optional detail message.
    pub fn alloc_exception(&mut self, class: &str, message: Option<String>) -> Value {
        self.objects.push(HleObject::Exception {
            class: class.to_string(),
            message,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The class descriptor of a throwable-ish object: exception objects
    /// carry their class directly; plain instances use their instance
    /// class (a user-defined exception created with `new-instance`).
    /// `None` for non-objects and non-instance objects.
    pub fn exception_class(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Exception { class, .. } => Some(class.clone()),
            HleObject::Instance { class, .. } => Some(class.clone()),
            _ => None,
        }
    }

    /// The detail message of an exception object, if it has one.
    pub fn exception_message(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Exception { message, .. } => message.clone(),
            _ => None,
        }
    }

    /// The runtime class descriptor of a reference value, for virtual
    /// dispatch and `instance-of` / `check-cast` (fork milestone 5).
    /// Arrays return `None` here; use `is_array_ref` for those.
    pub fn class_of(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Instance { class, .. } => Some(class.clone()),
            HleObject::Exception { class, .. } => Some(class.clone()),
            HleObject::View { class, .. } => Some(class.clone()),
            HleObject::String(_) => Some("Ljava/lang/String;".to_string()),
            HleObject::StringBuilder(_) => Some("Ljava/lang/StringBuilder;".to_string()),
            // A lambda's runtime class is its functional interface.
            HleObject::Lambda(info) => Some(info.iface.clone()),
            _ => None,
        }
    }

    /// Allocate a lambda object (see `HleObject::Lambda`).
    pub fn alloc_lambda(&mut self, info: LambdaInfo) -> Value {
        self.objects.push(HleObject::Lambda(info));
        Value::Obj(self.objects.len() as u32)
    }

    /// The lambda data behind `v`, cloned, if `v` is a lambda object.
    pub fn lambda_info(&self, v: Value) -> Option<LambdaInfo> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Lambda(info) => Some(info.clone()),
            _ => None,
        }
    }

    /// True when `v` refers to an array object.
    pub fn is_array_ref(&self, v: Value) -> bool {
        self.obj_slot(v)
            .is_some_and(|slot| matches!(self.objects[slot], HleObject::Array { .. }))
    }

    /// The text held by a view object (`TextView.getText` backing store).
    pub fn view_text(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::View { text, .. } => text.clone(),
            _ => None,
        }
    }

    /// Depth-first list of the non-empty text lines in a view tree:
    /// a view's own text first, then its children's, in add order.
    pub fn render_view_lines(&self, v: Value) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_view_lines(v, &mut out);
        out
    }

    fn collect_view_lines(&self, v: Value, out: &mut Vec<String>) {
        let Some(slot) = self.obj_slot(v) else { return };
        if let HleObject::View {
            text, children, ..
        } = &self.objects[slot]
        {
            if let Some(t) = text {
                if !t.is_empty() {
                    out.push(t.clone());
                }
            }
            let children = children.clone();
            for child in children {
                self.collect_view_lines(child, out);
            }
        }
    }

    /// The flattened text of the current content view (what the web UI
    /// shows through the canvas/VRAM text path), if one was set.
    pub fn content_view_text(&self) -> Option<String> {
        let view = self.content_view?;
        let lines = self.render_view_lines(view);
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// Allocate a view object of the given class (a descriptor) with
    /// no ID, no text and no children.
    pub fn alloc_view(&mut self, class: &str) -> Value {
        self.objects.push(HleObject::View {
            class: class.to_string(),
            id: -1,
            text: None,
            children: Vec::new(),
            on_click: None,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The resource ID of a view object (`View.getId` backing store).
    pub fn view_id(&self, v: Value) -> Option<i32> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::View { id, .. } => Some(*id),
            _ => None,
        }
    }

    /// The click listener recorded on a view, if any.
    pub fn view_on_click(&self, v: Value) -> Option<Value> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::View { on_click, .. } => *on_click,
            _ => None,
        }
    }

    /// Set a view's text directly (the host-side "typing" helper used
    /// to simulate user input into an `EditText`). False when `v` is
    /// not a view object.
    pub fn set_view_text_value(&mut self, v: Value, text: &str) -> bool {
        let Some(slot) = self.obj_slot(v) else { return false };
        match &mut self.objects[slot] {
            HleObject::View { text: t, .. } => {
                *t = Some(text.to_string());
                true
            }
            _ => false,
        }
    }

    /// Depth-first search of a view tree for the view with resource
    /// ID `id` (the view itself counts). This is the matching rule
    /// real Android uses for `findViewById`: the integer the DEX code
    /// passes (`R.id.…`, inlined by javac from the same aapt2 link)
    /// is compared against the integer the compiled layout stored in
    /// its `android:id` reference attribute.
    pub fn find_view_by_id(&self, root: Value, id: i32) -> Option<Value> {
        let slot = self.obj_slot(root)?;
        if let HleObject::View {
            id: vid,
            children,
            ..
        } = &self.objects[slot]
        {
            if *vid == id {
                return Some(root);
            }
            let children = children.clone();
            for child in children {
                if let Some(found) = self.find_view_by_id(child, id) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Depth-first search for the first view that has a click
    /// listener. Programmatic UIs (views built in code, never given
    /// IDs) are otherwise unclickable by ID; `AppRuntime::click(-1)`
    /// (NO_ID) falls back to this.
    pub fn find_first_clickable(&self, root: Value) -> Option<Value> {
        let slot = self.obj_slot(root)?;
        if let HleObject::View {
            children, on_click, ..
        } = &self.objects[slot]
        {
            if on_click.is_some() {
                return Some(root);
            }
            let children = children.clone();
            for child in children {
                if let Some(found) = self.find_first_clickable(child) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Recompute `canvas_text` from the current content view, after
    /// host-driven changes (click delivery, simulated typing) mutated
    /// view state outside a `setContentView` call.
    pub fn refresh_content_text(&mut self) {
        if let Some(text) = self.content_view_text() {
            self.canvas_text = text;
        }
    }

    /// Inflate a compiled layout resource into a real view tree
    /// (fork milestone 7): resolve the layout ID to its compiled XML
    /// through the resource table, then build `HleObject::View`s from
    /// the element tree. `None` when the APK has no resources or the
    /// ID does not name a layout file.
    pub fn inflate_layout(&mut self, layout_id: u32) -> Option<Value> {
        let res = self.resources.clone()?;
        let root_el = res.layout(layout_id)?;
        Some(self.build_view(&root_el, &res))
    }

    /// Build one view (and, recursively, its children) from a
    /// compiled layout element. Real attributes: `android:id`
    /// (reference value = the resource ID) and `android:text`
    /// (literal, pool string, or `@string/…` reference resolved
    /// through the resource table). Everything else a layout carries
    /// (`layout_width`, `layout_height`, `layout_weight`, `hint`,
    /// `orientation`, margins, …) is parsed by the AXML reader but
    /// intentionally not modelled — there is no layout engine here,
    /// rendering is text-only.
    fn build_view(
        &mut self,
        el: &crate::apkrt::binxml::XmlElement,
        res: &crate::android::res::Resources,
    ) -> Value {
        use crate::apkrt::binxml::{TYPE_REFERENCE, TYPE_STRING};
        let view = self.alloc_view(&view_class_for_tag(&el.name));
        let mut id: i32 = -1;
        let mut text: Option<String> = None;
        for attr in &el.attrs {
            match attr.name.as_str() {
                "id" => {
                    if attr.value.ty == TYPE_REFERENCE {
                        id = attr.value.data as i32;
                    }
                }
                "text" => {
                    text = if attr.value.ty == TYPE_REFERENCE {
                        res.string(attr.value.data)
                    } else if attr.value.ty == TYPE_STRING {
                        attr.raw.clone()
                    } else {
                        attr.raw
                            .clone()
                            .filter(|r| !r.starts_with('@'))
                    };
                }
                _ => {}
            }
        }
        // A TextView's text is never null in Android (the widget
        // initialises it to ""), even when the layout sets no
        // android:text — EditText.getText() depends on it.
        if text.is_none() && is_text_view_class(&view_class_for_tag(&el.name)) {
            text = Some(String::new());
        }
        let children: Vec<Value> = el
            .children
            .iter()
            .map(|child| self.build_view(child, res))
            .collect();
        if let Some(slot) = self.obj_slot(view) {
            if let HleObject::View {
                id: vid,
                text: vt,
                children: vc,
                ..
            } = &mut self.objects[slot]
            {
                *vid = id;
                *vt = text;
                *vc = children;
            }
        }
        view
    }

    /// Record a `StringIndexOutOfBoundsException` for the interpreter to
    /// dispatch after the current HLE call returns (see `pending_throw`).
    fn raise_string_oob(&mut self, message: String) {
        let exc = self.alloc_exception(
            "Ljava/lang/StringIndexOutOfBoundsException;",
            Some(message),
        );
        self.pending_throw = Some(exc);
    }

    /// Allocate an array pre-filled with `elems` (`filled-new-array`).
    pub fn alloc_array_elems(&mut self, elems: Vec<Value>) -> Value {
        let len = elems.len() as i32;
        self.objects.push(HleObject::Array { len, elems });
        Value::Obj(self.objects.len() as u32)
    }

    pub fn array_len(&self, v: Value) -> Option<i32> {
        match v {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => None,
            Value::Obj(i) => match self.objects.get((i - 1) as usize) {
                Some(HleObject::Array { len, .. }) => Some(*len),
                _ => None,
            },
        }
    }

    pub fn array_get(&self, arr: Value, idx: i32) -> Option<Value> {
        match arr {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => None,
            Value::Obj(i) => match self.objects.get((i - 1) as usize) {
                Some(HleObject::Array { elems, .. }) => elems.get(idx as usize).copied(),
                _ => None,
            },
        }
    }

    pub fn array_set(&mut self, arr: Value, idx: i32, val: Value) -> bool {
        match arr {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => false,
            Value::Obj(i) => match self.objects.get_mut((i - 1) as usize) {
                Some(HleObject::Array { elems, .. }) => {
                    if let Some(slot) = elems.get_mut(idx as usize) {
                        *slot = val;
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            },
        }
    }

    /// Read an instance field by DEX field index. Unset fields read as 0,
    /// matching JVM default field values.
    pub fn get_field(&self, obj: Value, field_idx: u32) -> Value {
        match obj {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => Value::Int(0),
            Value::Obj(i) => match self.objects.get((i - 1) as usize) {
                Some(HleObject::Instance { fields, .. }) => fields
                    .iter()
                    .find(|(idx, _)| *idx == field_idx)
                    .map(|(_, v)| *v)
                    .unwrap_or(Value::Int(0)),
                _ => Value::Int(0),
            },
        }
    }

    /// Write an instance field by DEX field index. Returns false when the
    /// target is not a live instance.
    pub fn set_field(&mut self, obj: Value, field_idx: u32, val: Value) -> bool {
        match obj {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => false,
            Value::Obj(i) => match self.objects.get_mut((i - 1) as usize) {
                Some(HleObject::Instance { fields, .. }) => {
                    if let Some(slot) = fields.iter_mut().find(|(idx, _)| *idx == field_idx) {
                        slot.1 = val;
                    } else {
                        fields.push((field_idx, val));
                    }
                    true
                }
                _ => false,
            },
        }
    }

    /// Read a static field by DEX field index. Unset fields read as 0.
    pub fn get_static(&self, field_idx: u32) -> Value {
        self.static_fields
            .get(&field_idx)
            .copied()
            .unwrap_or(Value::Int(0))
    }

    /// Write a static field by DEX field index.
    pub fn set_static(&mut self, field_idx: u32, val: Value) {
        self.static_fields.insert(field_idx, val);
    }

    pub fn get_string(&self, v: Value) -> Option<&str> {
        match v {
            Value::Obj(0) | Value::Int(_) | Value::Wide(_) => None,
            Value::Obj(i) => match self.objects.get((i - 1) as usize) {
                Some(HleObject::String(s)) => Some(s.as_str()),
                _ => None,
            },
        }
    }

    /// Slot index of the object behind `v`, if it is a live object ref.
    fn obj_slot(&self, v: Value) -> Option<usize> {
        match v {
            Value::Obj(i) if i > 0 => {
                let slot = (i - 1) as usize;
                if slot < self.objects.len() {
                    Some(slot)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Contents of a string-like object (`String` or a string builder),
    /// cloned. `None` for anything else, including null.
    pub fn string_content(&self, v: Value) -> Option<String> {
        match self.obj_slot(v) {
            Some(slot) => match &self.objects[slot] {
                HleObject::String(s) | HleObject::StringBuilder(s) => Some(s.clone()),
                _ => None,
            },
            None => None,
        }
    }

    /// Java `String.valueOf(Object)` semantics: null prints as `"null"`,
    /// strings and builders give their contents, ints their decimal form,
    /// and any other object falls back to the default `Class@hash` shape.
    pub fn value_of_string(&self, v: Value) -> String {
        match v {
            Value::Obj(0) => "null".to_string(),
            Value::Int(n) => n.to_string(),
            Value::Wide(w) => w.to_string(),
            Value::Obj(_) => match self.obj_slot(v) {
                Some(slot) => match &self.objects[slot] {
                    HleObject::String(s) | HleObject::StringBuilder(s) => s.clone(),
                    HleObject::Instance { class, .. } => {
                        format!("{}@{:x}", dotted_name(class), slot + 1)
                    }
                    HleObject::Exception { class, message } => match message {
                        Some(m) => format!("{}: {}", dotted_name(class), m),
                        None => dotted_name(class),
                    },
                    HleObject::Array { .. } => format!("[array]@{:x}", slot + 1),
                    HleObject::View { class, .. } => {
                        format!("{}@{:x}", dotted_name(class), slot + 1)
                    }
                    HleObject::Lambda(info) => {
                        format!("{}@{:x}", dotted_name(&info.iface), slot + 1)
                    }
                    HleObject::Null => "null".to_string(),
                },
                None => "null".to_string(),
            },
        }
    }

    /// Interpret an HLE array object as a Java `char[]`.
    pub fn char_array_string(&self, v: Value) -> String {
        match self.obj_slot(v) {
            Some(slot) => match &self.objects[slot] {
                HleObject::Array { elems, .. } => elems
                    .iter()
                    .map(|e| char::from_u32(e.as_int() as u16 as u32).unwrap_or('\u{fffd}'))
                    .collect(),
                _ => String::new(),
            },
            None => String::new(),
        }
    }

    /// Ensure the object behind `v` is a string builder buffer, converting
    /// a fresh `Instance` (post `new-instance`, pre-`<init>`) on first use.
    fn builder_slot(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::StringBuilder(_) => Some(slot),
            HleObject::Instance { class, .. } if is_builder_class(class) => {
                self.objects[slot] = HleObject::StringBuilder(String::new());
                Some(slot)
            }
            _ => None,
        }
    }

    /// Replace a builder object's contents. False if `v` is not a builder.
    fn builder_set(&mut self, v: Value, content: String) -> bool {
        match self.builder_slot(v) {
            Some(slot) => {
                self.objects[slot] = HleObject::StringBuilder(content);
                true
            }
            None => false,
        }
    }

    /// Append text to a builder object. False if `v` is not a builder.
    fn builder_push(&mut self, v: Value, text: &str) -> bool {
        match self.builder_slot(v) {
            Some(slot) => {
                if let HleObject::StringBuilder(s) = &mut self.objects[slot] {
                    s.push_str(text);
                }
                true
            }
            None => false,
        }
    }

    /// Install `view` as the activity content view and render its
    /// text to the canvas (shared by both `setContentView` overloads).
    fn install_content_view(&mut self, view: Value) {
        self.content_view = Some(view);
        let rendered = self.render_view_lines(view).join("\n");
        self.logs.push(format!(
            "setContentView: {}",
            rendered.replace('\n', " | ")
        ));
        self.canvas_text = rendered;
    }

    pub fn log_line(&mut self, line: impl Into<String>) {
        let line = line.into();
        self.logs.push(line.clone());
        if self.canvas_text.is_empty() {
            self.canvas_text = line;
        } else {
            self.canvas_text.push('\n');
            self.canvas_text.push_str(&line);
        }
    }

    /// Returns Some(result) if HLE handled the invoke; None to run DEX code.
    pub fn try_invoke(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();

        // android.util.Log.* (tag, msg) or (msg)
        if class == "Landroid/util/Log;" {
            let msg = args
                .get(1)
                .and_then(|v| self.string_content(*v))
                .or_else(|| args.first().and_then(|v| self.string_content(*v)))
                .unwrap_or_else(|| "<null>".into());
            let tag = args
                .first()
                .and_then(|v| self.string_content(*v))
                .unwrap_or_else(|| "App".into());
            self.log_line(format!("[{tag}] {msg}"));
            return Some(Value::Int(0));
        }

        // System.out.print / println, all overloads (formatted by proto)
        if (class == "Ljava/io/PrintStream;" || class == "Lnekodroid/Hle;")
            && (name == "println" || name == "print")
        {
            let line = self.format_print_value(method, args);
            self.log_line(line);
            return Some(Value::Int(0));
        }

        // HLE integer print (for arith fixtures)
        if class == "Lnekodroid/Hle;" && name == "printInt" {
            let n = args.last().map(|v| v.as_int()).unwrap_or(0);
            self.log_line(format!("{n}"));
            return Some(Value::Int(0));
        }

        // HLE long print (for wide fixtures): the wide argument arrives
        // as a (lo, hi) register pair, like every HLE boundary call.
        if class == "Lnekodroid/Hle;" && name == "printLong" {
            let n = wide_pair(args, 0);
            self.log_line(format!("{n}"));
            return Some(Value::Int(0));
        }

        // Android view surface (milestone 5): methods on View objects —
        // TextView.setText/getText, ViewGroup.addView, click listeners.
        // Runs before the legacy TextView branch below so a real view
        // object keeps its text in the view tree.
        if let Some(v) = self.try_invoke_view(method, args) {
            return Some(v);
        }

        // TextView.setText (legacy path: receiver is not a view object,
        // e.g. a DEX class whose name contains "TextView")
        if name == "setText" && class.contains("TextView") {
            let msg = args
                .get(1)
                .or_else(|| args.first())
                .and_then(|v| self.get_string(*v).map(|s| s.to_string()))
                .unwrap_or_default();
            self.canvas_text = msg.clone();
            self.log_line(format!("TextView: {msg}"));
            return Some(Value::Int(0));
        }

        // java.lang string family: String, StringBuilder/StringBuffer,
        // CharSequence. Must run before the generic <init> stub below.
        if let Some(v) = self.try_invoke_string(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_string_builder(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_char_sequence(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_string_like(method, args) {
            return Some(v);
        }

        // java.lang.Throwable family: <init> on the well-known exception
        // classes, getMessage()/toString() on throwable objects.
        if let Some(v) = self.try_invoke_throwable(method, args) {
            return Some(v);
        }

        // View constructors (milestone 5): convert the fresh instance
        // into a view object so the widget surface below can see it.
        // Must run before the generic <init> stub.
        if name == "<init>" && is_view_class(class) {
            if let Some(recv) = args.first().copied() {
                self.init_view(recv);
            }
            return Some(Value::Int(0));
        }

        // Activity.<init> / Object.<init>
        if name == "<init>" {
            return Some(Value::Int(0));
        }

        // Activity.setContentView (milestone 5): with a view argument
        // this stores the view tree as the host's content view and
        // renders its text to the canvas. The layout-resource overload
        // setContentView(int) inflates the compiled layout through
        // the resource table (milestone 7); without resources (or for
        // an unknown ID) it stays a no-op. setTitle remains a stub.
        if name == "setContentView" {
            if let Some(arg) = args.get(1).copied() {
                if self.obj_slot(arg).is_some_and(|slot| {
                    matches!(self.objects[slot], HleObject::View { .. })
                }) {
                    self.install_content_view(arg);
                } else if let Value::Int(layout_id) = arg {
                    if layout_id > 0 {
                        if let Some(root) = self.inflate_layout(layout_id as u32) {
                            self.install_content_view(root);
                        }
                    }
                }
            }
            return Some(Value::Int(0));
        }

        // Activity.findViewById (milestone 7): search the installed
        // content tree by resource ID; null when there is no content
        // view or no view carries the ID (real Android behaviour).
        if name == "findViewById" {
            let id = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
            let found = self
                .content_view
                .and_then(|root| self.find_view_by_id(root, id));
            return Some(found.unwrap_or(Value::Obj(0)));
        }
        if name == "setTitle" {
            return Some(Value::Int(0));
        }

        // MotionEvent-ish: Activity stubs can read last touch via HLE fields
        if name == "getLastTouchX" {
            return Some(Value::Int(self.touch_x));
        }
        if name == "getLastTouchY" {
            return Some(Value::Int(self.touch_y));
        }
        if name == "isTouchDown" {
            return Some(Value::Int(if self.touch_down { 1 } else { 0 }));
        }

        None
    }

    /// The minimal Android view surface (fork milestone 5).
    ///
    /// Real (state is kept and observable): `TextView.setText` /
    /// `getText`, `ViewGroup.addView(View[, int])`, `getChildCount`,
    /// `getChildAt`, `View.setId` / `getId`, `View.findViewById`
    /// (subtree search). `setOnClickListener` stores the listener on
    /// the view; since milestone 7 the runtime delivers clicks to it
    /// (`AppRuntime::click` dispatches `onClick` into DEX code).
    /// Pure no-op stubs: common cosmetic setters (`setOrientation`,
    /// `setVisibility`, `setTextSize`, …).
    fn try_invoke_view(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::View { .. }) {
            return None;
        }
        match name {
            "setText" => {
                let text = args
                    .get(1)
                    .and_then(|v| self.string_content(*v))
                    .unwrap_or_default();
                if let HleObject::View { text: t, .. } = &mut self.objects[slot] {
                    *t = Some(text);
                }
                Some(Value::Int(0))
            }
            "getText" => {
                let text = self.view_text(recv).unwrap_or_default();
                Some(self.alloc_string(text))
            }
            "addView" => {
                let child = *args.get(1)?;
                if let HleObject::View { children, .. } = &mut self.objects[slot] {
                    children.push(child);
                }
                Some(Value::Int(0))
            }
            "getChildCount" => {
                let n = match &self.objects[slot] {
                    HleObject::View { children, .. } => children.len() as i32,
                    _ => 0,
                };
                Some(Value::Int(n))
            }
            "getChildAt" => {
                let idx = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                let child = match &self.objects[slot] {
                    HleObject::View { children, .. } if idx >= 0 => {
                        children.get(idx as usize).copied()
                    }
                    _ => None,
                };
                Some(child.unwrap_or(Value::Obj(0)))
            }
            "setOnClickListener" => {
                let listener = args.get(1).copied().unwrap_or(Value::Obj(0));
                if let HleObject::View { on_click, .. } = &mut self.objects[slot] {
                    *on_click = Some(listener);
                }
                Some(Value::Int(0))
            }
            "setId" => {
                let id = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                if let HleObject::View { id: vid, .. } = &mut self.objects[slot] {
                    *vid = id;
                }
                Some(Value::Int(0))
            }
            "getId" => Some(Value::Int(self.view_id(recv).unwrap_or(-1))),
            "findViewById" => {
                let id = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                Some(self.find_view_by_id(recv, id).unwrap_or(Value::Obj(0)))
            }
            "setOrientation" | "setVisibility" | "setTextSize" | "setTextColor"
            | "setBackgroundColor" | "setLayoutParams" | "setGravity" | "setPadding" => {
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// Convert a fresh `new-instance` allocation for a view class into
    /// a view object. A chained superclass `<init>` (the object is
    /// already a view) is left untouched.
    fn init_view(&mut self, recv: Value) {
        let Some(slot) = self.obj_slot(recv) else { return };
        if let HleObject::Instance { class, .. } = &self.objects[slot] {
            let class = class.clone();
            self.objects[slot] = HleObject::View {
                class,
                id: -1,
                text: None,
                children: Vec::new(),
                on_click: None,
            };
        }
    }

    /// Format the argument of a `print`/`println` call according to the
    /// overload in the method proto (the old stub printed `<null>` for
    /// every non-String overload). `args` may include the receiver as
    /// `args[0]` for instance calls; wide parameters occupy two slots.
    fn format_print_value(&self, method: &MethodId, args: &[Value]) -> String {
        let params = &method.proto.parameters;
        if params.is_empty() {
            return String::new();
        }
        let width: usize = params
            .iter()
            .map(|p| if p == "J" || p == "D" { 2 } else { 1 })
            .sum();
        let start = args.len().saturating_sub(width);
        let first = args.get(start).copied().unwrap_or(Value::Obj(0));
        match params.last().map(|s| s.as_str()) {
            Some("Z") => bool_text(first.as_int()),
            Some("C") => char_text(first.as_int()),
            Some("I") | Some("S") | Some("B") => first.as_int().to_string(),
            Some("J") => wide_pair(args, start).to_string(),
            Some("F") => f32::from_bits(first.as_int() as u32).to_string(),
            Some("D") => f64::from_bits(wide_pair(args, start) as u64).to_string(),
            _ => self.value_of_string(first),
        }
    }

    /// `java.lang.Throwable` family HLE.
    ///
    /// - `<init>` on one of the well-known throwable classes converts
    ///   the fresh `Instance` (from `new-instance`) into an `Exception`
    ///   object, capturing the `(String)` / `(CharSequence)` message
    ///   argument when present, so a later `throw` carries it.
    /// - `getMessage()` / `toString()` answer from exception objects,
    ///   and from plain instances of the well-known classes (which
    ///   have no message).
    fn try_invoke_throwable(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let recv = *args.first()?;

        if name == "<init>" {
            if !is_throwable_class(&method.class) {
                return None;
            }
            let slot = self.obj_slot(recv)?;
            let matches_class = match &self.objects[slot] {
                HleObject::Instance { class, .. } => *class == method.class,
                HleObject::Exception { .. } => true,
                _ => false,
            };
            if !matches_class {
                return None;
            }
            let msg = match method.proto.parameters.first().map(|s| s.as_str()) {
                Some("Ljava/lang/String;") | Some("Ljava/lang/CharSequence;") => {
                    args.get(1).and_then(|v| self.string_content(*v))
                }
                _ => None,
            };
            match &mut self.objects[slot] {
                obj @ HleObject::Instance { .. } => {
                    *obj = HleObject::Exception {
                        class: method.class.clone(),
                        message: msg,
                    };
                }
                HleObject::Exception { message, .. } => {
                    if msg.is_some() {
                        *message = msg;
                    }
                }
                _ => unreachable!(),
            }
            return Some(Value::Int(0));
        }

        if name == "getMessage" || name == "toString" {
            let slot = self.obj_slot(recv)?;
            match &self.objects[slot] {
                HleObject::Exception { class, message } => {
                    let class = class.clone();
                    let message = message.clone();
                    if name == "getMessage" {
                        return Some(match message {
                            Some(m) => self.alloc_string(m),
                            None => Value::Obj(0),
                        });
                    }
                    let text = match message {
                        Some(m) => format!("{}: {}", dotted_name(&class), m),
                        None => dotted_name(&class),
                    };
                    return Some(self.alloc_string(text));
                }
                HleObject::Instance { class, .. } if is_throwable_class(class) => {
                    if name == "getMessage" {
                        return Some(Value::Obj(0));
                    }
                    let text = dotted_name(class);
                    return Some(self.alloc_string(text));
                }
                _ => return None,
            }
        }

        None
    }

    /// `java.lang.String` HLE: `valueOf` overloads, constructors, and the
    /// core instance methods real code chains on strings.
    fn try_invoke_string(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        if method.class != "Ljava/lang/String;" {
            return None;
        }
        let name = method.name.as_str();
        let params = &method.proto.parameters;

        if name == "valueOf" {
            let text = match params.first().map(|s| s.as_str()) {
                Some("I") | Some("S") | Some("B") => args.first()?.as_int().to_string(),
                Some("Z") => bool_text(args.first()?.as_int()),
                Some("C") => char_text(args.first()?.as_int()),
                Some("J") => wide_pair(args, 0).to_string(),
                Some("F") => f32::from_bits(args.first()?.as_int() as u32).to_string(),
                Some("D") => f64::from_bits(wide_pair(args, 0) as u64).to_string(),
                Some("Ljava/lang/Object;") => {
                    let a = *args.first()?;
                    if self.get_string(a).is_some() {
                        // String.valueOf(String) returns the string itself.
                        return Some(a);
                    }
                    self.value_of_string(a)
                }
                Some("[C") => self.char_array_string(*args.first()?),
                _ => return None,
            };
            return Some(self.alloc_string(text));
        }

        let recv = *args.first()?;

        if name == "<init>" {
            // `new String(...)` starts life as a plain Instance; convert it
            // into a real String object holding the copied contents.
            let content = match params.first().map(|s| s.as_str()) {
                None => String::new(),
                Some("Ljava/lang/String;") => args
                    .get(1)
                    .and_then(|v| self.get_string(*v))
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                Some("Ljava/lang/CharSequence;") => args
                    .get(1)
                    .and_then(|v| self.string_content(*v))
                    .unwrap_or_default(),
                Some("[C") => args
                    .get(1)
                    .map(|v| self.char_array_string(*v))
                    .unwrap_or_default(),
                _ => return None,
            };
            let slot = self.obj_slot(recv)?;
            let obj = &mut self.objects[slot];
            if matches!(obj, HleObject::Instance { .. } | HleObject::String(_)) {
                *obj = HleObject::String(content);
                return Some(Value::Int(0));
            }
            return None;
        }

        let s = self.get_string(recv)?.to_string();
        match name {
            "length" => Some(Value::Int(utf16_len(&s))),
            "isEmpty" => Some(Value::Int(if s.is_empty() { 1 } else { 0 })),
            "charAt" => {
                let idx = args.get(1)?.as_int();
                if idx < 0 || idx >= utf16_len(&s) {
                    // Real StringIndexOutOfBoundsException since
                    // milestone 4 (was clamped leniently before).
                    self.raise_string_oob(format!("String index out of range: {idx}"));
                    return Some(Value::Int(0));
                }
                Some(Value::Int(utf16_unit(&s, idx)))
            }
            "equals" => {
                let other = args.get(1).copied().unwrap_or(Value::Obj(0));
                let eq = other == recv || self.get_string(other) == Some(s.as_str());
                Some(Value::Int(if eq { 1 } else { 0 }))
            }
            "hashCode" => Some(Value::Int(java_string_hash(&s))),
            "concat" => {
                let other = args.get(1).copied().unwrap_or(Value::Obj(0));
                match self.get_string(other) {
                    Some(t) => {
                        let mut out = s;
                        out.push_str(t);
                        Some(self.alloc_string(out))
                    }
                    // Java would throw NPE on concat(null); stay lenient.
                    None => Some(recv),
                }
            }
            "substring" => {
                let begin = args.get(1)?.as_int();
                let end = if params.len() > 1 {
                    args.get(2)?.as_int()
                } else {
                    utf16_len(&s)
                };
                let len = utf16_len(&s);
                if begin < 0 || end > len || begin > end {
                    self.raise_string_oob(format!(
                        "begin {begin}, end {end}, length {len}"
                    ));
                    return Some(Value::Int(0));
                }
                Some(self.alloc_string(utf16_substring(&s, begin, end)))
            }
            "toString" => Some(recv),
            _ => None,
        }
    }

    /// `java.lang.StringBuilder` HLE (`StringBuffer` is dispatched through
    /// the same code; the two are interchangeable at this fidelity).
    fn try_invoke_string_builder(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if !is_builder_class(&method.class) {
            return None;
        }
        let recv = *args.first()?;
        let name = method.name.as_str();
        let p0 = method.proto.parameters.first().map(|s| s.as_str());

        match name {
            "<init>" => {
                let content = match p0 {
                    None | Some("I") => String::new(),
                    Some("Ljava/lang/String;") => args
                        .get(1)
                        .and_then(|v| self.get_string(*v))
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    Some("Ljava/lang/CharSequence;") => args
                        .get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default(),
                    _ => return None,
                };
                if self.builder_set(recv, content) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "append" => {
                let text = match p0 {
                    Some("Ljava/lang/String;") => args
                        .get(1)
                        .and_then(|v| self.get_string(*v))
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                    Some("Ljava/lang/Object;") => {
                        self.value_of_string(*args.get(1)?)
                    }
                    Some("Ljava/lang/CharSequence;")
                    | Some("Ljava/lang/StringBuilder;")
                    | Some("Ljava/lang/StringBuffer;") => {
                        let a = *args.get(1)?;
                        self.string_content(a)
                            .unwrap_or_else(|| self.value_of_string(a))
                    }
                    Some("I") | Some("S") | Some("B") => {
                        args.get(1)?.as_int().to_string()
                    }
                    Some("Z") => bool_text(args.get(1)?.as_int()),
                    Some("C") => char_text(args.get(1)?.as_int()),
                    Some("J") => wide_pair(args, 1).to_string(),
                    Some("F") => f32::from_bits(args.get(1)?.as_int() as u32).to_string(),
                    Some("D") => f64::from_bits(wide_pair(args, 1) as u64).to_string(),
                    Some("[C") => self.char_array_string(*args.get(1)?),
                    _ => return None,
                };
                // append returns `this` so chains keep working.
                if self.builder_push(recv, &text) {
                    Some(recv)
                } else {
                    None
                }
            }
            "toString" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                Some(self.alloc_string(content))
            }
            "length" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                Some(Value::Int(utf16_len(&content)))
            }
            "charAt" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                let idx = args.get(1)?.as_int();
                if idx < 0 || idx >= utf16_len(&content) {
                    self.raise_string_oob(format!("String index out of range: {idx}"));
                    return Some(Value::Int(0));
                }
                Some(Value::Int(utf16_unit(&content, idx)))
            }
            _ => None,
        }
    }

    /// String-content methods dispatched on the *receiver's* runtime
    /// type rather than the method reference's class. Real code calls
    /// `toString()` / `length()` / `charAt()` through static types
    /// the class-exact branches above do not cover — most commonly
    /// `android.text.Editable`, the declared return type of
    /// `TextView.getText()`: `editText.getText().toString()` compiles
    /// to an invoke on `Landroid/text/Editable;` whose receiver is
    /// the string object `getText` produced. When the receiver holds
    /// string content (a `String` or a builder), answer from the
    /// content, exactly as the CharSequence branch would.
    fn try_invoke_string_like(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let content = self.string_content(recv)?;
        match method.name.as_str() {
            "toString" => Some(self.alloc_string(content)),
            "length" => Some(Value::Int(utf16_len(&content))),
            "charAt" => {
                let idx = args.get(1)?.as_int();
                if idx < 0 || idx >= utf16_len(&content) {
                    self.raise_string_oob(format!("String index out of range: {idx}"));
                    return Some(Value::Int(0));
                }
                Some(Value::Int(utf16_unit(&content, idx)))
            }
            "subSequence" => {
                let begin = args.get(1)?.as_int();
                let end = args.get(2)?.as_int();
                let len = utf16_len(&content);
                if begin < 0 || end > len || begin > end {
                    self.raise_string_oob(format!(
                        "begin {begin}, end {end}, length {len}"
                    ));
                    return Some(Value::Int(0));
                }
                Some(self.alloc_string(utf16_substring(&content, begin, end)))
            }
            _ => None,
        }
    }

    /// `java.lang.CharSequence` interface calls on string-like receivers.
    fn try_invoke_char_sequence(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.class != "Ljava/lang/CharSequence;" {
            return None;
        }
        let recv = *args.first()?;
        let content = self.string_content(recv)?;
        match method.name.as_str() {
            "length" => Some(Value::Int(utf16_len(&content))),
            "charAt" => {
                let idx = args.get(1)?.as_int();
                if idx < 0 || idx >= utf16_len(&content) {
                    self.raise_string_oob(format!("String index out of range: {idx}"));
                    return Some(Value::Int(0));
                }
                Some(Value::Int(utf16_unit(&content, idx)))
            }
            "toString" => Some(self.alloc_string(content)),
            "subSequence" => {
                let begin = args.get(1)?.as_int();
                let end = args.get(2)?.as_int();
                let len = utf16_len(&content);
                if begin < 0 || end > len || begin > end {
                    self.raise_string_oob(format!(
                        "begin {begin}, end {end}, length {len}"
                    ));
                    return Some(Value::Int(0));
                }
                Some(self.alloc_string(utf16_substring(&content, begin, end)))
            }
            _ => None,
        }
    }
}

/// The TextView family (TextView itself plus its widget subclasses
/// the inflater can produce): these always carry a non-null text.
fn is_text_view_class(class: &str) -> bool {
    matches!(
        class,
        "Landroid/widget/TextView;"
            | "Landroid/widget/Button;"
            | "Landroid/widget/EditText;"
    )
}

fn is_builder_class(class: &str) -> bool {
    matches!(
        class,
        "Ljava/lang/StringBuilder;" | "Ljava/lang/StringBuffer;"
    )
}

/// Map a compiled layout element tag to the view class descriptor
/// the inflater instantiates (fork milestone 7). Layout tags are
/// either simple names (`LinearLayout`, resolved against
/// `android.widget` / `android.view`) or fully-qualified class names
/// (`android.widget.TextView`, or a custom view's own class, which
/// keeps its real descriptor). Unknown simple names degrade to a
/// plain `View` so their children still inflate under them.
fn view_class_for_tag(tag: &str) -> String {
    let simple = tag.rsplit('.').next().unwrap_or(tag);
    let known = match simple {
        "View" => Some("Landroid/view/View;"),
        "ViewGroup" => Some("Landroid/view/ViewGroup;"),
        "LinearLayout" => Some("Landroid/widget/LinearLayout;"),
        "FrameLayout" => Some("Landroid/widget/FrameLayout;"),
        "RelativeLayout" => Some("Landroid/widget/RelativeLayout;"),
        "TextView" => Some("Landroid/widget/TextView;"),
        "Button" => Some("Landroid/widget/Button;"),
        "EditText" => Some("Landroid/widget/EditText;"),
        "ImageView" => Some("Landroid/widget/ImageView;"),
        "ScrollView" => Some("Landroid/widget/ScrollView;"),
        "ListView" => Some("Landroid/widget/ListView;"),
        _ => None,
    };
    if let Some(desc) = known {
        return desc.to_string();
    }
    if tag.contains('.') {
        // A fully-qualified custom view class.
        return format!("L{};", tag.replace('.', "/"));
    }
    "Landroid/view/View;".to_string()
}

/// The well-known `java.lang` throwable classes whose `<init>` the HLE
/// converts into real exception objects. User-defined exception classes
/// still work as plain instances (the VM reads their class from the
/// instance when a `throw` happens).
/// Classes from the Android view/widget surface that the HLE runner
/// materialises as `HleObject::View` (fork milestone 5).
fn is_view_class(class: &str) -> bool {
    matches!(
        class,
        "Landroid/view/View;"
            | "Landroid/view/ViewGroup;"
            | "Landroid/widget/TextView;"
            | "Landroid/widget/Button;"
            | "Landroid/widget/EditText;"
            | "Landroid/widget/ImageView;"
            | "Landroid/widget/LinearLayout;"
            | "Landroid/widget/FrameLayout;"
            | "Landroid/widget/RelativeLayout;"
            | "Landroid/widget/ScrollView;"
            | "Landroid/widget/ListView;"
    )
}

fn is_throwable_class(class: &str) -> bool {
    matches!(
        class,
        "Ljava/lang/Throwable;"
            | "Ljava/lang/Error;"
            | "Ljava/lang/Exception;"
            | "Ljava/lang/RuntimeException;"
            | "Ljava/lang/ArithmeticException;"
            | "Ljava/lang/NullPointerException;"
            | "Ljava/lang/IndexOutOfBoundsException;"
            | "Ljava/lang/ArrayIndexOutOfBoundsException;"
            | "Ljava/lang/StringIndexOutOfBoundsException;"
            | "Ljava/lang/ClassCastException;"
            | "Ljava/lang/IllegalArgumentException;"
            | "Ljava/lang/NumberFormatException;"
            | "Ljava/lang/IllegalStateException;"
            | "Ljava/lang/UnsupportedOperationException;"
            | "Ljava/io/IOException;"
    )
}

fn bool_text(n: i32) -> String {
    if n != 0 {
        "true".to_string()
    } else {
        "false".to_string()
    }
}

fn char_text(n: i32) -> String {
    char::from_u32(n as u16 as u32)
        .unwrap_or('\u{fffd}')
        .to_string()
}

/// Combine the two registers a wide (`long`/`double`) argument occupies
/// in an invoke into one 64-bit value. The VM has no wide `Value` yet, so
/// HLE entry points that take a wide parameter reassemble it at the
/// boundary instead of reading only the low half.
fn wide_pair(args: &[Value], start: usize) -> i64 {
    let lo = args.get(start).map(|v| v.as_int()).unwrap_or(0);
    let hi = args.get(start + 1).map(|v| v.as_int()).unwrap_or(0);
    ((hi as i64) << 32) | (lo as u32 as i64)
}

/// Java strings are UTF-16: length/charAt/substring count code units.
fn utf16_len(s: &str) -> i32 {
    s.encode_utf16().count() as i32
}

fn utf16_unit(s: &str, idx: i32) -> i32 {
    if idx < 0 {
        return 0;
    }
    s.encode_utf16()
        .nth(idx as usize)
        .map(|u| u as i32)
        .unwrap_or(0)
}

fn utf16_substring(s: &str, begin: i32, end: i32) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let b = (begin.max(0) as usize).min(units.len());
    let e = (end.max(0) as usize).clamp(b, units.len());
    String::from_utf16_lossy(&units[b..e])
}

/// `java.lang.String.hashCode`: h = 31*h + unit over UTF-16 code units.
fn java_string_hash(s: &str) -> i32 {
    let mut h: i32 = 0;
    for u in s.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(u as i32);
    }
    h
}

/// `Ljava/lang/String;` -> `java.lang.String` (for default toString).
pub fn dotted_name(desc: &str) -> String {
    let core = desc
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .unwrap_or(desc);
    core.replace('/', ".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::android::dex::ProtoId;

    const SB: &str = "Ljava/lang/StringBuilder;";
    const STR: &str = "Ljava/lang/String;";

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

    fn new_builder(host: &mut HleHost) -> Value {
        let sb = host.alloc_instance(SB.to_string());
        let r = host.try_invoke(&mid(SB, "<init>", "V", &[]), &[sb]);
        assert_eq!(r, Some(Value::Int(0)));
        sb
    }

    #[test]
    fn string_builder_append_chain_and_tostring() {
        let mut host = HleHost::default();
        let sb = new_builder(&mut host);

        let hello = host.alloc_string("Hello".to_string());
        let r = host.try_invoke(
            &mid(SB, "append", SB, &["Ljava/lang/String;"]),
            &[sb, hello],
        );
        assert_eq!(r, Some(sb), "append returns this");

        let r = host.try_invoke(&mid(SB, "append", SB, &["I"]), &[sb, Value::Int(-42)]);
        assert_eq!(r, Some(sb));

        let bang = host.try_invoke(
            &mid(SB, "append", SB, &["C"]),
            &[sb, Value::Int('!' as i32)],
        );
        assert_eq!(bang, Some(sb));

        let out = host
            .try_invoke(&mid(SB, "toString", STR, &[]), &[sb])
            .expect("toString");
        assert_eq!(host.get_string(out), Some("Hello-42!"));

        let len = host
            .try_invoke(&mid(SB, "length", "I", &[]), &[sb])
            .expect("length");
        assert_eq!(len, Value::Int(9));
    }

    #[test]
    fn string_builder_init_from_string_and_null_append() {
        let mut host = HleHost::default();
        let sb = host.alloc_instance(SB.to_string());
        let seed = host.alloc_string("seed".to_string());
        let r = host.try_invoke(
            &mid(SB, "<init>", "V", &["Ljava/lang/String;"]),
            &[sb, seed],
        );
        assert_eq!(r, Some(Value::Int(0)));

        // append((String) null) appends the text "null", as in Java.
        let r = host.try_invoke(
            &mid(SB, "append", SB, &["Ljava/lang/String;"]),
            &[sb, Value::Obj(0)],
        );
        assert_eq!(r, Some(sb));
        let out = host
            .try_invoke(&mid(SB, "toString", STR, &[]), &[sb])
            .expect("toString");
        assert_eq!(host.get_string(out), Some("seednull"));
    }

    #[test]
    fn string_builder_append_object_and_wide() {
        let mut host = HleHost::default();
        let sb = new_builder(&mut host);
        // append(Object) on a nested builder uses its contents.
        let inner = new_builder(&mut host);
        let x = host.alloc_string("in".to_string());
        host.try_invoke(&mid(SB, "append", SB, &["Ljava/lang/String;"]), &[inner, x]);
        let r = host.try_invoke(
            &mid(SB, "append", SB, &["Ljava/lang/Object;"]),
            &[sb, inner],
        );
        assert_eq!(r, Some(sb));
        // append(long): the wide arg arrives as (lo, hi) register pair.
        let r = host.try_invoke(
            &mid(SB, "append", SB, &["J"]),
            &[sb, Value::Int(0), Value::Int(1)],
        );
        assert_eq!(r, Some(sb));
        let out = host
            .try_invoke(&mid(SB, "toString", STR, &[]), &[sb])
            .expect("toString");
        assert_eq!(host.get_string(out), Some("in4294967296"));
    }

    #[test]
    fn string_buffer_is_an_alias() {
        let mut host = HleHost::default();
        let sb = host.alloc_instance("Ljava/lang/StringBuffer;".to_string());
        let r = host.try_invoke(
            &mid("Ljava/lang/StringBuffer;", "<init>", "V", &[]),
            &[sb],
        );
        assert_eq!(r, Some(Value::Int(0)));
        let a = host.alloc_string("buf".to_string());
        let r = host.try_invoke(
            &mid(
                "Ljava/lang/StringBuffer;",
                "append",
                "Ljava/lang/StringBuffer;",
                &["Ljava/lang/String;"],
            ),
            &[sb, a],
        );
        assert_eq!(r, Some(sb));
        let out = host
            .try_invoke(&mid("Ljava/lang/StringBuffer;", "toString", STR, &[]), &[sb])
            .expect("toString");
        assert_eq!(host.get_string(out), Some("buf"));
    }

    #[test]
    fn string_basics() {
        let mut host = HleHost::default();
        let s = host.alloc_string("Hello".to_string());

        let len = host.try_invoke(&mid(STR, "length", "I", &[]), &[s]);
        assert_eq!(len, Some(Value::Int(5)));
        let empty = host.try_invoke(&mid(STR, "isEmpty", "Z", &[]), &[s]);
        assert_eq!(empty, Some(Value::Int(0)));
        let ch = host.try_invoke(&mid(STR, "charAt", "C", &["I"]), &[s, Value::Int(1)]);
        assert_eq!(ch, Some(Value::Int('e' as i32)));
        // Known Java value: "Hello".hashCode() == 69609650.
        let hash = host.try_invoke(&mid(STR, "hashCode", "I", &[]), &[s]);
        assert_eq!(hash, Some(Value::Int(69609650)));

        let same = host.alloc_string("Hello".to_string());
        let diff = host.alloc_string("Hellp".to_string());
        let eq = mid(STR, "equals", "Z", &["Ljava/lang/Object;"]);
        assert_eq!(host.try_invoke(&eq, &[s, same]), Some(Value::Int(1)));
        assert_eq!(host.try_invoke(&eq, &[s, diff]), Some(Value::Int(0)));
        assert_eq!(host.try_invoke(&eq, &[s, Value::Obj(0)]), Some(Value::Int(0)));
        assert_eq!(host.try_invoke(&eq, &[s, s]), Some(Value::Int(1)));
    }

    #[test]
    fn string_concat_and_substring() {
        let mut host = HleHost::default();
        let s = host.alloc_string("Hello, count=42".to_string());
        let bang = host.alloc_string("!".to_string());
        let out = host
            .try_invoke(&mid(STR, "concat", STR, &["Ljava/lang/String;"]), &[s, bang])
            .expect("concat");
        assert_eq!(host.get_string(out), Some("Hello, count=42!"));

        let sub = host
            .try_invoke(
                &mid(STR, "substring", STR, &["I", "I"]),
                &[s, Value::Int(7), Value::Int(12)],
            )
            .expect("substring(7,12)");
        assert_eq!(host.get_string(sub), Some("count"));
        let tail = host
            .try_invoke(&mid(STR, "substring", STR, &["I"]), &[s, Value::Int(13)])
            .expect("substring(13)");
        assert_eq!(host.get_string(tail), Some("42"));
    }

    #[test]
    fn string_valueof_overloads() {
        let mut host = HleHost::default();
        let v = host
            .try_invoke(&mid(STR, "valueOf", STR, &["I"]), &[Value::Int(-7)])
            .expect("valueOf(int)");
        assert_eq!(host.get_string(v), Some("-7"));
        let v = host
            .try_invoke(&mid(STR, "valueOf", STR, &["Z"]), &[Value::Int(1)])
            .expect("valueOf(boolean)");
        assert_eq!(host.get_string(v), Some("true"));
        // valueOf(long) reassembles the (lo, hi) register pair: -1.
        let v = host
            .try_invoke(
                &mid(STR, "valueOf", STR, &["J"]),
                &[Value::Int(-1), Value::Int(-1)],
            )
            .expect("valueOf(long)");
        assert_eq!(host.get_string(v), Some("-1"));
        // valueOf(Object) on null and on a String (identity).
        let v = host
            .try_invoke(
                &mid(STR, "valueOf", STR, &["Ljava/lang/Object;"]),
                &[Value::Obj(0)],
            )
            .expect("valueOf(null)");
        assert_eq!(host.get_string(v), Some("null"));
        let s = host.alloc_string("same".to_string());
        let v = host
            .try_invoke(
                &mid(STR, "valueOf", STR, &["Ljava/lang/Object;"]),
                &[s],
            )
            .expect("valueOf(String)");
        assert_eq!(v, s);
    }

    #[test]
    fn string_init_converts_instance() {
        let mut host = HleHost::default();
        let obj = host.alloc_instance(STR.to_string());
        let seed = host.alloc_string("copied".to_string());
        let r = host.try_invoke(
            &mid(STR, "<init>", "V", &["Ljava/lang/String;"]),
            &[obj, seed],
        );
        assert_eq!(r, Some(Value::Int(0)));
        assert_eq!(host.get_string(obj), Some("copied"));
        let len = host.try_invoke(&mid(STR, "length", "I", &[]), &[obj]);
        assert_eq!(len, Some(Value::Int(6)));
    }

    #[test]
    fn throwable_init_captures_message_and_getmessage_works() {
        let mut host = HleHost::default();
        let cls = "Ljava/lang/IllegalStateException;";
        let obj = host.alloc_instance(cls.to_string());
        let msg = host.alloc_string("bad state".to_string());
        let r = host.try_invoke(
            &mid(cls, "<init>", "V", &["Ljava/lang/String;"]),
            &[obj, msg],
        );
        assert_eq!(r, Some(Value::Int(0)));
        assert_eq!(host.exception_class(obj), Some(cls.to_string()));
        assert_eq!(host.exception_message(obj), Some("bad state".to_string()));

        let get = mid("Ljava/lang/Throwable;", "getMessage", STR, &[]);
        let out = host.try_invoke(&get, &[obj]).expect("getMessage");
        assert_eq!(host.get_string(out), Some("bad state"));

        let ts = mid("Ljava/lang/Throwable;", "toString", STR, &[]);
        let out = host.try_invoke(&ts, &[obj]).expect("toString");
        assert_eq!(
            host.get_string(out),
            Some("java.lang.IllegalStateException: bad state")
        );

        // No-arg construction: getMessage returns null, toString the
        // bare dotted class name.
        let obj2 = host.alloc_instance("Ljava/lang/ArithmeticException;".to_string());
        let r = host.try_invoke(
            &mid("Ljava/lang/ArithmeticException;", "<init>", "V", &[]),
            &[obj2],
        );
        assert_eq!(r, Some(Value::Int(0)));
        let out = host.try_invoke(&get, &[obj2]).expect("getMessage null");
        assert_eq!(out, Value::Obj(0));
        let out = host.try_invoke(&ts, &[obj2]).expect("toString bare");
        assert_eq!(host.get_string(out), Some("java.lang.ArithmeticException"));
    }

    #[test]
    fn string_oob_raises_pending_throw() {
        let mut host = HleHost::default();
        let s = host.alloc_string("Hello".to_string());
        let r = host.try_invoke(&mid(STR, "charAt", "C", &["I"]), &[s, Value::Int(9)]);
        assert_eq!(r, Some(Value::Int(0)), "dummy value; the throw carries it");
        let exc = host.pending_throw.take().expect("pending throw set");
        assert_eq!(
            host.exception_class(exc),
            Some("Ljava/lang/StringIndexOutOfBoundsException;".to_string())
        );
        assert_eq!(
            host.exception_message(exc),
            Some("String index out of range: 9".to_string())
        );

        let r = host.try_invoke(
            &mid(STR, "substring", STR, &["I", "I"]),
            &[s, Value::Int(3), Value::Int(2)],
        );
        assert_eq!(r, Some(Value::Int(0)));
        let exc = host.pending_throw.take().expect("pending throw set");
        assert_eq!(
            host.exception_message(exc),
            Some("begin 3, end 2, length 5".to_string())
        );

        // In-range calls stay throw-free.
        let r = host.try_invoke(&mid(STR, "charAt", "C", &["I"]), &[s, Value::Int(0)]);
        assert_eq!(r, Some(Value::Int('H' as i32)));
        assert!(host.pending_throw.is_none());
    }

    #[test]
    fn println_overloads_format_by_proto() {
        let mut host = HleHost::default();
        let ps = host.alloc_instance("Ljava/io/PrintStream;".to_string());
        let r = host.try_invoke(
            &mid("Ljava/io/PrintStream;", "println", "V", &["I"]),
            &[ps, Value::Int(42)],
        );
        assert_eq!(r, Some(Value::Int(0)));
        // println(Object) on a StringBuilder prints its contents.
        let sb = new_builder(&mut host);
        let x = host.alloc_string("built".to_string());
        host.try_invoke(&mid(SB, "append", SB, &["Ljava/lang/String;"]), &[sb, x]);
        host.try_invoke(
            &mid("Ljava/io/PrintStream;", "println", "V", &["Ljava/lang/Object;"]),
            &[ps, sb],
        );
        // println() with no argument prints an empty line.
        host.try_invoke(&mid("Ljava/io/PrintStream;", "println", "V", &[]), &[ps]);
        assert_eq!(host.logs, vec!["42", "built", ""]);
    }

    #[test]
    fn log_consumes_string_builder_message() {
        let mut host = HleHost::default();
        let sb = new_builder(&mut host);
        let x = host.alloc_string("msg".to_string());
        host.try_invoke(&mid(SB, "append", SB, &["Ljava/lang/String;"]), &[sb, x]);
        let tag = host.alloc_string("Tag".to_string());
        let r = host.try_invoke(
            &mid(
                "Landroid/util/Log;",
                "d",
                "I",
                &["Ljava/lang/String;", "Ljava/lang/String;"],
            ),
            &[tag, sb],
        );
        assert_eq!(r, Some(Value::Int(0)));
        assert_eq!(host.logs, vec!["[Tag] msg"]);
    }
}
