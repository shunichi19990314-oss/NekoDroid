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
    /// The loaded APK's package name (fork milestone 9), set by
    /// `AppRuntime::load`; backs `Context.getPackageName()` and
    /// `ComponentName` construction. Empty for dex-only fixtures.
    pub package_name: String,
    /// The activity stack (fork milestone 9): one record per started
    /// activity, bottom first. The top record's activity is the one
    /// on screen; `content_view` always holds *its* view tree, and a
    /// covered activity's tree is parked in its record until it is
    /// uncovered again (`AppRuntime::back` / `finish`).
    pub activity_stack: Vec<ActivityState>,
    /// The `Intent` each activity was started with, keyed by the
    /// activity object's index — the backing store of
    /// `Activity.getIntent()` (fork milestone 9).
    pub activity_intents: std::collections::HashMap<u32, Value>,
    /// A `startActivity` request recorded by the HLE (fork milestone
    /// 9): the Intent object to start. HLE methods cannot run DEX
    /// code, so the runtime drains this after the current host entry
    /// point's batch completes (`AppRuntime::drain_navigation`) —
    /// which is also how Android behaves: the new activity is created
    /// after the caller's current callback returns.
    pub pending_start: Option<PendingStart>,
    /// Results recorded by `Activity.setResult` (fork milestone 10),
    /// keyed by the activity object's index: (result code, data
    /// intent). Consumed by the runtime when the activity finishes;
    /// an activity that finishes without calling `setResult` yields
    /// Android's default, `RESULT_CANCELED` (0) with no data.
    pub activity_results: std::collections::HashMap<u32, (i32, Option<Value>)>,
    /// Every toast text shown this session, in order (fork milestone
    /// 10). Toasts have no view tree here; the log line and this
    /// record are their observable effect.
    pub toasts: Vec<String>,
    /// The most recent toast text shown, if any (fork milestone 10).
    pub last_toast: Option<String>,
    /// A `finish()` request recorded by the HLE (fork milestone 9):
    /// the activity object to finish. Drained like `pending_start`.
    pub pending_finish: Option<Value>,
    /// SharedPreferences stores (fork milestone 9), keyed by the
    /// preferences file name, then by key. In-memory only: the maps
    /// live as long as the `AppRuntime` session and are shared by
    /// every activity in it, which is what makes a visit counter
    /// survive navigation. Nothing is persisted to disk.
    pub prefs: std::collections::HashMap<String, std::collections::BTreeMap<String, StoredValue>>,
}

/// One entry of the activity stack (fork milestone 9).
#[derive(Debug, Clone)]
pub struct ActivityState {
    /// The activity instance.
    pub activity: Value,
    /// The intent it was started with (`None` for the launcher).
    pub intent: Option<Value>,
    /// Its content view tree, parked while another activity covers
    /// it. `None` while it is the top activity — then the live tree
    /// is `HleHost::content_view`.
    pub content_view: Option<Value>,
    /// The request code when this activity was started with
    /// `startActivityForResult` (fork milestone 10); `caller` is the
    /// activity that started it and receives `onActivityResult` when
    /// this one finishes. Both `None` for plain `startActivity` and
    /// for the launcher activity.
    pub request_code: Option<i32>,
    pub caller: Option<Value>,
}

/// A recorded `startActivity` / `startActivityForResult` request
/// (fork milestones 9–10), drained by `AppRuntime::drain_navigation`.
#[derive(Debug, Clone)]
pub struct PendingStart {
    /// The Intent object to start.
    pub intent: Value,
    /// The request code for `startActivityForResult`; `None` for a
    /// plain `startActivity`.
    pub request_code: Option<i32>,
    /// The activity that issued the start — the result recipient.
    pub caller: Value,
}

/// A typed value stored in a `Bundle`, an `Intent`'s extras, or a
/// SharedPreferences file (fork milestone 9). The four shapes the
/// milestone-9 surface moves around; a getter for the wrong shape
/// answers with the caller's default, as Android's `Bundle` does.
#[derive(Debug, Clone, PartialEq)]
pub enum StoredValue {
    Str(String),
    Int(i32),
    Long(i64),
    Bool(bool),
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
    /// A `java.lang.Class` object (fork milestone 9): the type a
    /// `const-class` instruction loaded, as a descriptor. Exists so
    /// `new Intent(context, DetailActivity.class)` and
    /// `Intent.setClass` can read the target class back.
    Class(String),
    /// A real `android.os.Bundle` (fork milestone 9): a key→value
    /// map with Android's typed getters and default semantics.
    Bundle(std::collections::BTreeMap<String, StoredValue>),
    /// A real `android.content.Intent` (fork milestone 9): an
    /// explicit target component (a class descriptor) or an action
    /// (implicit — recorded, but navigation rejects it), plus the
    /// extras map. `putExtra` / `get*Extra` operate on `extras`.
    Intent {
        component: Option<String>,
        action: Option<String>,
        extras: std::collections::BTreeMap<String, StoredValue>,
    },
    /// An `android.content.ComponentName` (fork milestone 9):
    /// package + dotted class name, the shape Android stores.
    ComponentName { pkg: String, cls: String },
    /// An `android.content.res.Resources` handle (fork milestone 9).
    /// Carries no state of its own: `getString` resolves through the
    /// host's resource table (`HleHost::resources`).
    AndroidResources,
    /// An `android.widget.Toast` (fork milestone 10): the text set
    /// by `makeText` / `setText` and the duration constant. `show()`
    /// records the text on the host (`toasts` / `last_toast`) and
    /// logs it — there is no overlay renderer to draw it on.
    Toast { text: String, duration: i32 },
    /// An `android.content.SharedPreferences` handle (fork milestone
    /// 9): just the file name; the data lives in `HleHost::prefs`,
    /// shared across activities for the whole session.
    SharedPreferences { name: String },
    /// A `SharedPreferences.Editor` (fork milestone 9): mutations
    /// are staged here (`None` = removal) and only reach
    /// `HleHost::prefs` on `commit()` / `apply()`, like Android.
    PrefsEditor {
        name: String,
        clear: bool,
        staged: std::collections::BTreeMap<String, Option<StoredValue>>,
    },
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
            HleObject::Class(_) => Some("Ljava/lang/Class;".to_string()),
            HleObject::Bundle(_) => Some("Landroid/os/Bundle;".to_string()),
            HleObject::Intent { .. } => Some("Landroid/content/Intent;".to_string()),
            HleObject::ComponentName { .. } => {
                Some("Landroid/content/ComponentName;".to_string())
            }
            HleObject::AndroidResources => {
                Some("Landroid/content/res/Resources;".to_string())
            }
            HleObject::Toast { .. } => Some("Landroid/widget/Toast;".to_string()),
            HleObject::SharedPreferences { .. } => {
                Some("Landroid/content/SharedPreferences;".to_string())
            }
            HleObject::PrefsEditor { .. } => {
                Some("Landroid/content/SharedPreferences$Editor;".to_string())
            }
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

    /// The object index behind a reference value — the key under
    /// which per-object side tables (`activity_intents`) are stored.
    fn obj_key(&self, v: Value) -> Option<u32> {
        match v {
            Value::Obj(i) if i > 0 => Some(i),
            _ => None,
        }
    }

    /// Allocate a `java.lang.Class` object for a type descriptor
    /// (what `const-class` produces, fork milestone 9).
    pub fn alloc_class(&mut self, descriptor: String) -> Value {
        self.objects.push(HleObject::Class(descriptor));
        Value::Obj(self.objects.len() as u32)
    }

    /// The type descriptor a Class object represents, if `v` is one.
    pub fn class_descriptor(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Class(desc) => Some(desc.clone()),
            _ => None,
        }
    }

    /// Allocate an empty `android.os.Bundle` object.
    pub fn alloc_bundle(&mut self) -> Value {
        self.alloc_bundle_with(std::collections::BTreeMap::new())
    }

    /// Allocate a Bundle pre-filled with the given entries.
    pub fn alloc_bundle_with(
        &mut self,
        map: std::collections::BTreeMap<String, StoredValue>,
    ) -> Value {
        self.objects.push(HleObject::Bundle(map));
        Value::Obj(self.objects.len() as u32)
    }

    /// Convert a fresh `new-instance` allocation for a framework
    /// value class (Bundle / Intent / ComponentName) into the real
    /// HLE object, if it is still a plain instance of that class.
    /// Returns false when `v` is not such an instance.
    fn convert_fresh_instance(&mut self, v: Value, replacement: HleObject) -> bool {
        let Some(slot) = self.obj_slot(v) else {
            return false;
        };
        if matches!(self.objects[slot], HleObject::Instance { .. }) {
            self.objects[slot] = replacement;
            true
        } else {
            false
        }
    }

    /// Read one entry of a Bundle object, cloned.
    pub fn bundle_get(&self, v: Value, key: &str) -> Option<StoredValue> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Bundle(map) => map.get(key).cloned(),
            _ => None,
        }
    }

    /// Write one entry of a Bundle object (`None` removes the key).
    /// False when `v` is not a Bundle object.
    pub fn bundle_put(&mut self, v: Value, key: &str, val: Option<StoredValue>) -> bool {
        let Some(slot) = self.obj_slot(v) else {
            return false;
        };
        match &mut self.objects[slot] {
            HleObject::Bundle(map) => {
                match val {
                    Some(sv) => {
                        map.insert(key.to_string(), sv);
                    }
                    None => {
                        map.remove(key);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Allocate an `android.content.Intent` object.
    pub fn alloc_intent(&mut self, component: Option<String>, action: Option<String>) -> Value {
        self.objects.push(HleObject::Intent {
            component,
            action,
            extras: std::collections::BTreeMap::new(),
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The explicit target class (a descriptor) of an Intent object,
    /// if it has one. Implicit (action-only) intents return `None`.
    pub fn intent_target(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Intent { component, .. } => component.clone(),
            _ => None,
        }
    }

    /// The action of an Intent object, if it has one.
    pub fn intent_action(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Intent { action, .. } => action.clone(),
            _ => None,
        }
    }

    /// Allocate an `android.content.ComponentName` object.
    pub fn alloc_component_name(&mut self, pkg: String, cls: String) -> Value {
        self.objects.push(HleObject::ComponentName { pkg, cls });
        Value::Obj(self.objects.len() as u32)
    }

    /// Record the intent an activity was started with (the backing
    /// store of `Activity.getIntent()`).
    pub fn set_activity_intent(&mut self, activity: Value, intent: Value) {
        if let Some(key) = self.obj_key(activity) {
            self.activity_intents.insert(key, intent);
        }
    }

    /// The intent an activity was started with, if any.
    pub fn activity_intent(&self, activity: Value) -> Option<Value> {
        self.activity_intents
            .get(&self.obj_key(activity)?)
            .copied()
    }

    /// Push an activity onto the activity stack (fork milestone 9):
    /// the currently displayed activity's content view is parked in
    /// its stack record, the new activity becomes the top with no
    /// content view yet, and its starting intent is registered for
    /// `getIntent()`.
    pub fn push_activity(
        &mut self,
        activity: Value,
        intent: Option<Value>,
        request_code: Option<i32>,
        caller: Option<Value>,
    ) {
        if let Some(top) = self.activity_stack.last_mut() {
            top.content_view = self.content_view;
        }
        self.activity_stack.push(ActivityState {
            activity,
            intent,
            content_view: None,
            request_code,
            caller,
        });
        self.content_view = None;
        if let Some(intent) = intent {
            self.set_activity_intent(activity, intent);
        }
    }

    /// Record a `setResult` call for an activity (fork milestone
    /// 10). The runtime reads it back when the activity finishes.
    pub fn set_activity_result(&mut self, activity: Value, code: i32, data: Option<Value>) {
        if let Some(key) = self.obj_key(activity) {
            self.activity_results.insert(key, (code, data));
        }
    }

    /// Take the result an activity recorded with `setResult`,
    /// defaulting to Android's no-setResult outcome:
    /// `RESULT_CANCELED` (0) and no data intent.
    pub fn take_activity_result(&mut self, activity: Value) -> (i32, Option<Value>) {
        self.obj_key(activity)
            .and_then(|k| self.activity_results.remove(&k))
            .unwrap_or((0, None))
    }

    /// Record a shown toast (fork milestone 10): kept on the host
    /// for tests / the web UI and written to the log, logcat-style.
    pub fn record_toast(&mut self, text: String) {
        self.log_line(format!("toast: {text}"));
        self.last_toast = Some(text.clone());
        self.toasts.push(text);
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
                    HleObject::Class(desc) => format!("class {}", dotted_name(desc)),
                    HleObject::Bundle(map) => format!("Bundle[{}]", map.len()),
                    HleObject::Intent { component, .. } => match component {
                        Some(c) => format!("Intent -> {}", dotted_name(c)),
                        None => "Intent (implicit)".to_string(),
                    },
                    HleObject::ComponentName { pkg, cls } => {
                        format!("ComponentInfo{{{pkg}/{cls}}}")
                    }
                    HleObject::AndroidResources => {
                        format!("android.content.res.Resources@{:x}", slot + 1)
                    }
                    HleObject::SharedPreferences { name } => {
                        format!("SharedPreferences[{name}]@{:x}", slot + 1)
                    }
                    HleObject::PrefsEditor { name, .. } => {
                        format!("SharedPreferences$Editor[{name}]@{:x}", slot + 1)
                    }
                    HleObject::Toast { text, .. } => {
                        format!("Toast[{text}]@{:x}", slot + 1)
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

        // Framework value/navigation surface (milestone 9): Bundle,
        // Intent, ComponentName, Resources, SharedPreferences and the
        // Context/Activity navigation methods. Must run before the
        // generic <init> stub below — Bundle/Intent/ComponentName
        // constructors convert the fresh instance into a real object.
        if let Some(v) = self.try_invoke_framework(method, args) {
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

    /// The framework value/navigation surface (fork milestone 9):
    /// real `Bundle`, `Intent`, `ComponentName`, `Resources`,
    /// `SharedPreferences`, and the `Context`/`Activity` methods
    /// multi-screen apps touch first (`startActivity`, `finish`,
    /// `getIntent`, `getResources`, `getString`, `getPackageName`,
    /// `getSharedPreferences`). Dispatch is by method-reference class
    /// for the value classes, and by name + receiver for the Context
    /// surface (javac refs those through `Activity`/`Context`/
    /// `ContextWrapper`, and the receiver is what identifies them).
    fn try_invoke_framework(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        match method.class.as_str() {
            "Landroid/os/Bundle;" => return self.try_invoke_bundle(method, args),
            "Landroid/content/Intent;" => return self.try_invoke_intent(method, args),
            "Landroid/content/ComponentName;" => {
                return self.try_invoke_component_name(method, args)
            }
            "Landroid/content/res/Resources;" => {
                return self.try_invoke_resources(method, args)
            }
            "Landroid/widget/Toast;" => return self.try_invoke_toast(method, args),
            "Landroid/content/SharedPreferences;" => {
                return self.try_invoke_prefs(method, args)
            }
            "Landroid/content/SharedPreferences$Editor;" => {
                return self.try_invoke_prefs_editor(method, args)
            }
            "Ljava/lang/Class;" => return self.try_invoke_class(method, args),
            _ => {}
        }
        self.try_invoke_context(method, args)
    }

    /// Slot of `v` as a Toast object, converting a not-yet-
    /// constructed `android.widget.Toast` instance on first use.
    fn as_toast(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Toast { .. } => Some(slot),
            HleObject::Instance { class, .. } if class == "Landroid/widget/Toast;" => {
                self.objects[slot] = HleObject::Toast {
                    text: String::new(),
                    duration: 0,
                };
                Some(slot)
            }
            _ => None,
        }
    }

    /// Resolve a Toast text argument: a CharSequence value's string
    /// content, or an `Int` read as a string-resource ID.
    fn toast_text_arg(&self, v: Value) -> String {
        if let Some(s) = self.string_content(v) {
            return s;
        }
        if let Value::Int(id) = v {
            if id > 0 {
                if let Some(s) = self.resources.as_ref().and_then(|r| r.string(id as u32)) {
                    return s;
                }
            }
        }
        String::new()
    }

    /// `android.widget.Toast` (fork milestone 10): `makeText` (both
    /// the CharSequence and the string-resource forms) builds a real
    /// Toast object; `show()` records the text on the host and logs
    /// it (`toast: …`) — the observable effect of a toast in a
    /// text-rendered UI. `setText` / `setDuration` mutate the object.
    fn try_invoke_toast(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        match name {
            "makeText" => {
                // Static: (Context, CharSequence|int, int duration).
                let text = self.toast_text_arg(*args.get(1)?);
                let duration = args.get(2).map(|v| v.as_int()).unwrap_or(0);
                self.objects.push(HleObject::Toast { text, duration });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "<init>" => {
                if let Some(recv) = args.first().copied() {
                    let _ = self.as_toast(recv);
                }
                Some(Value::Int(0))
            }
            "show" => {
                let recv = *args.first()?;
                let slot = self.as_toast(recv)?;
                let text = match &self.objects[slot] {
                    HleObject::Toast { text, .. } => text.clone(),
                    _ => return None,
                };
                self.record_toast(text);
                Some(Value::Int(0))
            }
            "setText" => {
                let recv = *args.first()?;
                let slot = self.as_toast(recv)?;
                let text = self.toast_text_arg(*args.get(1)?);
                if let HleObject::Toast { text: t, .. } = &mut self.objects[slot] {
                    *t = text;
                }
                Some(Value::Int(0))
            }
            "setDuration" => {
                let recv = *args.first()?;
                let slot = self.as_toast(recv)?;
                let d = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                if let HleObject::Toast { duration, .. } = &mut self.objects[slot] {
                    *duration = d;
                }
                Some(Value::Int(0))
            }
            "getDuration" => {
                let recv = *args.first()?;
                let slot = self.as_toast(recv)?;
                match &self.objects[slot] {
                    HleObject::Toast { duration, .. } => Some(Value::Int(*duration)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Slot of `v` as a Bundle object, converting a not-yet-
    /// constructed `android.os.Bundle` instance on first use.
    fn as_bundle(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Bundle(_) => Some(slot),
            HleObject::Instance { class, .. } if class == "Landroid/os/Bundle;" => {
                self.objects[slot] =
                    HleObject::Bundle(std::collections::BTreeMap::new());
                Some(slot)
            }
            _ => None,
        }
    }

    /// Slot of `v` as an Intent object (same lazy conversion).
    fn as_intent(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Intent { .. } => Some(slot),
            HleObject::Instance { class, .. } if class == "Landroid/content/Intent;" => {
                self.objects[slot] = HleObject::Intent {
                    component: None,
                    action: None,
                    extras: std::collections::BTreeMap::new(),
                };
                Some(slot)
            }
            _ => None,
        }
    }

    /// `android.os.Bundle` (fork milestone 9): a real key→value map.
    /// Typed getters answer with the stored value when the shape
    /// matches and with the caller's default otherwise — Android's
    /// own behaviour for missing keys and (in modern releases) for
    /// type mismatches. `putString(key, null)` removes the key,
    /// which is observationally identical through these getters.
    fn try_invoke_bundle(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let name = method.name.as_str();
        let params = &method.proto.parameters;

        if name == "<init>" {
            let initial = if params.first().map(|s| s.as_str())
                == Some("Landroid/os/Bundle;")
            {
                match args.get(1).and_then(|v| self.obj_slot(*v)) {
                    Some(s) => match &self.objects[s] {
                        HleObject::Bundle(map) => map.clone(),
                        _ => std::collections::BTreeMap::new(),
                    },
                    None => std::collections::BTreeMap::new(),
                }
            } else {
                std::collections::BTreeMap::new()
            };
            return if self.convert_fresh_instance(recv, HleObject::Bundle(initial)) {
                Some(Value::Int(0))
            } else {
                None
            };
        }

        let slot = self.as_bundle(recv)?;
        let map_len = match &self.objects[slot] {
            HleObject::Bundle(map) => map.len() as i32,
            _ => unreachable!(),
        };
        match name {
            "size" => Some(Value::Int(map_len)),
            "isEmpty" => Some(Value::Int(if map_len == 0 { 1 } else { 0 })),
            "containsKey" => {
                let key = self.string_content(*args.get(1)?)?;
                let has = match &self.objects[slot] {
                    HleObject::Bundle(map) => map.contains_key(&key),
                    _ => false,
                };
                Some(Value::Int(if has { 1 } else { 0 }))
            }
            "remove" => {
                let key = self.string_content(*args.get(1)?)?;
                self.bundle_put(recv, &key, None);
                Some(Value::Int(0))
            }
            "putString" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = args
                    .get(2)
                    .and_then(|v| self.string_content(*v))
                    .map(StoredValue::Str);
                self.bundle_put(recv, &key, val);
                Some(Value::Int(0))
            }
            "getString" => {
                let key = self.string_content(*args.get(1)?)?;
                match self.bundle_get(recv, &key) {
                    Some(StoredValue::Str(s)) => Some(self.alloc_string(s)),
                    // The two-arg overload's default is the second
                    // argument itself (a String object or null).
                    _ if params.len() > 1 => Some(*args.get(2)?),
                    _ => Some(Value::Obj(0)),
                }
            }
            "putInt" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = args.get(2)?.as_int();
                self.bundle_put(recv, &key, Some(StoredValue::Int(val)));
                Some(Value::Int(0))
            }
            "getInt" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = if params.len() > 1 {
                    args.get(2)?.as_int()
                } else {
                    0
                };
                match self.bundle_get(recv, &key) {
                    Some(StoredValue::Int(n)) => Some(Value::Int(n)),
                    _ => Some(Value::Int(def)),
                }
            }
            "putLong" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = wide_pair(args, 2);
                self.bundle_put(recv, &key, Some(StoredValue::Long(val)));
                Some(Value::Int(0))
            }
            "getLong" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = if params.len() > 1 {
                    wide_pair(args, 2)
                } else {
                    0
                };
                match self.bundle_get(recv, &key) {
                    Some(StoredValue::Long(n)) => Some(Value::Wide(n)),
                    _ => Some(Value::Wide(def)),
                }
            }
            "putBoolean" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = args.get(2)?.as_int() != 0;
                self.bundle_put(recv, &key, Some(StoredValue::Bool(val)));
                Some(Value::Int(0))
            }
            "getBoolean" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = if params.len() > 1 {
                    args.get(2)?.as_int() != 0
                } else {
                    false
                };
                match self.bundle_get(recv, &key) {
                    Some(StoredValue::Bool(b)) => {
                        Some(Value::Int(if b { 1 } else { 0 }))
                    }
                    _ => Some(Value::Int(if def { 1 } else { 0 })),
                }
            }
            _ => None,
        }
    }

    /// `android.content.Intent` (fork milestone 9). Explicit intents
    /// carry a target component; implicit (action-only) intents are
    /// recorded faithfully but the runtime refuses to navigate with
    /// them (see `AppRuntime::drain_navigation`).
    fn try_invoke_intent(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let name = method.name.as_str();
        let params = &method.proto.parameters;

        if name == "<init>" {
            let mut component: Option<String> = None;
            let mut action: Option<String> = None;
            let mut extras = std::collections::BTreeMap::new();
            match params.first().map(|s| s.as_str()) {
                None => {}
                Some("Ljava/lang/String;") => {
                    action = args.get(1).and_then(|v| self.string_content(*v));
                }
                Some("Landroid/content/Context;") => {
                    component = args.get(2).and_then(|v| self.class_descriptor(*v));
                }
                Some("Landroid/content/Intent;") => {
                    if let Some(s) = args.get(1).and_then(|v| self.obj_slot(*v)) {
                        if let HleObject::Intent {
                            component: c,
                            action: a,
                            extras: e,
                        } = &self.objects[s]
                        {
                            component = c.clone();
                            action = a.clone();
                            extras = e.clone();
                        }
                    }
                }
                _ => return None,
            }
            return if self.convert_fresh_instance(
                recv,
                HleObject::Intent {
                    component,
                    action,
                    extras,
                },
            ) {
                Some(Value::Int(0))
            } else {
                None
            };
        }

        let slot = self.as_intent(recv)?;
        match name {
            "putExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = match params.get(1).map(|s| s.as_str()) {
                    Some("Ljava/lang/String;") => args
                        .get(2)
                        .and_then(|v| self.string_content(*v))
                        .map(StoredValue::Str),
                    Some("I") => Some(StoredValue::Int(args.get(2)?.as_int())),
                    Some("J") => Some(StoredValue::Long(wide_pair(args, 2))),
                    Some("Z") => Some(StoredValue::Bool(args.get(2)?.as_int() != 0)),
                    _ => return None,
                };
                if let HleObject::Intent { extras, .. } = &mut self.objects[slot] {
                    match val {
                        Some(sv) => {
                            extras.insert(key, sv);
                        }
                        None => {
                            extras.remove(&key);
                        }
                    }
                }
                // putExtra is fluent: it returns the intent itself.
                Some(recv)
            }
            "getStringExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                match &self.objects[slot] {
                    HleObject::Intent { extras, .. } => match extras.get(&key) {
                        Some(StoredValue::Str(s)) => {
                            let s = s.clone();
                            Some(self.alloc_string(s))
                        }
                        _ => Some(Value::Obj(0)),
                    },
                    _ => None,
                }
            }
            "getIntExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = args.get(2)?.as_int();
                match &self.objects[slot] {
                    HleObject::Intent { extras, .. } => match extras.get(&key) {
                        Some(StoredValue::Int(n)) => Some(Value::Int(*n)),
                        _ => Some(Value::Int(def)),
                    },
                    _ => None,
                }
            }
            "getLongExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = wide_pair(args, 2);
                match &self.objects[slot] {
                    HleObject::Intent { extras, .. } => match extras.get(&key) {
                        Some(StoredValue::Long(n)) => Some(Value::Wide(*n)),
                        _ => Some(Value::Wide(def)),
                    },
                    _ => None,
                }
            }
            "getBooleanExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = args.get(2)?.as_int() != 0;
                match &self.objects[slot] {
                    HleObject::Intent { extras, .. } => match extras.get(&key) {
                        Some(StoredValue::Bool(b)) => {
                            Some(Value::Int(if *b { 1 } else { 0 }))
                        }
                        _ => Some(Value::Int(if def { 1 } else { 0 })),
                    },
                    _ => None,
                }
            }
            "hasExtra" => {
                let key = self.string_content(*args.get(1)?)?;
                match &self.objects[slot] {
                    HleObject::Intent { extras, .. } => {
                        Some(Value::Int(if extras.contains_key(&key) { 1 } else { 0 }))
                    }
                    _ => None,
                }
            }
            "getExtras" => match &self.objects[slot] {
                HleObject::Intent { extras, .. } => {
                    let extras = extras.clone();
                    Some(self.alloc_bundle_with(extras))
                }
                _ => None,
            },
            "setClass" => {
                let target = self.class_descriptor(*args.get(2)?)?;
                if let HleObject::Intent { component, .. } = &mut self.objects[slot] {
                    *component = Some(target);
                }
                Some(recv)
            }
            "setComponent" => {
                let target = self.component_descriptor(*args.get(1)?)?;
                if let HleObject::Intent { component, .. } = &mut self.objects[slot] {
                    *component = Some(target);
                }
                Some(recv)
            }
            "getComponent" => match &self.objects[slot] {
                HleObject::Intent {
                    component: Some(desc),
                    ..
                } => {
                    let desc = desc.clone();
                    let pkg = descriptor_package(&desc);
                    Some(self.alloc_component_name(pkg, dotted_name(&desc)))
                }
                _ => Some(Value::Obj(0)),
            },
            "setAction" => {
                let action = args.get(1).and_then(|v| self.string_content(*v));
                if let HleObject::Intent { action: a, .. } = &mut self.objects[slot] {
                    *a = action;
                }
                Some(recv)
            }
            "getAction" => match &self.objects[slot] {
                HleObject::Intent {
                    action: Some(a), ..
                } => {
                    let a = a.clone();
                    Some(self.alloc_string(a))
                }
                _ => Some(Value::Obj(0)),
            },
            _ => None,
        }
    }

    /// The target class descriptor a ComponentName object names:
    /// its class is stored dotted (possibly relative to the package
    /// with a leading `.`), and becomes a DEX descriptor here.
    fn component_descriptor(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::ComponentName { pkg, cls } => {
                let full = if let Some(rel) = cls.strip_prefix('.') {
                    format!("{pkg}.{rel}")
                } else {
                    cls.clone()
                };
                Some(format!("L{};", full.replace('.', "/")))
            }
            _ => None,
        }
    }

    /// `android.content.ComponentName` constructors (fork milestone 9).
    fn try_invoke_component_name(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.name != "<init>" {
            let recv = *args.first()?;
            let slot = self.obj_slot(recv)?;
            return match (&self.objects[slot], method.name.as_str()) {
                (HleObject::ComponentName { pkg, .. }, "getPackageName") => {
                    let pkg = pkg.clone();
                    Some(self.alloc_string(pkg))
                }
                (HleObject::ComponentName { cls, .. }, "getClassName") => {
                    let cls = cls.clone();
                    Some(self.alloc_string(cls))
                }
                _ => None,
            };
        }
        let recv = *args.first()?;
        let params = &method.proto.parameters;
        let (pkg, cls) = match (
            params.first().map(|s| s.as_str()),
            params.get(1).map(|s| s.as_str()),
        ) {
            (Some("Ljava/lang/String;"), Some("Ljava/lang/String;")) => (
                self.string_content(*args.get(1)?)?,
                self.string_content(*args.get(2)?)?,
            ),
            (Some("Landroid/content/Context;"), Some("Ljava/lang/Class;")) => (
                self.package_name.clone(),
                dotted_name(&self.class_descriptor(*args.get(2)?)?),
            ),
            (Some("Landroid/content/Context;"), Some("Ljava/lang/String;")) => (
                self.package_name.clone(),
                self.string_content(*args.get(2)?)?,
            ),
            _ => return None,
        };
        if self.convert_fresh_instance(recv, HleObject::ComponentName { pkg, cls }) {
            Some(Value::Int(0))
        } else {
            None
        }
    }

    /// `java.lang.Class` instance methods on Class objects (fork
    /// milestone 9): enough for code that inspects the class literals
    /// it passes around.
    fn try_invoke_class(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let desc = self.class_descriptor(recv)?;
        match method.name.as_str() {
            "getName" => Some(self.alloc_string(dotted_name(&desc))),
            "getSimpleName" => {
                let dotted = dotted_name(&desc);
                let simple = dotted
                    .rsplit(['.', '$'])
                    .next()
                    .unwrap_or(&dotted)
                    .to_string();
                Some(self.alloc_string(simple))
            }
            _ => None,
        }
    }

    /// `android.content.res.Resources` (fork milestone 9): `getString`
    /// resolves through the host's resource table — the same reader
    /// layout inflation uses. An unresolvable ID yields an empty
    /// string (real Android throws `NotFoundException`; an HLE that
    /// halts on a cosmetic string would be worse).
    fn try_invoke_resources(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        match &self.objects[slot] {
            HleObject::AndroidResources => {}
            HleObject::Instance { class, .. }
                if class == "Landroid/content/res/Resources;" =>
            {
                self.objects[slot] = HleObject::AndroidResources;
            }
            _ => return None,
        }
        match method.name.as_str() {
            "getString" | "getText"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let text = self
                    .resources
                    .as_ref()
                    .and_then(|r| r.string(id))
                    .unwrap_or_default();
                Some(self.alloc_string(text))
            }
            _ => None,
        }
    }

    /// `android.content.SharedPreferences` getters (fork milestone
    /// 9). The handle carries only the file name; the data lives in
    /// the host's `prefs` map, so every activity in the session sees
    /// the same store.
    fn try_invoke_prefs(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let prefs_name = match &self.objects[slot] {
            HleObject::SharedPreferences { name } => name.clone(),
            _ => return None,
        };
        let name = method.name.as_str();
        match name {
            "edit" => {
                self.objects.push(HleObject::PrefsEditor {
                    name: prefs_name,
                    clear: false,
                    staged: std::collections::BTreeMap::new(),
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "contains" => {
                let key = self.string_content(*args.get(1)?)?;
                let has = self
                    .prefs
                    .get(&prefs_name)
                    .is_some_and(|m| m.contains_key(&key));
                Some(Value::Int(if has { 1 } else { 0 }))
            }
            "getString" => {
                let key = self.string_content(*args.get(1)?)?;
                match self.prefs_get(&prefs_name, &key) {
                    Some(StoredValue::Str(s)) => Some(self.alloc_string(s)),
                    // The default is the second argument itself (a
                    // String object or null).
                    _ => Some(*args.get(2)?),
                }
            }
            "getInt" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = args.get(2)?.as_int();
                match self.prefs_get(&prefs_name, &key) {
                    Some(StoredValue::Int(n)) => Some(Value::Int(n)),
                    _ => Some(Value::Int(def)),
                }
            }
            "getLong" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = wide_pair(args, 2);
                match self.prefs_get(&prefs_name, &key) {
                    Some(StoredValue::Long(n)) => Some(Value::Wide(n)),
                    _ => Some(Value::Wide(def)),
                }
            }
            "getBoolean" => {
                let key = self.string_content(*args.get(1)?)?;
                let def = args.get(2)?.as_int() != 0;
                match self.prefs_get(&prefs_name, &key) {
                    Some(StoredValue::Bool(b)) => {
                        Some(Value::Int(if b { 1 } else { 0 }))
                    }
                    _ => Some(Value::Int(if def { 1 } else { 0 })),
                }
            }
            _ => None,
        }
    }

    /// One entry of a SharedPreferences file, cloned.
    fn prefs_get(&self, prefs_name: &str, key: &str) -> Option<StoredValue> {
        self.prefs.get(prefs_name)?.get(key).cloned()
    }

    /// `SharedPreferences.Editor` (fork milestone 9): mutations are
    /// staged on the editor object and land in the host's store only
    /// on `commit()` / `apply()` — so two editors, or an edit that is
    /// never committed, behave the way Android says they should.
    fn try_invoke_prefs_editor(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::PrefsEditor { .. }) {
            return None;
        }
        let name = method.name.as_str();
        match name {
            "putString" | "putInt" | "putLong" | "putBoolean" | "remove" => {
                let key = self.string_content(*args.get(1)?)?;
                let val = match name {
                    "putString" => args
                        .get(2)
                        .and_then(|v| self.string_content(*v))
                        .map(StoredValue::Str),
                    "putInt" => Some(StoredValue::Int(args.get(2)?.as_int())),
                    "putLong" => Some(StoredValue::Long(wide_pair(args, 2))),
                    "putBoolean" => {
                        Some(StoredValue::Bool(args.get(2)?.as_int() != 0))
                    }
                    _ => None, // remove stages a deletion
                };
                if let HleObject::PrefsEditor { staged, .. } = &mut self.objects[slot] {
                    staged.insert(key, val);
                }
                // Editor puts are fluent.
                Some(recv)
            }
            "clear" => {
                if let HleObject::PrefsEditor { clear, .. } = &mut self.objects[slot] {
                    *clear = true;
                }
                Some(recv)
            }
            "commit" | "apply" => {
                let (prefs_name, clear, staged) = match &mut self.objects[slot] {
                    HleObject::PrefsEditor {
                        name,
                        clear,
                        staged,
                    } => (
                        name.clone(),
                        std::mem::replace(clear, false),
                        std::mem::take(staged),
                    ),
                    _ => unreachable!(),
                };
                let store = self.prefs.entry(prefs_name).or_default();
                if clear {
                    store.clear();
                }
                for (key, val) in staged {
                    match val {
                        Some(sv) => {
                            store.insert(key, sv);
                        }
                        None => {
                            store.remove(&key);
                        }
                    }
                }
                // commit() reports success; apply() is void.
                Some(Value::Int(if name == "commit" { 1 } else { 0 }))
            }
            _ => None,
        }
    }

    /// The `Context`/`Activity` surface (fork milestone 9), matched
    /// by name on context-ish receivers. The receiver guard matters:
    /// navigation methods are only honoured on an activity that is
    /// actually on the runtime's stack (or when no stack exists yet,
    /// e.g. dex-only fixtures driving a bare VM), so an app class
    /// that happens to define its own `finish()`/`getIntent()` keeps
    /// its DEX semantics.
    fn try_invoke_context(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::Instance { .. }) {
            return None;
        }
        let on_stack = self.activity_stack.iter().any(|s| s.activity == recv);
        if !on_stack && !self.activity_stack.is_empty() {
            return None;
        }
        let name = method.name.as_str();
        let params = &method.proto.parameters;
        match name {
            "startActivity" | "startActivityForResult" => {
                let intent = *args.get(1)?;
                let islot = self.obj_slot(intent)?;
                if !matches!(self.objects[islot], HleObject::Intent { .. }) {
                    return None;
                }
                // The request code distinguishes the two entry
                // points (milestone 10): startActivityForResult's
                // second parameter is the code the result comes back
                // with. A negative code means "no result wanted" in
                // Android; it degrades to a plain start.
                let request_code = if name == "startActivityForResult" {
                    match args.get(2).map(|v| v.as_int()) {
                        Some(c) if c >= 0 => Some(c),
                        _ => None,
                    }
                } else {
                    None
                };
                // Record only: HLE code cannot run DEX, so the
                // runtime starts the target after the current host
                // entry point's batch (AppRuntime::drain_navigation).
                self.log_line(match self.intent_target(intent) {
                    Some(t) => format!("startActivity: -> {}", dotted_name(&t)),
                    None => "startActivity: implicit intent".to_string(),
                });
                self.pending_start = Some(PendingStart {
                    intent,
                    request_code,
                    caller: recv,
                });
                Some(Value::Int(0))
            }
            "setResult" => {
                // `setResult(int)` / `setResult(int, Intent)` —
                // final on Activity, so no DEX class defines it and
                // recording here is the only path (milestone 10). The
                // runtime delivers it to the caller's
                // onActivityResult when this activity finishes.
                let code = args.get(1)?.as_int();
                let data = args.get(2).copied().filter(|v| {
                    self.obj_slot(*v)
                        .is_some_and(|s| matches!(self.objects[s], HleObject::Intent { .. }))
                });
                self.set_activity_result(recv, code, data);
                Some(Value::Int(0))
            }
            "finish" => {
                self.log_line("finish: activity finishing".to_string());
                self.pending_finish = Some(recv);
                Some(Value::Int(0))
            }
            "getIntent" => Some(self.activity_intent(recv).unwrap_or(Value::Obj(0))),
            "getResources" => {
                self.objects.push(HleObject::AndroidResources);
                Some(Value::Obj(self.objects.len() as u32))
            }
            "getPackageName" => {
                let pkg = self.package_name.clone();
                Some(self.alloc_string(pkg))
            }
            "getString" | "getText"
                if params.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let text = self
                    .resources
                    .as_ref()
                    .and_then(|r| r.string(id))
                    .unwrap_or_default();
                Some(self.alloc_string(text))
            }
            "getSharedPreferences"
                if params.first().map(|s| s.as_str()) == Some("Ljava/lang/String;") =>
            {
                let prefs_name = self.string_content(*args.get(1)?)?;
                self.prefs.entry(prefs_name.clone()).or_default();
                self.objects.push(HleObject::SharedPreferences {
                    name: prefs_name,
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        }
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

/// The dotted package of a class descriptor (`Lcom/foo/Bar;` ->
/// `com.foo`); empty when the class sits in the default package.
fn descriptor_package(desc: &str) -> String {
    let core = desc
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .unwrap_or(desc);
    match core.rfind('/') {
        Some(i) => core[..i].replace('/', "."),
        None => String::new(),
    }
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
    fn bundle_roundtrip_defaults_and_type_mismatch() {
        let mut host = HleHost::default();
        let b = host.alloc_instance("Landroid/os/Bundle;".to_string());
        let r = host.try_invoke(&mid("Landroid/os/Bundle;", "<init>", "V", &[]), &[b]);
        assert_eq!(r, Some(Value::Int(0)));

        let key = host.alloc_string("count".to_string());
        let put = mid("Landroid/os/Bundle;", "putInt", "V", &["Ljava/lang/String;", "I"]);
        assert_eq!(host.try_invoke(&put, &[b, key, Value::Int(7)]), Some(Value::Int(0)));
        let get = mid("Landroid/os/Bundle;", "getInt", "I", &["Ljava/lang/String;", "I"]);
        assert_eq!(
            host.try_invoke(&get, &[b, key, Value::Int(-1)]),
            Some(Value::Int(7))
        );
        // Missing key -> the caller's default.
        let missing = host.alloc_string("nope".to_string());
        assert_eq!(
            host.try_invoke(&get, &[b, missing, Value::Int(-1)]),
            Some(Value::Int(-1))
        );
        // Wrong stored type -> default too (modern Android behaviour).
        let name_key = host.alloc_string("name".to_string());
        let name_val = host.alloc_string("neko".to_string());
        let put_s = mid(
            "Landroid/os/Bundle;",
            "putString",
            "V",
            &["Ljava/lang/String;", "Ljava/lang/String;"],
        );
        host.try_invoke(&put_s, &[b, name_key, name_val]);
        assert_eq!(
            host.try_invoke(&get, &[b, name_key, Value::Int(-3)]),
            Some(Value::Int(-3))
        );
        let get_s = mid(
            "Landroid/os/Bundle;",
            "getString",
            "Ljava/lang/String;",
            &["Ljava/lang/String;"],
        );
        let out = host.try_invoke(&get_s, &[b, name_key]).expect("getString");
        assert_eq!(host.get_string(out), Some("neko"));

        // Longs cross the HLE boundary as (lo, hi) register pairs.
        let big_key = host.alloc_string("big".to_string());
        let put_l = mid("Landroid/os/Bundle;", "putLong", "V", &["Ljava/lang/String;", "J"]);
        host.try_invoke(&put_l, &[b, big_key, Value::Int(7), Value::Int(1)]);
        let get_l = mid("Landroid/os/Bundle;", "getLong", "J", &["Ljava/lang/String;"]);
        assert_eq!(
            host.try_invoke(&get_l, &[b, big_key]),
            Some(Value::Wide(4_294_967_303))
        );

        let size = mid("Landroid/os/Bundle;", "size", "I", &[]);
        assert_eq!(host.try_invoke(&size, &[b]), Some(Value::Int(3)));
        let has = mid(
            "Landroid/os/Bundle;",
            "containsKey",
            "Z",
            &["Ljava/lang/String;"],
        );
        assert_eq!(host.try_invoke(&has, &[b, key]), Some(Value::Int(1)));
        let rem = mid("Landroid/os/Bundle;", "remove", "V", &["Ljava/lang/String;"]);
        host.try_invoke(&rem, &[b, key]);
        assert_eq!(host.try_invoke(&has, &[b, key]), Some(Value::Int(0)));
        assert_eq!(host.try_invoke(&size, &[b]), Some(Value::Int(2)));
    }

    #[test]
    fn toast_make_text_show_and_set_text() {
        // Milestone 10: makeText builds a real Toast object; show()
        // records the text on the host and logs it; setText replaces
        // the text a later show() reports.
        let mut host = HleHost::default();
        let ctx = host.alloc_instance("Landroid/app/Activity;".to_string());
        let msg = host.alloc_string("Saved: Neko".to_string());
        let make = mid(
            "Landroid/widget/Toast;",
            "makeText",
            "Landroid/widget/Toast;",
            &[
                "Landroid/content/Context;",
                "Ljava/lang/CharSequence;",
                "I",
            ],
        );
        let toast = host
            .try_invoke(&make, &[ctx, msg, Value::Int(0)])
            .expect("makeText returns the toast");
        assert_eq!(host.class_of(toast).as_deref(), Some("Landroid/widget/Toast;"));
        assert_eq!(host.last_toast, None, "nothing shown yet");

        let show = mid("Landroid/widget/Toast;", "show", "V", &[]);
        assert_eq!(host.try_invoke(&show, &[toast]), Some(Value::Int(0)));
        assert_eq!(host.last_toast.as_deref(), Some("Saved: Neko"));
        assert_eq!(host.toasts, vec!["Saved: Neko".to_string()]);
        assert!(host.logs.iter().any(|l| l == "toast: Saved: Neko"));

        let other = host.alloc_string("Again".to_string());
        let set_text = mid(
            "Landroid/widget/Toast;",
            "setText",
            "V",
            &["Ljava/lang/CharSequence;"],
        );
        assert_eq!(
            host.try_invoke(&set_text, &[toast, other]),
            Some(Value::Int(0))
        );
        assert_eq!(host.try_invoke(&show, &[toast]), Some(Value::Int(0)));
        assert_eq!(host.last_toast.as_deref(), Some("Again"));
        assert_eq!(host.toasts.len(), 2);
    }

    #[test]
    fn intent_component_extras_and_class_literal() {
        let mut host = HleHost::default();
        // const-class produces the Class object the constructor reads.
        let cls = host.alloc_class("Lcom/example/Detail;".to_string());
        let name = host
            .try_invoke(&mid("Ljava/lang/Class;", "getName", "Ljava/lang/String;", &[]), &[cls])
            .expect("getName");
        assert_eq!(host.get_string(name), Some("com.example.Detail"));

        let ctx = host.alloc_instance("Landroid/app/Activity;".to_string());
        let intent = host.alloc_instance("Landroid/content/Intent;".to_string());
        let init = mid(
            "Landroid/content/Intent;",
            "<init>",
            "V",
            &["Landroid/content/Context;", "Ljava/lang/Class;"],
        );
        assert_eq!(host.try_invoke(&init, &[intent, ctx, cls]), Some(Value::Int(0)));
        assert_eq!(
            host.intent_target(intent).as_deref(),
            Some("Lcom/example/Detail;")
        );

        let key = host.alloc_string("msg".to_string());
        let val = host.alloc_string("hello".to_string());
        let put = mid(
            "Landroid/content/Intent;",
            "putExtra",
            "Landroid/content/Intent;",
            &["Ljava/lang/String;", "Ljava/lang/String;"],
        );
        // putExtra is fluent.
        assert_eq!(host.try_invoke(&put, &[intent, key, val]), Some(intent));
        let get = mid(
            "Landroid/content/Intent;",
            "getStringExtra",
            "Ljava/lang/String;",
            &["Ljava/lang/String;"],
        );
        let out = host.try_invoke(&get, &[intent, key]).expect("getStringExtra");
        assert_eq!(host.get_string(out), Some("hello"));
        let has = mid(
            "Landroid/content/Intent;",
            "hasExtra",
            "Z",
            &["Ljava/lang/String;"],
        );
        assert_eq!(host.try_invoke(&has, &[intent, key]), Some(Value::Int(1)));
        // getExtras exposes the same entries as a Bundle.
        let extras = host
            .try_invoke(&mid("Landroid/content/Intent;", "getExtras", "Landroid/os/Bundle;", &[]), &[intent])
            .expect("getExtras");
        assert_eq!(
            host.bundle_get(extras, "msg"),
            Some(StoredValue::Str("hello".to_string()))
        );

        // An action-only intent is implicit: no target.
        let act = host.alloc_string("android.intent.action.VIEW".to_string());
        let implicit = host.alloc_instance("Landroid/content/Intent;".to_string());
        let init2 = mid(
            "Landroid/content/Intent;",
            "<init>",
            "V",
            &["Ljava/lang/String;"],
        );
        host.try_invoke(&init2, &[implicit, act]);
        assert_eq!(host.intent_target(implicit), None);
        assert_eq!(
            host.intent_action(implicit).as_deref(),
            Some("android.intent.action.VIEW")
        );
    }

    #[test]
    fn shared_prefs_stage_then_commit_and_share() {
        let mut host = HleHost::default();
        // A bare host has no activity stack, so the Context surface
        // accepts the call (the dex-fixture case in try_invoke_context).
        let ctx = host.alloc_instance("Landroid/app/Activity;".to_string());
        let name = host.alloc_string("visits".to_string());
        let get_prefs = mid(
            "Landroid/app/Activity;",
            "getSharedPreferences",
            "Landroid/content/SharedPreferences;",
            &["Ljava/lang/String;", "I"],
        );
        let prefs = host
            .try_invoke(&get_prefs, &[ctx, name, Value::Int(0)])
            .expect("getSharedPreferences");
        let key = host.alloc_string("count".to_string());
        let get_int = mid(
            "Landroid/content/SharedPreferences;",
            "getInt",
            "I",
            &["Ljava/lang/String;", "I"],
        );
        assert_eq!(
            host.try_invoke(&get_int, &[prefs, key, Value::Int(0)]),
            Some(Value::Int(0)),
            "default before anything is stored"
        );

        let editor = host
            .try_invoke(
                &mid(
                    "Landroid/content/SharedPreferences;",
                    "edit",
                    "Landroid/content/SharedPreferences$Editor;",
                    &[],
                ),
                &[prefs],
            )
            .expect("edit");
        let put = mid(
            "Landroid/content/SharedPreferences$Editor;",
            "putInt",
            "Landroid/content/SharedPreferences$Editor;",
            &["Ljava/lang/String;", "I"],
        );
        assert_eq!(
            host.try_invoke(&put, &[editor, key, Value::Int(3)]),
            Some(editor),
            "editor puts are fluent"
        );
        // Staged, not yet visible.
        assert_eq!(
            host.try_invoke(&get_int, &[prefs, key, Value::Int(0)]),
            Some(Value::Int(0))
        );
        let commit = mid(
            "Landroid/content/SharedPreferences$Editor;",
            "commit",
            "Z",
            &[],
        );
        assert_eq!(host.try_invoke(&commit, &[editor]), Some(Value::Int(1)));
        assert_eq!(
            host.try_invoke(&get_int, &[prefs, key, Value::Int(0)]),
            Some(Value::Int(3))
        );
        // A second handle to the same file sees the same store.
        let prefs2 = host
            .try_invoke(&get_prefs, &[ctx, name, Value::Int(0)])
            .expect("getSharedPreferences again");
        assert_eq!(
            host.try_invoke(&get_int, &[prefs2, key, Value::Int(0)]),
            Some(Value::Int(3))
        );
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
