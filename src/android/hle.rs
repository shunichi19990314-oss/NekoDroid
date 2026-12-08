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
    /// Per-activity `android.app.ActionBar` objects (fork milestone
    /// 15), keyed by the activity object's handle: `getActionBar()`
    /// returns the same bar for the same activity, as the framework
    /// does.
    pub action_bars: std::collections::HashMap<u32, Value>,
    /// Runnables handed to an HLE executor (fork milestone 15). HLE
    /// methods cannot run DEX code, so `execute`/`submit` queue here
    /// and the runtime drains the queue between host entry points
    /// (`AppRuntime::drain_runnables`) — the same pattern as
    /// `pending_start` navigation.
    pub pending_runnables: Vec<Value>,
    /// The shared `android.view.ViewTreeObserver` (fork milestone
    /// 15): one per host rather than one per view root; listener
    /// registration on it is inert (no layout pass ever fires).
    pub view_tree_observer: Option<Value>,
    /// `TextWatcher`s registered per view (fork milestone 15),
    /// keyed by the view object's handle.
    pub text_watchers: std::collections::HashMap<u32, Vec<Value>>,
    /// The live `Editable` of each EditText (fork milestone 15),
    /// keyed by the view object's handle: `getText()` returns the
    /// same object every time, as Android's does.
    pub view_editables: std::collections::HashMap<u32, Value>,
    /// Text changes waiting for watcher delivery (fork milestone
    /// 15). HLE methods cannot run DEX watcher code, so a change is
    /// queued here and the runtime delivers
    /// before/on/afterTextChanged between host entry points — the
    /// `pending_runnables` pattern again.
    pub pending_text_changes: Vec<PendingTextChange>,
    /// The shared `android.content.res.Configuration` object handed
    /// out by `Resources.getConfiguration()` (fork milestone 15).
    /// Its well-known fields are answered by
    /// `framework_field_value`, since instance fields are keyed by
    /// DEX field index and the values are a property of the
    /// (emulated) device, not of any one DEX.
    pub configuration: Option<Value>,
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
    /// State of the deterministic `Math.random()` sequence (fork
    /// milestone 11): a splitmix64 counter, so `random()` returns
    /// valid doubles in [0, 1) that differ per call but are
    /// reproducible across runs (and tests).
    pub math_random_state: u64,
    /// The dialog currently shown (fork milestone 12): the
    /// `AlertDialog` object passed to `show()`, or `None`. A dialog
    /// is modal here exactly like Android's: while one is recorded,
    /// its title/message/buttons are appended to the rendered
    /// content text, and the runtime's `click_dialog` delivers a
    /// button (or item) click and dismisses it.
    pub current_dialog: Option<Value>,
    /// Row-text resolutions for `ListView` items whose class
    /// overrides `toString()` in the DEX (fork milestone 12), keyed
    /// by the item's object index. HLE rendering cannot run DEX
    /// code, so the runtime fills this in between batches
    /// (`Vm::call_to_string` via `AppRuntime`); the renderer prefers
    /// an entry here over the host's default `value_of_string`.
    /// `ArrayAdapter.notifyDataSetChanged` drops the entries of the
    /// adapter's current items, matching Android's re-render.
    pub row_texts: std::collections::HashMap<u32, String>,
    /// Row snapshots of `ListView` adapters implemented in DEX code
    /// (fork milestone 13): an app-defined `BaseAdapter` subclass is
    /// not an HLE object, so its rows cannot be read synchronously
    /// by the renderer. The runtime fills these caches between
    /// batches by invoking the adapter's real `getCount()` /
    /// `getItem(int)` / `getItemId(int)` through the VM
    /// (`Vm::call_adapter_snapshot` via `AppRuntime::refresh`), keyed
    /// by the adapter's object index. Rebuilt on every refresh, so
    /// a `notifyDataSetChanged()` from app code is honoured by
    /// construction on the next render.
    pub dex_adapter_items: std::collections::HashMap<u32, Vec<Value>>,
    /// The `getItemId` values matching `dex_adapter_items`, same key.
    pub dex_adapter_ids: std::collections::HashMap<u32, Vec<i64>>,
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
    /// A `SharedPreferences` string set (milestone 15): insertion
    /// order, duplicates removed on write, like the real store.
    StrSet(Vec<String>),
}

#[derive(Debug, Clone)]
pub enum HleObject {
    String(String),
    /// Mutable backing buffer of a `java.lang.StringBuilder` /
    /// `java.lang.StringBuffer` (the two are interchangeable at HLE level).
    StringBuilder(String),
    Instance { class: String, fields: Vec<(u32, Value)> },
    /// A Dalvik array. `component` is the component type descriptor
    /// (fork milestone 13): `"Ljava/lang/String;"` for a `String[]`,
    /// `"I"` for an `int[]`, `"[I"` for an `int[][]`. It is recorded
    /// at creation by the paths that know the array's type
    /// (`new-array`, `filled-new-array`, collection `toArray`,
    /// `String.split`, …) and drives `instance-of` / `check-cast` /
    /// `aput-object` store checks for array types. `None` for arrays
    /// whose creation path did not record a type (host-internal
    /// arrays, `fill-array-data` targets are covered — those are
    /// created by `new-array` first); untracked arrays keep the
    /// pre-milestone-13 `instance-of` answers.
    Array {
        len: i32,
        elems: Vec<Value>,
        component: Option<String>,
    },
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
    ///
    /// Milestone 12: `adapter` is the adapter bound by
    /// `AbsListView.setAdapter` (a `ListView`'s rows come from it,
    /// not from `children`), and `on_item_click` is the
    /// `AdapterView.OnItemClickListener` the runtime's
    /// `click_item` delivers row taps to.
    View {
        class: String,
        id: i32,
        text: Option<String>,
        children: Vec<Value>,
        on_click: Option<Value>,
        adapter: Option<Value>,
        on_item_click: Option<Value>,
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
        /// The data URI (`setData`/`getData`, milestone 15): a
        /// `Uri` object, or `None` — the launcher intent's data is
        /// null, which is what file-opening activities branch on.
        data: Option<Value>,
        /// The MIME type (`setType`/`getType`, milestone 15).
        mime_type: Option<String>,
    },
    /// An `android.net.Uri` (fork milestone 15): the string form;
    /// scheme/host/path are parsed out of it on demand.
    Uri(String),
    /// The live `Editable` of an EditText (fork milestone 15):
    /// a handle on the view — its character content *is* the
    /// view's current text, resolved on every read, so a watcher
    /// that inspects the `Editable` it is handed sees the text as
    /// it stands at delivery time.
    EditableText { view: Value },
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
    /// An `android.app.ActionBar` (fork milestone 15): title,
    /// subtitle and the custom view (`setCustomView(int)` inflates
    /// the layout resource into a real view tree, so the
    /// `getCustomView()` an app then casts and reads is genuine).
    ActionBar {
        title: Option<String>,
        subtitle: Option<String>,
        custom_view: Option<Value>,
    },
    /// A `java.util.concurrent` executor (fork milestone 15): no
    /// state of its own — submitted runnables queue on the host
    /// (`pending_runnables`) and the runtime drains them between
    /// host entry points, which is the closest a single-threaded
    /// HLE gets to a worker thread.
    ExecutorService,
    /// The `Future` an executor's `submit` returns (fork milestone
    /// 15): the queued runnable plus the result `get()` hands back
    /// (the value passed to `submit(Runnable, T)`, else null).
    ExecutorFuture { runnable: Value, result: Value },
    /// An `android.view.ViewTreeObserver` (fork milestone 15):
    /// listener registrations are recorded nowhere — there is no
    /// layout pass to fire them — so the object is a pure handle
    /// whose methods are no-ops (and `isAlive` is true).
    ViewTreeObserver,
    /// A compiled `java.util.regex.Pattern` (fork milestone 15):
    /// the source text, the Java flag bits, and the compiled form
    /// from `android::regex`. A pattern using constructs outside
    /// the engine's subset compiles to a never-matching form —
    /// `Pattern.compile` must not break an app's `<clinit>` over a
    /// pattern it only uses for best-effort syntax highlighting.
    RegexPattern {
        source: String,
        flags: i32,
        compiled: std::rc::Rc<crate::android::regex::Regex>,
    },
    /// A `java.util.regex.Matcher` (fork milestone 15): the
    /// pattern object, a snapshot of the input text (Java copies
    /// the CharSequence's characters when the matcher is created
    /// or reset, so a later edit does not change what this matcher
    /// searches), the position the next `find` starts from, and
    /// the current match (`group`/`start`/`end` read it and raise
    /// `IllegalStateException` while it is `None`).
    RegexMatcher {
        pattern: Value,
        text: String,
        search_pos: usize,
        current: Option<crate::android::regex::Match>,
    },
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
    /// A boxed primitive (fork milestone 11): the object a
    /// `java.lang.Integer` / `Long` / `Double` / `Float` /
    /// `Boolean` / `Character` / `Byte` / `Short` holds. Autoboxing
    /// (`Integer.valueOf`, the call javac emits for every boxed
    /// assignment) produces these, and the collections below store
    /// them like any other element.
    Boxed(BoxedValue),
    /// A `java.util.ArrayList` (fork milestone 11): a real element
    /// vector. Elements are VM `Value`s, so app-defined objects,
    /// strings and boxed numbers all live here unchanged.
    ArrayList(Vec<Value>),
    /// The fixed-size list `java.util.Arrays.asList` returns (fork
    /// milestone 15, for third-party APKs): a live view of the array
    /// object behind the value — `get`/`set` read and write the
    /// array itself, and the structural mutators (`add`/`remove`/
    /// `clear`) raise `UnsupportedOperationException`, exactly like
    /// `java.util.Arrays$ArrayList`.
    ArrayBackedList(Value),
    /// A `java.util.HashMap` (fork milestone 11): key/value pairs in
    /// insertion order (real `HashMap` order is unspecified; an
    /// insertion-ordered scan is the `LinkedHashMap` shape and keeps
    /// iteration deterministic). Lookup is a linear scan with
    /// `values_equal` semantics — more than fast enough at
    /// hello-world scale.
    HashMap(Vec<(Value, Value)>),
    /// A `java.util.HashSet` (fork milestone 11): a value vector
    /// with set semantics enforced by `values_equal`.
    HashSet(Vec<Value>),
    /// A `java.util.LinkedList` (fork milestone 14): a value vector
    /// used with deque discipline — the head is index 0, so
    /// `addFirst`/`pollLast` and friends are vector operations.
    /// Elements are VM `Value`s, like `ArrayList`.
    LinkedList(Vec<Value>),
    /// A `java.util.TreeMap` (fork milestone 14): key/value pairs
    /// kept sorted by the keys' natural ordering (`natural_cmp`) at
    /// insertion time, so `keySet`/`entrySet` iteration comes out
    /// sorted with no extra work. A `TreeMap(Comparator)` constructor
    /// is accepted but the comparator is not consulted — natural
    /// ordering is used (documented in MILESTONE.md).
    TreeMap(Vec<(Value, Value)>),
    /// The live `keySet()` view of the map object behind the value
    /// (fork milestone 11): size/contains/iteration delegate to the
    /// map, exactly like Android's view.
    MapKeys(Value),
    /// The live `values()` view of the map object behind the value.
    MapValues(Value),
    /// The live `entrySet()` view of the map object behind the value.
    MapEntries(Value),
    /// One `Map.Entry` of a map (fork milestone 11): a live handle —
    /// `getValue` re-reads the map by key and `setValue` writes
    /// through, matching the entrySet iterator's entries.
    MapEntry { map: Value, key: Value },
    /// A `java.util.Iterator` over a collection object (fork
    /// milestone 11). `cursor` is the index the next `next()` call
    /// reads; `last_ret` is the index `next()` returned most
    /// recently (what `remove()` deletes), or `None` when `remove()`
    /// would be an `IllegalStateException`.
    CollectionIter {
        source: IterSource,
        cursor: usize,
        last_ret: Option<usize>,
    },
    /// A `java.util.Formatter` (fork milestone 11): the accumulated
    /// output of `format(...)` calls; `toString()` reads it back.
    Formatter(String),
    /// An `android.widget.ArrayAdapter` (fork milestone 12): a real
    /// item store behind the `ListAdapter` surface. When the adapter
    /// was constructed over a `java.util.List` (`source` is that list
    /// object), reads and mutations go through to the list's live
    /// storage, exactly like Android's adapter, which keeps the
    /// reference; the array and no-data constructors own `items`
    /// instead. `context` is the construction context, returned by
    /// `getContext()`. The layout/text-view resource IDs are accepted
    /// and ignored — row rendering is text-based (see
    /// `HleHost::adapter_row_text`).
    ArrayAdapter {
        context: Value,
        source: Option<Value>,
        items: Vec<Value>,
    },
    /// A `java.lang.invoke.MethodHandle` produced by
    /// `const-method-handle` (fork milestone 13): the handle kind
    /// plus the field/method index it names, in the (merged) DEX's
    /// tables — exactly what the DEX `method_handle_id_item`
    /// recorded. `invoke-polymorphic` dispatches through it (see
    /// `Vm::exec_invoke_polymorphic`).
    MethodHandle {
        kind: HandleKind,
        target_idx: u32,
    },
    /// A `java.lang.invoke.MethodType` produced by
    /// `const-method-type` (fork milestone 13): the proto it names,
    /// resolved at load. Exists so code can hold and pass method
    /// types; nothing in the current surface interprets it further.
    MethodType(crate::android::dex::ProtoId),
    /// An `android.app.AlertDialog` (fork milestone 12): the state
    /// an `AlertDialog$Builder` accumulated, copied at `create()`.
    /// `show()` records the dialog on the host (`current_dialog`);
    /// the runtime delivers button/item clicks and dismisses it.
    AlertDialog(DialogData),
    /// An `android.app.AlertDialog$Builder` (fork milestone 12):
    /// accumulates `DialogData`; its setters return the builder
    /// itself, as the fluent API requires.
    DialogBuilder(DialogData),
    Null,
}

/// The state of an `AlertDialog` / its builder (fork milestone 12):
/// title and message (already resolved to strings — the resource-ID
/// overloads resolve through the resource table at call time), the
/// buttons in insertion order, and the `setItems` list with its
/// listener. `cancelable` is recorded but has no observable effect
/// here (there is no touch-outside / Back-key routing to a dialog;
/// host Back still finishes the activity).
#[derive(Debug, Clone, Default)]
pub struct DialogData {
    pub title: Option<String>,
    pub message: Option<String>,
    pub buttons: Vec<DialogButton>,
    pub items: Option<Vec<String>>,
    pub items_listener: Option<Value>,
    pub cancelable: bool,
}

/// One dialog button (fork milestone 12): `which` is the
/// `DialogInterface.BUTTON_*` code (-1 positive, -2 negative,
/// -3 neutral) the listener receives; a `None` listener is legal
/// (the button then only dismisses, as in Android).
#[derive(Debug, Clone)]
pub struct DialogButton {
    pub which: i32,
    pub label: String,
    pub listener: Option<Value>,
}

/// A boxed primitive value (fork milestone 11). The variant *is*
/// the wrapper class: `Integer(5).equals(Long(5))` is false in
/// Java, so equality requires the same variant, not just the same
/// number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoxedValue {
    Int(i32),
    Long(i64),
    Double(f64),
    Float(f32),
    Bool(bool),
    Char(u16),
    Byte(i8),
    Short(i16),
}

impl BoxedValue {
    /// The wrapper class descriptor (`Ljava/lang/Integer;`, …).
    pub fn class_desc(&self) -> &'static str {
        match self {
            BoxedValue::Int(_) => "Ljava/lang/Integer;",
            BoxedValue::Long(_) => "Ljava/lang/Long;",
            BoxedValue::Double(_) => "Ljava/lang/Double;",
            BoxedValue::Float(_) => "Ljava/lang/Float;",
            BoxedValue::Bool(_) => "Ljava/lang/Boolean;",
            BoxedValue::Char(_) => "Ljava/lang/Character;",
            BoxedValue::Byte(_) => "Ljava/lang/Byte;",
            BoxedValue::Short(_) => "Ljava/lang/Short;",
        }
    }

    /// Java `hashCode()` of the wrapper: the value itself for
    /// Integer/Character/Byte/Short, the folded bits for Long /
    /// Double / Float, 1231/1237 for Boolean.
    pub fn java_hash(&self) -> i32 {
        match *self {
            BoxedValue::Int(n) => n,
            BoxedValue::Long(v) => (v ^ (v >> 32)) as i32,
            BoxedValue::Double(d) => {
                let b = d.to_bits();
                (b ^ (b >> 32)) as i32
            }
            BoxedValue::Float(f) => f.to_bits() as i32,
            BoxedValue::Bool(b) => {
                if b {
                    1231
                } else {
                    1237
                }
            }
            BoxedValue::Char(c) => c as i32,
            BoxedValue::Byte(b) => b as i32,
            BoxedValue::Short(s) => s as i32,
        }
    }

    /// The value as an `int` with Java's `Number.intValue()`
    /// narrowing (floats truncate toward zero, longs truncate).
    pub fn as_int(&self) -> i32 {
        match *self {
            BoxedValue::Int(n) => n,
            BoxedValue::Long(v) => v as i32,
            BoxedValue::Double(d) => d as i32,
            BoxedValue::Float(f) => f as i32,
            BoxedValue::Bool(b) => {
                if b {
                    1
                } else {
                    0
                }
            }
            BoxedValue::Char(c) => c as i32,
            BoxedValue::Byte(b) => b as i32,
            BoxedValue::Short(s) => s as i32,
        }
    }

    /// The value as a `long` with Java's `Number.longValue()`
    /// widening/narrowing.
    pub fn as_long(&self) -> i64 {
        match *self {
            BoxedValue::Double(d) => d as i64,
            BoxedValue::Float(f) => f as i64,
            BoxedValue::Long(v) => v,
            other => other.as_int() as i64,
        }
    }

    /// The value as a `double` with Java's `Number.doubleValue()`.
    pub fn as_double(&self) -> f64 {
        match *self {
            BoxedValue::Double(d) => d,
            BoxedValue::Float(f) => f as f64,
            BoxedValue::Long(v) => v as f64,
            other => other.as_int() as f64,
        }
    }

    /// The value as a `float` with Java's `Number.floatValue()`.
    pub fn as_float(&self) -> f32 {
        match *self {
            BoxedValue::Float(f) => f,
            BoxedValue::Double(d) => d as f32,
            BoxedValue::Long(v) => v as f32,
            other => other.as_int() as f32,
        }
    }

    /// Java `toString()` of the wrapper.
    pub fn java_string(&self) -> String {
        match *self {
            BoxedValue::Int(n) => n.to_string(),
            BoxedValue::Long(v) => v.to_string(),
            BoxedValue::Double(d) => java_double_string(d),
            BoxedValue::Float(f) => java_float_string(f),
            BoxedValue::Bool(b) => bool_text(if b { 1 } else { 0 }),
            BoxedValue::Char(c) => char_text(c as i32),
            BoxedValue::Byte(b) => b.to_string(),
            BoxedValue::Short(s) => s.to_string(),
        }
    }
}

/// A text change queued for `TextWatcher` delivery (fork
/// milestone 15): the view, a snapshot of its watchers, and the
/// old/new text (the callback arguments are computed from these).
#[derive(Debug, Clone)]
pub struct PendingTextChange {
    pub view: Value,
    pub watchers: Vec<Value>,
    pub old_text: String,
    pub new_text: String,
}

/// What a `CollectionIter` walks (fork milestone 11). The `Value`
/// is the backing collection object; iteration is index-based over
/// its *live* storage, so it observes the same fail-fast-ish shape
/// Android iterators have (no concurrent-modification check is
/// modelled — documented in MILESTONE.md).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IterSource {
    /// Over an ArrayList's elements.
    ListOf(Value),
    /// Over a LinkedList's elements (fork milestone 14).
    LinkedListOf(Value),
    /// Over a HashSet's elements.
    SetOf(Value),
    /// Over a map's keys (the map object itself).
    MapKeysOf(Value),
    /// Over a map's values.
    MapValuesOf(Value),
    /// Over a map's entries; `next()` allocates a `MapEntry`.
    MapEntriesOf(Value),
}

impl IterSource {
    /// The backing collection object.
    pub fn backing(&self) -> Value {
        match *self {
            IterSource::ListOf(v)
            | IterSource::LinkedListOf(v)
            | IterSource::SetOf(v)
            | IterSource::MapKeysOf(v)
            | IterSource::MapValuesOf(v)
            | IterSource::MapEntriesOf(v) => v,
        }
    }

    /// The iterator class `class_of` reports for this source.
    pub fn class_desc(&self) -> &'static str {
        match self {
            IterSource::ListOf(_) => "Ljava/util/ArrayList$Itr;",
            IterSource::LinkedListOf(_) => "Ljava/util/LinkedList$ListItr;",
            IterSource::SetOf(_) | IterSource::MapKeysOf(_) => {
                "Ljava/util/HashMap$KeyIterator;"
            }
            IterSource::MapValuesOf(_) => "Ljava/util/HashMap$ValueIterator;",
            IterSource::MapEntriesOf(_) => "Ljava/util/HashMap$EntryIterator;",
        }
    }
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
        self.alloc_array_typed(len, fill, None)
    }

    /// Allocate an array with a recorded component type descriptor
    /// (fork milestone 13; see `HleObject::Array`). `component` is
    /// the descriptor of one element: `"Ljava/lang/String;"` for a
    /// `String[]`, `"I"` for an `int[]`, `"[I"` for an `int[][]`.
    pub fn alloc_array_typed(
        &mut self,
        len: i32,
        fill: Value,
        component: Option<String>,
    ) -> Value {
        let n = len.max(0) as usize;
        self.objects.push(HleObject::Array {
            len,
            elems: vec![fill; n],
            component,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The recorded component type descriptor of an array object
    /// (fork milestone 13), or `None` when `v` is not an array or
    /// the array's creation path did not record one.
    pub fn array_component(&self, v: Value) -> Option<String> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Array { component, .. } => component.clone(),
            _ => None,
        }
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
            HleObject::ActionBar { .. } => {
                Some("Landroid/app/ActionBar;".to_string())
            }
            HleObject::ExecutorService => {
                Some("Ljava/util/concurrent/ThreadPoolExecutor;".to_string())
            }
            HleObject::ExecutorFuture { .. } => {
                Some("Ljava/util/concurrent/FutureTask;".to_string())
            }
            HleObject::ViewTreeObserver => {
                Some("Landroid/view/ViewTreeObserver;".to_string())
            }
            HleObject::RegexPattern { .. } => {
                Some("Ljava/util/regex/Pattern;".to_string())
            }
            HleObject::RegexMatcher { .. } => {
                Some("Ljava/util/regex/Matcher;".to_string())
            }
            HleObject::Uri(_) => Some("Landroid/net/Uri;".to_string()),
            HleObject::EditableText { .. } => {
                Some("Landroid/text/SpannableStringBuilder;".to_string())
            }
            HleObject::ArrayAdapter { .. } => {
                Some("Landroid/widget/ArrayAdapter;".to_string())
            }
            HleObject::MethodHandle { .. } => {
                Some("Ljava/lang/invoke/MethodHandle;".to_string())
            }
            HleObject::MethodType(_) => {
                Some("Ljava/lang/invoke/MethodType;".to_string())
            }
            HleObject::AlertDialog(_) => Some("Landroid/app/AlertDialog;".to_string()),
            HleObject::DialogBuilder(_) => {
                Some("Landroid/app/AlertDialog$Builder;".to_string())
            }
            HleObject::SharedPreferences { .. } => {
                Some("Landroid/content/SharedPreferences;".to_string())
            }
            HleObject::PrefsEditor { .. } => {
                Some("Landroid/content/SharedPreferences$Editor;".to_string())
            }
            HleObject::Boxed(b) => Some(b.class_desc().to_string()),
            HleObject::ArrayList(_) => Some("Ljava/util/ArrayList;".to_string()),
            HleObject::ArrayBackedList(_) => {
                Some("Ljava/util/Arrays$ArrayList;".to_string())
            }
            HleObject::HashMap(_) => Some("Ljava/util/HashMap;".to_string()),
            HleObject::HashSet(_) => Some("Ljava/util/HashSet;".to_string()),
            HleObject::LinkedList(_) => Some("Ljava/util/LinkedList;".to_string()),
            HleObject::TreeMap(_) => Some("Ljava/util/TreeMap;".to_string()),
            HleObject::MapKeys(_) => Some("Ljava/util/HashMap$KeySet;".to_string()),
            HleObject::MapValues(_) => Some("Ljava/util/HashMap$Values;".to_string()),
            HleObject::MapEntries(_) => Some("Ljava/util/HashMap$EntrySet;".to_string()),
            HleObject::MapEntry { .. } => Some("Ljava/util/HashMap$Node;".to_string()),
            HleObject::CollectionIter { source, .. } => {
                Some(source.class_desc().to_string())
            }
            HleObject::Formatter(_) => Some("Ljava/util/Formatter;".to_string()),
            _ => None,
        }
    }

    /// Allocate a lambda object (see `HleObject::Lambda`).
    pub fn alloc_lambda(&mut self, info: LambdaInfo) -> Value {
        self.objects.push(HleObject::Lambda(info));
        Value::Obj(self.objects.len() as u32)
    }

    /// Allocate a `java.lang.invoke.MethodHandle` object for the
    /// DEX method handle `kind`/`target_idx` (fork milestone 13,
    /// the `const-method-handle` instruction).
    pub fn alloc_method_handle(&mut self, kind: HandleKind, target_idx: u32) -> Value {
        self.objects.push(HleObject::MethodHandle { kind, target_idx });
        Value::Obj(self.objects.len() as u32)
    }

    /// The method handle behind `v` (kind + field/method index), if
    /// `v` is a `MethodHandle` object this host created.
    pub fn method_handle(&self, v: Value) -> Option<(HandleKind, u32)> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::MethodHandle { kind, target_idx } => Some((*kind, *target_idx)),
            _ => None,
        }
    }

    /// Allocate a `java.lang.invoke.MethodType` object for a proto
    /// (fork milestone 13, the `const-method-type` instruction).
    pub fn alloc_method_type(&mut self, proto: crate::android::dex::ProtoId) -> Value {
        self.objects.push(HleObject::MethodType(proto));
        Value::Obj(self.objects.len() as u32)
    }

    /// The proto behind a `MethodType` object, if `v` is one.
    pub fn method_type(&self, v: Value) -> Option<crate::android::dex::ProtoId> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::MethodType(p) => Some(p.clone()),
            _ => None,
        }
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
            data: None,
            mime_type: None,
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
            text,
            children,
            adapter,
            ..
        } = &self.objects[slot]
        {
            if let Some(t) = text {
                if !t.is_empty() {
                    out.push(t.clone());
                }
            }
            // A ListView's rows come from its adapter, not from
            // child views (fork milestone 12): one line per item,
            // rendered from the item's text (see `adapter_row_text`).
            if let Some(adapter) = adapter {
                let adapter = *adapter;
                if let Some(items) = self.adapter_items(adapter) {
                    for item in items {
                        out.push(self.adapter_row_text(item));
                    }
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
    /// While a dialog is shown (fork milestone 12), its lines are
    /// appended after the view tree's, in the `[dialog] …` shape of
    /// `dialog_lines`.
    pub fn content_view_text(&self) -> Option<String> {
        let mut lines = match self.content_view {
            Some(view) => self.render_view_lines(view),
            None => Vec::new(),
        };
        if let Some(dialog) = self.current_dialog {
            lines.extend(self.dialog_lines(dialog));
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// The rendered lines of a shown dialog (fork milestone 12):
    /// `[dialog] <title>`, then the message, then the `setItems`
    /// rows, then one `[Label] [Label]` line for the buttons. Only
    /// the parts the dialog actually has appear.
    pub fn dialog_lines(&self, dialog: Value) -> Vec<String> {
        let Some(slot) = self.obj_slot(dialog) else {
            return Vec::new();
        };
        let HleObject::AlertDialog(data) = &self.objects[slot] else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(title) = &data.title {
            out.push(format!("[dialog] {title}"));
        }
        if let Some(message) = &data.message {
            out.push(message.clone());
        }
        if let Some(items) = &data.items {
            if data.title.is_none() && data.message.is_none() {
                out.push("[dialog]".to_string());
            }
            out.extend(items.iter().cloned());
        }
        if !data.buttons.is_empty() {
            let labels: Vec<String> = data
                .buttons
                .iter()
                .map(|b| format!("[{}]", b.label))
                .collect();
            out.push(labels.join(" "));
        }
        out
    }

    /// The adapter bound to a view (`AbsListView.getAdapter`), if any.
    pub fn view_adapter(&self, v: Value) -> Option<Value> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::View { adapter, .. } => *adapter,
            _ => None,
        }
    }

    /// The `OnItemClickListener` recorded on a view, if any.
    pub fn view_on_item_click(&self, v: Value) -> Option<Value> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::View { on_item_click, .. } => *on_item_click,
            _ => None,
        }
    }

    /// Depth-first collection of every view in the tree that has an
    /// adapter bound (the `ListView`s), in render order. Used by the
    /// runtime to resolve row texts and by `click_item` with no ID.
    pub fn collect_list_views(&self, root: Value, out: &mut Vec<Value>) {
        let Some(slot) = self.obj_slot(root) else { return };
        if let HleObject::View {
            children, adapter, ..
        } = &self.objects[slot]
        {
            if adapter.is_some() {
                out.push(root);
            }
            let children = children.clone();
            for child in children {
                self.collect_list_views(child, out);
            }
        }
    }

    /// The items of an adapter object, cloned: the live contents of
    /// its source list when it was constructed over one, else its
    /// own store. For an adapter implemented in DEX code (fork
    /// milestone 13) the runtime's between-batches snapshot
    /// (`dex_adapter_items`) answers. `None` when `v` is not an
    /// adapter (or no snapshot exists yet).
    pub fn adapter_items(&self, v: Value) -> Option<Vec<Value>> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::ArrayAdapter {
                source: Some(list),
                ..
            } => self.collection_elements_snapshot(*list),
            HleObject::ArrayAdapter { items, .. } => Some(items.clone()),
            _ => match v {
                Value::Obj(idx) => self.dex_adapter_items.get(&idx).cloned(),
                _ => None,
            },
        }
    }

    /// True when `v` is the HLE `ArrayAdapter` object, whose items
    /// the host reads directly. Anything else bound to a `ListView`
    /// is treated as a DEX-implemented adapter (fork milestone 13)
    /// and answered from the runtime's snapshot caches instead.
    pub fn is_hle_adapter(&self, v: Value) -> bool {
        match self.obj_slot(v) {
            Some(slot) => matches!(self.objects[slot], HleObject::ArrayAdapter { .. }),
            None => false,
        }
    }

    /// The item id an adapter reports for `position` (fork
    /// milestone 13): the `ArrayAdapter` convention is the position
    /// itself; a DEX-implemented adapter answers from the runtime's
    /// snapshot of its real `getItemId(int)` (falling back to the
    /// position when the adapter does not override it or the
    /// position is outside the snapshot).
    pub fn adapter_item_id(&self, v: Value, position: i32) -> i64 {
        if position < 0 {
            return position as i64;
        }
        if let Value::Obj(idx) = v {
            if let Some(ids) = self.dex_adapter_ids.get(&idx) {
                if let Some(id) = ids.get(position as usize) {
                    return *id;
                }
            }
        }
        position as i64
    }

    /// `adapter_items` without the `&mut` the general
    /// `collection_elements` wants (it allocates entry handles for
    /// map views; an adapter source is a plain list, so a read-only
    /// walk suffices).
    fn collection_elements_snapshot(&self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::ArrayList(elems)
            | HleObject::HashSet(elems)
            | HleObject::LinkedList(elems) => Some(elems.clone()),
            HleObject::ArrayBackedList(arr) => Some(self.array_elems(*arr)),
            HleObject::MapKeys(map) => self.map_keys(*map),
            HleObject::MapValues(map) => self.map_values(*map),
            _ => None,
        }
    }

    /// The number of items an adapter reports (`getCount`).
    pub fn adapter_count(&self, v: Value) -> Option<usize> {
        Some(self.adapter_items(v)?.len())
    }

    /// One adapter item by position (`getItem`); `None` when the
    /// position is out of range or `v` is not an adapter.
    pub fn adapter_item(&self, v: Value, position: i32) -> Option<Value> {
        if position < 0 {
            return None;
        }
        self.adapter_items(v)?
            .into_iter()
            .nth(position as usize)
    }

    /// Replace an adapter's items: written through to the source
    /// list when there is one (so the app's own list reference sees
    /// the change, as in Android), else to the adapter's own store.
    fn adapter_replace_items(&mut self, v: Value, items: Vec<Value>) -> bool {
        let Some(slot) = self.obj_slot(v) else {
            return false;
        };
        let source = match &self.objects[slot] {
            HleObject::ArrayAdapter { source, .. } => *source,
            _ => return false,
        };
        if let Some(list) = source {
            if self.list_replace_all(list, items.clone()) {
                return true;
            }
            // The source is not a replaceable list object after all;
            // fall back to the adapter's own store.
        }
        match &mut self.objects[slot] {
            HleObject::ArrayAdapter { items: own, .. } => {
                *own = items;
                true
            }
            _ => false,
        }
    }

    /// The text one adapter row renders as (fork milestone 12):
    /// the runtime-resolved DEX `toString()` when the item's class
    /// overrides it (cached in `row_texts`), otherwise the host's
    /// `value_of_string` — a `String` item renders as itself, a boxed
    /// number as its digits, and any other object in the default
    /// `Class@hash` shape. Null items render as the empty line
    /// Android's default `ArrayAdapter.getView` would leave blank-ish
    /// (its `toString` call would NPE; the text renderer shows an
    /// empty row instead of crashing the render).
    pub fn adapter_row_text(&self, item: Value) -> String {
        if let Value::Obj(idx) = item {
            if let Some(text) = self.row_texts.get(&idx) {
                return text.clone();
            }
        }
        if Self::is_null_ref(item) {
            return String::new();
        }
        self.value_of_string(item)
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
            adapter: None,
            on_item_click: None,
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
        let old = match &self.objects[slot] {
            HleObject::View { text: t, .. } => t.clone().unwrap_or_default(),
            _ => return false,
        };
        match &mut self.objects[slot] {
            HleObject::View { text: t, .. } => {
                *t = Some(text.to_string());
            }
            _ => unreachable!(),
        }
        // Queue TextWatcher delivery (fork milestone 15): the
        // runtime delivers the callbacks between host entry points,
        // since HLE code cannot run DEX watchers itself.
        if old != text {
            let key = match v {
                Value::Obj(i) => i,
                _ => 0,
            };
            if let Some(watchers) = self.text_watchers.get(&key) {
                if !watchers.is_empty() {
                    let watchers = watchers.clone();
                    self.pending_text_changes.push(PendingTextChange {
                        view: v,
                        watchers,
                        old_text: old,
                        new_text: text.to_string(),
                    });
                }
            }
        }
        true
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
        self.raise_exception("Ljava/lang/StringIndexOutOfBoundsException;", message);
    }

    /// Record an exception of the given class (a descriptor) for the
    /// interpreter to dispatch after the current HLE call returns
    /// (see `pending_throw`). The general form of `raise_string_oob`,
    /// used by the milestone-11 library surface (parse failures,
    /// iterator exhaustion, index errors, …).
    pub fn raise_exception(&mut self, class: &str, message: String) {
        let exc = self.alloc_exception(class, Some(message));
        self.pending_throw = Some(exc);
    }

    /// Allocate a boxed-primitive object (`Integer.valueOf` & friends).
    pub fn alloc_boxed(&mut self, b: BoxedValue) -> Value {
        self.objects.push(HleObject::Boxed(b));
        Value::Obj(self.objects.len() as u32)
    }

    /// The boxed value behind `v`, if it is a wrapper object.
    pub fn boxed(&self, v: Value) -> Option<BoxedValue> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Boxed(b) => Some(*b),
            _ => None,
        }
    }

    /// Java `.equals()` semantics between two element values, as the
    /// collections use them (`contains`, `indexOf`, map keys, …):
    ///
    /// - identical values (same object, same int) are equal;
    /// - two `String`s compare by content;
    /// - two boxed primitives compare by wrapper class *and* value
    ///   (`Integer(5)` ≠ `Long(5)`), with `Double`/`Float` compared
    ///   by bit pattern (so `NaN` equals `NaN`, `0.0` ≠ `-0.0` —
    ///   the `Double.equals` contract);
    /// - everything else compares by identity.
    ///
    /// Documented limit: an app class's own DEX `equals()` override
    /// is *not* consulted — HLE methods cannot run DEX code
    /// synchronously, so elements of app-defined types match by
    /// identity only.
    pub fn values_equal(&self, a: Value, b: Value) -> bool {
        if a == b {
            return true;
        }
        if let (Some(x), Some(y)) = (self.get_string(a), self.get_string(b)) {
            return x == y;
        }
        if let (Some(x), Some(y)) = (self.boxed(a), self.boxed(b)) {
            return match (x, y) {
                (BoxedValue::Double(p), BoxedValue::Double(q)) => {
                    p.to_bits() == q.to_bits()
                }
                (BoxedValue::Float(p), BoxedValue::Float(q)) => {
                    p.to_bits() == q.to_bits()
                }
                _ => x == y,
            };
        }
        false
    }

    /// Java `hashCode()` of an element value, consistent with
    /// `values_equal`: strings by the Java string hash, boxed values
    /// by the wrapper hash, plain ints by themselves, other objects
    /// by identity (their object index — the HLE analogue of the
    /// identity hash).
    pub fn value_hash(&self, v: Value) -> i32 {
        match v {
            Value::Int(n) => n,
            Value::Wide(w) => (w ^ (w >> 32)) as i32,
            Value::Obj(0) => 0,
            Value::Obj(i) => {
                if let Some(s) = self.get_string(v) {
                    java_string_hash(s)
                } else if let Some(b) = self.boxed(v) {
                    b.java_hash()
                } else {
                    i as i32
                }
            }
        }
    }

    /// The elements of a *list-shaped* object (`ArrayList`,
    /// `LinkedList`, the array-backed `Arrays.asList` view), cloned;
    /// `None` for anything else. Backs the `AbstractList` equals
    /// contract, which is defined over any `List` implementation.
    fn list_elements_of(&self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::ArrayList(elems) | HleObject::LinkedList(elems) => {
                Some(elems.clone())
            }
            HleObject::ArrayBackedList(arr) => Some(self.array_elems(*arr)),
            _ => None,
        }
    }

    /// The elements of any collection-shaped object (list, set, the
    /// map views), cloned; `None` for non-collections. What
    /// `ArrayList(Collection)` copies and `String.join` walks.
    pub fn collection_elements(&mut self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::ArrayList(elems)
            | HleObject::HashSet(elems)
            | HleObject::LinkedList(elems) => Some(elems.clone()),
            HleObject::ArrayBackedList(arr) => Some(self.array_elems(*arr)),
            HleObject::MapKeys(map) => self.map_keys(*map),
            HleObject::MapValues(map) => self.map_values(*map),
            HleObject::MapEntries(map) => {
                let map = *map;
                let pairs = self.map_pairs(map)?;
                let mut out = Vec::with_capacity(pairs.len());
                for (key, _) in pairs {
                    out.push(self.alloc_map_entry(map, key));
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// The key list of a map object, cloned (insertion order for
    /// `HashMap`, sorted order for `TreeMap` — its storage is kept
    /// sorted, milestone 14).
    pub fn map_keys(&self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => {
                Some(pairs.iter().map(|(k, _)| *k).collect())
            }
            _ => None,
        }
    }

    /// The value list of a map object, cloned (insertion order for
    /// `HashMap`, key-sorted order for `TreeMap`).
    pub fn map_values(&self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => {
                Some(pairs.iter().map(|(_, val)| *val).collect())
            }
            _ => None,
        }
    }

    /// The pair list of a map object, cloned (insertion order for
    /// `HashMap`, key-sorted order for `TreeMap`).
    pub fn map_pairs(&self, v: Value) -> Option<Vec<(Value, Value)>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => {
                Some(pairs.clone())
            }
            _ => None,
        }
    }

    /// `map.get(key)`: the stored value, or `None` when absent (a
    /// stored null also reads as `None` here — callers that must
    /// distinguish use `map_contains_key`).
    pub fn map_get(&self, map: Value, key: Value) -> Option<Value> {
        let pairs = self.map_pairs(map)?;
        pairs
            .iter()
            .find(|(k, _)| self.values_equal(*k, key))
            .map(|(_, v)| *v)
    }

    /// Whether `map` holds `key` (even with a null value).
    pub fn map_contains_key(&self, map: Value, key: Value) -> bool {
        match self.map_pairs(map) {
            Some(pairs) => pairs.iter().any(|(k, _)| self.values_equal(*k, key)),
            None => false,
        }
    }

    /// Allocate a live `Map.Entry` handle for `key` of `map`.
    pub fn alloc_map_entry(&mut self, map: Value, key: Value) -> Value {
        self.objects.push(HleObject::MapEntry { map, key });
        Value::Obj(self.objects.len() as u32)
    }

    /// Replace an ArrayList object's elements in place (what
    /// `Collections.sort` writes back). False for non-lists.
    pub fn list_replace_all(&mut self, v: Value, elems: Vec<Value>) -> bool {
        let Some(slot) = self.obj_slot(v) else {
            return false;
        };
        // The array-backed list writes through to its array (same
        // length only — its size is fixed).
        if let HleObject::ArrayBackedList(arr) = &self.objects[slot] {
            let arr = *arr;
            if self.array_len(arr) != Some(elems.len() as i32) {
                return false;
            }
            for (i, e) in elems.into_iter().enumerate() {
                self.array_set(arr, i as i32, e);
            }
            return true;
        }
        match &mut self.objects[slot] {
            HleObject::ArrayList(e) | HleObject::LinkedList(e) => {
                *e = elems;
                true
            }
            _ => false,
        }
    }

    /// Natural ordering (`Comparable`) between two element values:
    /// strings by UTF-16 lexicographic order, boxed values by their
    /// `compareTo`, raw ints/longs numerically, anything else by
    /// identity. An app class's DEX `compareTo` is not consulted
    /// (the same documented limit as `values_equal`).
    pub fn natural_cmp(&self, a: Value, b: Value) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        if let (Some(x), Some(y)) = (self.get_string(a), self.get_string(b)) {
            let au: Vec<u16> = x.encode_utf16().collect();
            let bu: Vec<u16> = y.encode_utf16().collect();
            return au.cmp(&bu);
        }
        if let (Some(x), Some(y)) = (self.boxed(a), self.boxed(b)) {
            return boxed_compare(x, y).cmp(&0);
        }
        match (a, b) {
            (Value::Int(x), Value::Int(y)) => x.cmp(&y),
            (Value::Wide(x), Value::Wide(y)) => x.cmp(&y),
            (Value::Obj(x), Value::Obj(y)) => x.cmp(&y),
            _ => Ordering::Equal,
        }
    }

    /// Allocate an iterator over `source`.
    pub fn alloc_iterator(&mut self, source: IterSource) -> Value {
        self.objects.push(HleObject::CollectionIter {
            source,
            cursor: 0,
            last_ret: None,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// Java's `AbstractCollection.toString()` shape: `[a, b, c]`
    /// with elements rendered by `value_of_string`.
    fn collection_to_string(&self, elems: &[Value]) -> String {
        let parts: Vec<String> = elems
            .iter()
            .map(|e| self.value_of_string(*e))
            .collect();
        format!("[{}]", parts.join(", "))
    }

    /// Allocate an array pre-filled with `elems` (`filled-new-array`).
    pub fn alloc_array_elems(&mut self, elems: Vec<Value>) -> Value {
        self.alloc_array_elems_typed(elems, None)
    }

    /// `alloc_array_elems` with a recorded component type descriptor
    /// (fork milestone 13).
    pub fn alloc_array_elems_typed(
        &mut self,
        elems: Vec<Value>,
        component: Option<String>,
    ) -> Value {
        let len = elems.len() as i32;
        self.objects.push(HleObject::Array {
            len,
            elems,
            component,
        });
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

    /// A field of a framework value object whose contents the host
    /// defines (fork milestone 15): today that is
    /// `android.content.res.Configuration`, whose public fields apps
    /// read directly (`config.uiMode`, `config.fontScale`, …). The
    /// interpreter resolves the DEX field index to a (class, name)
    /// pair and asks here before falling back to per-instance
    /// storage. The emulated device is a portrait phone in day mode:
    /// `uiMode` = UI_MODE_TYPE_NORMAL | UI_MODE_NIGHT_NO (0x11),
    /// `fontScale` = 1.0, `orientation` = ORIENTATION_PORTRAIT.
    /// `None` for anything else (the caller uses instance storage).
    pub fn framework_field_value(
        &self,
        obj: Value,
        class: &str,
        name: &str,
    ) -> Option<Value> {
        if class != "Landroid/content/res/Configuration;" {
            return None;
        }
        let slot = self.obj_slot(obj)?;
        match &self.objects[slot] {
            HleObject::Instance { class: c, .. }
                if c == "Landroid/content/res/Configuration;" => {}
            _ => return None,
        }
        match name {
            "uiMode" => Some(Value::Int(0x11)),
            "fontScale" => Some(Value::Int(1.0f32.to_bits() as i32)),
            "orientation" => Some(Value::Int(1)),
            "keyboardHidden" | "hardKeyboardHidden" => Some(Value::Int(1)),
            "screenLayout" => Some(Value::Int(0x02)),
            "screenWidthDp" => Some(Value::Int(360)),
            "screenHeightDp" => Some(Value::Int(640)),
            "smallestScreenWidthDp" => Some(Value::Int(360)),
            "densityDpi" => Some(Value::Int(320)),
            _ => None,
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
                HleObject::EditableText { view } => self.view_text(*view),
                _ => None,
            },
            None => None,
        }
    }

    /// The live `Editable` object of an EditText view (fork
    /// milestone 15), created on first ask and shared afterwards,
    /// as Android's `getText()` identity requires.
    pub fn editable_for(&mut self, view: Value) -> Value {
        let key = match view {
            Value::Obj(i) => i,
            _ => 0,
        };
        if let Some(e) = self.view_editables.get(&key) {
            return *e;
        }
        self.objects.push(HleObject::EditableText { view });
        let e = Value::Obj(self.objects.len() as u32);
        self.view_editables.insert(key, e);
        e
    }

    /// Whether `v` is a null reference. DEX code materialises null
    /// as `Value::Obj(0)`, but a `const/4 0` register read as an
    /// object argument arrives as `Value::Int(0)` — both are null
    /// (the interpreter's `is_null` makes the same identification).
    fn is_null_ref(v: Value) -> bool {
        matches!(v, Value::Obj(0) | Value::Int(0))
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
                    HleObject::ArrayAdapter { .. } => {
                        let n = self.adapter_count(v).unwrap_or(0);
                        format!("ArrayAdapter[count={n}]@{:x}", slot + 1)
                    }
                    HleObject::AlertDialog(data) => {
                        format!(
                            "AlertDialog[{}]@{:x}",
                            data.title.as_deref().unwrap_or(""),
                            slot + 1
                        )
                    }
                    HleObject::DialogBuilder(_) => {
                        format!("AlertDialog$Builder@{:x}", slot + 1)
                    }
                    HleObject::Boxed(b) => b.java_string(),
                    HleObject::ArrayList(elems) => self.collection_to_string(elems),
                    HleObject::ArrayBackedList(arr) => {
                        let elems = self.array_elems(*arr);
                        self.collection_to_string(&elems)
                    }
                    HleObject::HashSet(elems) => self.collection_to_string(elems),
                    HleObject::LinkedList(elems) => self.collection_to_string(elems),
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => {
                        let parts: Vec<String> = pairs
                            .iter()
                            .map(|(k, v)| {
                                format!(
                                    "{}={}",
                                    self.value_of_string(*k),
                                    self.value_of_string(*v)
                                )
                            })
                            .collect();
                        format!("{{{}}}", parts.join(", "))
                    }
                    HleObject::MapKeys(map) => {
                        let keys = self.map_keys(*map).unwrap_or_default();
                        self.collection_to_string(&keys)
                    }
                    HleObject::MapValues(map) => {
                        let vals = self.map_values(*map).unwrap_or_default();
                        self.collection_to_string(&vals)
                    }
                    HleObject::MapEntries(map) => {
                        let pairs = self.map_pairs(*map).unwrap_or_default();
                        let parts: Vec<String> = pairs
                            .iter()
                            .map(|(k, v)| {
                                format!(
                                    "{}={}",
                                    self.value_of_string(*k),
                                    self.value_of_string(*v)
                                )
                            })
                            .collect();
                        format!("[{}]", parts.join(", "))
                    }
                    HleObject::MapEntry { map, key } => {
                        let val = self.map_get(*map, *key).unwrap_or(Value::Obj(0));
                        format!(
                            "{}={}",
                            self.value_of_string(*key),
                            self.value_of_string(val)
                        )
                    }
                    HleObject::CollectionIter { .. } => {
                        format!("Iterator@{:x}", slot + 1)
                    }
                    HleObject::MethodHandle { .. } => {
                        format!("MethodHandle@{:x}", slot + 1)
                    }
                    HleObject::MethodType(p) => {
                        let mut s = String::from("(");
                        for param in &p.parameters {
                            s.push_str(&dotted_name(param));
                        }
                        s.push_str(")");
                        s.push_str(&dotted_name(&p.return_type));
                        s
                    }
                    HleObject::Formatter(buf) => buf.clone(),
                    HleObject::ActionBar { title, .. } => {
                        format!(
                            "ActionBar[{}]@{:x}",
                            title.as_deref().unwrap_or(""),
                            slot + 1
                        )
                    }
                    HleObject::ExecutorService => {
                        format!("ThreadPoolExecutor@{:x}", slot + 1)
                    }
                    HleObject::ExecutorFuture { .. } => {
                        format!("FutureTask@{:x}", slot + 1)
                    }
                    HleObject::ViewTreeObserver => {
                        format!("ViewTreeObserver@{:x}", slot + 1)
                    }
                    // Pattern.toString() is the pattern source.
                    HleObject::RegexPattern { source, .. } => source.clone(),
                    HleObject::RegexMatcher { text, .. } => {
                        format!("Matcher[{text}]@{:x}", slot + 1)
                    }
                    HleObject::Uri(s) => s.clone(),
                    HleObject::EditableText { view } => {
                        self.view_text(*view).unwrap_or_default()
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

        // Widget data/dialog surface (milestone 12): ArrayAdapter
        // and AlertDialog(+Builder). Must run before the generic
        // <init> stub below — their constructors convert the fresh
        // instance into a real backing object.
        if let Some(v) = self.try_invoke_adapter(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_dialog(method, args) {
            return Some(v);
        }

        // Core Java library (milestone 11): java.util collections,
        // boxed primitives, java.lang.Math, java.util.Formatter.
        // Must run before the generic <init> stub below — collection
        // and wrapper constructors convert the fresh instance into a
        // real backing object.
        if let Some(v) = self.try_invoke_collections(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_boxed(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_math(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_formatter(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_concurrent(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_regex(method, args) {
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
            "Landroid/net/Uri;" => return self.try_invoke_uri(method, args),
            "Landroid/content/ComponentName;" => {
                return self.try_invoke_component_name(method, args)
            }
            "Landroid/content/res/Resources;" => {
                return self.try_invoke_resources(method, args)
            }
            "Landroid/widget/Toast;" => return self.try_invoke_toast(method, args),
            "Landroid/app/ActionBar;" => {
                return self.try_invoke_action_bar(method, args)
            }
            "Landroid/view/ViewTreeObserver;" => {
                // Listener registration is inert (no layout pass);
                // every method is a no-op, `isAlive` is true.
                let recv = *args.first()?;
                let slot = self.obj_slot(recv)?;
                if !matches!(self.objects[slot], HleObject::ViewTreeObserver) {
                    return None;
                }
                return Some(Value::Int(if method.name == "isAlive" {
                    1
                } else {
                    0
                }));
            }
            "Landroid/content/SharedPreferences;" => {
                return self.try_invoke_prefs(method, args)
            }
            "Landroid/content/SharedPreferences$Editor;" => {
                return self.try_invoke_prefs_editor(method, args)
            }
            "Ljava/lang/Class;" => return self.try_invoke_class(method, args),
            // Milestone 15: `PreferenceManager.getDefaultSharedPreferences`
            // is how most pre-AndroidX apps get their prefs. The
            // default store's name is `<package>_preferences`, the
            // same store `getSharedPreferences` with that name sees.
            "Landroid/preference/PreferenceManager;"
                if method.name == "getDefaultSharedPreferences" =>
            {
                let prefs_name = format!("{}_preferences", self.package_name);
                self.prefs.entry(prefs_name.clone()).or_default();
                self.objects.push(HleObject::SharedPreferences {
                    name: prefs_name,
                });
                return Some(Value::Obj(self.objects.len() as u32));
            }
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

    /// `android.app.ActionBar` (fork milestone 15): the title and
    /// subtitle are stored as text; `setCustomView(int)` inflates
    /// the layout resource into a real view tree (what apps like a
    /// text editor use for a word-count view in the bar), and
    /// `getCustomView` returns it. Display-flag setters are no-ops —
    /// there is no bar renderer; the bar's *text* is its observable
    /// surface here.
    fn try_invoke_action_bar(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::ActionBar { .. }) {
            return None;
        }
        match method.name.as_str() {
            "setTitle" | "setSubtitle" => {
                let text = self.toast_text_arg(*args.get(1)?);
                if let HleObject::ActionBar {
                    title, subtitle, ..
                } = &mut self.objects[slot]
                {
                    if method.name == "setTitle" {
                        *title = Some(text);
                    } else {
                        *subtitle = Some(text);
                    }
                }
                Some(Value::Int(0))
            }
            "getTitle" | "getSubtitle" => {
                let text = match &self.objects[slot] {
                    HleObject::ActionBar {
                        title, subtitle, ..
                    } => {
                        if method.name == "getTitle" {
                            title.clone()
                        } else {
                            subtitle.clone()
                        }
                    }
                    _ => unreachable!(),
                };
                match text {
                    Some(t) => Some(self.alloc_string(t)),
                    None => Some(Value::Obj(0)),
                }
            }
            "setCustomView" => {
                let arg = *args.get(1)?;
                let view = match arg {
                    Value::Int(layout_id) if layout_id > 0 => {
                        self.inflate_layout(layout_id as u32)
                    }
                    Value::Obj(_) => Some(arg),
                    _ => None,
                };
                if let HleObject::ActionBar { custom_view, .. } =
                    &mut self.objects[slot]
                {
                    *custom_view = view;
                }
                Some(Value::Int(0))
            }
            "getCustomView" => {
                let view = match &self.objects[slot] {
                    HleObject::ActionBar { custom_view, .. } => *custom_view,
                    _ => unreachable!(),
                };
                Some(view.unwrap_or(Value::Obj(0)))
            }
            "isShowing" => Some(Value::Int(1)),
            "getHeight" => Some(Value::Int(0)),
            "getNavigationMode" => Some(Value::Int(0)),
            "getSelectedNavigationIndex" => Some(Value::Int(0)),
            "getNavigationItemCount" => Some(Value::Int(0)),
            "show" | "hide" | "setDisplayShowCustomEnabled"
            | "setDisplayHomeAsUpEnabled" | "setDisplayShowTitleEnabled"
            | "setDisplayShowHomeEnabled" | "setDisplayUseLogoEnabled"
            | "setDisplayOptions" | "setHomeButtonEnabled" | "setIcon"
            | "setLogo" | "setBackgroundDrawable" | "setNavigationMode"
            | "setListNavigationCallbacks" | "setSelectedNavigationItem"
            | "setHomeAsUpIndicator" | "setElevation" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `java.util.concurrent` executors (fork milestone 15): the
    /// `Executors` factory statics hand out a real executor object;
    /// `execute`/`submit` queue the runnable on the host and the
    /// runtime drains the queue between host entry points (there is
    /// no worker thread in an HLE). `submit` returns a Future whose
    /// `get()` yields the result argument and whose `isDone` tracks
    /// the queue. Scheduling (`schedule`, delays) is not modelled.
    fn try_invoke_concurrent(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        if method.class == "Ljava/util/concurrent/Executors;" {
            return match name {
                "newSingleThreadExecutor" | "newCachedThreadPool"
                | "newFixedThreadPool" | "newSingleThreadScheduledExecutor"
                | "newScheduledThreadPool" | "newWorkStealingPool" => {
                    self.objects.push(HleObject::ExecutorService);
                    Some(Value::Obj(self.objects.len() as u32))
                }
                _ => None,
            };
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        match &self.objects[slot] {
            HleObject::ExecutorService => match name {
                "execute" => {
                    let r = *args.get(1)?;
                    if r != Value::Obj(0) {
                        self.pending_runnables.push(r);
                    }
                    Some(Value::Int(0))
                }
                "submit" => {
                    let task = *args.get(1)?;
                    let result = if method.proto.parameters.len() >= 2 {
                        *args.get(2)?
                    } else {
                        Value::Obj(0)
                    };
                    if task != Value::Obj(0) {
                        self.pending_runnables.push(task);
                    }
                    self.objects.push(HleObject::ExecutorFuture {
                        runnable: task,
                        result,
                    });
                    Some(Value::Obj(self.objects.len() as u32))
                }
                "shutdown" => Some(Value::Int(0)),
                "shutdownNow" => {
                    self.pending_runnables.clear();
                    Some(self.alloc_array_elems_typed(
                        Vec::new(),
                        Some("Ljava/lang/Runnable;".to_string()),
                    ))
                }
                "isShutdown" | "isTerminated" => Some(Value::Int(0)),
                "awaitTermination" => Some(Value::Int(1)),
                _ => None,
            },
            HleObject::ExecutorFuture { runnable, result } => {
                let (runnable, result) = (*runnable, *result);
                match name {
                    "get" => Some(result),
                    "isDone" => Some(Value::Int(
                        if self.pending_runnables.contains(&runnable) {
                            0
                        } else {
                            1
                        },
                    )),
                    "isCancelled" => Some(Value::Int(0)),
                    "cancel" => {
                        let before = self.pending_runnables.len();
                        self.pending_runnables.retain(|r| *r != runnable);
                        Some(Value::Int(
                            if self.pending_runnables.len() != before {
                                1
                            } else {
                                0
                            },
                        ))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The compiled form behind a `Pattern` object.
    fn regex_compiled(
        &self,
        pattern: Value,
    ) -> Option<std::rc::Rc<crate::android::regex::Regex>> {
        match &self.objects[self.obj_slot(pattern)?] {
            HleObject::RegexPattern { compiled, .. } => Some(compiled.clone()),
            _ => None,
        }
    }

    /// `java.util.regex` (fork milestone 15): `Pattern.compile`
    /// (always succeeds — a pattern outside the engine's subset
    /// compiles to a never-matching form and is logged), `matcher`,
    /// `split`, and the `Matcher` state machine (`find`/`matches`/
    /// `lookingAt`/`group`/`start`/`end`/`reset`/`replaceAll`/
    /// `replaceFirst`) over the backtracking engine in
    /// `android::regex`. Third-party apps lean on this from
    /// `<clinit>` on (Editor's static word/highlight patterns were
    /// the milestone-15 wall: every one of them was null).
    fn try_invoke_regex(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        match method.class.as_str() {
            "Ljava/util/regex/Pattern;" => match name {
                "compile" => {
                    let src = self.string_content(*args.first()?)?;
                    let flags = if method.proto.parameters.len() > 1 {
                        args.get(1).map(|v| v.as_int()).unwrap_or(0)
                    } else {
                        0
                    };
                    let compiled = crate::android::regex::Regex::compile(&src, flags);
                    if !compiled.supported() {
                        self.log_line(format!(
                            "regex: pattern outside the engine subset, \
                             degrades to never-matching: {src}"
                        ));
                    }
                    self.objects.push(HleObject::RegexPattern {
                        source: src,
                        flags,
                        compiled: std::rc::Rc::new(compiled),
                    });
                    Some(Value::Obj(self.objects.len() as u32))
                }
                "matches" => {
                    // Static: matches(String regex, CharSequence input).
                    let src = self.string_content(*args.first()?)?;
                    let input = args
                        .get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    let re = crate::android::regex::Regex::compile(&src, 0);
                    let units: Vec<u16> = input.encode_utf16().collect();
                    Some(Value::Int(if re.matches_all(&units).is_some() {
                        1
                    } else {
                        0
                    }))
                }
                "quote" => {
                    let src = self.string_content(*args.first()?)?;
                    let quoted = if src.contains("\\E") {
                        src.clone()
                    } else {
                        format!("\\Q{src}\\E")
                    };
                    Some(self.alloc_string(quoted))
                }
                "matcher" => {
                    let recv = *args.first()?;
                    self.regex_compiled(recv)?;
                    let input = args
                        .get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    self.objects.push(HleObject::RegexMatcher {
                        pattern: recv,
                        text: input,
                        search_pos: 0,
                        current: None,
                    });
                    Some(Value::Obj(self.objects.len() as u32))
                }
                "pattern" => {
                    let recv = *args.first()?;
                    match &self.objects[self.obj_slot(recv)?] {
                        HleObject::RegexPattern { source, .. } => {
                            let s = source.clone();
                            Some(self.alloc_string(s))
                        }
                        _ => None,
                    }
                }
                "flags" => {
                    let recv = *args.first()?;
                    match &self.objects[self.obj_slot(recv)?] {
                        HleObject::RegexPattern { flags, .. } => {
                            Some(Value::Int(*flags))
                        }
                        _ => None,
                    }
                }
                "split" => {
                    let recv = *args.first()?;
                    let compiled = self.regex_compiled(recv)?;
                    let input = args
                        .get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    let limit = if method.proto.parameters.len() > 1 {
                        args.get(2).map(|v| v.as_int()).unwrap_or(0)
                    } else {
                        0
                    };
                    let units: Vec<u16> = input.encode_utf16().collect();
                    let pieces = regex_split(&units, &compiled, limit);
                    let mut vals = Vec::with_capacity(pieces.len());
                    for p in pieces {
                        vals.push(self.alloc_string(p));
                    }
                    Some(self.alloc_array_elems_typed(
                        vals,
                        Some("Ljava/lang/String;".to_string()),
                    ))
                }
                _ => None,
            },
            "Ljava/util/regex/Matcher;" => {
                let recv = *args.first()?;
                match name {
                    "find" => {
                        let from = if method.proto.parameters.is_empty() {
                            None
                        } else {
                            Some(args.get(1)?.as_int())
                        };
                        self.matcher_find(recv, from)
                    }
                    "matches" => self.matcher_anchor(recv, true),
                    "lookingAt" => self.matcher_anchor(recv, false),
                    "start" | "end" | "group" => {
                        let group = if method.proto.parameters.is_empty() {
                            0
                        } else {
                            args.get(1).map(|v| v.as_int()).unwrap_or(0)
                        };
                        self.matcher_group_part(recv, name, group)
                    }
                    "groupCount" => {
                        let (_, compiled) = self.matcher_parts(recv)?;
                        Some(Value::Int(compiled.group_count() as i32))
                    }
                    "pattern" => {
                        let (pattern, _) = self.matcher_parts(recv)?;
                        Some(pattern)
                    }
                    "reset" => {
                        let slot = self.obj_slot(recv)?;
                        let new_text = if method.proto.parameters.is_empty() {
                            None
                        } else {
                            Some(
                                args.get(1)
                                    .and_then(|v| self.string_content(*v))
                                    .unwrap_or_default(),
                            )
                        };
                        if let HleObject::RegexMatcher {
                            text,
                            search_pos,
                            current,
                            ..
                        } = &mut self.objects[slot]
                        {
                            if let Some(t) = new_text {
                                *text = t;
                            }
                            *search_pos = 0;
                            *current = None;
                        } else {
                            return None;
                        }
                        Some(recv)
                    }
                    "replaceAll" | "replaceFirst" => {
                        let replacement = self.string_content(*args.get(1)?)?;
                        self.matcher_replace(recv, &replacement, name == "replaceFirst")
                    }
                    "quoteReplacement" => {
                        let s = self.string_content(*args.first()?)?;
                        let mut out = String::with_capacity(s.len());
                        for ch in s.chars() {
                            if ch == '$' || ch == '\\' {
                                out.push('\\');
                            }
                            out.push(ch);
                        }
                        Some(self.alloc_string(out))
                    }
                    "toString" => {
                        let (_, text, _, _) = self.matcher_state(recv)?;
                        Some(self.alloc_string(text))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// (pattern value, compiled form) behind a Matcher object.
    fn matcher_parts(
        &self,
        recv: Value,
    ) -> Option<(Value, std::rc::Rc<crate::android::regex::Regex>)> {
        let pattern = match &self.objects[self.obj_slot(recv)?] {
            HleObject::RegexMatcher { pattern, .. } => *pattern,
            _ => return None,
        };
        let compiled = self.regex_compiled(pattern)?;
        Some((pattern, compiled))
    }

    /// (pattern, text, search_pos, current) snapshot of a Matcher.
    fn matcher_state(
        &self,
        recv: Value,
    ) -> Option<(Value, String, usize, Option<crate::android::regex::Match>)> {
        match &self.objects[self.obj_slot(recv)?] {
            HleObject::RegexMatcher {
                pattern,
                text,
                search_pos,
                current,
            } => Some((*pattern, text.clone(), *search_pos, current.clone())),
            _ => None,
        }
    }

    /// `Matcher.find()` / `find(int)`: Java semantics — the next
    /// search starts at the previous match's end, or one past it
    /// when that match was empty; a failed search clears the
    /// current match. `find(int)` raises
    /// `IndexOutOfBoundsException` for an out-of-range start.
    fn matcher_find(&mut self, recv: Value, from: Option<i32>) -> Option<Value> {
        let slot = self.obj_slot(recv)?;
        let (_, compiled) = self.matcher_parts(recv)?;
        let (_, text, search_pos, _) = self.matcher_state(recv)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let start = match from {
            Some(n) => {
                if n < 0 || n as usize > units.len() {
                    self.raise_exception(
                        "Ljava/lang/IndexOutOfBoundsException;",
                        format!("Illegal start index: {n}"),
                    );
                    return Some(Value::Int(0));
                }
                n as usize
            }
            None => search_pos,
        };
        let found = if start <= units.len() {
            compiled.find_from(&units, start)
        } else {
            None
        };
        if let HleObject::RegexMatcher {
            search_pos: sp,
            current,
            ..
        } = &mut self.objects[slot]
        {
            if let Some(m) = &found {
                *sp = if m.end > m.start { m.end } else { m.end + 1 };
            }
            *current = found.clone();
        }
        Some(Value::Int(if found.is_some() { 1 } else { 0 }))
    }

    /// `Matcher.matches()` (whole input) / `lookingAt()` (prefix).
    fn matcher_anchor(&mut self, recv: Value, whole: bool) -> Option<Value> {
        let slot = self.obj_slot(recv)?;
        let (_, compiled) = self.matcher_parts(recv)?;
        let (_, text, _, _) = self.matcher_state(recv)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let found = if whole {
            compiled.matches_all(&units)
        } else {
            compiled.looking_at(&units)
        };
        if let HleObject::RegexMatcher {
            search_pos,
            current,
            ..
        } = &mut self.objects[slot]
        {
            *current = found.clone();
            *search_pos = 0;
        }
        Some(Value::Int(if found.is_some() { 1 } else { 0 }))
    }

    /// `Matcher.start([int])` / `end([int])` / `group([int])`:
    /// read the current match, raising `IllegalStateException`
    /// when there is none and `IndexOutOfBoundsException` for a
    /// group the pattern does not have — both are exceptions real
    /// apps catch, so they must be real.
    fn matcher_group_part(
        &mut self,
        recv: Value,
        name: &str,
        group: i32,
    ) -> Option<Value> {
        let (_, text, _, current) = self.matcher_state(recv)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let fail = |this: &mut Self, class: &str, msg: String| {
            this.raise_exception(class, msg);
            Some(if name == "group" {
                Value::Obj(0)
            } else {
                Value::Int(0)
            })
        };
        let Some(m) = current else {
            return fail(
                self,
                "Ljava/lang/IllegalStateException;",
                "No match found".to_string(),
            );
        };
        if group < 0 || group as usize >= m.caps.len() {
            return fail(
                self,
                "Ljava/lang/IndexOutOfBoundsException;",
                format!("No group {group}"),
            );
        }
        match name {
            "start" => Some(Value::Int(match m.caps[group as usize] {
                Some((s, _)) => s as i32,
                None => -1,
            })),
            "end" => Some(Value::Int(match m.caps[group as usize] {
                Some((_, e)) => e as i32,
                None => -1,
            })),
            _ => match m.caps[group as usize] {
                Some((s, e)) => {
                    let slice = String::from_utf16_lossy(&units[s..e]);
                    Some(self.alloc_string(slice))
                }
                None => Some(Value::Obj(0)),
            },
        }
    }

    /// `Matcher.replaceAll` / `replaceFirst`: substitute every
    /// (or the first) match, expanding `$n` group references and
    /// `\` escapes in the replacement, then reset the matcher like
    /// Java does.
    fn matcher_replace(
        &mut self,
        recv: Value,
        replacement: &str,
        first_only: bool,
    ) -> Option<Value> {
        let slot = self.obj_slot(recv)?;
        let (_, compiled) = self.matcher_parts(recv)?;
        let (_, text, _, _) = self.matcher_state(recv)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        let out = regex_replace(&units, &compiled, replacement, first_only);
        if let HleObject::RegexMatcher {
            search_pos,
            current,
            ..
        } = &mut self.objects[slot]
        {
            *search_pos = 0;
            *current = None;
        }
        Some(self.alloc_string(out))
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

    /// Slot of `v` as an ArrayAdapter object, converting a
    /// not-yet-constructed `android.widget.ArrayAdapter` instance on
    /// first use. The instance's own class may be an app subclass of
    /// ArrayAdapter — conversion still applies (the `<init>` that
    /// reaches here is ArrayAdapter's), but the object's reported
    /// class becomes ArrayAdapter itself, so DEX overrides declared
    /// on the subclass (e.g. a custom `getView`) are not consulted;
    /// row rendering is text-based and never calls `getView`.
    fn as_adapter(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::ArrayAdapter { .. } => Some(slot),
            HleObject::Instance { .. } => {
                self.objects[slot] = HleObject::ArrayAdapter {
                    context: Value::Obj(0),
                    source: None,
                    items: Vec::new(),
                };
                Some(slot)
            }
            _ => None,
        }
    }

    /// `android.widget.ArrayAdapter` (fork milestone 12): the data
    /// surface of the `ListAdapter` ordinary list apps use.
    /// Constructors convert the fresh instance and seed the item
    /// store — from the live `List` (write-through), from the array,
    /// or empty. The resource arguments (the row layout and text-view
    /// IDs, usually `android.R.layout.simple_list_item_1`) are
    /// accepted and ignored: rows render as text. Dispatch is by
    /// receiver kind, so calls referenced through `ListAdapter` /
    /// `BaseAdapter` / a subclass land here too.
    fn try_invoke_adapter(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        if name == "<init>" {
            if method.class != "Landroid/widget/ArrayAdapter;" {
                return None;
            }
            let recv = *args.first()?;
            let slot = self.as_adapter(recv)?;
            let context = args.get(1).copied().unwrap_or(Value::Obj(0));
            // The data argument, when present, is the one argument
            // that is an array or a collection object; the resource
            // IDs around it are plain ints.
            let mut source = None;
            let mut items = Vec::new();
            for arg in args.iter().skip(2) {
                match self.obj_slot(*arg) {
                    Some(s) => match &self.objects[s] {
                        HleObject::Array { elems, .. } => items = elems.clone(),
                        HleObject::ArrayList(_) => source = Some(*arg),
                        _ => {}
                    },
                    None => {}
                }
            }
            if let Some(list) = source {
                if let Some(elems) = self.collection_elements_snapshot(list) {
                    items = elems;
                } else {
                    source = None;
                }
            }
            if let HleObject::ArrayAdapter {
                context: c,
                source: s,
                items: i,
            } = &mut self.objects[slot]
            {
                *c = context;
                *s = source;
                *i = items;
            }
            return Some(Value::Int(0));
        }

        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::ArrayAdapter { .. }) {
            return None;
        }
        match name {
            "getCount" => Some(Value::Int(self.adapter_count(recv)? as i32)),
            "getItem" => {
                let pos = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                match self.adapter_item(recv, pos) {
                    Some(item) => Some(item),
                    None => {
                        let n = self.adapter_count(recv).unwrap_or(0);
                        self.raise_exception(
                            "Ljava/lang/IndexOutOfBoundsException;",
                            format!("Index {pos} out of bounds for length {n}"),
                        );
                        Some(Value::Obj(0))
                    }
                }
            }
            "getItemId" => {
                let pos = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                Some(Value::Wide(pos as i64))
            }
            "getPosition" => {
                let target = *args.get(1)?;
                let items = self.adapter_items(recv)?;
                let pos = items
                    .iter()
                    .position(|it| self.values_equal(*it, target))
                    .map(|p| p as i32)
                    .unwrap_or(-1);
                Some(Value::Int(pos))
            }
            "add" => {
                let item = *args.get(1)?;
                let mut items = self.adapter_items(recv)?;
                items.push(item);
                self.adapter_replace_items(recv, items);
                Some(Value::Int(0))
            }
            "addAll" => {
                let extra = *args.get(1)?;
                let mut items = self.adapter_items(recv)?;
                match self.obj_slot(extra) {
                    Some(s) => match &self.objects[s] {
                        HleObject::Array { elems, .. } => items.extend(elems.iter().copied()),
                        _ => {
                            let elems = self.collection_elements_snapshot(extra)?;
                            items.extend(elems);
                        }
                    },
                    None => return None,
                }
                self.adapter_replace_items(recv, items);
                Some(Value::Int(0))
            }
            "insert" => {
                let item = *args.get(1)?;
                let pos = args.get(2).map(|v| v.as_int()).unwrap_or(-1);
                let mut items = self.adapter_items(recv)?;
                if pos < 0 || pos as usize > items.len() {
                    let n = items.len();
                    self.raise_exception(
                        "Ljava/lang/IndexOutOfBoundsException;",
                        format!("Index {pos} out of bounds for length {n}"),
                    );
                } else {
                    items.insert(pos as usize, item);
                    self.adapter_replace_items(recv, items);
                }
                Some(Value::Int(0))
            }
            "remove" => {
                let target = *args.get(1)?;
                let mut items = self.adapter_items(recv)?;
                if let Some(pos) = items.iter().position(|it| self.values_equal(*it, target)) {
                    items.remove(pos);
                    self.adapter_replace_items(recv, items);
                }
                Some(Value::Int(0))
            }
            "clear" => {
                self.adapter_replace_items(recv, Vec::new());
                Some(Value::Int(0))
            }
            "isEmpty" => Some(Value::Int(if self.adapter_count(recv)? == 0 {
                1
            } else {
                0
            })),
            "getContext" => match &self.objects[slot] {
                HleObject::ArrayAdapter { context, .. } => Some(*context),
                _ => None,
            },
            // A data change invalidates the resolved DEX-toString
            // row texts of the adapter's items; the renderer then
            // re-reads them (the runtime re-resolves overrides on
            // its next refresh).
            "notifyDataSetChanged" | "notifyDataSetInvalidated" => {
                if let Some(items) = self.adapter_items(recv) {
                    for item in items {
                        if let Value::Obj(idx) = item {
                            self.row_texts.remove(&idx);
                        }
                    }
                }
                Some(Value::Int(0))
            }
            "setNotifyOnChange" => Some(Value::Int(0)),
            // Row views are materialised on demand as a TextView
            // carrying the row text — enough for the rare app code
            // that calls getView itself; the list renderer does not
            // go through here (it renders items as text directly).
            "getView" | "getDropDownView" => {
                let pos = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                let item = self.adapter_item(recv, pos)?;
                let text = self.adapter_row_text(item);
                let view = self.alloc_view("Landroid/widget/TextView;");
                self.set_view_text_value(view, &text);
                Some(view)
            }
            "getItemViewType" => Some(Value::Int(0)),
            "getViewTypeCount" => Some(Value::Int(1)),
            "hasStableIds" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// Resolve a dialog text argument: a `CharSequence` gives its
    /// string content; an `int` is a string-resource ID resolved
    /// through the resource table (the `setTitle(int)` overloads).
    fn dialog_text_arg(&mut self, v: Value) -> Option<String> {
        if let Value::Int(id) = v {
            if id > 0 {
                if let Some(res) = self.resources.clone() {
                    if let Some(s) = res.string(id as u32) {
                        return Some(s);
                    }
                }
            }
            return Some(String::new());
        }
        self.string_content(v)
    }

    /// Slot of `v` as a dialog-builder object, converting the fresh
    /// `AlertDialog$Builder` instance on first use.
    fn as_builder(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::DialogBuilder(_) => Some(slot),
            HleObject::Instance { class, .. }
                if class == "Landroid/app/AlertDialog$Builder;" =>
            {
                self.objects[slot] = HleObject::DialogBuilder(DialogData::default());
                Some(slot)
            }
            _ => None,
        }
    }

    /// Slot of `v` as an AlertDialog object, converting the fresh
    /// instance on first use (the `AlertDialog(Context)` constructor
    /// path; `Builder.create()` allocates the object directly).
    fn as_dialog(&mut self, v: Value) -> Option<usize> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::AlertDialog(_) => Some(slot),
            HleObject::Instance { class, .. } if class == "Landroid/app/AlertDialog;" => {
                self.objects[slot] = HleObject::AlertDialog(DialogData::default());
                Some(slot)
            }
            _ => None,
        }
    }

    /// Record `dialog` as the shown dialog and log it (fork
    /// milestone 12). While recorded, `content_view_text` appends
    /// the dialog's lines to the rendered content.
    pub fn show_dialog(&mut self, dialog: Value) {
        self.current_dialog = Some(dialog);
        let lines = self.dialog_lines(dialog);
        self.log_line(format!("dialog: show {}", lines.join(" | ")));
    }

    /// A snapshot of a dialog object's state, for the runtime and
    /// the web UI. `None` when `v` is not a dialog.
    pub fn dialog_data(&self, v: Value) -> Option<DialogData> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::AlertDialog(d) => Some(d.clone()),
            _ => None,
        }
    }

    /// What a host dialog click on `which` would deliver to (fork
    /// milestone 12): for a `setItems` dialog, a non-negative
    /// `which` inside the item range targets the items listener
    /// with `which` as the item index; otherwise the button with
    /// that `DialogInterface.BUTTON_*` code. The payload is the
    /// listener to dispatch to (`None` = a listener-less button,
    /// which still dismisses).
    pub fn dialog_click_target(&self, dialog: Value, which: i32) -> Option<Option<Value>> {
        let data = self.dialog_data(dialog)?;
        if let Some(items) = &data.items {
            if which >= 0 && (which as usize) < items.len() {
                return Some(data.items_listener);
            }
        }
        data.buttons
            .iter()
            .find(|b| b.which == which)
            .map(|b| b.listener)
    }

    /// Dismiss the shown dialog, if it is `dialog` (or any dialog
    /// when `dialog` is null). Logs the dismissal.
    pub fn dismiss_dialog(&mut self, dialog: Value) {
        if self.current_dialog == Some(dialog) || Self::is_null_ref(dialog) {
            if self.current_dialog.take().is_some() {
                self.log_line("dialog: dismiss".to_string());
            }
        }
    }

    /// `android.app.AlertDialog` + `AlertDialog$Builder` (fork
    /// milestone 12). The builder accumulates title/message/buttons/
    /// items; every setter returns the builder for chaining.
    /// `create()` copies the state into a dialog object; `show()`
    /// (on either class) records it on the host, where the runtime's
    /// `click_dialog` can deliver a button or item click and dismiss
    /// it. Post-create `setTitle`/`setMessage` on the dialog mutate
    /// the shown state. `getButton` is not modelled (it would hand
    /// back a live Button view; apps in scope use builder listeners).
    fn try_invoke_dialog(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let class = method.class.as_str();

        // Builder branch: referenced through the Builder class, or
        // the receiver already is a builder object (calls referenced
        // through a subclass land here too).
        let is_builder = class == "Landroid/app/AlertDialog$Builder;"
            || args
                .first()
                .and_then(|v| self.obj_slot(*v))
                .is_some_and(|s| matches!(self.objects[s], HleObject::DialogBuilder(_)));
        if is_builder {
            let recv = *args.first()?;
            if name == "<init>" {
                let _ = self.as_builder(recv)?;
                return Some(Value::Int(0));
            }
            let slot = self.as_builder(recv)?;
            match name {
                "setTitle" => {
                    let text = self.dialog_text_arg(*args.get(1)?);
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.title = text;
                    }
                    Some(recv)
                }
                "setMessage" => {
                    let text = self.dialog_text_arg(*args.get(1)?);
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.message = text;
                    }
                    Some(recv)
                }
                "setPositiveButton" | "setNegativeButton" | "setNeutralButton" => {
                    let which = match name {
                        "setPositiveButton" => -1,
                        "setNegativeButton" => -2,
                        _ => -3,
                    };
                    let label = self.dialog_text_arg(*args.get(1)?)?;
                    let listener = match args.get(2).copied() {
                        Some(l) if !Self::is_null_ref(l) => Some(l),
                        _ => None,
                    };
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.buttons.retain(|b| b.which != which);
                        d.buttons.push(DialogButton {
                            which,
                            label,
                            listener,
                        });
                    }
                    Some(recv)
                }
                "setItems" => {
                    // Only the CharSequence[] form: a string-array
                    // resource ID would need an array reader the
                    // resource table does not have (documented).
                    let arr = *args.get(1)?;
                    let arr_slot = self.obj_slot(arr)?;
                    let items = match &self.objects[arr_slot] {
                        HleObject::Array { elems, .. } => elems
                            .iter()
                            .map(|e| {
                                self.string_content(*e)
                                    .unwrap_or_else(|| self.value_of_string(*e))
                            })
                            .collect::<Vec<String>>(),
                        _ => return None,
                    };
                    let listener = match args.get(2).copied() {
                        Some(l) if !Self::is_null_ref(l) => Some(l),
                        _ => None,
                    };
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.items = Some(items);
                        d.items_listener = listener;
                    }
                    Some(recv)
                }
                "setCancelable" => {
                    let flag = args.get(1).map(|v| v.as_int() != 0).unwrap_or(true);
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.cancelable = flag;
                    }
                    Some(recv)
                }
                // Accepted and ignored, returning the builder so
                // chains keep working: no cancel/dismiss event
                // routing exists to deliver them to.
                "setOnCancelListener" | "setOnDismissListener" | "setIcon"
                | "setView" | "setInverseBackgroundForced" => Some(recv),
                "create" => {
                    let data = match &self.objects[slot] {
                        HleObject::DialogBuilder(d) => d.clone(),
                        _ => return None,
                    };
                    self.objects.push(HleObject::AlertDialog(data));
                    Some(Value::Obj(self.objects.len() as u32))
                }
                "show" => {
                    let data = match &self.objects[slot] {
                        HleObject::DialogBuilder(d) => d.clone(),
                        _ => return None,
                    };
                    self.objects.push(HleObject::AlertDialog(data));
                    let dialog = Value::Obj(self.objects.len() as u32);
                    self.show_dialog(dialog);
                    Some(dialog)
                }
                _ => None,
            }
        } else {
            // AlertDialog / Dialog instance methods.
            let recv = *args.first()?;
            if name == "<init>" {
                if class != "Landroid/app/AlertDialog;" {
                    return None;
                }
                let _ = self.as_dialog(recv)?;
                return Some(Value::Int(0));
            }
            let slot = self.as_dialog(recv)?;
            match name {
                "show" => {
                    self.show_dialog(recv);
                    Some(Value::Int(0))
                }
                "dismiss" | "cancel" => {
                    self.dismiss_dialog(recv);
                    Some(Value::Int(0))
                }
                "isShowing" => Some(Value::Int(if self.current_dialog == Some(recv) {
                    1
                } else {
                    0
                })),
                "setTitle" => {
                    let text = self.dialog_text_arg(*args.get(1)?);
                    if let HleObject::AlertDialog(d) = &mut self.objects[slot] {
                        d.title = text;
                    }
                    Some(Value::Int(0))
                }
                "setMessage" => {
                    let text = self.dialog_text_arg(*args.get(1)?);
                    if let HleObject::AlertDialog(d) = &mut self.objects[slot] {
                        d.message = text;
                    }
                    Some(Value::Int(0))
                }
                "setCancelable" => {
                    let flag = args.get(1).map(|v| v.as_int() != 0).unwrap_or(true);
                    if let HleObject::AlertDialog(d) = &mut self.objects[slot] {
                        d.cancelable = flag;
                    }
                    Some(Value::Int(0))
                }
                "setCanceledOnTouchOutside" => Some(Value::Int(0)),
                _ => None,
            }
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
                    data: None,
                    mime_type: None,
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
            let mut data: Option<Value> = None;
            let mut mime_type: Option<String> = None;
            match params.first().map(|s| s.as_str()) {
                None => {}
                Some("Ljava/lang/String;") => {
                    action = args.get(1).and_then(|v| self.string_content(*v));
                    // Intent(String action, Uri uri) — the 3-arg form
                    // (action, uri, context, class) also starts here;
                    // only the data URI is picked up.
                    if params.len() >= 2
                        && params[1] == "Landroid/net/Uri;"
                    {
                        let uri = *args.get(2)?;
                        data = if uri == Value::Obj(0) { None } else { Some(uri) };
                    }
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
                            data: d,
                            mime_type: t,
                        } = &self.objects[s]
                        {
                            component = c.clone();
                            action = a.clone();
                            extras = e.clone();
                            data = *d;
                            mime_type = t.clone();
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
                    data,
                    mime_type,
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
            // Milestone 15: data URI and MIME type round-trip.
            "getData" => match &self.objects[slot] {
                HleObject::Intent { data, .. } => {
                    Some(data.unwrap_or(Value::Obj(0)))
                }
                _ => Some(Value::Obj(0)),
            },
            "setData" => {
                let uri = *args.get(1)?;
                if let HleObject::Intent { data, .. } = &mut self.objects[slot] {
                    *data = if uri == Value::Obj(0) { None } else { Some(uri) };
                }
                Some(recv)
            }
            "getType" => match &self.objects[slot] {
                HleObject::Intent {
                    mime_type: Some(t),
                    ..
                } => {
                    let t = t.clone();
                    Some(self.alloc_string(t))
                }
                _ => Some(Value::Obj(0)),
            },
            "setType" => {
                let t = args.get(1).and_then(|v| self.string_content(*v));
                if let HleObject::Intent { mime_type, .. } = &mut self.objects[slot] {
                    *mime_type = t;
                }
                Some(recv)
            }
            "setDataAndType" => {
                let uri = *args.get(1)?;
                let t = args.get(2).and_then(|v| self.string_content(*v));
                if let HleObject::Intent {
                    data, mime_type, ..
                } = &mut self.objects[slot]
                {
                    *data = if uri == Value::Obj(0) { None } else { Some(uri) };
                    *mime_type = t;
                }
                Some(recv)
            }
            _ => None,
        }
    }

    /// `android.net.Uri` (fork milestone 15): `parse` plus the
    /// scheme/host/path accessors, computed from the string form.
    /// Opaque URIs (`mailto:…`) have no path, like the real class.
    fn try_invoke_uri(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        if name == "parse" {
            let s = self.string_content(*args.first()?)?;
            self.objects.push(HleObject::Uri(s));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let text = match &self.objects[slot] {
            HleObject::Uri(s) => s.clone(),
            _ => return None,
        };
        match name {
            "toString" => Some(self.alloc_string(text)),
            "getScheme" => match text.split(':').next() {
                Some(s) if s.len() < text.len() => {
                    Some(self.alloc_string(s.to_string()))
                }
                _ => Some(Value::Obj(0)),
            },
            "getPath" | "getEncodedPath" => match uri_path(&text) {
                Some(p) => Some(self.alloc_string(p)),
                None => Some(Value::Obj(0)),
            },
            "getHost" => match uri_host(&text) {
                Some(h) => Some(self.alloc_string(h)),
                None => Some(Value::Obj(0)),
            },
            "getLastPathSegment" => match uri_path(&text) {
                Some(p) => {
                    let seg = p.rsplit('/').next().unwrap_or("").to_string();
                    if seg.is_empty() {
                        Some(Value::Obj(0))
                    } else {
                        Some(self.alloc_string(seg))
                    }
                }
                None => Some(Value::Obj(0)),
            },
            "getSchemeSpecificPart" => {
                let ssp = text
                    .split_once(':')
                    .map(|(_, rest)| rest.to_string())
                    .unwrap_or_default();
                Some(self.alloc_string(ssp))
            }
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
            // Milestone 15: `getConfiguration` returns the host's
            // shared Configuration object; its fields are answered
            // by `framework_field_value`.
            "getConfiguration" => {
                if let Some(cfg) = self.configuration {
                    return Some(cfg);
                }
                let cfg = self.alloc_instance(
                    "Landroid/content/res/Configuration;".to_string(),
                );
                self.configuration = Some(cfg);
                Some(cfg)
            }
            // Milestone 15 (third-party APKs): `getStringArray` /
            // `getTextArray` resolve a `<string-array>` entry through
            // the resource table into a real `String[]`. An unknown
            // ID yields an empty array (real Android throws
            // NotFoundException; see getString above).
            "getStringArray" | "getTextArray"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let items = self
                    .resources
                    .as_ref()
                    .map(|r| r.string_array(id))
                    .unwrap_or_default();
                let mut elems = Vec::with_capacity(items.len());
                for s in items {
                    elems.push(self.alloc_string(s));
                }
                Some(
                    self.alloc_array_elems_typed(
                        elems,
                        Some("Ljava/lang/String;".to_string()),
                    ),
                )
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
            // Milestone 15: getStringSet returns a real HashSet of
            // the stored strings; when the key is absent the
            // caller's default set is returned, as Android does.
            "getStringSet" => {
                let key = self.string_content(*args.get(1)?)?;
                match self.prefs_get(&prefs_name, &key) {
                    Some(StoredValue::StrSet(items)) => {
                        let mut elems = Vec::with_capacity(items.len());
                        for s in items {
                            elems.push(self.alloc_string(s));
                        }
                        self.objects.push(HleObject::HashSet(elems));
                        Some(Value::Obj(self.objects.len() as u32))
                    }
                    _ => Some(*args.get(2)?),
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
            "putStringSet" => {
                let key = self.string_content(*args.get(1)?)?;
                // A null set removes the key (Android semantics);
                // otherwise snapshot the set's strings, deduped.
                let set_arg = *args.get(2)?;
                let val = if set_arg == Value::Obj(0) {
                    None
                } else {
                    let elems = self.collection_elements(set_arg)?;
                    let mut items: Vec<String> = Vec::new();
                    for e in elems {
                        if let Some(s) = self.string_content(e) {
                            if !items.contains(&s) {
                                items.push(s);
                            }
                        }
                    }
                    Some(StoredValue::StrSet(items))
                };
                if let HleObject::PrefsEditor { staged, .. } = &mut self.objects[slot] {
                    staged.insert(key, val);
                }
                Some(recv)
            }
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
            // Milestone 15: each activity owns an ActionBar object
            // (created on first ask, like the framework's); third-
            // party apps call setSubtitle/setCustomView on it during
            // onCreate and would NPE on a null bar.
            "getActionBar" => {
                let key = match recv {
                    Value::Obj(i) => i,
                    _ => 0,
                };
                if let Some(bar) = self.action_bars.get(&key) {
                    return Some(*bar);
                }
                self.objects.push(HleObject::ActionBar {
                    title: None,
                    subtitle: None,
                    custom_view: None,
                });
                let bar = Value::Obj(self.objects.len() as u32);
                self.action_bars.insert(key, bar);
                Some(bar)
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
                // Overloads: (CharSequence), (int resId),
                // (CharSequence, BufferType), (char[], int, int).
                let text = if method.proto.parameters.first().map(|s| s.as_str())
                    == Some("I")
                {
                    let id = args.get(1)?.as_int();
                    self.resources
                        .as_ref()
                        .and_then(|r| r.string(id as u32))
                        .unwrap_or_default()
                } else {
                    args.get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default()
                };
                self.set_view_text_value(recv, &text);
                Some(Value::Int(0))
            }
            "getText" => {
                // An EditText's text is a live Editable (milestone
                // 15); a plain TextView's is a snapshot CharSequence.
                let is_edit = match &self.objects[slot] {
                    HleObject::View { class, .. } => class.contains("EditText"),
                    _ => false,
                };
                if is_edit {
                    Some(self.editable_for(recv))
                } else {
                    let text = self.view_text(recv).unwrap_or_default();
                    Some(self.alloc_string(text))
                }
            }
            "length" => {
                // TextView.length(): the UTF-16 length of the
                // current text (milestone 15 — Editor's word-count
                // display reads it next to the regex word count).
                let text = self.view_text(recv).unwrap_or_default();
                Some(Value::Int(text.encode_utf16().count() as i32))
            }
            "addTextChangedListener" => {
                let watcher = *args.get(1)?;
                if watcher != Value::Obj(0) {
                    let key = match recv {
                        Value::Obj(i) => i,
                        _ => 0,
                    };
                    self.text_watchers.entry(key).or_default().push(watcher);
                }
                Some(Value::Int(0))
            }
            "removeTextChangedListener" => {
                let watcher = *args.get(1)?;
                let key = match recv {
                    Value::Obj(i) => i,
                    _ => 0,
                };
                if let Some(list) = self.text_watchers.get_mut(&key) {
                    list.retain(|w| *w != watcher);
                }
                Some(Value::Int(0))
            }
            // View.post / postDelayed queue on the host's runnable
            // queue (milestone 15): the delay is not modelled — the
            // runtime drains posted runnables at the next host entry
            // point. removeCallbacks dequeues, as on Android.
            "post" | "postDelayed" => {
                let r = *args.get(1)?;
                if r != Value::Obj(0) {
                    self.pending_runnables.push(r);
                }
                Some(Value::Int(1))
            }
            "removeCallbacks" => {
                let r = *args.get(1)?;
                self.pending_runnables.retain(|q| *q != r);
                Some(Value::Int(1))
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
            // AbsListView.setAdapter (fork milestone 12): bind the
            // adapter object to this ListView; its rows render from
            // the adapter's items from now on.
            "setAdapter" => {
                let adapter = args.get(1).copied().unwrap_or(Value::Obj(0));
                if let HleObject::View { adapter: a, .. } = &mut self.objects[slot] {
                    *a = if Self::is_null_ref(adapter) {
                        None
                    } else {
                        Some(adapter)
                    };
                }
                Some(Value::Int(0))
            }
            "getAdapter" => Some(self.view_adapter(recv).unwrap_or(Value::Obj(0))),
            // AdapterView.setOnItemClickListener (fork milestone
            // 12): stored on the view; the runtime's `click_item`
            // delivers row taps to it.
            "setOnItemClickListener" => {
                let listener = args.get(1).copied().unwrap_or(Value::Obj(0));
                if let HleObject::View { on_item_click, .. } = &mut self.objects[slot] {
                    *on_item_click = if Self::is_null_ref(listener) {
                        None
                    } else {
                        Some(listener)
                    };
                }
                Some(Value::Int(0))
            }
            "getOnItemClickListener" => {
                Some(self.view_on_item_click(recv).unwrap_or(Value::Obj(0)))
            }
            "setId" => {
                let id = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                if let HleObject::View { id: vid, .. } = &mut self.objects[slot] {
                    *vid = id;
                }
                Some(Value::Int(0))
            }
            "getId" => Some(Value::Int(self.view_id(recv).unwrap_or(-1))),
            // Milestone 15: every view hands out the host's shared
            // ViewTreeObserver (real Android has one per view root;
            // listener registration is inert here because there is
            // no layout pass to fire it).
            "getViewTreeObserver" => {
                if let Some(obs) = self.view_tree_observer {
                    return Some(obs);
                }
                self.objects.push(HleObject::ViewTreeObserver);
                let obs = Value::Obj(self.objects.len() as u32);
                self.view_tree_observer = Some(obs);
                Some(obs)
            }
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
                adapter: None,
                on_item_click: None,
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
            Some("F") => java_float_string(f32::from_bits(first.as_int() as u32)),
            Some("D") => {
                java_double_string(f64::from_bits(wide_pair(args, start) as u64))
            }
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
                Some("F") => {
                    java_float_string(f32::from_bits(args.first()?.as_int() as u32))
                }
                Some("D") => {
                    java_double_string(f64::from_bits(wide_pair(args, 0) as u64))
                }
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

        // String.format (milestone 11): (String, Object...) and
        // (Locale, String, Object...) forms.
        if name == "format" {
            let (fmt, arr) = if params.first().map(|s| s.as_str())
                == Some("Ljava/util/Locale;")
            {
                (
                    self.string_content(*args.get(1)?)?,
                    *args.get(2)?,
                )
            } else {
                (
                    self.string_content(*args.first()?)?,
                    *args.get(1)?,
                )
            };
            let fargs = self.array_elems(arr);
            let text = self.java_format(&fmt, &fargs);
            return Some(self.alloc_string(text));
        }

        // String.join (milestone 11): varargs-array and Iterable
        // forms. Null elements render as "null" (Java throws NPE;
        // the lenient rendering is documented).
        if name == "join" {
            let delim = self.string_content(*args.first()?)?.clone();
            let second = *args.get(1)?;
            let parts: Vec<String> = if params
                .get(1)
                .map(|s| s.starts_with('['))
                .unwrap_or(false)
            {
                self.array_elems(second)
                    .iter()
                    .map(|v| self.value_of_string(*v))
                    .collect()
            } else {
                match self.collection_elements(second) {
                    Some(elems) => elems
                        .iter()
                        .map(|v| self.value_of_string(*v))
                        .collect(),
                    None => return None,
                }
            };
            return Some(self.alloc_string(parts.join(&delim)));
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
            // ---- milestone 11: the broader String surface ----
            "trim" => {
                // Java trim removes chars <= U+0020 at both ends.
                let t = s.trim_matches(|c: char| c <= ' ');
                Some(self.alloc_string(t.to_string()))
            }
            "strip" => Some(self.alloc_string(s.trim().to_string())),
            "stripLeading" => Some(self.alloc_string(s.trim_start().to_string())),
            "stripTrailing" => Some(self.alloc_string(s.trim_end().to_string())),
            "isBlank" => Some(Value::Int(if s.chars().all(|c| c.is_whitespace()) {
                1
            } else {
                0
            })),
            "contains" => {
                let needle = self.string_content(*args.get(1)?)?;
                Some(Value::Int(if s.contains(&needle) { 1 } else { 0 }))
            }
            "startsWith" => {
                let needle = self.string_content(*args.get(1)?)?;
                let hit = if params.len() > 1 {
                    let off = args.get(2)?.as_int();
                    let len = utf16_len(&s);
                    if off < 0 || off > len {
                        false
                    } else {
                        utf16_substring(&s, off, len).starts_with(&needle)
                    }
                } else {
                    s.starts_with(&needle)
                };
                Some(Value::Int(if hit { 1 } else { 0 }))
            }
            "endsWith" => {
                let needle = self.string_content(*args.get(1)?)?;
                Some(Value::Int(if s.ends_with(&needle) { 1 } else { 0 }))
            }
            "indexOf" | "lastIndexOf" => {
                let units: Vec<u16> = s.encode_utf16().collect();
                let (needle, from): (Vec<u16>, i32) =
                    match params.first().map(|p| p.as_str()) {
                        Some("I") => {
                            let cp = args.get(1)?.as_int();
                            let n: Vec<u16> = if (0..=0xFFFF).contains(&cp) {
                                vec![cp as u16]
                            } else {
                                let c =
                                    char::from_u32(cp as u32).unwrap_or('\u{fffd}');
                                let mut v = vec![0u16; 2];
                                c.encode_utf16(&mut v);
                                v
                            };
                            let f = if params.len() > 1 {
                                args.get(2)?.as_int()
                            } else if name == "indexOf" {
                                0
                            } else {
                                units.len() as i32
                            };
                            (n, f)
                        }
                        _ => {
                            let needle_s = self.string_content(*args.get(1)?)?;
                            let f = if params.len() > 1 {
                                args.get(2)?.as_int()
                            } else if name == "indexOf" {
                                0
                            } else {
                                units.len() as i32
                            };
                            (needle_s.encode_utf16().collect(), f)
                        }
                    };
                let found = if needle.is_empty() {
                    // Java: indexOf("") is the clamped fromIndex;
                    // lastIndexOf("") is min(fromIndex, length).
                    if name == "indexOf" {
                        from.clamp(0, units.len() as i32)
                    } else {
                        from.min(units.len() as i32)
                    }
                } else if name == "indexOf" {
                    let start = from.max(0) as usize;
                    find_units(&units, &needle, start)
                        .map(|i| i as i32)
                        .unwrap_or(-1)
                } else {
                    let start = (from.max(0) as usize)
                        .min(units.len().saturating_sub(needle.len()));
                    rfind_units(&units, &needle, start)
                        .map(|i| i as i32)
                        .unwrap_or(-1)
                };
                Some(Value::Int(found))
            }
            "compareTo" => {
                let other = self.string_content(*args.get(1)?)?;
                let a: Vec<u16> = s.encode_utf16().collect();
                let b: Vec<u16> = other.encode_utf16().collect();
                let cmp = compare_units(&a, &b);
                Some(Value::Int(cmp))
            }
            "compareToIgnoreCase" => {
                let other = self.string_content(*args.get(1)?)?;
                let a: Vec<u16> = s.to_lowercase().encode_utf16().collect();
                let b: Vec<u16> = other.to_lowercase().encode_utf16().collect();
                Some(Value::Int(compare_units(&a, &b)))
            }
            "toLowerCase" => Some(self.alloc_string(s.to_lowercase())),
            "toUpperCase" => Some(self.alloc_string(s.to_uppercase())),
            "replace" => {
                match params.first().map(|p| p.as_str()) {
                    Some("C") => {
                        let from = char_text(args.get(1)?.as_int());
                        let to = char_text(args.get(2)?.as_int());
                        let from_c = from.chars().next().unwrap_or('\0');
                        let to_c = to.chars().next().unwrap_or('\0');
                        Some(self.alloc_string(
                            s.replace(from_c, &to_c.to_string()),
                        ))
                    }
                    _ => {
                        let from = self.string_content(*args.get(1)?)?;
                        let to = self.string_content(*args.get(2)?)?;
                        if from.is_empty() {
                            // Java inserts `to` around every char;
                            // approximate with the plain concat of
                            // ends (documented edge).
                            let mut out = to.clone();
                            out.push_str(&s);
                            out.push_str(&to);
                            return Some(self.alloc_string(out));
                        }
                        Some(self.alloc_string(s.replace(&from, &to)))
                    }
                }
            }
            "matches" => {
                // String.matches runs the real regex engine
                // (milestone 15); before that it fell through to
                // the generic stub and returned null.
                let pattern = self.string_content(*args.get(1)?)?;
                let re = crate::android::regex::Regex::compile(&pattern, 0);
                let units: Vec<u16> = s.encode_utf16().collect();
                Some(Value::Int(if re.matches_all(&units).is_some() {
                    1
                } else {
                    0
                }))
            }
            "replaceAll" | "replaceFirst" => {
                let pattern = self.string_content(*args.get(1)?)?;
                let replacement = self.string_content(*args.get(2)?)?;
                let first_only = name == "replaceFirst";
                // Milestone 15: the real engine handles the
                // pattern; patterns outside its subset keep the
                // milestone-11 lite replacer.
                let out = replace_with_engine(&s, &pattern, &replacement, first_only)
                    .unwrap_or_else(|| {
                        replace_regex_lite(&s, &pattern, &replacement, first_only)
                    });
                Some(self.alloc_string(out))
            }
            "split" => {
                let pattern = self.string_content(*args.get(1)?)?;
                let limit = if params.len() > 1 {
                    args.get(2)?.as_int()
                } else {
                    0
                };
                let pieces = split_java(&s, &pattern, limit);
                let mut vals = Vec::with_capacity(pieces.len());
                for p in pieces {
                    vals.push(self.alloc_string(p));
                }
                // String.split returns a String[] (milestone 13).
                Some(self.alloc_array_elems_typed(
                    vals,
                    Some("Ljava/lang/String;".to_string()),
                ))
            }
            "repeat" => {
                let count = args.get(1)?.as_int();
                if count < 0 {
                    self.raise_exception(
                        "Ljava/lang/IllegalArgumentException;",
                        format!("count is negative: {count}"),
                    );
                    return Some(recv);
                }
                Some(self.alloc_string(s.repeat(count as usize)))
            }
            "intern" => Some(recv),
            "toCharArray" => {
                let units: Vec<Value> = s
                    .encode_utf16()
                    .map(|u| Value::Int(u as i32))
                    .collect();
                // A char[] (milestone 13 component tracking).
                Some(self.alloc_array_elems_typed(units, Some("C".to_string())))
            }
            "subSequence" => {
                let begin = args.get(1)?.as_int();
                let end = args.get(2)?.as_int();
                let len = utf16_len(&s);
                if begin < 0 || end > len || begin > end {
                    self.raise_string_oob(format!(
                        "begin {begin}, end {end}, length {len}"
                    ));
                    return Some(Value::Int(0));
                }
                Some(self.alloc_string(utf16_substring(&s, begin, end)))
            }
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
                    Some("F") => {
                        java_float_string(f32::from_bits(args.get(1)?.as_int() as u32))
                    }
                    Some("D") => {
                        java_double_string(f64::from_bits(wide_pair(args, 1) as u64))
                    }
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
            // The range-editing family (fork milestone 14). All
            // offsets are UTF-16 unit indices, converted to byte
            // indices with `utf16_byte_index`; bounds follow
            // AbstractStringBuilder exactly (delete/replace clamp
            // the end to the length, the rest throw).
            "insert" => {
                self.builder_slot(recv)?;
                let offset = args.get(1)?.as_int();
                let content = self.string_content(recv)?;
                let len = utf16_len(&content);
                if offset < 0 || offset > len {
                    self.raise_string_oob(format!(
                        "String index out of range: {offset}"
                    ));
                    return Some(recv);
                }
                let text = match method.proto.parameters.get(1).map(|s| s.as_str()) {
                    Some("Ljava/lang/String;") => args
                        .get(2)
                        .and_then(|v| self.get_string(*v))
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "null".to_string()),
                    Some("Ljava/lang/Object;") => {
                        self.value_of_string(*args.get(2)?)
                    }
                    Some("Ljava/lang/CharSequence;")
                    | Some("Ljava/lang/StringBuilder;")
                    | Some("Ljava/lang/StringBuffer;") => {
                        let a = *args.get(2)?;
                        self.string_content(a)
                            .unwrap_or_else(|| self.value_of_string(a))
                    }
                    Some("I") | Some("S") | Some("B") => {
                        args.get(2)?.as_int().to_string()
                    }
                    Some("Z") => bool_text(args.get(2)?.as_int()),
                    Some("C") => char_text(args.get(2)?.as_int()),
                    Some("J") => wide_pair(args, 2).to_string(),
                    Some("F") => {
                        java_float_string(f32::from_bits(args.get(2)?.as_int() as u32))
                    }
                    Some("D") => {
                        java_double_string(f64::from_bits(wide_pair(args, 2) as u64))
                    }
                    Some("[C") => self.char_array_string(*args.get(2)?),
                    _ => return None,
                };
                let byte = utf16_byte_index(&content, offset)?;
                let mut next = content.clone();
                next.insert_str(byte, &text);
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            "delete" => {
                self.builder_slot(recv)?;
                let start = args.get(1)?.as_int();
                let end = args.get(2)?.as_int();
                let content = self.string_content(recv)?;
                let len = utf16_len(&content);
                if start < 0 || start > len || start > end {
                    self.raise_string_oob(format!(
                        "start {start}, end {end}, length {len}"
                    ));
                    return Some(recv);
                }
                let end = end.min(len);
                if start < end {
                    let sb = utf16_byte_index(&content, start)?;
                    let eb = utf16_byte_index(&content, end)?;
                    let mut next = content.clone();
                    next.replace_range(sb..eb, "");
                    if !self.builder_set(recv, next) {
                        return None;
                    }
                }
                Some(recv)
            }
            "deleteCharAt" => {
                self.builder_slot(recv)?;
                let idx = args.get(1)?.as_int();
                let content = self.string_content(recv)?;
                if idx < 0 || idx >= utf16_len(&content) {
                    self.raise_string_oob(format!(
                        "String index out of range: {idx}"
                    ));
                    return Some(recv);
                }
                let sb = utf16_byte_index(&content, idx)?;
                let ch_len = content[sb..].chars().next()?.len_utf8();
                let mut next = content.clone();
                next.replace_range(sb..sb + ch_len, "");
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            "setCharAt" => {
                self.builder_slot(recv)?;
                let idx = args.get(1)?.as_int();
                let content = self.string_content(recv)?;
                if idx < 0 || idx >= utf16_len(&content) {
                    self.raise_string_oob(format!(
                        "String index out of range: {idx}"
                    ));
                    return Some(recv);
                }
                let sb = utf16_byte_index(&content, idx)?;
                let ch_len = content[sb..].chars().next()?.len_utf8();
                let mut next = content.clone();
                next.replace_range(sb..sb + ch_len, &char_text(args.get(2)?.as_int()));
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            "replace" => {
                self.builder_slot(recv)?;
                let start = args.get(1)?.as_int();
                let end = args.get(2)?.as_int();
                let content = self.string_content(recv)?;
                let len = utf16_len(&content);
                if start < 0 || start > len || start > end {
                    self.raise_string_oob(format!(
                        "start {start}, end {end}, length {len}"
                    ));
                    return Some(recv);
                }
                let Some(text) = args
                    .get(3)
                    .and_then(|v| self.get_string(*v))
                    .map(|s| s.to_string())
                else {
                    self.raise_exception(
                        "Ljava/lang/NullPointerException;",
                        "replace string is null".to_string(),
                    );
                    return Some(recv);
                };
                let end = end.min(len);
                let sb = utf16_byte_index(&content, start)?;
                let eb = utf16_byte_index(&content, end)?;
                let mut next = content.clone();
                next.replace_range(sb..eb, &text);
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            "reverse" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                // Reversing by scalar value keeps surrogate pairs
                // together, which is what the JDK's pair-aware
                // reverse produces for well-formed text.
                let next: String = content.chars().rev().collect();
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            "substring" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                let begin = args.get(1)?.as_int();
                let end = if method.proto.parameters.len() > 1 {
                    args.get(2)?.as_int()
                } else {
                    utf16_len(&content)
                };
                let len = utf16_len(&content);
                if begin < 0 || end > len || begin > end {
                    self.raise_string_oob(format!(
                        "begin {begin}, end {end}, length {len}"
                    ));
                    return Some(Value::Int(0));
                }
                Some(self.alloc_string(utf16_substring(&content, begin, end)))
            }
            "indexOf" | "lastIndexOf" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                let Some(needle) = args
                    .get(1)
                    .and_then(|v| self.get_string(*v))
                    .map(|s| s.to_string())
                else {
                    self.raise_exception(
                        "Ljava/lang/NullPointerException;",
                        "indexOf string is null".to_string(),
                    );
                    return Some(Value::Int(0));
                };
                let found = if name == "indexOf" {
                    content.find(&needle)
                } else {
                    content.rfind(&needle)
                };
                let idx = match found {
                    Some(byte) => utf16_len(&content[..byte]),
                    None => -1,
                };
                Some(Value::Int(idx))
            }
            "setLength" => {
                self.builder_slot(recv)?;
                let new_len = args.get(1)?.as_int();
                let content = self.string_content(recv)?;
                let len = utf16_len(&content);
                if new_len < 0 {
                    self.raise_string_oob(format!("Negative length: {new_len}"));
                    return Some(recv);
                }
                let mut next = content.clone();
                if new_len < len {
                    let eb = utf16_byte_index(&content, new_len)?;
                    next.truncate(eb);
                } else if new_len > len {
                    for _ in 0..(new_len - len) {
                        next.push('\0');
                    }
                }
                if self.builder_set(recv, next) {
                    Some(recv)
                } else {
                    None
                }
            }
            // The buffer's capacity is not modelled (the Rust
            // String grows as needed); `capacity()` answering the
            // current length satisfies the Java contract that
            // capacity >= length.
            "capacity" => {
                self.builder_slot(recv)?;
                let content = self.string_content(recv)?;
                Some(Value::Int(utf16_len(&content)))
            }
            "ensureCapacity" | "trimToSize" => {
                self.builder_slot(recv)?;
                Some(Value::Int(0))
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

    // ----------------------------------------------------------------
    // Milestone 11: core Java library — collections, boxed
    // primitives, Math, Formatter. See MILESTONE.md for the honest
    // coverage list.
    // ----------------------------------------------------------------

    /// Convert a fresh `new-instance` allocation into `replacement`,
    /// but only when the instance's class is exactly `class` — an
    /// app subclass of a collection/wrapper must keep its own
    /// identity (its `<init>` chain reaches the framework
    /// constructor with the subclass instance as receiver).
    fn convert_exact_instance(
        &mut self,
        v: Value,
        class: &str,
        replacement: HleObject,
    ) -> bool {
        let Some(slot) = self.obj_slot(v) else {
            return false;
        };
        let exact = match &self.objects[slot] {
            HleObject::Instance { class: c, .. } => c == class,
            _ => false,
        };
        if exact {
            self.objects[slot] = replacement;
            true
        } else {
            false
        }
    }

    /// `java.util` collections (fork milestone 11): `ArrayList`,
    /// `HashMap`, `HashSet`, their map views and entries, and the
    /// iterators over all of them. Dispatch is by *receiver object*
    /// (the method reference may name the concrete class or any of
    /// its interfaces — `List`, `Map`, `Collection`, …), gated on
    /// the reference class being one of the collection types so app
    /// classes are never intercepted. Element equality is
    /// `values_equal` (strings by content, boxed by class+value,
    /// everything else by identity — DEX `equals` overrides are not
    /// consulted; see MILESTONE.md).
    fn try_invoke_collections(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let class = method.class.as_str();

        // java.util.Collections statics: natural-order sort and
        // reverse over a list's live storage. The Comparator
        // overloads are *not* handled (they need DEX dispatch);
        // they fall through to the stub, as documented.
        if class == "Ljava/util/Collections;" {
            match name {
                "sort" if method.proto.parameters.len() == 1 => {
                    let list = *args.first()?;
                    let mut elems = self.collection_elements(list)?;
                    elems.sort_by(|a, b| self.natural_cmp(*a, *b));
                    return if self.list_replace_all(list, elems) {
                        Some(Value::Int(0))
                    } else {
                        None
                    };
                }
                "reverse" => {
                    let list = *args.first()?;
                    let mut elems = self.collection_elements(list)?;
                    elems.reverse();
                    return if self.list_replace_all(list, elems) {
                        Some(Value::Int(0))
                    } else {
                        None
                    };
                }
                _ => return None,
            }
        }

        // java.util.Arrays statics (milestone 15): `asList` is the
        // one third-party code reaches for constantly — it returns
        // the fixed-size array-backed list (see ArrayBackedList).
        // Only the reference-array form is modelled: passing a
        // primitive array (where Java makes the array itself the
        // single element) is not — it would expose the primitives
        // as elements, so such a call site is vanishingly rare in
        // real code (it is almost always a bug there too).
        if class == "Ljava/util/Arrays;" && name == "asList" {
            let arr = *args.first()?;
            if self.obj_slot(arr).is_none() {
                return None;
            }
            self.objects.push(HleObject::ArrayBackedList(arr));
            return Some(Value::Obj(self.objects.len() as u32));
        }

        if name == "<init>" {
            return self.collection_init(method, args);
        }
        if !is_collection_ref_class(class) && class != "Ljava/lang/Object;" {
            return None;
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        // Only real collection objects are handled here — an app
        // object that merely *references* a collection type through
        // a field is a plain instance and keeps DEX dispatch (so an
        // app class's own equals/toString overrides still win).
        if !matches!(
            self.objects[slot],
            HleObject::ArrayList(_)
                | HleObject::ArrayBackedList(_)
                | HleObject::HashMap(_)
                | HleObject::HashSet(_)
                | HleObject::LinkedList(_)
                | HleObject::TreeMap(_)
                | HleObject::MapKeys(_)
                | HleObject::MapValues(_)
                | HleObject::MapEntries(_)
                | HleObject::MapEntry { .. }
                | HleObject::CollectionIter { .. }
        ) {
            return None;
        }

        // Object methods every collection answers for itself, with
        // the real Java contracts (AbstractList / AbstractMap /
        // AbstractSet equals+hashCode) — identity would break code
        // that compares collections or uses them as map keys.
        match name {
            "equals" => {
                let other = args.get(1).copied().unwrap_or(Value::Obj(0));
                if recv == other {
                    return Some(Value::Int(1));
                }
                // Lists compare element-wise (AbstractList.equals),
                // whatever their backing — ArrayList, LinkedList and
                // the array-backed Arrays.asList view are all equal
                // to a List with the same elements (milestone 15).
                if let Some(mine) = self.list_elements_of(recv) {
                    let eq = self.list_elements_of(other).is_some_and(|theirs| {
                        mine.len() == theirs.len()
                            && mine
                                .iter()
                                .zip(theirs.iter())
                                .all(|(a, b)| self.values_equal(*a, *b))
                    });
                    return Some(Value::Int(if eq { 1 } else { 0 }));
                }
                let eq = match &self.objects[slot] {
                    HleObject::HashSet(e) => match self.obj_slot(other) {
                        Some(os) => match &self.objects[os] {
                            HleObject::HashSet(o) => {
                                e.len() == o.len()
                                    && e.iter().all(|a| {
                                        o.iter().any(|b| self.values_equal(*a, *b))
                                    })
                            }
                            _ => false,
                        },
                        None => false,
                    },
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => match self.map_pairs(other) {
                        Some(o) => {
                            pairs.len() == o.len()
                                && pairs.iter().all(|(k, v)| {
                                    self.map_pairs(other)
                                        .map(|op| {
                                            op.iter().any(|(ok, ov)| {
                                                self.values_equal(*ok, *k)
                                                    && self.values_equal(*ov, *v)
                                            })
                                        })
                                        .unwrap_or(false)
                                })
                        }
                        None => false,
                    },
                    HleObject::MapEntry { map, key } => {
                        let val = self.map_get(*map, *key).unwrap_or(Value::Obj(0));
                        match self.obj_slot(other) {
                            Some(os) => match &self.objects[os] {
                                HleObject::MapEntry {
                                    map: omap,
                                    key: okey,
                                } => {
                                    let oval = self
                                        .map_get(*omap, *okey)
                                        .unwrap_or(Value::Obj(0));
                                    self.values_equal(*key, *okey)
                                        && self.values_equal(val, oval)
                                }
                                _ => false,
                            },
                            None => false,
                        }
                    }
                    _ => false,
                };
                return Some(Value::Int(if eq { 1 } else { 0 }));
            }
            "hashCode" => {
                let h = match &self.objects[slot] {
                    HleObject::ArrayList(e) | HleObject::LinkedList(e) => {
                        e.iter().fold(1i32, |acc, v| {
                            acc.wrapping_mul(31).wrapping_add(self.value_hash(*v))
                        })
                    }
                    HleObject::ArrayBackedList(arr) => {
                        let elems = self.array_elems(*arr);
                        elems.iter().fold(1i32, |acc, v| {
                            acc.wrapping_mul(31).wrapping_add(self.value_hash(*v))
                        })
                    }
                    HleObject::HashSet(e) => e
                        .iter()
                        .fold(0i32, |acc, v| acc.wrapping_add(self.value_hash(*v))),
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) => pairs
                        .iter()
                        .fold(0i32, |acc, (k, v)| {
                            acc.wrapping_add(self.value_hash(*k) ^ self.value_hash(*v))
                        }),
                    HleObject::MapEntry { map, key } => {
                        let val = self.map_get(*map, *key).unwrap_or(Value::Obj(0));
                        self.value_hash(*key) ^ self.value_hash(val)
                    }
                    _ => slot as i32 + 1,
                };
                return Some(Value::Int(h));
            }
            "toString" => {
                let text = self.value_of_string(recv);
                return Some(self.alloc_string(text));
            }
            _ => {}
        }

        match &self.objects[slot] {
            HleObject::ArrayList(_) => self.invoke_array_list(recv, method, args),
            HleObject::ArrayBackedList(_) => {
                self.invoke_array_backed_list(recv, method, args)
            }
            HleObject::HashSet(_) => self.invoke_hash_set(recv, method, args),
            HleObject::HashMap(_) => self.invoke_hash_map(recv, method, args),
            HleObject::LinkedList(_) => self.invoke_linked_list(recv, method, args),
            HleObject::TreeMap(_) => self.invoke_tree_map(recv, method, args),
            HleObject::MapKeys(_) | HleObject::MapValues(_) | HleObject::MapEntries(_) => {
                self.invoke_map_view(recv, method, args)
            }
            HleObject::MapEntry { .. } => self.invoke_map_entry(recv, method, args),
            HleObject::CollectionIter { .. } => {
                self.invoke_iterator(recv, method, args)
            }
            _ => None,
        }
    }

    /// Collection constructors: `ArrayList` / `HashMap` / `HashSet`
    /// `<init>` in their standard forms.
    fn collection_init(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let class = method.class.as_str();
        let params = &method.proto.parameters;
        let p0 = params.first().map(|s| s.as_str());
        match class {
            "Ljava/util/ArrayList;" => {
                let elems = match p0 {
                    None | Some("I") => Vec::new(),
                    Some("Ljava/util/Collection;") => {
                        self.collection_elements(*args.get(1)?)?
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(recv, class, HleObject::ArrayList(elems)) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/HashSet;" => {
                let elems = match p0 {
                    None | Some("I") | Some("IF") => Vec::new(),
                    Some("Ljava/util/Collection;") => {
                        let src = self.collection_elements(*args.get(1)?)?;
                        let mut out: Vec<Value> = Vec::new();
                        for e in src {
                            if !out.iter().any(|x| self.values_equal(*x, e)) {
                                out.push(e);
                            }
                        }
                        out
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(recv, class, HleObject::HashSet(elems)) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/HashMap;" => {
                let pairs = match p0 {
                    None | Some("I") | Some("IF") => Vec::new(),
                    Some("Ljava/util/Map;") => {
                        self.map_pairs(*args.get(1)?)?
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(recv, class, HleObject::HashMap(pairs)) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/LinkedList;" => {
                let elems = match p0 {
                    None => Vec::new(),
                    Some("Ljava/util/Collection;") => {
                        self.collection_elements(*args.get(1)?)?
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(recv, class, HleObject::LinkedList(elems)) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/TreeMap;" => {
                let src: Vec<(Value, Value)> = match p0 {
                    None => Vec::new(),
                    // TreeMap(Comparator): the comparator object is
                    // accepted but not consulted — entries are kept
                    // in natural key order (documented limit).
                    Some("Ljava/util/Comparator;") => Vec::new(),
                    Some("Ljava/util/Map;") | Some("Ljava/util/SortedMap;") => {
                        self.map_pairs(*args.get(1)?)?
                    }
                    _ => return None,
                };
                let mut pairs: Vec<(Value, Value)> = Vec::with_capacity(src.len());
                for (k, v) in src {
                    tree_map_insert(&mut pairs, |a, b| self.natural_cmp(a, b), k, v);
                }
                if self.convert_exact_instance(recv, class, HleObject::TreeMap(pairs)) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Bounds failure shared by the list accessors, in the modern
    /// ART message shape.
    fn raise_index_oob(&mut self, idx: i32, len: usize) {
        self.raise_exception(
            "Ljava/lang/IndexOutOfBoundsException;",
            format!("Index {idx} out of bounds for length {len}"),
        );
    }

    /// The empty-collection failure of the `Deque`/`SortedMap`
    /// throwing accessors (fork milestone 14). Returns the dummy
    /// null the caller answers while the throw is pending.
    fn raise_no_such_element(&mut self) -> Value {
        self.raise_exception(
            "Ljava/util/NoSuchElementException;",
            String::new(),
        );
        Value::Obj(0)
    }

    /// The `java.util.Arrays$ArrayList` surface (milestone 15):
    /// reads and `set` go through to the backing array; structural
    /// mutators raise `UnsupportedOperationException`, as the real
    /// fixed-size list does.
    fn invoke_array_backed_list(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let arr = match &self.objects[slot] {
            HleObject::ArrayBackedList(a) => *a,
            _ => return None,
        };
        let elems = self.array_elems(arr);
        match name {
            "size" => Some(Value::Int(elems.len() as i32)),
            "isEmpty" => Some(Value::Int(if elems.is_empty() { 1 } else { 0 })),
            "get" => {
                let idx = args.get(1)?.as_int();
                match elems.get(idx as usize) {
                    Some(v) => Some(*v),
                    None => {
                        self.raise_index_oob(idx, elems.len());
                        Some(Value::Obj(0))
                    }
                }
            }
            "set" => {
                let idx = args.get(1)?.as_int();
                let v = *args.get(2)?;
                match elems.get(idx as usize) {
                    Some(old) => {
                        let old = *old;
                        self.array_set(arr, idx, v);
                        Some(old)
                    }
                    None => {
                        self.raise_index_oob(idx, elems.len());
                        Some(Value::Obj(0))
                    }
                }
            }
            "indexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().position(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "lastIndexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().rposition(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "contains" => {
                let target = *args.get(1)?;
                let found = elems.iter().any(|x| self.values_equal(*x, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "containsAll" => {
                let other = self.collection_elements(*args.get(1)?)?;
                let all = other
                    .iter()
                    .all(|t| elems.iter().any(|x| self.values_equal(*x, *t)));
                Some(Value::Int(if all { 1 } else { 0 }))
            }
            "iterator" | "listIterator" => {
                Some(self.alloc_iterator(IterSource::ListOf(recv)))
            }
            "toArray" => {
                if method.proto.parameters.is_empty() {
                    Some(self.alloc_array_elems_typed(
                        elems,
                        Some("Ljava/lang/Object;".to_string()),
                    ))
                } else {
                    // toArray(T[]): fill the given array when it is
                    // big enough (null-terminating after the last
                    // element, per the Collection contract), else
                    // allocate one of the same component type.
                    let target = *args.get(1)?;
                    if (self.array_len(target).unwrap_or(0) as usize) >= elems.len() {
                        for (i, e) in elems.iter().enumerate() {
                            self.array_set(target, i as i32, *e);
                        }
                        if (self.array_len(target).unwrap_or(0) as usize) > elems.len() {
                            self.array_set(target, elems.len() as i32, Value::Obj(0));
                        }
                        Some(target)
                    } else {
                        let comp = self.array_component(target);
                        Some(self.alloc_array_elems_typed(elems, comp))
                    }
                }
            }
            "sort" => {
                // List.sort(null) is natural ordering; a real
                // Comparator needs DEX dispatch (not modelled — the
                // call falls through to the stub, as documented).
                let cmp = args.get(1).copied().unwrap_or(Value::Obj(0));
                if cmp != Value::Obj(0) {
                    return None;
                }
                let mut sorted = elems;
                sorted.sort_by(|a, b| self.natural_cmp(*a, *b));
                self.list_replace_all(recv, sorted);
                Some(Value::Int(0))
            }
            "add" | "addAll" | "remove" | "removeAll" | "retainAll" | "clear"
            | "removeIf" | "replaceAll" => {
                self.raise_exception(
                    "Ljava/lang/UnsupportedOperationException;",
                    String::new(),
                );
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    fn invoke_array_list(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        // Work on a clone of the storage so element-equality calls
        // (which borrow the host) never fight a live &mut borrow;
        // the result is written back at the end. Lists at this
        // scale are small, and Bundle already clones its map the
        // same way.
        let mut elems = match &self.objects[slot] {
            HleObject::ArrayList(e) => e.clone(),
            _ => return None,
        };
        let result = match name {
            "add" => {
                if method.proto.parameters.len() == 1 {
                    let v = *args.get(1)?;
                    elems.push(v);
                    Some(Value::Int(1))
                } else {
                    let idx = args.get(1)?.as_int();
                    let v = *args.get(2)?;
                    if idx < 0 || idx as usize > elems.len() {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        return Some(Value::Int(0));
                    }
                    elems.insert(idx as usize, v);
                    Some(Value::Int(0))
                }
            }
            "addAll" => {
                let (src, at) = if method.proto.parameters.len() == 1 {
                    (self.collection_elements(*args.get(1)?)?, None)
                } else {
                    (
                        self.collection_elements(*args.get(2)?)?,
                        Some(args.get(1)?.as_int()),
                    )
                };
                if src.is_empty() {
                    Some(Value::Int(0))
                } else {
                    match at {
                        None => {
                            elems.extend(src);
                            Some(Value::Int(1))
                        }
                        Some(idx) => {
                            if idx < 0 || idx as usize > elems.len() {
                                let len = elems.len();
                                self.raise_index_oob(idx, len);
                                return Some(Value::Int(0));
                            }
                            for (i, v) in src.into_iter().enumerate() {
                                elems.insert(idx as usize + i, v);
                            }
                            Some(Value::Int(1))
                        }
                    }
                }
            }
            "get" => {
                let idx = args.get(1)?.as_int();
                match elems.get(idx as usize) {
                    Some(v) => Some(*v),
                    None => {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        Some(Value::Obj(0))
                    }
                }
            }
            "set" => {
                let idx = args.get(1)?.as_int();
                let v = *args.get(2)?;
                if idx < 0 || idx as usize >= elems.len() {
                    let len = elems.len();
                    self.raise_index_oob(idx, len);
                    return Some(Value::Obj(0));
                }
                Some(std::mem::replace(&mut elems[idx as usize], v))
            }
            "remove" => {
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                    let idx = args.get(1)?.as_int();
                    if idx < 0 || idx as usize >= elems.len() {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        return Some(Value::Obj(0));
                    }
                    Some(elems.remove(idx as usize))
                } else {
                    let target = *args.get(1)?;
                    match elems.iter().position(|x| self.values_equal(*x, target)) {
                        Some(i) => {
                            elems.remove(i);
                            Some(Value::Int(1))
                        }
                        None => Some(Value::Int(0)),
                    }
                }
            }
            "clear" => {
                elems.clear();
                Some(Value::Int(0))
            }
            "size" => Some(Value::Int(elems.len() as i32)),
            "isEmpty" => Some(Value::Int(if elems.is_empty() { 1 } else { 0 })),
            "contains" => {
                let target = *args.get(1)?;
                let found = elems.iter().any(|x| self.values_equal(*x, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "indexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().position(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "lastIndexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().rposition(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "iterator" | "listIterator" => {
                Some(self.alloc_iterator(IterSource::ListOf(recv)))
            }
            "toArray" => {
                if method.proto.parameters.is_empty() {
                    // Collection.toArray() returns an Object[]
                    // (milestone 13 component tracking).
                    Some(self.alloc_array_elems_typed(
                        elems.clone(),
                        Some("Ljava/lang/Object;".to_string()),
                    ))
                } else {
                    let arr = *args.get(1)?;
                    let alen = self.array_len(arr).unwrap_or(-1);
                    if alen as usize >= elems.len() {
                        for (i, v) in elems.iter().enumerate() {
                            self.array_set(arr, i as i32, *v);
                        }
                        if (alen as usize) > elems.len() {
                            self.array_set(arr, elems.len() as i32, Value::Obj(0));
                        }
                        Some(arr)
                    } else {
                        // Too small: Java allocates a fresh array of
                        // the argument's runtime component type.
                        let comp = self.array_component(arr);
                        Some(self.alloc_array_elems_typed(elems.clone(), comp))
                    }
                }
            }
            "clone" => {
                self.objects.push(HleObject::ArrayList(elems.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "ensureCapacity" | "trimToSize" => Some(Value::Int(0)),
            _ => None,
        };
        if let HleObject::ArrayList(e) = &mut self.objects[slot] {
            *e = elems;
        }
        result
    }

    fn invoke_hash_set(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let mut elems = match &self.objects[slot] {
            HleObject::HashSet(e) => e.clone(),
            _ => return None,
        };
        let result = match name {
            "add" => {
                let v = *args.get(1)?;
                if elems.iter().any(|x| self.values_equal(*x, v)) {
                    Some(Value::Int(0))
                } else {
                    elems.push(v);
                    Some(Value::Int(1))
                }
            }
            "contains" => {
                let target = *args.get(1)?;
                let found = elems.iter().any(|x| self.values_equal(*x, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "remove" => {
                let target = *args.get(1)?;
                match elems.iter().position(|x| self.values_equal(*x, target)) {
                    Some(i) => {
                        elems.remove(i);
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            "clear" => {
                elems.clear();
                Some(Value::Int(0))
            }
            "size" => Some(Value::Int(elems.len() as i32)),
            "isEmpty" => Some(Value::Int(if elems.is_empty() { 1 } else { 0 })),
            "iterator" => Some(self.alloc_iterator(IterSource::SetOf(recv))),
            "toArray" => Some(self.alloc_array_elems_typed(
                elems.clone(),
                Some("Ljava/lang/Object;".to_string()),
            )),
            "clone" => {
                self.objects.push(HleObject::HashSet(elems.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        if let HleObject::HashSet(e) = &mut self.objects[slot] {
            *e = elems;
        }
        result
    }

    fn invoke_hash_map(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let mut pairs = match &self.objects[slot] {
            HleObject::HashMap(p) => p.clone(),
            _ => return None,
        };
        let result = match name {
            "put" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter_mut().find(|(k, _)| self.values_equal(*k, key)) {
                    Some((_, old)) => Some(std::mem::replace(old, val)),
                    None => {
                        pairs.push((key, val));
                        Some(Value::Obj(0))
                    }
                }
            }
            "get" => {
                let key = *args.get(1)?;
                Some(
                    pairs
                        .iter()
                        .find(|(k, _)| self.values_equal(*k, key))
                        .map(|(_, v)| *v)
                        .unwrap_or(Value::Obj(0)),
                )
            }
            "getOrDefault" => {
                let key = *args.get(1)?;
                let def = *args.get(2)?;
                match pairs.iter().find(|(k, _)| self.values_equal(*k, key)) {
                    Some((_, v)) => Some(*v),
                    None => Some(def),
                }
            }
            "putIfAbsent" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter().find(|(k, _)| self.values_equal(*k, key)) {
                    Some((_, v)) if *v != Value::Obj(0) => Some(*v),
                    _ => {
                        match pairs.iter_mut().find(|(k, _)| self.values_equal(*k, key)) {
                            Some((_, old)) => *old = val,
                            None => pairs.push((key, val)),
                        }
                        Some(Value::Obj(0))
                    }
                }
            }
            "containsKey" => {
                let key = *args.get(1)?;
                let has = pairs.iter().any(|(k, _)| self.values_equal(*k, key));
                Some(Value::Int(if has { 1 } else { 0 }))
            }
            "containsValue" => {
                let target = *args.get(1)?;
                let found = pairs.iter().any(|(_, v)| self.values_equal(*v, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "remove" => {
                let key = *args.get(1)?;
                if method.proto.parameters.len() == 2 {
                    let val = *args.get(2)?;
                    match pairs.iter().position(|(k, v)| {
                        self.values_equal(*k, key) && self.values_equal(*v, val)
                    }) {
                        Some(i) => {
                            pairs.remove(i);
                            Some(Value::Int(1))
                        }
                        None => Some(Value::Int(0)),
                    }
                } else {
                    match pairs.iter().position(|(k, _)| self.values_equal(*k, key)) {
                        Some(i) => Some(pairs.remove(i).1),
                        None => Some(Value::Obj(0)),
                    }
                }
            }
            "replace" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter_mut().find(|(k, _)| self.values_equal(*k, key)) {
                    Some((_, old)) => Some(std::mem::replace(old, val)),
                    None => Some(Value::Obj(0)),
                }
            }
            "putAll" => {
                let src = self.map_pairs(*args.get(1)?)?;
                for (k, v) in src {
                    match pairs.iter_mut().find(|(ek, _)| self.values_equal(*ek, k)) {
                        Some((_, old)) => *old = v,
                        None => pairs.push((k, v)),
                    }
                }
                Some(Value::Int(0))
            }
            "clear" => {
                pairs.clear();
                Some(Value::Int(0))
            }
            "size" => Some(Value::Int(pairs.len() as i32)),
            "isEmpty" => Some(Value::Int(if pairs.is_empty() { 1 } else { 0 })),
            "keySet" => {
                self.objects.push(HleObject::MapKeys(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "values" => {
                self.objects.push(HleObject::MapValues(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "entrySet" => {
                self.objects.push(HleObject::MapEntries(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "clone" => {
                self.objects.push(HleObject::HashMap(pairs.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        if let HleObject::HashMap(p) = &mut self.objects[slot] {
            *p = pairs;
        }
        result
    }

    /// `java.util.LinkedList` (fork milestone 14): the `List`
    /// surface of `invoke_array_list` plus the `Deque` head/tail
    /// operations, over the same value-vector storage (head = index
    /// 0). The empty-deque split follows the JDK exactly: the
    /// `peek*`/`poll*` forms answer null, the `get*`/`remove*`/
    /// `element`/`pop` forms throw `NoSuchElementException`.
    fn invoke_linked_list(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let mut elems = match &self.objects[slot] {
            HleObject::LinkedList(e) => e.clone(),
            _ => return None,
        };
        // The empty-deque throwing forms raise through
        // `raise_no_such_element` below and answer a dummy null;
        // the VM drains the pending throw before the caller
        // advances (the same pattern as `raise_index_oob`).
        let result = match name {
            "add" => {
                if method.proto.parameters.len() == 1 {
                    elems.push(*args.get(1)?);
                    Some(Value::Int(1))
                } else {
                    let idx = args.get(1)?.as_int();
                    let v = *args.get(2)?;
                    if idx < 0 || idx as usize > elems.len() {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        return Some(Value::Int(0));
                    }
                    elems.insert(idx as usize, v);
                    Some(Value::Int(0))
                }
            }
            "addAll" => {
                let src = self.collection_elements(*args.get(1)?)?;
                if src.is_empty() {
                    Some(Value::Int(0))
                } else {
                    elems.extend(src);
                    Some(Value::Int(1))
                }
            }
            "addFirst" | "push" => {
                elems.insert(0, *args.get(1)?);
                Some(Value::Int(0))
            }
            "addLast" => {
                elems.push(*args.get(1)?);
                Some(Value::Int(0))
            }
            "offer" | "offerLast" => {
                elems.push(*args.get(1)?);
                Some(Value::Int(1))
            }
            "offerFirst" => {
                elems.insert(0, *args.get(1)?);
                Some(Value::Int(1))
            }
            "getFirst" | "element" => match elems.first() {
                Some(v) => Some(*v),
                None => Some(self.raise_no_such_element()),
            },
            "getLast" => match elems.last() {
                Some(v) => Some(*v),
                None => Some(self.raise_no_such_element()),
            },
            "peek" | "peekFirst" => Some(elems.first().copied().unwrap_or(Value::Obj(0))),
            "peekLast" => Some(elems.last().copied().unwrap_or(Value::Obj(0))),
            "poll" | "pollFirst" => {
                if elems.is_empty() {
                    Some(Value::Obj(0))
                } else {
                    Some(elems.remove(0))
                }
            }
            "pollLast" => Some(elems.pop().unwrap_or(Value::Obj(0))),
            "removeFirst" | "pop" => {
                if elems.is_empty() {
                    Some(self.raise_no_such_element())
                } else {
                    Some(elems.remove(0))
                }
            }
            "removeLast" => match elems.pop() {
                Some(v) => Some(v),
                None => Some(self.raise_no_such_element()),
            },
            "remove" => {
                let params = &method.proto.parameters;
                if params.is_empty() {
                    // Deque.remove(): the head, throwing when empty.
                    if elems.is_empty() {
                        Some(self.raise_no_such_element())
                    } else {
                        Some(elems.remove(0))
                    }
                } else if params.first().map(|s| s.as_str()) == Some("I") {
                    let idx = args.get(1)?.as_int();
                    if idx < 0 || idx as usize >= elems.len() {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        return Some(Value::Obj(0));
                    }
                    Some(elems.remove(idx as usize))
                } else {
                    let target = *args.get(1)?;
                    match elems.iter().position(|x| self.values_equal(*x, target)) {
                        Some(i) => {
                            elems.remove(i);
                            Some(Value::Int(1))
                        }
                        None => Some(Value::Int(0)),
                    }
                }
            }
            "removeFirstOccurrence" => {
                let target = *args.get(1)?;
                match elems.iter().position(|x| self.values_equal(*x, target)) {
                    Some(i) => {
                        elems.remove(i);
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            "removeLastOccurrence" => {
                let target = *args.get(1)?;
                match elems.iter().rposition(|x| self.values_equal(*x, target)) {
                    Some(i) => {
                        elems.remove(i);
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            "get" => {
                let idx = args.get(1)?.as_int();
                match elems.get(idx as usize) {
                    Some(v) => Some(*v),
                    None => {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        Some(Value::Obj(0))
                    }
                }
            }
            "set" => {
                let idx = args.get(1)?.as_int();
                let v = *args.get(2)?;
                if idx < 0 || idx as usize >= elems.len() {
                    let len = elems.len();
                    self.raise_index_oob(idx, len);
                    return Some(Value::Obj(0));
                }
                Some(std::mem::replace(&mut elems[idx as usize], v))
            }
            "clear" => {
                elems.clear();
                Some(Value::Int(0))
            }
            "size" => Some(Value::Int(elems.len() as i32)),
            "isEmpty" => Some(Value::Int(if elems.is_empty() { 1 } else { 0 })),
            "contains" => {
                let target = *args.get(1)?;
                let found = elems.iter().any(|x| self.values_equal(*x, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "indexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().position(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "lastIndexOf" => {
                let target = *args.get(1)?;
                let pos = elems.iter().rposition(|x| self.values_equal(*x, target));
                Some(Value::Int(pos.map(|i| i as i32).unwrap_or(-1)))
            }
            "iterator" => Some(self.alloc_iterator(IterSource::LinkedListOf(recv))),
            "listIterator" => {
                let it = self.alloc_iterator(IterSource::LinkedListOf(recv));
                if method.proto.parameters.len() == 1 {
                    let idx = args.get(1)?.as_int();
                    if idx < 0 || idx as usize > elems.len() {
                        let len = elems.len();
                        self.raise_index_oob(idx, len);
                        return Some(Value::Obj(0));
                    }
                    if let Some(islot) = self.obj_slot(it) {
                        if let HleObject::CollectionIter { cursor, .. } =
                            &mut self.objects[islot]
                        {
                            *cursor = idx as usize;
                        }
                    }
                }
                Some(it)
            }
            "toArray" => {
                if method.proto.parameters.is_empty() {
                    Some(self.alloc_array_elems_typed(
                        elems.clone(),
                        Some("Ljava/lang/Object;".to_string()),
                    ))
                } else {
                    let arr = *args.get(1)?;
                    let alen = self.array_len(arr).unwrap_or(-1);
                    if alen as usize >= elems.len() {
                        for (i, v) in elems.iter().enumerate() {
                            self.array_set(arr, i as i32, *v);
                        }
                        if (alen as usize) > elems.len() {
                            self.array_set(arr, elems.len() as i32, Value::Obj(0));
                        }
                        Some(arr)
                    } else {
                        let comp = self.array_component(arr);
                        Some(self.alloc_array_elems_typed(elems.clone(), comp))
                    }
                }
            }
            "clone" => {
                self.objects.push(HleObject::LinkedList(elems.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        if let HleObject::LinkedList(e) = &mut self.objects[slot] {
            *e = elems;
        }
        result
    }

    /// `java.util.TreeMap` (fork milestone 14): the `SortedMap`
    /// surface over pair storage kept sorted by the keys' natural
    /// ordering. Lookups compare with `natural_cmp` (the comparator
    /// contract), *not* `values_equal` — that is the real TreeMap
    /// distinction from HashMap. The navigable extras (`lowerKey`,
    /// `headMap`, `descendingMap`, the `poll*Entry` snapshots) are
    /// not modelled and fall through to the stub.
    fn invoke_tree_map(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let mut pairs = match &self.objects[slot] {
            HleObject::TreeMap(p) => p.clone(),
            _ => return None,
        };
        let result = match name {
            "put" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match tree_map_insert(&mut pairs, |a, b| self.natural_cmp(a, b), key, val)
                {
                    Some(old) => Some(old),
                    None => Some(Value::Obj(0)),
                }
            }
            "putAll" => {
                let src = self.map_pairs(*args.get(1)?)?;
                for (k, v) in src {
                    tree_map_insert(&mut pairs, |a, b| self.natural_cmp(a, b), k, v);
                }
                Some(Value::Int(0))
            }
            "get" => {
                let key = *args.get(1)?;
                match tree_map_find(&pairs, |a, b| self.natural_cmp(a, b), key) {
                    Ok(i) => Some(pairs[i].1),
                    Err(_) => Some(Value::Obj(0)),
                }
            }
            "getOrDefault" => {
                let key = *args.get(1)?;
                match tree_map_find(&pairs, |a, b| self.natural_cmp(a, b), key) {
                    Ok(i) => Some(pairs[i].1),
                    Err(_) => Some(*args.get(2)?),
                }
            }
            "putIfAbsent" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match tree_map_find(&pairs, |a, b| self.natural_cmp(a, b), key) {
                    Ok(i) if pairs[i].1 != Value::Obj(0) => Some(pairs[i].1),
                    _ => {
                        tree_map_insert(
                            &mut pairs,
                            |a, b| self.natural_cmp(a, b),
                            key,
                            val,
                        );
                        Some(Value::Obj(0))
                    }
                }
            }
            "containsKey" => {
                let key = *args.get(1)?;
                let found =
                    tree_map_find(&pairs, |a, b| self.natural_cmp(a, b), key).is_ok();
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "containsValue" => {
                let target = *args.get(1)?;
                let found = pairs.iter().any(|(_, v)| self.values_equal(*v, target));
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "remove" => {
                let key = *args.get(1)?;
                match tree_map_find(&pairs, |a, b| self.natural_cmp(a, b), key) {
                    Ok(i) => Some(pairs.remove(i).1),
                    Err(_) => Some(Value::Obj(0)),
                }
            }
            "clear" => {
                pairs.clear();
                Some(Value::Int(0))
            }
            "size" => Some(Value::Int(pairs.len() as i32)),
            "isEmpty" => Some(Value::Int(if pairs.is_empty() { 1 } else { 0 })),
            "firstKey" => match pairs.first() {
                Some((k, _)) => Some(*k),
                None => {
                    self.raise_exception(
                        "Ljava/util/NoSuchElementException;",
                        String::new(),
                    );
                    return Some(Value::Obj(0));
                }
            },
            "lastKey" => match pairs.last() {
                Some((k, _)) => Some(*k),
                None => {
                    self.raise_exception(
                        "Ljava/util/NoSuchElementException;",
                        String::new(),
                    );
                    return Some(Value::Obj(0));
                }
            },
            "firstEntry" => match pairs.first() {
                Some((k, _)) => {
                    let key = *k;
                    Some(self.alloc_map_entry(recv, key))
                }
                None => Some(Value::Obj(0)),
            },
            "lastEntry" => match pairs.last() {
                Some((k, _)) => {
                    let key = *k;
                    Some(self.alloc_map_entry(recv, key))
                }
                None => Some(Value::Obj(0)),
            },
            "comparator" => Some(Value::Obj(0)),
            "keySet" => {
                self.objects.push(HleObject::MapKeys(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "values" => {
                self.objects.push(HleObject::MapValues(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "entrySet" => {
                self.objects.push(HleObject::MapEntries(recv));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "clone" => {
                self.objects.push(HleObject::TreeMap(pairs.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        if let HleObject::TreeMap(p) = &mut self.objects[slot] {
            *p = pairs;
        }
        result
    }

    /// The map views (`keySet` / `values` / `entrySet` results):
    /// read operations delegate to the backing map; `clear` and the
    /// key view's `remove` write through, as Android's views do.
    fn invoke_map_view(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let (flavor, map) = match &self.objects[slot] {
            HleObject::MapKeys(m) => (0, *m),
            HleObject::MapValues(m) => (1, *m),
            HleObject::MapEntries(m) => (2, *m),
            _ => return None,
        };
        let pairs = self.map_pairs(map)?;
        match name {
            "size" => Some(Value::Int(pairs.len() as i32)),
            "isEmpty" => Some(Value::Int(if pairs.is_empty() { 1 } else { 0 })),
            "contains" => {
                let target = *args.get(1)?;
                let found = match flavor {
                    0 => pairs.iter().any(|(k, _)| self.values_equal(*k, target)),
                    1 => pairs.iter().any(|(_, v)| self.values_equal(*v, target)),
                    _ => match self.obj_slot(target) {
                        Some(ts) => match &self.objects[ts] {
                            HleObject::MapEntry { key, .. } => {
                                let key = *key;
                                let entry_val = self.entry_value(target);
                                match pairs.iter().find(|(k, _)| {
                                    self.values_equal(*k, key)
                                }) {
                                    Some((_, v)) => self.values_equal(*v, entry_val),
                                    None => false,
                                }
                            }
                            _ => false,
                        },
                        None => false,
                    },
                };
                Some(Value::Int(if found { 1 } else { 0 }))
            }
            "iterator" => {
                let source = match flavor {
                    0 => IterSource::MapKeysOf(map),
                    1 => IterSource::MapValuesOf(map),
                    _ => IterSource::MapEntriesOf(map),
                };
                Some(self.alloc_iterator(source))
            }
            "toArray" => {
                let elems = self.collection_elements(recv)?;
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/Object;".to_string()),
                ))
            }
            "clear" => {
                if let Some(ms) = self.obj_slot(map) {
                    if let HleObject::HashMap(p) = &mut self.objects[ms] {
                        p.clear();
                    }
                }
                Some(Value::Int(0))
            }
            "remove" => {
                let target = *args.get(1)?;
                let pos = match flavor {
                    0 => pairs.iter().position(|(k, _)| self.values_equal(*k, target)),
                    1 => pairs.iter().position(|(_, v)| self.values_equal(*v, target)),
                    _ => None,
                };
                match pos {
                    Some(i) => {
                        if let Some(ms) = self.obj_slot(map) {
                            if let HleObject::HashMap(p) = &mut self.objects[ms] {
                                if i < p.len() {
                                    p.remove(i);
                                }
                            }
                        }
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            _ => None,
        }
    }

    /// The current value of a `MapEntry` handle (Obj(0) when its key
    /// has left the map or `v` is not an entry).
    fn entry_value(&self, v: Value) -> Value {
        let Some(slot) = self.obj_slot(v) else {
            return Value::Obj(0);
        };
        match &self.objects[slot] {
            HleObject::MapEntry { map, key } => {
                self.map_get(*map, *key).unwrap_or(Value::Obj(0))
            }
            _ => Value::Obj(0),
        }
    }

    fn invoke_map_entry(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let slot = self.obj_slot(recv)?;
        let (map, key) = match &self.objects[slot] {
            HleObject::MapEntry { map, key } => (*map, *key),
            _ => return None,
        };
        match method.name.as_str() {
            "getKey" => Some(key),
            "getValue" => Some(self.map_get(map, key).unwrap_or(Value::Obj(0))),
            "setValue" => {
                let val = *args.get(1)?;
                let old = self.map_get(map, key).unwrap_or(Value::Obj(0));
                let pos = self
                    .map_pairs(map)
                    .and_then(|ps| {
                        ps.iter()
                            .position(|(k, _)| self.values_equal(*k, key))
                    });
                if let Some(ms) = self.obj_slot(map) {
                    if let HleObject::HashMap(p) = &mut self.objects[ms] {
                        match pos {
                            Some(i) => p[i].1 = val,
                            None => p.push((key, val)),
                        }
                    }
                }
                Some(old)
            }
            _ => None,
        }
    }

    /// Iterator state: the element count of the source's *live*
    /// backing store.
    fn iter_len(&self, source: IterSource) -> usize {
        let backing = source.backing();
        let Some(slot) = self.obj_slot(backing) else {
            return 0;
        };
        match &self.objects[slot] {
            HleObject::ArrayList(e) | HleObject::HashSet(e) | HleObject::LinkedList(e) => {
                e.len()
            }
            HleObject::ArrayBackedList(arr) => {
                self.array_len(*arr).unwrap_or(0) as usize
            }
            HleObject::HashMap(p) | HleObject::TreeMap(p) => p.len(),
            _ => 0,
        }
    }

    /// Element `idx` of an iterator source; map entries allocate a
    /// fresh live `MapEntry` handle.
    fn iter_elem(&mut self, source: IterSource, idx: usize) -> Option<Value> {
        let backing = source.backing();
        match source {
            IterSource::ListOf(_) | IterSource::LinkedListOf(_) | IterSource::SetOf(_) => {
                match &self.objects[self.obj_slot(backing)?] {
                    HleObject::ArrayList(e)
                    | HleObject::HashSet(e)
                    | HleObject::LinkedList(e) => e.get(idx).copied(),
                    HleObject::ArrayBackedList(arr) => {
                        self.array_get(*arr, idx as i32)
                    }
                    _ => None,
                }
            }
            IterSource::MapKeysOf(_) => {
                self.map_pairs(backing)?.get(idx).map(|(k, _)| *k)
            }
            IterSource::MapValuesOf(_) => {
                self.map_pairs(backing)?.get(idx).map(|(_, v)| *v)
            }
            IterSource::MapEntriesOf(_) => {
                let key = self.map_pairs(backing)?.get(idx).map(|(k, _)| *k)?;
                Some(self.alloc_map_entry(backing, key))
            }
        }
    }

    /// Remove element/pair `idx` from an iterator source's backing.
    fn iter_remove(&mut self, source: IterSource, idx: usize) {
        let backing = source.backing();
        let Some(slot) = self.obj_slot(backing) else {
            return;
        };
        match &mut self.objects[slot] {
            HleObject::ArrayList(e) | HleObject::HashSet(e) | HleObject::LinkedList(e) => {
                if idx < e.len() {
                    e.remove(idx);
                }
            }
            HleObject::HashMap(p) | HleObject::TreeMap(p) => {
                if idx < p.len() {
                    p.remove(idx);
                }
            }
            _ => {}
        }
    }

    fn invoke_iterator(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let _ = args;
        let slot = self.obj_slot(recv)?;
        let (source, cursor, last_ret) = match &self.objects[slot] {
            HleObject::CollectionIter {
                source,
                cursor,
                last_ret,
            } => (*source, *cursor, *last_ret),
            _ => return None,
        };
        match method.name.as_str() {
            "hasNext" => Some(Value::Int(if cursor < self.iter_len(source) {
                1
            } else {
                0
            })),
            "next" => {
                if cursor >= self.iter_len(source) {
                    self.raise_exception(
                        "Ljava/util/NoSuchElementException;",
                        String::new(),
                    );
                    return Some(Value::Obj(0));
                }
                let elem = self.iter_elem(source, cursor)?;
                if let HleObject::CollectionIter {
                    cursor: c,
                    last_ret: lr,
                    ..
                } = &mut self.objects[slot]
                {
                    *lr = Some(cursor);
                    *c = cursor + 1;
                }
                Some(elem)
            }
            "remove" => {
                // The Arrays.asList view's iterator cannot remove
                // (fixed-size list) — real Java throws
                // UnsupportedOperationException (milestone 15).
                if self.obj_slot(source.backing()).is_some_and(|s| {
                    matches!(self.objects[s], HleObject::ArrayBackedList(_))
                }) {
                    self.raise_exception(
                        "Ljava/lang/UnsupportedOperationException;",
                        String::new(),
                    );
                    return Some(Value::Int(0));
                }
                match last_ret {
                    None => {
                        self.raise_exception(
                            "Ljava/lang/IllegalStateException;",
                            String::new(),
                        );
                    }
                    Some(idx) => {
                        self.iter_remove(source, idx);
                        if let HleObject::CollectionIter {
                            cursor: c,
                            last_ret: lr,
                            ..
                        } = &mut self.objects[slot]
                        {
                            *c = idx;
                            *lr = None;
                        }
                    }
                }
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// The `java.lang` wrapper classes (fork milestone 11):
    /// `Integer`, `Long`, `Double`, `Float`, `Boolean`,
    /// `Character`, `Byte`, `Short` — constructors, `valueOf`,
    /// the `parse*` statics (with catchable
    /// `NumberFormatException`s), `toString` statics, and the
    /// `Number` instance accessors on boxed objects.
    fn try_invoke_boxed(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();
        let params = &method.proto.parameters;
        if !is_wrapper_class(class) && class != "Ljava/lang/Number;" {
            return None;
        }

        if name == "<init>" {
            let recv = *args.first()?;
            let boxed = match (class, params.first().map(|s| s.as_str())) {
                ("Ljava/lang/Integer;", Some("I")) => {
                    BoxedValue::Int(args.get(1)?.as_int())
                }
                ("Ljava/lang/Long;", Some("J")) => {
                    BoxedValue::Long(wide_pair(args, 1))
                }
                ("Ljava/lang/Double;", Some("D")) => BoxedValue::Double(
                    f64::from_bits(wide_pair(args, 1) as u64),
                ),
                ("Ljava/lang/Float;", Some("F")) => BoxedValue::Float(
                    f32::from_bits(args.get(1)?.as_int() as u32),
                ),
                ("Ljava/lang/Boolean;", Some("Z")) => {
                    BoxedValue::Bool(args.get(1)?.as_int() != 0)
                }
                ("Ljava/lang/Character;", Some("C")) => {
                    BoxedValue::Char(args.get(1)?.as_int() as u16)
                }
                ("Ljava/lang/Byte;", Some("B")) => {
                    BoxedValue::Byte(args.get(1)?.as_int() as i8)
                }
                ("Ljava/lang/Short;", Some("S")) => {
                    BoxedValue::Short(args.get(1)?.as_int() as i16)
                }
                ("Ljava/lang/Integer;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Int(self.parse_int_or_throw(&s, 10))
                }
                ("Ljava/lang/Long;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Long(self.parse_long_or_throw(&s, 10))
                }
                ("Ljava/lang/Double;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Double(self.parse_double_or_throw(&s))
                }
                ("Ljava/lang/Float;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Float(self.parse_float_or_throw(&s))
                }
                ("Ljava/lang/Boolean;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Bool(s.eq_ignore_ascii_case("true"))
                }
                ("Ljava/lang/Byte;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Byte(self.parse_int_or_throw(&s, 10) as i8)
                }
                ("Ljava/lang/Short;", Some("Ljava/lang/String;")) => {
                    let s = self.string_content(*args.get(1)?)?;
                    BoxedValue::Short(self.parse_int_or_throw(&s, 10) as i16)
                }
                _ => return None,
            };
            return if self.convert_exact_instance(recv, class, HleObject::Boxed(boxed)) {
                Some(Value::Int(0))
            } else {
                None
            };
        }

        // Statics.
        match name {
            "valueOf" => {
                let boxed = match (class, params.first().map(|s| s.as_str())) {
                    ("Ljava/lang/Integer;", Some("I")) => {
                        BoxedValue::Int(args.first()?.as_int())
                    }
                    ("Ljava/lang/Integer;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        let radix = if params.len() > 1 {
                            args.get(1)?.as_int() as u32
                        } else {
                            10
                        };
                        BoxedValue::Int(self.parse_int_or_throw(&s, radix))
                    }
                    ("Ljava/lang/Long;", Some("J")) => {
                        BoxedValue::Long(wide_pair(args, 0))
                    }
                    ("Ljava/lang/Long;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        let radix = if params.len() > 1 {
                            args.get(1)?.as_int() as u32
                        } else {
                            10
                        };
                        BoxedValue::Long(self.parse_long_or_throw(&s, radix))
                    }
                    ("Ljava/lang/Double;", Some("D")) => BoxedValue::Double(
                        f64::from_bits(wide_pair(args, 0) as u64),
                    ),
                    ("Ljava/lang/Double;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        BoxedValue::Double(self.parse_double_or_throw(&s))
                    }
                    ("Ljava/lang/Float;", Some("F")) => BoxedValue::Float(
                        f32::from_bits(args.first()?.as_int() as u32),
                    ),
                    ("Ljava/lang/Float;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        BoxedValue::Float(self.parse_float_or_throw(&s))
                    }
                    ("Ljava/lang/Boolean;", Some("Z")) => {
                        BoxedValue::Bool(args.first()?.as_int() != 0)
                    }
                    ("Ljava/lang/Boolean;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        BoxedValue::Bool(s.eq_ignore_ascii_case("true"))
                    }
                    ("Ljava/lang/Character;", Some("C")) => {
                        BoxedValue::Char(args.first()?.as_int() as u16)
                    }
                    ("Ljava/lang/Byte;", Some("B")) => {
                        BoxedValue::Byte(args.first()?.as_int() as i8)
                    }
                    ("Ljava/lang/Byte;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        BoxedValue::Byte(self.parse_int_or_throw(&s, 10) as i8)
                    }
                    ("Ljava/lang/Short;", Some("S")) => {
                        BoxedValue::Short(args.first()?.as_int() as i16)
                    }
                    ("Ljava/lang/Short;", Some("Ljava/lang/String;")) => {
                        let s = self.string_content(*args.first()?)?;
                        BoxedValue::Short(self.parse_int_or_throw(&s, 10) as i16)
                    }
                    _ => return None,
                };
                return Some(self.alloc_boxed(boxed));
            }
            "parseInt" => {
                let s = self.string_content(*args.first()?)?;
                let radix = if params.len() > 1 {
                    args.get(1)?.as_int() as u32
                } else {
                    10
                };
                return Some(Value::Int(self.parse_int_or_throw(&s, radix)));
            }
            "parseLong" => {
                let s = self.string_content(*args.first()?)?;
                let radix = if params.len() > 1 {
                    args.get(1)?.as_int() as u32
                } else {
                    10
                };
                return Some(Value::Wide(self.parse_long_or_throw(&s, radix)));
            }
            "parseDouble" => {
                let s = self.string_content(*args.first()?)?;
                return Some(Value::Wide(
                    self.parse_double_or_throw(&s).to_bits() as i64,
                ));
            }
            "parseFloat" => {
                let s = self.string_content(*args.first()?)?;
                return Some(Value::Int(
                    self.parse_float_or_throw(&s).to_bits() as i32,
                ));
            }
            "parseBoolean" => {
                let s = self.string_content(*args.first()?)?;
                return Some(Value::Int(if s.eq_ignore_ascii_case("true") {
                    1
                } else {
                    0
                }));
            }
            "parseByte" => {
                let s = self.string_content(*args.first()?)?;
                let radix = if params.len() > 1 {
                    args.get(1)?.as_int() as u32
                } else {
                    10
                };
                let n = self.parse_int_or_throw(&s, radix);
                if !(i8::MIN as i32..=i8::MAX as i32).contains(&n) {
                    self.raise_number_format(&s);
                    return Some(Value::Int(0));
                }
                return Some(Value::Int(n));
            }
            "parseShort" => {
                let s = self.string_content(*args.first()?)?;
                let radix = if params.len() > 1 {
                    args.get(1)?.as_int() as u32
                } else {
                    10
                };
                let n = self.parse_int_or_throw(&s, radix);
                if !(i16::MIN as i32..=i16::MAX as i32).contains(&n) {
                    self.raise_number_format(&s);
                    return Some(Value::Int(0));
                }
                return Some(Value::Int(n));
            }
            "toString" if !params.is_empty() => {
                // The static overloads: toString(int), toString(int,int),
                // toString(long), toString(double), toString(boolean)…
                let text = match (class, params.first().map(|s| s.as_str())) {
                    ("Ljava/lang/Integer;", Some("I")) => {
                        let v = args.first()?.as_int();
                        if params.len() > 1 {
                            radix_string(v as i64, args.get(1)?.as_int() as u32)
                        } else {
                            v.to_string()
                        }
                    }
                    ("Ljava/lang/Long;", Some("J")) => {
                        let v = wide_pair(args, 0);
                        if params.len() > 1 {
                            radix_string(v, args.get(2)?.as_int() as u32)
                        } else {
                            v.to_string()
                        }
                    }
                    ("Ljava/lang/Double;", Some("D")) => {
                        java_double_string(f64::from_bits(wide_pair(args, 0) as u64))
                    }
                    ("Ljava/lang/Float;", Some("F")) => java_float_string(
                        f32::from_bits(args.first()?.as_int() as u32),
                    ),
                    ("Ljava/lang/Boolean;", Some("Z")) => {
                        bool_text(args.first()?.as_int())
                    }
                    ("Ljava/lang/Character;", Some("C")) => {
                        char_text(args.first()?.as_int())
                    }
                    ("Ljava/lang/Byte;", Some("B")) => {
                        (args.first()?.as_int() as i8).to_string()
                    }
                    ("Ljava/lang/Short;", Some("S")) => {
                        (args.first()?.as_int() as i16).to_string()
                    }
                    _ => return None,
                };
                return Some(self.alloc_string(text));
            }
            "toHexString" | "toOctalString" | "toBinaryString" => {
                let radix = match name {
                    "toHexString" => 16,
                    "toOctalString" => 8,
                    _ => 2,
                };
                let text = match (class, params.first().map(|s| s.as_str())) {
                    ("Ljava/lang/Integer;", Some("I")) => {
                        let v = args.first()?.as_int() as u32 as u64;
                        radix_string_unsigned(v, radix)
                    }
                    ("Ljava/lang/Long;", Some("J")) => {
                        radix_string_unsigned(wide_pair(args, 0) as u64, radix)
                    }
                    _ => return None,
                };
                return Some(self.alloc_string(text));
            }
            _ => {}
        }

        // Instance methods on a boxed receiver (also reached through
        // `java.lang.Number` references).
        let recv = *args.first()?;
        let b = self.boxed(recv)?;
        match name {
            "intValue" => Some(Value::Int(b.as_int())),
            "longValue" => Some(Value::Wide(b.as_long())),
            "doubleValue" => Some(Value::Wide(b.as_double().to_bits() as i64)),
            "floatValue" => Some(Value::Int(b.as_float().to_bits() as i32)),
            "byteValue" => Some(Value::Int(b.as_int() as i8 as i32)),
            "shortValue" => Some(Value::Int(b.as_int() as i16 as i32)),
            "charValue" => Some(Value::Int(match b {
                BoxedValue::Char(c) => c as i32,
                _ => b.as_int(),
            })),
            "booleanValue" => Some(Value::Int(match b {
                BoxedValue::Bool(v) => {
                    if v {
                        1
                    } else {
                        0
                    }
                }
                _ => 0,
            })),
            "toString" => Some(self.alloc_string(b.java_string())),
            "hashCode" => Some(Value::Int(b.java_hash())),
            "equals" => {
                let other = args.get(1).copied().unwrap_or(Value::Obj(0));
                Some(Value::Int(if self.values_equal(recv, other) {
                    1
                } else {
                    0
                }))
            }
            "compareTo" => {
                let other = self.boxed(*args.get(1)?)?;
                let ord = boxed_compare(b, other);
                Some(Value::Int(ord))
            }
            _ => None,
        }
    }

    /// Record a `NumberFormatException` for `input` and return
    /// `None` so the caller can bail with `?` after raising.
    fn raise_number_format(&mut self, input: &str) -> Option<()> {
        self.raise_exception(
            "Ljava/lang/NumberFormatException;",
            format!("For input string: \"{input}\""),
        );
        None
    }

    /// Parse-or-raise helpers: on malformed input they record the
    /// `NumberFormatException` in `pending_throw` and return a dummy
    /// zero — the interpreter dispatches the exception before the
    /// value is ever observed (the same contract `String.charAt`
    /// uses for its out-of-range return).
    fn parse_int_or_throw(&mut self, s: &str, radix: u32) -> i32 {
        match parse_java_long(s, radix) {
            Ok(v) if v >= i32::MIN as i64 && v <= i32::MAX as i64 => v as i32,
            _ => {
                self.raise_number_format(s);
                0
            }
        }
    }

    fn parse_long_or_throw(&mut self, s: &str, radix: u32) -> i64 {
        match parse_java_long(s, radix) {
            Ok(v) => v,
            Err(()) => {
                self.raise_number_format(s);
                0
            }
        }
    }

    fn parse_double_or_throw(&mut self, s: &str) -> f64 {
        match parse_java_double(s) {
            Ok(v) => v,
            Err(()) => {
                self.raise_number_format(s);
                0.0
            }
        }
    }

    fn parse_float_or_throw(&mut self, s: &str) -> f32 {
        match parse_java_double(s) {
            Ok(v) => v as f32,
            Err(()) => {
                self.raise_number_format(s);
                0.0
            }
        }
    }

    /// `java.lang.Math` (fork milestone 11): the static numeric
    /// surface ordinary code uses. NaN/±0 semantics follow the Java
    /// contracts (Math.max propagates NaN, unlike Rust's `f64::max`).
    fn try_invoke_math(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.class != "Ljava/lang/Math;" {
            return None;
        }
        let name = method.name.as_str();
        let p0 = method.proto.parameters.first().map(|s| s.as_str());
        let int1 = |args: &[Value]| args.first().map(|v| v.as_int());
        let dbl1 = |args: &[Value]| f64::from_bits(wide_pair(args, 0) as u64);
        let dbl2 = |args: &[Value]| f64::from_bits(wide_pair(args, 2) as u64);
        match (name, p0) {
            ("abs", Some("I")) => Some(Value::Int(int1(args)?.wrapping_abs())),
            ("abs", Some("J")) => Some(Value::Wide(wide_pair(args, 0).wrapping_abs())),
            ("abs", Some("F")) => {
                let f = f32::from_bits(int1(args)? as u32);
                Some(Value::Int(f.abs().to_bits() as i32))
            }
            ("abs", Some("D")) => {
                Some(Value::Wide(dbl1(args).abs().to_bits() as i64))
            }
            ("max", Some("I")) | ("min", Some("I")) => {
                let (a, b) = (int1(args)?, args.get(1)?.as_int());
                Some(Value::Int(if name == "max" { a.max(b) } else { a.min(b) }))
            }
            ("max", Some("J")) | ("min", Some("J")) => {
                let (a, b) = (wide_pair(args, 0), wide_pair(args, 2));
                Some(Value::Wide(if name == "max" {
                    a.max(b)
                } else {
                    a.min(b)
                }))
            }
            ("max", Some("F")) | ("min", Some("F")) => {
                let a = f32::from_bits(int1(args)? as u32);
                let b = f32::from_bits(args.get(1)?.as_int() as u32);
                let r = java_max_f32(a, b, name == "max");
                Some(Value::Int(r.to_bits() as i32))
            }
            ("max", Some("D")) | ("min", Some("D")) => {
                let r = java_max_f64(dbl1(args), dbl2(args), name == "max");
                Some(Value::Wide(r.to_bits() as i64))
            }
            ("floor", Some("D")) => {
                Some(Value::Wide(dbl1(args).floor().to_bits() as i64))
            }
            ("ceil", Some("D")) => {
                Some(Value::Wide(dbl1(args).ceil().to_bits() as i64))
            }
            ("rint", Some("D")) => {
                // Round-half-to-even on the exact value: Rust's
                // `round_ties_even` is exactly Java's rint.
                Some(Value::Wide(
                    dbl1(args).round_ties_even().to_bits() as i64,
                ))
            }
            ("round", Some("F")) => {
                let f = f32::from_bits(int1(args)? as u32) as f64;
                Some(Value::Int(java_round(f) as i32))
            }
            ("round", Some("D")) => Some(Value::Wide(java_round(dbl1(args)))),
            ("sqrt", Some("D")) => {
                Some(Value::Wide(dbl1(args).sqrt().to_bits() as i64))
            }
            // The transcendental family (fork milestone 14): Rust's
            // f64 intrinsics are the platform libm, well inside the
            // 1-ulp freedom the Java contracts allow.
            ("cbrt", Some("D")) => {
                Some(Value::Wide(dbl1(args).cbrt().to_bits() as i64))
            }
            ("exp", Some("D")) => {
                Some(Value::Wide(dbl1(args).exp().to_bits() as i64))
            }
            ("expm1", Some("D")) => {
                Some(Value::Wide(dbl1(args).exp_m1().to_bits() as i64))
            }
            ("log", Some("D")) => {
                Some(Value::Wide(dbl1(args).ln().to_bits() as i64))
            }
            ("log10", Some("D")) => {
                Some(Value::Wide(dbl1(args).log10().to_bits() as i64))
            }
            ("log1p", Some("D")) => {
                Some(Value::Wide(dbl1(args).ln_1p().to_bits() as i64))
            }
            ("sin", Some("D")) => {
                Some(Value::Wide(dbl1(args).sin().to_bits() as i64))
            }
            ("cos", Some("D")) => {
                Some(Value::Wide(dbl1(args).cos().to_bits() as i64))
            }
            ("tan", Some("D")) => {
                Some(Value::Wide(dbl1(args).tan().to_bits() as i64))
            }
            ("asin", Some("D")) => {
                Some(Value::Wide(dbl1(args).asin().to_bits() as i64))
            }
            ("acos", Some("D")) => {
                Some(Value::Wide(dbl1(args).acos().to_bits() as i64))
            }
            ("atan", Some("D")) => {
                Some(Value::Wide(dbl1(args).atan().to_bits() as i64))
            }
            ("atan2", Some("D")) => {
                // Java atan2(y, x): the first argument is y.
                Some(Value::Wide(
                    dbl1(args).atan2(dbl2(args)).to_bits() as i64,
                ))
            }
            ("sinh", Some("D")) => {
                Some(Value::Wide(dbl1(args).sinh().to_bits() as i64))
            }
            ("cosh", Some("D")) => {
                Some(Value::Wide(dbl1(args).cosh().to_bits() as i64))
            }
            ("tanh", Some("D")) => {
                Some(Value::Wide(dbl1(args).tanh().to_bits() as i64))
            }
            ("hypot", Some("D")) => {
                Some(Value::Wide(
                    dbl1(args).hypot(dbl2(args)).to_bits() as i64,
                ))
            }
            ("signum", Some("D")) => {
                let d = dbl1(args);
                let r = if d == 0.0 || d.is_nan() {
                    d
                } else if d > 0.0 {
                    1.0
                } else {
                    -1.0
                };
                Some(Value::Wide(r.to_bits() as i64))
            }
            ("signum", Some("F")) => {
                let f = f32::from_bits(int1(args)? as u32);
                let r = if f == 0.0 || f.is_nan() {
                    f
                } else if f > 0.0 {
                    1.0
                } else {
                    -1.0
                };
                Some(Value::Int(r.to_bits() as i32))
            }
            ("toRadians", Some("D")) => {
                Some(Value::Wide(dbl1(args).to_radians().to_bits() as i64))
            }
            ("toDegrees", Some("D")) => {
                Some(Value::Wide(dbl1(args).to_degrees().to_bits() as i64))
            }
            ("copySign", Some("D")) => {
                Some(Value::Wide(
                    dbl1(args).copysign(dbl2(args)).to_bits() as i64,
                ))
            }
            ("copySign", Some("F")) => {
                let a = f32::from_bits(int1(args)? as u32);
                let b = f32::from_bits(args.get(1)?.as_int() as u32);
                Some(Value::Int(a.copysign(b).to_bits() as i32))
            }
            // Exact arithmetic and floor division (fork milestone
            // 14): overflow and division by zero raise the same
            // catchable ArithmeticException the VM raises for
            // div/rem. MIN_VALUE / -1 wraps for floorDiv (the JDK
            // contract) instead of trapping.
            ("floorDiv", Some("I")) | ("floorMod", Some("I")) => {
                let (a, b) = (int1(args)?, args.get(1)?.as_int());
                if b == 0 {
                    self.raise_exception(
                        "Ljava/lang/ArithmeticException;",
                        "/ by zero".to_string(),
                    );
                    return Some(Value::Int(0));
                }
                let r = if name == "floorDiv" {
                    if a == i32::MIN && b == -1 {
                        i32::MIN
                    } else {
                        a.div_euclid(b)
                    }
                } else {
                    a.rem_euclid(b)
                };
                Some(Value::Int(r))
            }
            ("floorDiv", Some("J")) | ("floorMod", Some("J")) => {
                let (a, b) = (wide_pair(args, 0), wide_pair(args, 2));
                if b == 0 {
                    self.raise_exception(
                        "Ljava/lang/ArithmeticException;",
                        "/ by zero".to_string(),
                    );
                    return Some(Value::Wide(0));
                }
                let r = if name == "floorDiv" {
                    if a == i64::MIN && b == -1 {
                        i64::MIN
                    } else {
                        a.div_euclid(b)
                    }
                } else {
                    a.rem_euclid(b)
                };
                Some(Value::Wide(r))
            }
            ("addExact", Some("I"))
            | ("subtractExact", Some("I"))
            | ("multiplyExact", Some("I")) => {
                let (a, b) = (int1(args)?, args.get(1)?.as_int());
                let r = match name {
                    "addExact" => a.checked_add(b),
                    "subtractExact" => a.checked_sub(b),
                    _ => a.checked_mul(b),
                };
                match r {
                    Some(v) => Some(Value::Int(v)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/ArithmeticException;",
                            "integer overflow".to_string(),
                        );
                        Some(Value::Int(0))
                    }
                }
            }
            ("addExact", Some("J"))
            | ("subtractExact", Some("J"))
            | ("multiplyExact", Some("J")) => {
                let (a, b) = (wide_pair(args, 0), wide_pair(args, 2));
                let r = match name {
                    "addExact" => a.checked_add(b),
                    "subtractExact" => a.checked_sub(b),
                    _ => a.checked_mul(b),
                };
                match r {
                    Some(v) => Some(Value::Wide(v)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/ArithmeticException;",
                            "long overflow".to_string(),
                        );
                        Some(Value::Wide(0))
                    }
                }
            }
            ("negateExact", Some("I")) | ("incrementExact", Some("I")) | ("decrementExact", Some("I")) => {
                let a = int1(args)?;
                let r = match name {
                    "negateExact" => a.checked_neg(),
                    "incrementExact" => a.checked_add(1),
                    _ => a.checked_sub(1),
                };
                match r {
                    Some(v) => Some(Value::Int(v)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/ArithmeticException;",
                            "integer overflow".to_string(),
                        );
                        Some(Value::Int(0))
                    }
                }
            }
            ("negateExact", Some("J")) | ("incrementExact", Some("J")) | ("decrementExact", Some("J")) => {
                let a = wide_pair(args, 0);
                let r = match name {
                    "negateExact" => a.checked_neg(),
                    "incrementExact" => a.checked_add(1),
                    _ => a.checked_sub(1),
                };
                match r {
                    Some(v) => Some(Value::Wide(v)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/ArithmeticException;",
                            "long overflow".to_string(),
                        );
                        Some(Value::Wide(0))
                    }
                }
            }
            ("pow", Some("D")) => {
                Some(Value::Wide(dbl1(args).powf(dbl2(args)).to_bits() as i64))
            }
            ("random", None) => {
                // Deterministic splitmix64 sequence (documented):
                // valid [0, 1) doubles, reproducible across runs.
                self.math_random_state = self
                    .math_random_state
                    .wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.math_random_state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^= z >> 31;
                let d = (z >> 11) as f64 / (1u64 << 53) as f64;
                Some(Value::Wide(d.to_bits() as i64))
            }
            ("toIntExact", Some("J")) => {
                let v = wide_pair(args, 0);
                if v < i32::MIN as i64 || v > i32::MAX as i64 {
                    self.raise_exception(
                        "Ljava/lang/ArithmeticException;",
                        "integer overflow".to_string(),
                    );
                    return Some(Value::Int(0));
                }
                Some(Value::Int(v as i32))
            }
            _ => None,
        }
    }

    /// `java.util.Formatter` (fork milestone 11): the `format(...)`
    /// accumulator behind `String.format`. Only the no-arg and
    /// `Locale` constructors are materialised.
    fn try_invoke_formatter(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.class != "Ljava/util/Formatter;" {
            return None;
        }
        let name = method.name.as_str();
        let recv = *args.first()?;
        if name == "<init>" {
            if method.proto.parameters.is_empty()
                || method.proto.parameters.first().map(|s| s.as_str())
                    == Some("Ljava/util/Locale;")
            {
                return if self.convert_exact_instance(
                    recv,
                    "Ljava/util/Formatter;",
                    HleObject::Formatter(String::new()),
                ) {
                    Some(Value::Int(0))
                } else {
                    None
                };
            }
            return None;
        }
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::Formatter(_)) {
            return None;
        }
        match name {
            "format" => {
                let params = &method.proto.parameters;
                let (fmt, arr) = if params.first().map(|s| s.as_str())
                    == Some("Ljava/util/Locale;")
                {
                    (
                        self.string_content(*args.get(2)?)?,
                        *args.get(3)?,
                    )
                } else {
                    (
                        self.string_content(*args.get(1)?)?,
                        *args.get(2)?,
                    )
                };
                let fargs = self.array_elems(arr);
                let text = self.java_format(&fmt, &fargs);
                if let HleObject::Formatter(buf) = &mut self.objects[slot] {
                    buf.push_str(&text);
                }
                Some(recv)
            }
            "toString" => match &self.objects[slot] {
                HleObject::Formatter(buf) => Some(self.alloc_string(buf.clone())),
                _ => None,
            },
            "flush" => Some(recv),
            "close" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// The element values of an array object (empty for non-arrays):
    /// how varargs (`Object...`) reach `String.format`.
    fn array_elems(&self, v: Value) -> Vec<Value> {
        let Some(slot) = self.obj_slot(v) else {
            return Vec::new();
        };
        match &self.objects[slot] {
            HleObject::Array { elems, .. } => elems.clone(),
            _ => Vec::new(),
        }
    }

    /// Java's `printf`-style formatting (fork milestone 11), shared
    /// by `String.format` and `java.util.Formatter`. Supports the
    /// conversions ordinary code uses — `%s %d %f %e %g %x %o %c %b
    /// %h %% %n` — with argument indexes (`%2$s`), the `<` reuse
    /// flag, `- 0 + space ,` flags, width and precision. `%a`
    /// (hex float) and the date/time `%t*` family are *not*
    /// supported and raise `IllegalFormatException`, as do missing
    /// arguments. On error the exception is recorded in
    /// `pending_throw` and the text formatted so far is returned.
    pub fn java_format(&mut self, fmt: &str, fargs: &[Value]) -> String {
        let chars: Vec<char> = fmt.chars().collect();
        let mut out = String::new();
        let mut i = 0usize;
        let mut ordinary = 0usize; // next implicit argument index
        let mut last_used: Option<usize> = None;
        while i < chars.len() {
            if chars[i] != '%' {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            i += 1;
            if i >= chars.len() {
                break;
            }
            // Explicit argument index: digits followed by '$'.
            let mut arg_idx: Option<usize> = None;
            {
                let mut j = i;
                let mut num = String::new();
                while j < chars.len() && chars[j].is_ascii_digit() {
                    num.push(chars[j]);
                    j += 1;
                }
                if j < chars.len() && chars[j] == '$' && !num.is_empty() {
                    arg_idx = num.parse::<usize>().ok().map(|n| n.saturating_sub(1));
                    i = j + 1;
                }
            }
            // Flags.
            let mut flags = String::new();
            while i < chars.len()
                && matches!(chars[i], '-' | '+' | ' ' | '0' | ',' | '(' | '<' | '#')
            {
                flags.push(chars[i]);
                i += 1;
            }
            let reuse_prev = flags.contains('<');
            // Width.
            let mut width = String::new();
            while i < chars.len() && chars[i].is_ascii_digit() {
                width.push(chars[i]);
                i += 1;
            }
            // Precision.
            let mut precision: Option<usize> = None;
            if i < chars.len() && chars[i] == '.' {
                i += 1;
                let mut p = String::new();
                while i < chars.len() && chars[i].is_ascii_digit() {
                    p.push(chars[i]);
                    i += 1;
                }
                precision = p.parse::<usize>().ok();
            }
            if i >= chars.len() {
                break;
            }
            let conv = chars[i];
            i += 1;
            if conv == '%' {
                out.push('%');
                continue;
            }
            if conv == 'n' {
                out.push('\n');
                continue;
            }
            let idx = if reuse_prev {
                match last_used {
                    Some(u) => u,
                    None => {
                        self.raise_exception(
                            "Ljava/util/IllegalFormatException;",
                            "missing previous argument for '<' flag".to_string(),
                        );
                        return out;
                    }
                }
            } else if let Some(ai) = arg_idx {
                ai
            } else {
                let u = ordinary;
                ordinary += 1;
                u
            };
            last_used = Some(idx);
            let Some(arg) = fargs.get(idx).copied() else {
                self.raise_exception(
                    "Ljava/util/IllegalFormatException;",
                    format!("missing format argument at index {idx}"),
                );
                return out;
            };
            let width_n: usize = width.parse().unwrap_or(0);
            let piece = self.format_conversion(conv, arg, &flags, width_n, precision);
            let Some(piece) = piece else {
                return out; // exception already recorded
            };
            out.push_str(&piece);
        }
        out
    }

    /// One `%…` conversion for `java_format`. `None` (with an
    /// exception recorded) for unsupported conversions.
    fn format_conversion(
        &mut self,
        conv: char,
        arg: Value,
        flags: &str,
        width: usize,
        precision: Option<usize>,
    ) -> Option<String> {
        let left = flags.contains('-');
        let zero = flags.contains('0') && !left;
        let plus = flags.contains('+');
        let space = flags.contains(' ');
        let group = flags.contains(',');
        let raw: String = match conv {
            's' | 'S' => {
                let mut t = self.value_of_string(arg);
                if let Some(p) = precision {
                    t = t.chars().take(p).collect();
                }
                if conv == 'S' {
                    t = t.to_uppercase();
                }
                t
            }
            'd' => {
                let v = self.arg_as_long(arg)?;
                let mut digits = v.unsigned_abs().to_string();
                if group {
                    digits = group_digits(&digits);
                }
                let sign = if v < 0 {
                    "-"
                } else if plus {
                    "+"
                } else if space {
                    " "
                } else {
                    ""
                };
                return Some(pad_numeric(&format!("{sign}{digits}"), width, left, zero));
            }
            'o' | 'x' | 'X' => {
                let radix = if conv == 'o' { 8 } else { 16 };
                let bits = match self.boxed(arg) {
                    Some(BoxedValue::Long(v)) => v as u64,
                    _ => self.arg_as_long(arg)? as i32 as u32 as u64,
                };
                let mut t = radix_string_unsigned(bits, radix);
                if conv == 'X' {
                    t = t.to_uppercase();
                }
                return Some(pad_numeric(&t, width, left, zero));
            }
            'f' => {
                let v = self.arg_as_double(arg)?;
                if v.is_nan() {
                    "NaN".to_string()
                } else if v.is_infinite() {
                    if v > 0.0 {
                        "Infinity".to_string()
                    } else {
                        "-Infinity".to_string()
                    }
                } else {
                    let p = precision.unwrap_or(6);
                    let body = format!("{:.*}", p, v.abs());
                    let body = if group {
                        group_float_body(&body)
                    } else {
                        body
                    };
                    let sign = if v.is_sign_negative() {
                        "-"
                    } else if plus {
                        "+"
                    } else if space {
                        " "
                    } else {
                        ""
                    };
                    return Some(pad_numeric(
                        &format!("{sign}{body}"),
                        width,
                        left,
                        zero,
                    ));
                }
            }
            'e' | 'E' => {
                let v = self.arg_as_double(arg)?;
                if !v.is_finite() {
                    let t = if v.is_nan() {
                        "NaN".to_string()
                    } else if v > 0.0 {
                        "Infinity".to_string()
                    } else {
                        "-Infinity".to_string()
                    };
                    return Some(pad_numeric(&t, width, left, false));
                }
                let p = precision.unwrap_or(6);
                let rust = format!("{:.*e}", p, v);
                let t = java_sci_from_rust(&rust, conv == 'E');
                return Some(pad_numeric(&t, width, left, zero));
            }
            'g' | 'G' => {
                let v = self.arg_as_double(arg)?;
                if !v.is_finite() {
                    let t = if v.is_nan() {
                        "NaN".to_string()
                    } else if v > 0.0 {
                        "Infinity".to_string()
                    } else {
                        "-Infinity".to_string()
                    };
                    return Some(pad_numeric(&t, width, left, false));
                }
                let p = precision.unwrap_or(6).max(1);
                let t = java_g_format(v, p, conv == 'G');
                return Some(pad_numeric(&t, width, left, zero));
            }
            'c' | 'C' => {
                let code = match self.boxed(arg) {
                    Some(BoxedValue::Char(c)) => c as i32,
                    _ => self.arg_as_long(arg)? as i32,
                };
                let mut t = char_text(code);
                if conv == 'C' {
                    t = t.to_uppercase();
                }
                t
            }
            'b' | 'B' => {
                let t = match arg {
                    Value::Obj(0) => "false",
                    _ => match self.boxed(arg) {
                        Some(BoxedValue::Bool(b)) => {
                            if b {
                                "true"
                            } else {
                                "false"
                            }
                        }
                        _ => "true",
                    },
                };
                let mut t = t.to_string();
                if conv == 'B' {
                    t = t.to_uppercase();
                }
                t
            }
            'h' | 'H' => {
                let mut t = format!("{:x}", self.value_hash(arg));
                if conv == 'H' {
                    t = t.to_uppercase();
                }
                t
            }
            _ => {
                self.raise_exception(
                    "Ljava/util/IllegalFormatException;",
                    format!("unsupported format conversion '%{conv}'"),
                );
                return None;
            }
        };
        Some(pad_str(&raw, width, left))
    }

    /// A format argument read as a `long` (ints widen, boxed values
    /// unbox). `None` with an `IllegalFormatException` recorded for
    /// non-numeric arguments.
    fn arg_as_long(&mut self, arg: Value) -> Option<i64> {
        match arg {
            Value::Int(n) => Some(n as i64),
            Value::Wide(w) => Some(w),
            Value::Obj(_) => match self.boxed(arg) {
                Some(b) => Some(b.as_long()),
                None => {
                    self.raise_exception(
                        "Ljava/util/IllegalFormatException;",
                        "argument is not a number".to_string(),
                    );
                    None
                }
            },
        }
    }

    /// A format argument read as a `double`.
    fn arg_as_double(&mut self, arg: Value) -> Option<f64> {
        match arg {
            Value::Int(n) => Some(n as f64),
            Value::Wide(w) => Some(f64::from_bits(w as u64)),
            Value::Obj(_) => match self.boxed(arg) {
                Some(b) => Some(b.as_double()),
                None => {
                    self.raise_exception(
                        "Ljava/util/IllegalFormatException;",
                        "argument is not a number".to_string(),
                    );
                    None
                }
            },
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
            | "Ljava/lang/ArrayStoreException;"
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
/// The path of a hierarchical URI string (`scheme://auth/path`),
/// without the query/fragment. `None` for opaque URIs.
fn uri_path(text: &str) -> Option<String> {
    let rest = text.split_once("://")?.1;
    let path_start = rest.find('/')?;
    let path = &rest[path_start..];
    let end = path
        .find(['?', '#'])
        .unwrap_or(path.len());
    Some(path[..end].to_string())
}

/// The host of a hierarchical URI string's authority
/// (`scheme://user@host:port/path`), without userinfo/port.
fn uri_host(text: &str) -> Option<String> {
    let rest = text.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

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

/// Byte index of the char that starts at UTF-16 unit offset
/// `unit_idx` in `s`; `s.len()` when `unit_idx` is the end offset;
/// `None` when the offset is negative, past the end, or splits a
/// surrogate pair. The `StringBuilder` range editors (insert /
/// delete / replace / setCharAt, fork milestone 14) address the
/// buffer in UTF-16 units like Java but mutate the UTF-8 `String`.
fn utf16_byte_index(s: &str, unit_idx: i32) -> Option<usize> {
    if unit_idx < 0 {
        return None;
    }
    let mut units = 0i32;
    for (byte, ch) in s.char_indices() {
        if units == unit_idx {
            return Some(byte);
        }
        units += ch.len_utf16() as i32;
        if units > unit_idx {
            return None;
        }
    }
    if units == unit_idx {
        Some(s.len())
    } else {
        None
    }
}

/// First index of `needle` in `hay` at or after `start`.
fn find_units(hay: &[u16], needle: &[u16], start: usize) -> Option<usize> {
    if needle.is_empty() || start > hay.len() {
        return None;
    }
    (start..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// Last index of `needle` in `hay` at or before `start`.
fn rfind_units(hay: &[u16], needle: &[u16], start: usize) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let hi = start.min(hay.len() - needle.len());
    (0..=hi)
        .rev()
        .find(|&i| &hay[i..i + needle.len()] == needle)
}

/// Java `String.compareTo` over UTF-16 units: first differing
/// unit difference, else the length difference.
fn compare_units(a: &[u16], b: &[u16]) -> i32 {
    let n = a.len().min(b.len());
    for i in 0..n {
        if a[i] != b[i] {
            return a[i] as i32 - b[i] as i32;
        }
    }
    a.len() as i32 - b.len() as i32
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

/// Method-reference classes the milestone-11 collection dispatch
/// answers for: the concrete classes plus the interfaces javac
/// emits references through (`List<String> l = new ArrayList<>()`
/// invokes on `Ljava/util/List;`).
/// Insert `(key, val)` into a sorted pair vector (the `TreeMap`
/// storage shape), replacing the value of an equal key. Returns the
/// previous value, as `Map.put` does. The comparator is
/// `HleHost::natural_cmp` at every call site.
fn tree_map_insert(
    pairs: &mut Vec<(Value, Value)>,
    cmp: impl Fn(Value, Value) -> std::cmp::Ordering,
    key: Value,
    val: Value,
) -> Option<Value> {
    match pairs.binary_search_by(|(k, _)| cmp(*k, key)) {
        Ok(i) => Some(std::mem::replace(&mut pairs[i].1, val)),
        Err(i) => {
            pairs.insert(i, (key, val));
            None
        }
    }
}

/// Find `key` in a sorted pair vector; `Ok(i)` is the pair index,
/// `Err(i)` the sorted insertion point.
fn tree_map_find(
    pairs: &[(Value, Value)],
    cmp: impl Fn(Value, Value) -> std::cmp::Ordering,
    key: Value,
) -> Result<usize, usize> {
    pairs.binary_search_by(|(k, _)| cmp(*k, key))
}

fn is_collection_ref_class(class: &str) -> bool {
    matches!(
        class,
        "Ljava/util/ArrayList;"
            | "Ljava/util/HashMap;"
            | "Ljava/util/HashSet;"
            | "Ljava/util/LinkedList;"
            | "Ljava/util/TreeMap;"
            | "Ljava/util/List;"
            | "Ljava/util/Deque;"
            | "Ljava/util/Queue;"
            | "Ljava/util/Collection;"
            | "Ljava/util/Map;"
            | "Ljava/util/SortedMap;"
            | "Ljava/util/NavigableMap;"
            | "Ljava/util/Set;"
            | "Ljava/util/SortedSet;"
            | "Ljava/util/NavigableSet;"
            | "Ljava/util/Iterator;"
            | "Ljava/util/Iterable;"
            | "Ljava/util/Map$Entry;"
            | "Ljava/util/AbstractList;"
            | "Ljava/util/AbstractCollection;"
            | "Ljava/util/AbstractMap;"
            | "Ljava/util/AbstractSet;"
            | "Ljava/lang/Iterable;"
    )
}

/// The eight `java.lang` primitive wrapper classes.
fn is_wrapper_class(class: &str) -> bool {
    matches!(
        class,
        "Ljava/lang/Integer;"
            | "Ljava/lang/Long;"
            | "Ljava/lang/Double;"
            | "Ljava/lang/Float;"
            | "Ljava/lang/Boolean;"
            | "Ljava/lang/Character;"
            | "Ljava/lang/Byte;"
            | "Ljava/lang/Short;"
    )
}

/// `java.lang.Double.toString` shape (fork milestone 11): the
/// shortest decimal that round-trips, plain notation for
/// magnitudes in [1e-3, 1e7), scientific (`1.0E7`, `5.0E-4`)
/// outside it. Rust's `Display` supplies the shortest digits but
/// never uses exponents and drops the trailing `.0`; both are
/// fixed up here. (Digit selection itself is Ryu/Grisu in both
/// runtimes, so the digits agree; only the notation differs.)
pub fn java_double_string(d: f64) -> String {
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if d == 0.0 {
        return if d.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let a = d.abs();
    if (1e-3..1e7).contains(&a) {
        let t = format!("{d}");
        if t.contains('.') || t.contains('e') || t.contains("inf") {
            t
        } else {
            format!("{t}.0")
        }
    } else {
        java_sci_from_rust(&format!("{d:e}"), true)
    }
}

/// `java.lang.Float.toString` shape; same rules as the double
/// form with `f32` digits.
pub fn java_float_string(f: f32) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let a = f.abs();
    if (1e-3..1e7).contains(&a) {
        let t = format!("{f}");
        if t.contains('.') || t.contains('e') || t.contains("inf") {
            t
        } else {
            format!("{t}.0")
        }
    } else {
        java_sci_from_rust(&format!("{f:e}"), true)
    }
}

/// Convert a Rust scientific-notation string (`-1.234e7`,
/// `5e-4`) to Java's (`-1.234E7`, `5.0E-4`): capital E, no `+`,
/// and a `.0` on an integral mantissa.
fn java_sci_from_rust(rust: &str, upper: bool) -> String {
    let (mant, exp) = match rust.split_once('e') {
        Some((m, e)) => (m.to_string(), e),
        None => return rust.to_string(),
    };
    let mant = if mant.contains('.') {
        mant
    } else {
        format!("{mant}.0")
    };
    let e: i32 = exp.parse().unwrap_or(0);
    format!("{}{}{}", mant, if upper { 'E' } else { 'e' }, e)
}

/// Java `%g`: `precision` significant digits, plain notation when
/// the decimal exponent is in [-4, precision), scientific
/// otherwise, trailing zeros kept (Java does not strip them for
/// `%g`… it does keep them; e.g. `%g` of 100.0 is `100.000`).
fn java_g_format(v: f64, precision: usize, upper: bool) -> String {
    if v == 0.0 {
        let zeros = "0".repeat(precision.saturating_sub(1));
        return if zeros.is_empty() {
            "0".to_string()
        } else {
            format!("0.{zeros}")
        };
    }
    let exp = v.abs().log10().floor() as i32;
    if exp >= -4 && (exp as usize) < precision {
        let decimals = precision as i32 - 1 - exp;
        format!("{:.*}", decimals.max(0) as usize, v)
    } else {
        let rust = format!("{:.*e}", precision.saturating_sub(1), v);
        java_sci_from_rust(&rust, upper)
    }
}

/// Java `Math.max`/`min` for `double`: NaN propagates, and
/// +0.0 outranks -0.0 for max (the reverse for min).
fn java_max_f64(a: f64, b: f64, is_max: bool) -> f64 {
    if a.is_nan() || b.is_nan() {
        return f64::NAN;
    }
    if a != b {
        return if (a > b) == is_max { a } else { b };
    }
    // Equal values: only the sign of zero can differ.
    if a == 0.0 && a.is_sign_positive() != b.is_sign_positive() {
        return if is_max {
            a.max(b)
        } else {
            a.min(b)
        };
    }
    a
}

fn java_max_f32(a: f32, b: f32, is_max: bool) -> f32 {
    java_max_f64(a as f64, b as f64, is_max) as f32
}

/// Java `Math.round`: floor(a + 0.5), NaN → 0, clamped to the
/// target type (the caller narrows for the float overload).
fn java_round(v: f64) -> i64 {
    if v.is_nan() {
        return 0;
    }
    let r = (v + 0.5).floor();
    if r >= i64::MAX as f64 {
        i64::MAX
    } else if r <= i64::MIN as f64 {
        i64::MIN
    } else {
        r as i64
    }
}

/// `compareTo` between two boxed values of the same wrapper class
/// (different classes are a `ClassCastException` in Java; the HLE
/// caller only reaches here with a boxed argument, and a kind
/// mismatch compares by class name to stay total).
fn boxed_compare(a: BoxedValue, b: BoxedValue) -> i32 {
    let ord = match (a, b) {
        (BoxedValue::Int(x), BoxedValue::Int(y)) => x.cmp(&y),
        (BoxedValue::Long(x), BoxedValue::Long(y)) => x.cmp(&y),
        (BoxedValue::Double(x), BoxedValue::Double(y)) => {
            // Double.compare: NaN is greatest and equal to itself,
            // -0.0 < 0.0 (decided by the signed bit pattern).
            if x.is_nan() && y.is_nan() {
                std::cmp::Ordering::Equal
            } else if x.is_nan() {
                std::cmp::Ordering::Greater
            } else if y.is_nan() {
                std::cmp::Ordering::Less
            } else if x < y {
                std::cmp::Ordering::Less
            } else if x > y {
                std::cmp::Ordering::Greater
            } else {
                (x.to_bits() as i64).cmp(&(y.to_bits() as i64))
            }
        }
        (BoxedValue::Float(x), BoxedValue::Float(y)) => {
            return boxed_compare(
                BoxedValue::Double(x as f64),
                BoxedValue::Double(y as f64),
            )
        }
        (BoxedValue::Bool(x), BoxedValue::Bool(y)) => x.cmp(&y),
        (BoxedValue::Char(x), BoxedValue::Char(y)) => x.cmp(&y),
        (BoxedValue::Byte(x), BoxedValue::Byte(y)) => x.cmp(&y),
        (BoxedValue::Short(x), BoxedValue::Short(y)) => x.cmp(&y),
        _ => a.class_desc().cmp(b.class_desc()),
    };
    match ord {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// Parse a Java integer literal (`Integer.parseInt` /
/// `Long.parseLong` grammar): optional sign, then digits in
/// `radix` — no whitespace, no underscores, no `0x`. Overflow is
/// an error, as is any malformed input.
fn parse_java_long(s: &str, radix: u32) -> Result<i64, ()> {
    if !(2..=36).contains(&radix) {
        return Err(());
    }
    let mut chars = s.chars();
    let (negative, first) = match chars.next() {
        Some('-') => (true, chars.next()),
        Some('+') => (false, chars.next()),
        other => (false, other),
    };
    let mut acc: i64 = 0; // accumulated negatively, like the JDK
    let mut any = false;
    let mut cur = first;
    while let Some(c) = cur {
        let digit = c.to_digit(radix).ok_or(())? as i64;
        acc = acc
            .checked_mul(radix as i64)
            .and_then(|a| a.checked_sub(digit))
            .ok_or(())?;
        any = true;
        cur = chars.next();
    }
    if !any {
        return Err(());
    }
    if negative {
        Ok(acc)
    } else {
        acc.checked_neg().ok_or(())
    }
}

/// Parse a Java floating literal (`Double.parseDouble` grammar,
/// approximately): surrounding whitespace is trimmed, `NaN` /
/// `Infinity` are named, a trailing `f`/`d` suffix is allowed.
/// Hexadecimal floating point (`0x1.8p1`) is *not* supported and
/// errors like any other malformed input (documented).
fn parse_java_double(s: &str) -> Result<f64, ()> {
    let t = s.trim_matches(|c: char| c <= ' ');
    let (neg, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let v = match body {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        _ => {
            let core = body
                .strip_suffix(['f', 'F', 'd', 'D'])
                .unwrap_or(body);
            if core.is_empty()
                || core.contains(['x', 'X', '_'])
                || !core
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-'))
            {
                return Err(());
            }
            core.parse::<f64>().map_err(|_| ())?
        }
    };
    Ok(if neg { -v } else { v })
}

/// `Integer.toString(value, radix)`: signed radix conversion.
fn radix_string(v: i64, radix: u32) -> String {
    if !(2..=36).contains(&radix) {
        return v.to_string();
    }
    if v < 0 {
        format!("-{}", radix_string_unsigned(v.unsigned_abs(), radix))
    } else {
        radix_string_unsigned(v as u64, radix)
    }
}

/// Unsigned radix conversion (`toHexString` & friends).
fn radix_string_unsigned(mut v: u64, radix: u32) -> String {
    if v == 0 {
        return "0".to_string();
    }
    let mut digits = Vec::new();
    while v > 0 {
        let d = (v % radix as u64) as u32;
        digits.push(char::from_digit(d, radix).unwrap_or('?'));
        v /= radix as u64;
    }
    digits.iter().rev().collect()
}

/// Insert `,` grouping separators into a digit string (the `,`
/// format flag).
fn group_digits(digits: &str) -> String {
    let n = digits.len();
    let mut out = String::with_capacity(n + n / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (n - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Group the integer part of a fixed-point float body.
fn group_float_body(body: &str) -> String {
    match body.split_once('.') {
        Some((int, frac)) => format!("{}.{}", group_digits(int), frac),
        None => group_digits(body),
    }
}

/// Pad a formatted string conversion to `width`.
fn pad_str(text: &str, width: usize, left: bool) -> String {
    let len = text.chars().count();
    if len >= width {
        return text.to_string();
    }
    let pad = " ".repeat(width - len);
    if left {
        format!("{text}{pad}")
    } else {
        format!("{pad}{text}")
    }
}

/// Pad a numeric conversion: zero-padding goes after the sign.
fn pad_numeric(text: &str, width: usize, left: bool, zero: bool) -> String {
    let len = text.chars().count();
    if len >= width {
        return text.to_string();
    }
    if left {
        return format!("{}{}", text, " ".repeat(width - len));
    }
    if zero {
        let (sign, digits) = match text.strip_prefix(['-', '+', ' ']) {
            Some(rest) => (&text[..1], rest),
            None => ("", text),
        };
        return format!("{sign}{}{digits}", "0".repeat(width - len));
    }
    format!("{}{}", " ".repeat(width - len), text)
}

// ----------------------------------------------------------------
// Regex-lite (fork milestone 11): the pattern subset String.split /
// replaceAll / replaceFirst honestly support. A pattern compiles to
// one atom plus a quantifier:
//
//   - a literal string (no metacharacters, or an unsupported
//     construct — the whole pattern is then matched literally,
//     which is the documented fallback);
//   - a single character, optionally with `+` / `*`;
//   - a character class `[...]` with ranges and the `\d \w \s`
//     families (and their negations), optionally with `+` / `*`;
//   - `\d \w \s \D \W \S` alone, optionally quantified;
//   - `.` (any char), optionally quantified.
//
// `*` is treated as `+` (a separator that can match empty is
// clamped to consume at least one char) and `?` as exactly-one;
// group references in replacements are not interpreted.
// ----------------------------------------------------------------

#[derive(Debug, Clone)]
enum SepAtom {
    Literal(String),
    Class {
        items: Vec<SepClassItem>,
        negated: bool,
    },
    AnyChar,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SepClassItem {
    Range(char, char),
    Digit,
    NotDigit,
    Word,
    NotWord,
    Space,
    NotSpace,
}

impl SepClassItem {
    fn matches(&self, c: char) -> bool {
        match *self {
            SepClassItem::Range(a, b) => a <= c && c <= b,
            SepClassItem::Digit => c.is_ascii_digit(),
            SepClassItem::NotDigit => !c.is_ascii_digit(),
            SepClassItem::Word => c.is_alphanumeric() || c == '_',
            SepClassItem::NotWord => !(c.is_alphanumeric() || c == '_'),
            SepClassItem::Space => c.is_whitespace(),
            SepClassItem::NotSpace => !c.is_whitespace(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SepQuant {
    One,
    Run, // one-or-more (also used for `*`, clamped)
}

fn parse_separator(pattern: &str) -> (SepAtom, SepQuant) {
    let chars: Vec<char> = pattern.chars().collect();
    let quant_of = |i: usize| -> SepQuant {
        match chars.get(i) {
            Some('+') | Some('*') => SepQuant::Run,
            _ => SepQuant::One,
        }
    };
    // Character class.
    if chars.first() == Some(&'[') {
        if let Some((items, negated, next)) = parse_class(&chars) {
            return (
                SepAtom::Class { items, negated },
                quant_of(next),
            );
        }
        return (SepAtom::Literal(pattern.to_string()), SepQuant::One);
    }
    // Escape family.
    if chars.first() == Some(&'\\') && chars.len() >= 2 {
        let item = match chars[1] {
            'd' => Some(SepClassItem::Digit),
            'D' => Some(SepClassItem::NotDigit),
            'w' => Some(SepClassItem::Word),
            'W' => Some(SepClassItem::NotWord),
            's' => Some(SepClassItem::Space),
            'S' => Some(SepClassItem::NotSpace),
            _ => None,
        };
        if let Some(item) = item {
            return (
                SepAtom::Class {
                    items: vec![item],
                    negated: false,
                },
                quant_of(2),
            );
        }
        // An escaped literal char (\. \, \\ \t …).
        let lit = match chars[1] {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            other => other,
        };
        if chars.len() == 2 || (chars.len() == 3 && matches!(chars[2], '+' | '*')) {
            return (
                SepAtom::Class {
                    items: vec![SepClassItem::Range(lit, lit)],
                    negated: false,
                },
                quant_of(2),
            );
        }
        return (SepAtom::Literal(pattern.to_string()), SepQuant::One);
    }
    // Any-char.
    if chars.first() == Some(&'.')
        && (chars.len() == 1 || (chars.len() == 2 && matches!(chars[1], '+' | '*')))
    {
        return (SepAtom::AnyChar, quant_of(1));
    }
    // Single char, optionally quantified.
    if chars.len() == 1
        || (chars.len() == 2 && matches!(chars[1], '+' | '*') && !is_regex_meta(chars[0]))
    {
        let c = chars[0];
        return (
            SepAtom::Class {
                items: vec![SepClassItem::Range(c, c)],
                negated: false,
            },
            quant_of(1),
        );
    }
    // Plain literal (no metacharacters at all).
    if !chars.iter().any(|c| is_regex_meta(*c)) {
        return (SepAtom::Literal(pattern.to_string()), SepQuant::One);
    }
    // Unsupported construct: documented literal fallback.
    (SepAtom::Literal(pattern.to_string()), SepQuant::One)
}

fn is_regex_meta(c: char) -> bool {
    matches!(c, '.' | '[' | ']' | '{' | '}' | '(' | ')' | '*' | '+' | '?' | '^' | '$' | '|' | '\\')
}

/// Parse a `[...]` class starting at `chars[0] == '['`. Returns
/// the items, the negation flag, and the index just past `]`.
fn parse_class(chars: &[char]) -> Option<(Vec<SepClassItem>, bool, usize)> {
    let mut i = 1usize;
    let negated = if chars.get(i) == Some(&'^') {
        i += 1;
        true
    } else {
        false
    };
    let mut items = Vec::new();
    let mut first = true;
    while i < chars.len() {
        let c = chars[i];
        if c == ']' && !first {
            return Some((items, negated, i + 1));
        }
        first = false;
        if c == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'd' => items.push(SepClassItem::Digit),
                'D' => items.push(SepClassItem::NotDigit),
                'w' => items.push(SepClassItem::Word),
                'W' => items.push(SepClassItem::NotWord),
                's' => items.push(SepClassItem::Space),
                'S' => items.push(SepClassItem::NotSpace),
                't' => items.push(SepClassItem::Range('\t', '\t')),
                'n' => items.push(SepClassItem::Range('\n', '\n')),
                'r' => items.push(SepClassItem::Range('\r', '\r')),
                other => items.push(SepClassItem::Range(other, other)),
            }
            i += 2;
            continue;
        }
        if chars.get(i + 1) == Some(&'-')
            && chars.get(i + 2).is_some_and(|&e| e != ']')
        {
            items.push(SepClassItem::Range(c, chars[i + 2]));
            i += 3;
            continue;
        }
        items.push(SepClassItem::Range(c, c));
        i += 1;
    }
    None
}

fn sep_atom_matches(atom: &SepAtom, c: char) -> bool {
    match atom {
        SepAtom::Literal(_) => false, // literals match whole strings
        SepAtom::AnyChar => c != '\n',
        SepAtom::Class { items, negated } => {
            items.iter().any(|it| it.matches(c)) != *negated
        }
    }
}

/// The separator spans of `text` under the regex-lite pattern, as
/// (start, end) char-index pairs.
fn separator_spans(text: &str, pattern: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if pattern.is_empty() {
        // "".split semantics: every char boundary separates.
        return (0..chars.len()).map(|i| (i, i + 1)).collect();
    }
    let (atom, quant) = parse_separator(pattern);
    let mut spans = Vec::new();
    match &atom {
        SepAtom::Literal(lit) => {
            let lit_chars: Vec<char> = lit.chars().collect();
            if lit_chars.is_empty() {
                return spans;
            }
            let mut i = 0;
            while i + lit_chars.len() <= chars.len() {
                if chars[i..i + lit_chars.len()] == lit_chars[..] {
                    spans.push((i, i + lit_chars.len()));
                    i += lit_chars.len();
                } else {
                    i += 1;
                }
            }
        }
        _ => {
            let mut i = 0;
            while i < chars.len() {
                if sep_atom_matches(&atom, chars[i]) {
                    let start = i;
                    i += 1;
                    if quant == SepQuant::Run {
                        while i < chars.len() && sep_atom_matches(&atom, chars[i]) {
                            i += 1;
                        }
                    }
                    spans.push((start, i));
                } else {
                    i += 1;
                }
            }
        }
    }
    spans
}

/// Java `String.split(regex, limit)` over the regex-lite subset.
fn split_java(text: &str, pattern: &str, limit: i32) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let spans = separator_spans(text, pattern);
    if spans.is_empty() {
        return vec![text.to_string()];
    }
    let max_pieces = if limit > 0 { limit as usize } else { usize::MAX };
    let mut pieces: Vec<String> = Vec::new();
    let mut prev = 0usize;
    for (start, end) in &spans {
        if pieces.len() + 1 >= max_pieces {
            break;
        }
        pieces.push(chars[prev..*start].iter().collect());
        prev = *end;
    }
    pieces.push(chars[prev..].iter().collect());
    if limit == 0 {
        while pieces.len() > 1 && pieces.last().is_some_and(|p| p.is_empty()) {
            pieces.pop();
        }
    }
    pieces
}

/// Java `String.replaceAll` / `replaceFirst` over the regex-lite
/// subset. The replacement is literal except that `\\` and `\$`
/// unescape (group references are not interpreted — documented).
/// Expand a Java regex replacement string against a match: `$n`
/// group references (a non-participating or missing group expands
/// to nothing) and `\` escapes (the next character is literal)
/// (fork milestone 15, shared by `Matcher.replaceAll` and
/// `String.replaceAll`).
fn expand_replacement(
    replacement: &str,
    text: &[u16],
    m: &crate::android::regex::Match,
) -> String {
    let chars: Vec<char> = replacement.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => {
                if i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '$' => {
                let mut j = i + 1;
                let mut num: usize = 0;
                let mut any = false;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    num = num * 10 + (chars[j] as usize - '0' as usize);
                    any = true;
                    j += 1;
                }
                if any {
                    if let Some(Some((s, e))) = m.caps.get(num) {
                        out.push_str(&String::from_utf16_lossy(&text[*s..*e]));
                    }
                    i = j;
                } else {
                    out.push('$');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Replace every (or the first) match of `re` in `units`,
/// expanding the replacement per match — the shared core of
/// `Matcher.replaceAll` / `String.replaceAll` (milestone 15).
fn regex_replace(
    units: &[u16],
    re: &crate::android::regex::Regex,
    replacement: &str,
    first_only: bool,
) -> String {
    let mut out = String::new();
    let mut index = 0usize;
    let mut search = 0usize;
    loop {
        let Some(m) = re.find_from(units, search) else {
            break;
        };
        out.push_str(&String::from_utf16_lossy(&units[index..m.start]));
        out.push_str(&expand_replacement(replacement, units, &m));
        index = m.end;
        if first_only {
            break;
        }
        search = if m.end > m.start { m.end } else { m.end + 1 };
    }
    out.push_str(&String::from_utf16_lossy(&units[index..]));
    out
}

/// `String.replaceAll` / `replaceFirst` through the real regex
/// engine (milestone 15); `None` when the pattern is outside the
/// engine's subset, so the caller falls back to the milestone-11
/// lite replacer.
fn replace_with_engine(
    text: &str,
    pattern: &str,
    replacement: &str,
    first_only: bool,
) -> Option<String> {
    let re = crate::android::regex::Regex::compile(pattern, 0);
    if !re.supported() {
        return None;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    Some(regex_replace(&units, &re, replacement, first_only))
}

/// `java.util.regex.Pattern.split` (milestone 15): a faithful
/// port of the JDK algorithm — limit > 0 caps the piece count
/// (the last piece keeps the unsplit remainder), limit == 0
/// drops trailing empty pieces (possibly all of them), limit < 0
/// keeps them; a zero-width match at the very start never yields
/// a leading empty piece, and when no piece was cut (`index`
/// never moved) the whole input is the single piece.
fn regex_split(
    units: &[u16],
    re: &crate::android::regex::Regex,
    limit: i32,
) -> Vec<String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut index = 0usize;
    let mut search = 0usize;
    let match_limited = limit > 0;
    while search <= units.len() {
        let Some(m) = re.find_from(units, search) else {
            break;
        };
        // Advance exactly like Matcher.find does after a match.
        search = if m.end > m.start { m.end } else { m.end + 1 };
        if !match_limited || (pieces.len() as i32) < limit - 1 {
            if index == 0 && m.start == 0 && m.end == 0 {
                continue;
            }
            pieces.push(String::from_utf16_lossy(&units[index..m.start]));
            index = m.end;
        } else if pieces.len() as i32 == limit - 1 {
            pieces.push(String::from_utf16_lossy(&units[index..]));
            index = m.end;
        }
    }
    if index == 0 {
        return vec![String::from_utf16_lossy(units)];
    }
    if !match_limited || (pieces.len() as i32) < limit {
        pieces.push(String::from_utf16_lossy(&units[index..]));
    }
    if limit == 0 {
        while pieces.last().is_some_and(|p| p.is_empty()) {
            pieces.pop();
        }
    }
    pieces
}

fn replace_regex_lite(
    text: &str,
    pattern: &str,
    replacement: &str,
    first_only: bool,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let spans = separator_spans(text, pattern);
    if spans.is_empty() {
        return text.to_string();
    }
    let repl = unescape_replacement(replacement);
    let mut out = String::new();
    let mut prev = 0usize;
    for (n, (start, end)) in spans.iter().enumerate() {
        if first_only && n > 0 {
            break;
        }
        out.extend(&chars[prev..*start]);
        out.push_str(&repl);
        prev = *end;
    }
    out.extend(&chars[prev..]);
    out
}

fn unescape_replacement(replacement: &str) -> String {
    let mut out = String::with_capacity(replacement.len());
    let mut it = replacement.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some(next) => out.push(next),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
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
    fn array_adapter_data_surface_and_write_through() {
        // Milestone 12: ArrayAdapter over a live ArrayList writes
        // through to the list; the array constructor owns a copy;
        // the data methods behave like Android's.
        let mut host = HleHost::default();
        let ctx = host.alloc_instance("Landroid/app/Activity;".to_string());

        // Backing list with two strings, built through the
        // collection surface like DEX code would.
        let list = host.alloc_instance("Ljava/util/ArrayList;".to_string());
        let list_init = mid("Ljava/util/ArrayList;", "<init>", "V", &[]);
        assert_eq!(host.try_invoke(&list_init, &[list]), Some(Value::Int(0)));
        let add = mid("Ljava/util/ArrayList;", "add", "Z", &["Ljava/lang/Object;"]);
        let a = host.alloc_string("alpha".to_string());
        let b = host.alloc_string("beta".to_string());
        host.try_invoke(&add, &[list, a]);
        host.try_invoke(&add, &[list, b]);

        // (Context, int, List) constructor: live write-through.
        let adapter = host.alloc_instance("Landroid/widget/ArrayAdapter;".to_string());
        let ctor = mid(
            "Landroid/widget/ArrayAdapter;",
            "<init>",
            "V",
            &["Landroid/content/Context;", "I", "Ljava/util/List;"],
        );
        assert_eq!(
            host.try_invoke(&ctor, &[adapter, ctx, Value::Int(0x0109_000a), list]),
            Some(Value::Int(0))
        );
        assert_eq!(
            host.class_of(adapter).as_deref(),
            Some("Landroid/widget/ArrayAdapter;")
        );
        let get_count = mid("Landroid/widget/ArrayAdapter;", "getCount", "I", &[]);
        assert_eq!(host.try_invoke(&get_count, &[adapter]), Some(Value::Int(2)));
        let get_item = mid(
            "Landroid/widget/ArrayAdapter;",
            "getItem",
            "Ljava/lang/Object;",
            &["I"],
        );
        assert_eq!(
            host.try_invoke(&get_item, &[adapter, Value::Int(1)]),
            Some(b)
        );
        let get_id = mid("Landroid/widget/ArrayAdapter;", "getItemId", "J", &["I"]);
        assert_eq!(
            host.try_invoke(&get_id, &[adapter, Value::Int(1)]),
            Some(Value::Wide(1))
        );

        // Adapter mutation is visible through the app's own list
        // reference (write-through), and vice versa.
        let add_ad = mid(
            "Landroid/widget/ArrayAdapter;",
            "add",
            "V",
            &["Ljava/lang/Object;"],
        );
        let c = host.alloc_string("gamma".to_string());
        host.try_invoke(&add_ad, &[adapter, c]);
        let list_size = mid("Ljava/util/ArrayList;", "size", "I", &[]);
        assert_eq!(host.try_invoke(&list_size, &[list]), Some(Value::Int(3)));
        let remove_ad = mid(
            "Landroid/widget/ArrayAdapter;",
            "remove",
            "V",
            &["Ljava/lang/Object;"],
        );
        host.try_invoke(&remove_ad, &[adapter, a]);
        assert_eq!(host.try_invoke(&get_count, &[adapter]), Some(Value::Int(2)));
        let get_pos = mid(
            "Landroid/widget/ArrayAdapter;",
            "getPosition",
            "I",
            &["Ljava/lang/Object;"],
        );
        assert_eq!(
            host.try_invoke(&get_pos, &[adapter, c]),
            Some(Value::Int(1))
        );
        assert_eq!(
            host.try_invoke(&get_pos, &[adapter, a]),
            Some(Value::Int(-1))
        );

        // getItem out of range raises (pending throw), like Android.
        let _ = host.try_invoke(&get_item, &[adapter, Value::Int(9)]);
        let exc = host.pending_throw.take().expect("pending throw set");
        assert_eq!(
            host.exception_class(exc),
            Some("Ljava/lang/IndexOutOfBoundsException;".to_string())
        );

        // (Context, int, T[]) constructor: the adapter owns a copy —
        // later array edits do not leak in.
        let arr = host.alloc_array_elems(vec![a, b]);
        let adapter2 = host.alloc_instance("Landroid/widget/ArrayAdapter;".to_string());
        let ctor_arr = mid(
            "Landroid/widget/ArrayAdapter;",
            "<init>",
            "V",
            &["Landroid/content/Context;", "I", "[Ljava/lang/Object;"],
        );
        assert_eq!(
            host.try_invoke(&ctor_arr, &[adapter2, ctx, Value::Int(0), arr]),
            Some(Value::Int(0))
        );
        assert_eq!(host.try_invoke(&get_count, &[adapter2]), Some(Value::Int(2)));
        let insert = mid(
            "Landroid/widget/ArrayAdapter;",
            "insert",
            "V",
            &["Ljava/lang/Object;", "I"],
        );
        host.try_invoke(&insert, &[adapter2, c, Value::Int(0)]);
        assert_eq!(
            host.try_invoke(&get_item, &[adapter2, Value::Int(0)]),
            Some(c)
        );
        let clear = mid("Landroid/widget/ArrayAdapter;", "clear", "V", &[]);
        host.try_invoke(&clear, &[adapter2]);
        assert_eq!(host.try_invoke(&get_count, &[adapter2]), Some(Value::Int(0)));
    }

    #[test]
    fn alert_dialog_builder_items_and_buttons() {
        // Milestone 12: the fluent Builder accumulates state and
        // returns itself; show() records the dialog on the host;
        // click targets resolve buttons by which-code and items by
        // index; a null listener stays None.
        let mut host = HleHost::default();
        let ctx = host.alloc_instance("Landroid/app/Activity;".to_string());
        let builder =
            host.alloc_instance("Landroid/app/AlertDialog$Builder;".to_string());
        let b_init = mid(
            "Landroid/app/AlertDialog$Builder;",
            "<init>",
            "V",
            &["Landroid/content/Context;"],
        );
        assert_eq!(host.try_invoke(&b_init, &[builder, ctx]), Some(Value::Int(0)));

        let title = host.alloc_string("Pick one".to_string());
        let set_title = mid(
            "Landroid/app/AlertDialog$Builder;",
            "setTitle",
            "Landroid/app/AlertDialog$Builder;",
            &["Ljava/lang/CharSequence;"],
        );
        // Fluent: the setter returns the builder itself.
        assert_eq!(
            host.try_invoke(&set_title, &[builder, title]),
            Some(builder)
        );

        let items = {
            let x = host.alloc_string("first".to_string());
            let y = host.alloc_string("second".to_string());
            host.alloc_array_elems(vec![x, y])
        };
        let listener = host.alloc_instance("Lcom/example/L;".to_string());
        let set_items = mid(
            "Landroid/app/AlertDialog$Builder;",
            "setItems",
            "Landroid/app/AlertDialog$Builder;",
            &[
                "[Ljava/lang/CharSequence;",
                "Landroid/content/DialogInterface$OnClickListener;",
            ],
        );
        assert_eq!(
            host.try_invoke(&set_items, &[builder, items, listener]),
            Some(builder)
        );

        let cancel = host.alloc_string("Cancel".to_string());
        let set_neg = mid(
            "Landroid/app/AlertDialog$Builder;",
            "setNegativeButton",
            "Landroid/app/AlertDialog$Builder;",
            &[
                "Ljava/lang/CharSequence;",
                "Landroid/content/DialogInterface$OnClickListener;",
            ],
        );
        // A null listener (Int(0), the const/4 shape) stays None.
        assert_eq!(
            host.try_invoke(&set_neg, &[builder, cancel, Value::Int(0)]),
            Some(builder)
        );

        let show = mid(
            "Landroid/app/AlertDialog$Builder;",
            "show",
            "Landroid/app/AlertDialog;",
            &[],
        );
        let dialog = host.try_invoke(&show, &[builder]).expect("show returns dialog");
        assert_eq!(host.current_dialog, Some(dialog));
        assert_eq!(
            host.dialog_lines(dialog),
            vec![
                "[dialog] Pick one".to_string(),
                "first".to_string(),
                "second".to_string(),
                "[Cancel]".to_string(),
            ]
        );
        // Item index 1 targets the items listener; the negative
        // button targets its (absent) listener; an unknown code
        // targets nothing.
        assert_eq!(host.dialog_click_target(dialog, 1), Some(Some(listener)));
        assert_eq!(host.dialog_click_target(dialog, -2), Some(None));
        assert_eq!(host.dialog_click_target(dialog, -1), None);

        let is_showing = mid("Landroid/app/AlertDialog;", "isShowing", "Z", &[]);
        assert_eq!(
            host.try_invoke(&is_showing, &[dialog]),
            Some(Value::Int(1))
        );
        let dismiss = mid("Landroid/app/AlertDialog;", "dismiss", "V", &[]);
        assert_eq!(
            host.try_invoke(&dismiss, &[dialog]),
            Some(Value::Int(0))
        );
        assert_eq!(host.current_dialog, None);
        assert_eq!(
            host.try_invoke(&is_showing, &[dialog]),
            Some(Value::Int(0))
        );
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

    // ---- milestone 11: collections, boxed, Math, String breadth ----

    const LIST: &str = "Ljava/util/ArrayList;";
    const MAP: &str = "Ljava/util/HashMap;";
    const SET: &str = "Ljava/util/HashSet;";

    fn new_list(host: &mut HleHost) -> Value {
        let l = host.alloc_instance(LIST.to_string());
        let r = host.try_invoke(&mid(LIST, "<init>", "V", &[]), &[l]);
        assert_eq!(r, Some(Value::Int(0)));
        l
    }

    fn list_add(host: &mut HleHost, list: Value, v: Value) {
        // Referenced through the List interface, as javac emits for
        // a `List`-typed variable.
        let r = host.try_invoke(
            &mid("Ljava/util/List;", "add", "Z", &["Ljava/lang/Object;"]),
            &[list, v],
        );
        assert_eq!(r, Some(Value::Int(1)));
    }

    #[test]
    fn array_list_add_get_iterate_remove() {
        let mut host = HleHost::default();
        let list = new_list(&mut host);
        for w in ["ant", "bee", "cat"] {
            let s = host.alloc_string(w.to_string());
            list_add(&mut host, list, s);
        }
        let size = host.try_invoke(&mid(LIST, "size", "I", &[]), &[list]);
        assert_eq!(size, Some(Value::Int(3)));

        // A *different* String object with equal content matches:
        // contains/indexOf use value equality for strings.
        let probe = host.alloc_string("bee".to_string());
        let idx = host.try_invoke(
            &mid(LIST, "indexOf", "I", &["Ljava/lang/Object;"]),
            &[list, probe],
        );
        assert_eq!(idx, Some(Value::Int(1)));
        let got = host
            .try_invoke(&mid(LIST, "get", "Ljava/lang/Object;", &["I"]), &[list, Value::Int(2)])
            .expect("get");
        assert_eq!(host.get_string(got), Some("cat"));

        // Out-of-range get raises IndexOutOfBoundsException.
        let r = host.try_invoke(
            &mid(LIST, "get", "Ljava/lang/Object;", &["I"]),
            &[list, Value::Int(9)],
        );
        assert_eq!(r, Some(Value::Obj(0)));
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/lang/IndexOutOfBoundsException;")
        );

        // Iterator: walk, remove "bee" mid-iteration, exhaust.
        let it = host
            .try_invoke(&mid(LIST, "iterator", "Ljava/util/Iterator;", &[]), &[list])
            .expect("iterator");
        let has_next = mid("Ljava/util/Iterator;", "hasNext", "Z", &[]);
        let next = mid("Ljava/util/Iterator;", "next", "Ljava/lang/Object;", &[]);
        assert_eq!(host.try_invoke(&has_next, &[it]), Some(Value::Int(1)));
        let first = host.try_invoke(&next, &[it]).expect("next");
        assert_eq!(host.get_string(first), Some("ant"));
        let second = host.try_invoke(&next, &[it]).expect("next");
        assert_eq!(host.get_string(second), Some("bee"));
        let rm = host.try_invoke(&mid("Ljava/util/Iterator;", "remove", "V", &[]), &[it]);
        assert_eq!(rm, Some(Value::Int(0)));
        let size = host.try_invoke(&mid(LIST, "size", "I", &[]), &[list]);
        assert_eq!(size, Some(Value::Int(2)));
        let third = host.try_invoke(&next, &[it]).expect("next");
        assert_eq!(host.get_string(third), Some("cat"));
        assert_eq!(host.try_invoke(&has_next, &[it]), Some(Value::Int(0)));
        // Exhausted next() raises NoSuchElementException.
        let r = host.try_invoke(&next, &[it]);
        assert_eq!(r, Some(Value::Obj(0)));
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/util/NoSuchElementException;")
        );
    }

    #[test]
    fn hash_map_put_get_and_views() {
        let mut host = HleHost::default();
        let map = host.alloc_instance(MAP.to_string());
        let r = host.try_invoke(&mid(MAP, "<init>", "V", &[]), &[map]);
        assert_eq!(r, Some(Value::Int(0)));
        let put = mid(
            "Ljava/util/Map;",
            "put",
            "Ljava/lang/Object;",
            &["Ljava/lang/Object;", "Ljava/lang/Object;"],
        );
        let get = mid("Ljava/util/Map;", "get", "Ljava/lang/Object;", &["Ljava/lang/Object;"]);
        // Elements here are raw ints standing in for boxed values
        // (the HLE stores Values opaquely). put returns the previous
        // value: null, null, then 1 for the overwrite of "a".
        let expected_prev = [Value::Obj(0), Value::Obj(0), Value::Int(1)];
        for (i, (k, v)) in [("a", 1), ("b", 2), ("a", 3)].iter().enumerate() {
            let ks = host.alloc_string(k.to_string());
            let r = host.try_invoke(&put, &[map, ks, Value::Int(*v)]);
            assert_eq!(r, Some(expected_prev[i]), "put #{i}");
        }
        let size = host.try_invoke(&mid(MAP, "size", "I", &[]), &[map]);
        assert_eq!(size, Some(Value::Int(2)));
        let ka = host.alloc_string("a".to_string());
        let got = host.try_invoke(&get, &[map, ka]).expect("get");
        assert_eq!(got, Value::Int(3), "second put wins");
        let missing = host.alloc_string("zz".to_string());
        assert_eq!(
            host.try_invoke(&get, &[map, missing]),
            Some(Value::Obj(0))
        );
        let def = host
            .try_invoke(
                &mid(
                    MAP,
                    "getOrDefault",
                    "Ljava/lang/Object;",
                    &["Ljava/lang/Object;", "Ljava/lang/Object;"],
                ),
                &[map, missing, Value::Int(42)],
            )
            .expect("getOrDefault");
        assert_eq!(def, Value::Int(42));

        // keySet iteration sees both keys (insertion order).
        let keys = host
            .try_invoke(&mid(MAP, "keySet", "Ljava/util/Set;", &[]), &[map])
            .expect("keySet");
        let kit = host
            .try_invoke(&mid("Ljava/util/Set;", "iterator", "Ljava/util/Iterator;", &[]), &[keys])
            .expect("keySet iterator");
        let next = mid("Ljava/util/Iterator;", "next", "Ljava/lang/Object;", &[]);
        let k1 = host.try_invoke(&next, &[kit]).expect("next key");
        let k2 = host.try_invoke(&next, &[kit]).expect("next key");
        assert_eq!(host.get_string(k1), Some("a"));
        assert_eq!(host.get_string(k2), Some("b"));

        // entrySet: getValue/setValue write through to the map.
        let entries = host
            .try_invoke(&mid(MAP, "entrySet", "Ljava/util/Set;", &[]), &[map])
            .expect("entrySet");
        let eit = host
            .try_invoke(&mid("Ljava/util/Set;", "iterator", "Ljava/util/Iterator;", &[]), &[entries])
            .expect("entrySet iterator");
        let e1 = host.try_invoke(&next, &[eit]).expect("next entry");
        let ek = host
            .try_invoke(&mid("Ljava/util/Map$Entry;", "getKey", "Ljava/lang/Object;", &[]), &[e1])
            .expect("getKey");
        assert_eq!(host.get_string(ek), Some("a"));
        let old = host
            .try_invoke(
                &mid("Ljava/util/Map$Entry;", "setValue", "Ljava/lang/Object;", &["Ljava/lang/Object;"]),
                &[e1, Value::Int(30)],
            )
            .expect("setValue");
        assert_eq!(old, Value::Int(3));
        let ka2 = host.alloc_string("a".to_string());
        assert_eq!(host.try_invoke(&get, &[map, ka2]), Some(Value::Int(30)));
    }

    #[test]
    fn hash_set_dedups_by_string_content() {
        let mut host = HleHost::default();
        let set = host.alloc_instance(SET.to_string());
        let r = host.try_invoke(&mid(SET, "<init>", "V", &[]), &[set]);
        assert_eq!(r, Some(Value::Int(0)));
        let add = mid(SET, "add", "Z", &["Ljava/lang/Object;"]);
        let s1 = host.alloc_string("same".to_string());
        let s2 = host.alloc_string("same".to_string());
        assert_eq!(host.try_invoke(&add, &[set, s1]), Some(Value::Int(1)));
        assert_eq!(
            host.try_invoke(&add, &[set, s2]),
            Some(Value::Int(0)),
            "equal-content string is a duplicate"
        );
        let size = host.try_invoke(&mid(SET, "size", "I", &[]), &[set]);
        assert_eq!(size, Some(Value::Int(1)));
    }

    #[test]
    fn boxed_valueof_parse_and_equals() {
        let mut host = HleHost::default();
        let int_cls = "Ljava/lang/Integer;";
        let five = host
            .try_invoke(&mid(int_cls, "valueOf", "Ljava/lang/Integer;", &["I"]), &[Value::Int(5)])
            .expect("Integer.valueOf");
        assert_eq!(host.boxed(five), Some(BoxedValue::Int(5)));
        let back = host
            .try_invoke(&mid(int_cls, "intValue", "I", &[]), &[five])
            .expect("intValue");
        assert_eq!(back, Value::Int(5));

        let text = host.alloc_string("123".to_string());
        let parsed = host
            .try_invoke(&mid(int_cls, "parseInt", "I", &["Ljava/lang/String;"]), &[text])
            .expect("parseInt");
        assert_eq!(parsed, Value::Int(123));

        // A bad parse raises a catchable NumberFormatException.
        let bad = host.alloc_string("12x".to_string());
        let r = host.try_invoke(&mid(int_cls, "parseInt", "I", &["Ljava/lang/String;"]), &[bad]);
        assert_eq!(r, Some(Value::Int(0)));
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/lang/NumberFormatException;")
        );
        assert_eq!(
            host.exception_message(exc).as_deref(),
            Some("For input string: \"12x\"")
        );

        // Integer(5) != Long(5) under Java equals.
        let long5 = host
            .try_invoke(
                &mid("Ljava/lang/Long;", "valueOf", "Ljava/lang/Long;", &["J"]),
                &[Value::Int(5), Value::Int(0)],
            )
            .expect("Long.valueOf");
        let eq = host
            .try_invoke(
                &mid(int_cls, "equals", "Z", &["Ljava/lang/Object;"]),
                &[five, long5],
            )
            .expect("equals");
        assert_eq!(eq, Value::Int(0));

        // Double.toString keeps the trailing .0 Java requires.
        let d = host
            .try_invoke(
                &mid("Ljava/lang/Double;", "valueOf", "Ljava/lang/Double;", &["D"]),
                &[Value::Int(0), Value::Int(0x3FF0_0000)],
            )
            .expect("Double.valueOf(1.0)");
        let ts = host
            .try_invoke(&mid("Ljava/lang/Double;", "toString", STR, &[]), &[d])
            .expect("Double toString");
        assert_eq!(host.get_string(ts), Some("1.0"));
        assert_eq!(java_double_string(1.0e7), "1.0E7");
        assert_eq!(java_double_string(0.0005), "5.0E-4");
        assert_eq!(java_double_string(3.75), "3.75");
    }

    #[test]
    fn math_surface_basics() {
        let mut host = HleHost::default();
        let math = "Ljava/lang/Math;";
        let r = host
            .try_invoke(&mid(math, "abs", "I", &["I"]), &[Value::Int(-7)])
            .expect("abs");
        assert_eq!(r, Value::Int(7));
        let r = host
            .try_invoke(&mid(math, "max", "I", &["I", "I"]), &[Value::Int(3), Value::Int(9)])
            .expect("max");
        assert_eq!(r, Value::Int(9));
        let r = host
            .try_invoke(
                &mid(math, "floor", "D", &["D"]),
                &[Value::Int(0x8000_0000u32 as i32), Value::Int(0x4009_9999)],
            )
            .expect("floor(3.1)");
        assert_eq!(r, Value::Wide(3.0f64.to_bits() as i64));
        let r = host
            .try_invoke(
                &mid(math, "round", "J", &["D"]),
                &[Value::Int(0), Value::Int(0x4004_0000)],
            )
            .expect("round(2.5)");
        assert_eq!(r, Value::Wide(3));
        let r = host
            .try_invoke(&mid(math, "random", "D", &[]), &[])
            .expect("random");
        match r {
            Value::Wide(bits) => {
                let d = f64::from_bits(bits as u64);
                assert!((0.0..1.0).contains(&d), "random in [0,1): {d}");
            }
            other => panic!("random returns wide: {other:?}"),
        }
    }

    #[test]
    fn linked_list_deque_operations() {
        const LL: &str = "Ljava/util/LinkedList;";
        let mut host = HleHost::default();
        let l = host.alloc_instance(LL.to_string());
        let r = host.try_invoke(&mid(LL, "<init>", "V", &[]), &[l]);
        assert_eq!(r, Some(Value::Int(0)));
        let obj = "Ljava/lang/Object;";
        let add = mid(LL, "add", "Z", &[obj]);
        for w in ["bee", "cat"] {
            let s = host.alloc_string(w.to_string());
            assert_eq!(host.try_invoke(&add, &[l, s]), Some(Value::Int(1)));
        }
        let a = host.alloc_string("ant".to_string());
        let r = host.try_invoke(&mid(LL, "addFirst", "V", &[obj]), &[l, a]);
        assert_eq!(r, Some(Value::Int(0)));
        let d = host.alloc_string("dog".to_string());
        host.try_invoke(&mid(LL, "addLast", "V", &[obj]), &[l, d]);
        // [ant, bee, cat, dog]
        let size = host.try_invoke(&mid(LL, "size", "I", &[]), &[l]);
        assert_eq!(size, Some(Value::Int(4)));
        let first = host
            .try_invoke(&mid(LL, "getFirst", obj, &[]), &[l])
            .expect("getFirst");
        assert_eq!(host.get_string(first), Some("ant"));
        let last = host
            .try_invoke(&mid(LL, "getLast", obj, &[]), &[l])
            .expect("getLast");
        assert_eq!(host.get_string(last), Some("dog"));
        let polled = host
            .try_invoke(&mid(LL, "poll", obj, &[]), &[l])
            .expect("poll");
        assert_eq!(host.get_string(polled), Some("ant"));
        let popped = host
            .try_invoke(&mid(LL, "removeLast", obj, &[]), &[l])
            .expect("removeLast");
        assert_eq!(host.get_string(popped), Some("dog"));

        // Iterator over the remaining [bee, cat], in order.
        let it = host
            .try_invoke(&mid(LL, "iterator", "Ljava/util/Iterator;", &[]), &[l])
            .expect("iterator");
        let next = mid("Ljava/util/Iterator;", "next", obj, &[]);
        let e1 = host.try_invoke(&next, &[it]).expect("next");
        let e2 = host.try_invoke(&next, &[it]).expect("next");
        assert_eq!(host.get_string(e1), Some("bee"));
        assert_eq!(host.get_string(e2), Some("cat"));

        // Drain, then the split: poll answers null, getFirst throws.
        host.try_invoke(&mid(LL, "clear", "V", &[]), &[l]);
        let p = host.try_invoke(&mid(LL, "poll", obj, &[]), &[l]);
        assert_eq!(p, Some(Value::Obj(0)));
        assert!(host.pending_throw.is_none());
        let g = host.try_invoke(&mid(LL, "getFirst", obj, &[]), &[l]);
        assert_eq!(g, Some(Value::Obj(0)));
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/util/NoSuchElementException;")
        );
    }

    #[test]
    fn tree_map_keeps_keys_sorted() {
        const TM: &str = "Ljava/util/TreeMap;";
        let mut host = HleHost::default();
        let m = host.alloc_instance(TM.to_string());
        let r = host.try_invoke(&mid(TM, "<init>", "V", &[]), &[m]);
        assert_eq!(r, Some(Value::Int(0)));
        let obj = "Ljava/lang/Object;";
        let put = mid(
            "Ljava/util/Map;",
            "put",
            obj,
            &[obj, obj],
        );
        // Insert out of order; raw ints stand in for boxed values.
        for (k, v) in [("banana", 2), ("apple", 1), ("cherry", 3)] {
            let ks = host.alloc_string(k.to_string());
            let r = host.try_invoke(&put, &[m, ks, Value::Int(v)]);
            assert_eq!(r, Some(Value::Obj(0)), "put {k}");
        }
        // Overwriting an existing key returns the old value and
        // does not grow the map.
        let kb = host.alloc_string("banana".to_string());
        let r = host.try_invoke(&put, &[m, kb, Value::Int(22)]);
        assert_eq!(r, Some(Value::Int(2)));
        let size = host.try_invoke(&mid(TM, "size", "I", &[]), &[m]);
        assert_eq!(size, Some(Value::Int(3)));

        let get = mid("Ljava/util/Map;", "get", obj, &[obj]);
        let ka = host.alloc_string("apple".to_string());
        assert_eq!(host.try_invoke(&get, &[m, ka]), Some(Value::Int(1)));

        // keySet iteration is sorted, not insertion order.
        let keys = host
            .try_invoke(&mid(TM, "keySet", "Ljava/util/Set;", &[]), &[m])
            .expect("keySet");
        let kit = host
            .try_invoke(&mid("Ljava/util/Set;", "iterator", "Ljava/util/Iterator;", &[]), &[keys])
            .expect("keySet iterator");
        let next = mid("Ljava/util/Iterator;", "next", obj, &[]);
        let mut seen = Vec::new();
        for _ in 0..3 {
            let k = host.try_invoke(&next, &[kit]).expect("next key");
            seen.push(host.get_string(k).unwrap().to_string());
        }
        assert_eq!(seen, vec!["apple", "banana", "cherry"]);

        let fk = host
            .try_invoke(&mid(TM, "firstKey", obj, &[]), &[m])
            .expect("firstKey");
        assert_eq!(host.get_string(fk), Some("apple"));
        let lk = host
            .try_invoke(&mid(TM, "lastKey", obj, &[]), &[m])
            .expect("lastKey");
        assert_eq!(host.get_string(lk), Some("cherry"));

        // remove returns the value and shrinks the map.
        let kc = host.alloc_string("cherry".to_string());
        let rm = host.try_invoke(
            &mid("Ljava/util/Map;", "remove", obj, &[obj]),
            &[m, kc],
        );
        assert_eq!(rm, Some(Value::Int(3)));
        let size = host.try_invoke(&mid(TM, "size", "I", &[]), &[m]);
        assert_eq!(size, Some(Value::Int(2)));
    }

    #[test]
    fn string_builder_range_edits() {
        let mut host = HleHost::default();
        let sb = new_builder(&mut host);
        let text = host.alloc_string("Hello world".to_string());
        let app = mid(SB, "append", "Ljava/lang/StringBuilder;", &["Ljava/lang/String;"]);
        host.try_invoke(&app, &[sb, text]);
        let content = |host: &mut HleHost| -> String {
            let r = host
                .try_invoke(&mid(SB, "toString", "Ljava/lang/String;", &[]), &[sb])
                .expect("toString");
            host.get_string(r).unwrap().to_string()
        };
        assert_eq!(content(&mut host), "Hello world");

        let comma = host.alloc_string(",".to_string());
        let ins = mid(SB, "insert", "Ljava/lang/StringBuilder;", &["I", "Ljava/lang/String;"]);
        host.try_invoke(&ins, &[sb, Value::Int(5), comma]);
        assert_eq!(content(&mut host), "Hello, world");

        let set_ch = mid(SB, "setCharAt", "V", &["I", "C"]);
        host.try_invoke(&set_ch, &[sb, Value::Int(0), Value::Int('J' as i32)]);
        assert_eq!(content(&mut host), "Jello, world");

        let del = mid(SB, "delete", "Ljava/lang/StringBuilder;", &["I", "I"]);
        host.try_invoke(&del, &[sb, Value::Int(5), Value::Int(6)]);
        assert_eq!(content(&mut host), "Jello world");

        let there = host.alloc_string("there".to_string());
        let rep = mid(
            SB,
            "replace",
            "Ljava/lang/StringBuilder;",
            &["I", "I", "Ljava/lang/String;"],
        );
        host.try_invoke(&rep, &[sb, Value::Int(6), Value::Int(11), there]);
        assert_eq!(content(&mut host), "Jello there");

        let sub = host
            .try_invoke(&mid(SB, "substring", "Ljava/lang/String;", &["I", "I"]), &[sb, Value::Int(6), Value::Int(11)])
            .expect("substring");
        assert_eq!(host.get_string(sub), Some("there"));

        let idx = host
            .try_invoke(&mid(SB, "indexOf", "I", &["Ljava/lang/String;"]), &[sb, there])
            .expect("indexOf");
        assert_eq!(idx, Value::Int(6));

        host.try_invoke(&mid(SB, "reverse", "Ljava/lang/StringBuilder;", &[]), &[sb]);
        assert_eq!(content(&mut host), "ereht olleJ");

        host.try_invoke(&mid(SB, "deleteCharAt", "Ljava/lang/StringBuilder;", &["I"]), &[sb, Value::Int(0)]);
        assert_eq!(content(&mut host), "reht olleJ");

        // An out-of-range insert raises StringIndexOutOfBounds and
        // leaves the buffer unchanged.
        let bang = host.alloc_string("!".to_string());
        host.try_invoke(&ins, &[sb, Value::Int(99), bang]);
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/lang/StringIndexOutOfBoundsException;")
        );
        assert_eq!(content(&mut host), "reht olleJ");

        // StringBuffer goes through the same dispatch (parity).
        const SBUF: &str = "Ljava/lang/StringBuffer;";
        let buf = host.alloc_instance(SBUF.to_string());
        let init = mid(SBUF, "<init>", "V", &["Ljava/lang/String;"]);
        let hello = host.alloc_string("abc".to_string());
        assert_eq!(host.try_invoke(&init, &[buf, hello]), Some(Value::Int(0)));
        let ins_b = mid(SBUF, "insert", "Ljava/lang/StringBuffer;", &["I", "C"]);
        host.try_invoke(&ins_b, &[buf, Value::Int(1), Value::Int('X' as i32)]);
        let out = host
            .try_invoke(&mid(SBUF, "toString", "Ljava/lang/String;", &[]), &[buf])
            .expect("buffer toString");
        assert_eq!(host.get_string(out), Some("aXbc"));
    }

    #[test]
    fn math_transcendentals_and_exact_ops() {
        let mut host = HleHost::default();
        let math = "Ljava/lang/Math;";
        // Doubles cross the HLE boundary as (lo, hi) Int pairs.
        let darg = |d: f64| -> [Value; 2] {
            let bits = d.to_bits();
            [
                Value::Int(bits as u32 as i32),
                Value::Int((bits >> 32) as u32 as i32),
            ]
        };
        let dun = |host: &mut HleHost, name: &str, d: f64| -> f64 {
            let r = host
                .try_invoke(&mid(math, name, "D", &["D"]), &darg(d))
                .unwrap_or_else(|| panic!("{name}"));
            match r {
                Value::Wide(bits) => f64::from_bits(bits as u64),
                other => panic!("{name} returns wide: {other:?}"),
            }
        };
        assert_eq!(dun(&mut host, "exp", 0.0), 1.0);
        assert_eq!(dun(&mut host, "log", std::f64::consts::E), 1.0);
        assert_eq!(dun(&mut host, "log10", 1000.0), 3.0);
        assert_eq!(dun(&mut host, "cbrt", 27.0), 3.0);
        assert_eq!(dun(&mut host, "sin", 0.0), 0.0);
        assert_eq!(dun(&mut host, "cos", 0.0), 1.0);
        assert_eq!(dun(&mut host, "signum", -2.5), -1.0);
        assert_eq!(dun(&mut host, "signum", 0.0), 0.0);
        let r = host
            .try_invoke(
                &mid(math, "hypot", "D", &["D", "D"]),
                &[Value::Int(0), Value::Int(0x4008_0000), Value::Int(0), Value::Int(0x4010_0000)],
            )
            .expect("hypot(3,4)");
        assert_eq!(r, Value::Wide(5.0f64.to_bits() as i64));

        // floorDiv/floorMod round toward negative infinity, unlike
        // the truncating / and %.
        let fd = host
            .try_invoke(&mid(math, "floorDiv", "I", &["I", "I"]), &[Value::Int(-7), Value::Int(2)])
            .expect("floorDiv");
        assert_eq!(fd, Value::Int(-4));
        let fm = host
            .try_invoke(&mid(math, "floorMod", "I", &["I", "I"]), &[Value::Int(-7), Value::Int(2)])
            .expect("floorMod");
        assert_eq!(fm, Value::Int(1));

        // addExact overflow raises a catchable ArithmeticException.
        let r = host
            .try_invoke(
                &mid(math, "addExact", "I", &["I", "I"]),
                &[Value::Int(i32::MAX), Value::Int(1)],
            )
            .expect("addExact");
        assert_eq!(r, Value::Int(0));
        let exc = host.pending_throw.take().expect("pending throw");
        assert_eq!(
            host.exception_class(exc).as_deref(),
            Some("Ljava/lang/ArithmeticException;")
        );
        let ok = host
            .try_invoke(
                &mid(math, "addExact", "I", &["I", "I"]),
                &[Value::Int(40), Value::Int(2)],
            )
            .expect("addExact ok");
        assert_eq!(ok, Value::Int(42));
    }

    #[test]
    fn string_breadth_split_format_friends() {
        let mut host = HleHost::default();
        let s = host.alloc_string("the quick  brown fox".to_string());
        let pat = host.alloc_string("\\s+".to_string());
        let parts = host
            .try_invoke(&mid(STR, "split", "[Ljava/lang/String;", &["Ljava/lang/String;"]), &[s, pat])
            .expect("split");
        let elems = host.array_elems(parts);
        let texts: Vec<&str> = elems.iter().map(|v| host.get_string(*v).unwrap()).collect();
        assert_eq!(texts, vec!["the", "quick", "brown", "fox"]);

        let csv = host.alloc_string("a,,b,".to_string());
        let comma = host.alloc_string(",".to_string());
        let parts = host
            .try_invoke(&mid(STR, "split", "[Ljava/lang/String;", &["Ljava/lang/String;"]), &[csv, comma])
            .expect("split csv");
        let texts: Vec<String> = host
            .array_elems(parts)
            .iter()
            .map(|v| host.get_string(*v).unwrap().to_string())
            .collect();
        assert_eq!(texts, vec!["a", "", "b"], "limit 0 drops trailing empties");

        let hay = host.alloc_string("hello world hello".to_string());
        let hello_s = host.alloc_string("hello".to_string());
        let first = host
            .try_invoke(&mid(STR, "indexOf", "I", &["Ljava/lang/String;"]), &[hay, hello_s])
            .expect("indexOf");
        assert_eq!(first, Value::Int(0));
        let world = host.alloc_string("world".to_string());
        let there = host.alloc_string("there".to_string());
        let replaced = host
            .try_invoke(
                &mid(STR, "replace", STR, &["Ljava/lang/CharSequence;", "Ljava/lang/CharSequence;"]),
                &[hay, world, there],
            )
            .expect("replace");
        assert_eq!(host.get_string(replaced), Some("hello there hello"));

        // String.format with a positional index and zero padding.
        let fmt_s = host.alloc_string("%2$s=%1$03d".to_string());
        let num = host
            .try_invoke(&mid("Ljava/lang/Integer;", "valueOf", "Ljava/lang/Integer;", &["I"]), &[Value::Int(7)])
            .expect("box 7");
        let label = host.alloc_string("count".to_string());
        let arr = host.alloc_array_elems(vec![num, label]);
        let out = host
            .try_invoke(
                &mid(STR, "format", STR, &["Ljava/lang/String;", "[Ljava/lang/Object;"]),
                &[fmt_s, arr],
            )
            .expect("format");
        assert_eq!(host.get_string(out), Some("count=007"));

        // join over an ArrayList (the Iterable overload).
        let list = new_list(&mut host);
        for w in ["x", "y"] {
            let p = host.alloc_string(w.to_string());
            list_add(&mut host, list, p);
        }
        let dash = host.alloc_string("-".to_string());
        let joined = host
            .try_invoke(
                &mid(STR, "join", STR, &["Ljava/lang/CharSequence;", "Ljava/lang/Iterable;"]),
                &[dash, list],
            )
            .expect("join");
        assert_eq!(host.get_string(joined), Some("x-y"));

        // Formatter accumulates.
        let f = host.alloc_instance("Ljava/util/Formatter;".to_string());
        let r = host.try_invoke(&mid("Ljava/util/Formatter;", "<init>", "V", &[]), &[f]);
        assert_eq!(r, Some(Value::Int(0)));
        let fs = host.alloc_string("n=%d".to_string());
        let arr = host.alloc_array_elems(vec![Value::Int(4)]);
        host.try_invoke(
            &mid("Ljava/util/Formatter;", "format", "Ljava/util/Formatter;", &["Ljava/lang/String;", "[Ljava/lang/Object;"]),
            &[f, fs, arr],
        );
        let out = host
            .try_invoke(&mid("Ljava/util/Formatter;", "toString", STR, &[]), &[f])
            .expect("formatter toString");
        assert_eq!(host.get_string(out), Some("n=4"));
    }
}
