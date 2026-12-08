//! Framework HLE stubs.

use crate::android::dex::{HandleKind, MethodId};
use crate::apkrt::binxml::ResValue;

/// One declared field of a DEX class, as reflection sees it
/// (fork milestone 19): filled by `Vm::new` from the class def,
/// with the field's annotations resolved against the DEX's
/// string/type/field tables.
#[derive(Debug, Clone)]
pub struct DexFieldInfo {
    pub field_idx: u32,
    pub name: String,
    pub type_desc: String,
    pub access_flags: u32,
    pub is_static: bool,
    pub annotations: Vec<DexAnnotation>,
}

/// One annotation on a DEX field (fork milestone 19), resolved:
/// element values are `DexAnnValue`s, not raw table indices.
#[derive(Debug, Clone)]
pub struct DexAnnotation {
    pub type_desc: String,
    pub elements: Vec<(String, DexAnnValue)>,
}

/// An annotation element value with all DEX table indices
/// resolved (fork milestone 19).
#[derive(Debug, Clone)]
pub enum DexAnnValue {
    Str(String),
    Int(i64),
    Bool(bool),
    Double(f64),
    Float(f32),
    /// A class literal element: the type descriptor.
    Class(String),
    /// An enum constant element: (enum class descriptor,
    /// constant name).
    Enum(String, String),
    Array(Vec<DexAnnValue>),
    Annotation(DexAnnotation),
    Null,
}

#[derive(Debug, Clone, Default)]
pub struct HleHost {
    pub logs: Vec<String>,
    pub canvas_text: String,
    pub objects: Vec<HleObject>,
    /// Canonical `Class` objects by descriptor (fork milestone
    /// 18): on a real device `Foo.class`, `Class.forName` and
    /// `getClass()` all return the *same* Class instance, and
    /// library code compares them with `==`/`equals` (identity
    /// for Class) — AndroidX's InitializerViewModelFactory finds
    /// its initializers that way. `alloc_class` consults this
    /// cache so identity holds here too.
    pub class_cache: std::collections::HashMap<String, Value>,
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
    /// Views inflated from compiled layouts whose class is
    /// defined by the app's own DEX (fork milestone 17), paired
    /// with an `AttributeSet` object positioned on their element.
    /// On a real device `LayoutInflater` runs the widget's
    /// `(Context, AttributeSet)` constructor reflectively as it
    /// inflates; the host cannot execute DEX, so it queues the
    /// pair here and the interpreter runs the constructor
    /// synchronously at the next invoke boundary (see
    /// `VirtualMachine::drain_view_inits`). Without this, DEX
    /// widget fields the constructor initialises (Toolbar's
    /// hidden-view list, …) stay null for the class's own
    /// methods.
    pub pending_view_inits: Vec<(Value, Value)>,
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
    /// SQLite databases (fork milestone 19), keyed by database
    /// name: the tables behind every `SQLiteDatabase` handle of
    /// that name. In-memory only, living for the `AppRuntime`
    /// session — the database analogue of the `prefs` stores.
    pub databases: std::collections::HashMap<String, crate::android::sqlite::Database>,
    /// `SQLiteOpenHelper` instance state (fork milestone 19),
    /// keyed by the helper object's slot: what its constructor
    /// recorded and the handle it opened. See `DbHelperState`.
    pub db_helpers: std::collections::HashMap<u32, DbHelperState>,
    /// Helper lifecycle callbacks waiting for the interpreter
    /// (fork milestone 19): `onConfigure` / `onCreate` /
    /// `onUpgrade` / `onDowngrade` / `onOpen` are DEX methods on
    /// the app's helper subclass, so the HLE `getWritableDatabase`
    /// queues them and the interpreter drains the queue right
    /// after the call, before the caller's next instruction.
    pub pending_db_callbacks: std::collections::VecDeque<DbCallback>,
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
    /// Descriptors of every class the loaded DEX defines (fork
    /// milestone 16), filled by `Vm::new`. Backs the honest
    /// `Class.forName` / `ClassLoader.loadClass`: a class outside
    /// the framework prefixes must be in this set to "exist",
    /// otherwise the lookup raises `ClassNotFoundException` the
    /// way ART does — Kotlin's `Reflection` factory bootstrap, for
    /// one, branches on exactly that exception.
    pub dex_classes: std::collections::HashSet<String>,
    /// Constructors the loaded DEX declares (fork milestone 18),
    /// filled by `Vm::new`: class descriptor → `(parameter
    /// descriptors, is-public)` per declared `<init>`. Backs
    /// `Class.getConstructor` / `getDeclaredConstructor` with real
    /// DEX reflection — before this, the lookup fell through to
    /// the generic stub, answered null, and AndroidX's
    /// `PreferenceInflater.createItem` NPE'd on
    /// `Constructor.setAccessible`.
    pub dex_constructors:
        std::collections::HashMap<String, Vec<(Vec<String>, bool)>>,
    /// Declared fields of every DEX class (fork milestone 19),
    /// filled by `Vm::new`: class descriptor → field infos with
    /// annotations resolved against the DEX's tables. Backs
    /// `Class.getDeclaredFields()` and the `Field` reflection
    /// surface — uhabits' `Repository` builds its SQL from
    /// `@Column`-annotated model fields.
    pub dex_fields: std::collections::HashMap<String, Vec<DexFieldInfo>>,
    /// Superclass of every DEX class (fork milestone 19),
    /// filled by `Vm::new`, for the reflection walks that cross
    /// class boundaries (`Class.getFields`, `getField`).
    pub dex_parents: std::collections::HashMap<String, String>,
    /// Annotation element defaults (fork milestone 19), filled
    /// by `Vm::new` from the DEX's `AnnotationDefault` metadata:
    /// annotation type descriptor → default element values, the
    /// fallback when an annotation use site omits an element.
    pub annotation_defaults:
        std::collections::HashMap<String, Vec<(String, DexAnnValue)>>,
    /// A stream terminal operation waiting for the VM to
    /// execute it with DEX function calls (fork milestone 19);
    /// set by `try_invoke_stream`, consumed by the VM inside
    /// the invoke that produced it.
    pub pending_stream_terminal: Option<StreamTerminal>,
    /// Class-level annotations per DEX class (fork milestone
    /// 19), filled by `Vm::new`, behind `Class.getAnnotations()`
    /// and friends.
    pub class_annotations:
        std::collections::HashMap<String, Vec<DexAnnotation>>,
    /// Declared methods per DEX class (fork milestone 19),
    /// filled by `Vm::new`, behind `Class.getDeclaredMethod(s)`
    /// reflection.
    pub dex_methods: std::collections::HashMap<String, Vec<DexMethodInfo>>,
    /// A reflective invocation waiting for the VM to execute
    /// it (fork milestone 19); set by `Method.invoke` /
    /// `Constructor.newInstance`, consumed inside the invoke.
    pub pending_reflect_invoke: Option<ReflectInvoke>,
    /// The manifest's `<service>` class descriptors (fork
    /// milestone 18), seeded by `AppRuntime::load`: the
    /// components the service registry may instantiate.
    pub manifest_services: Vec<String>,
    /// Service operations recorded by the HLE (fork milestone
    /// 18), drained by `AppRuntime::drain_services` between host
    /// entry points — the `pending_start` pattern: HLE methods
    /// cannot run the service's DEX lifecycle, so the runtime
    /// instantiates and dispatches it after the caller's batch.
    pub pending_service_ops: std::collections::VecDeque<ServiceOp>,
    /// Running services (fork milestone 18), keyed by component
    /// class descriptor: the instance and its start state. A
    /// service is "running" from its `onCreate` until its
    /// `onDestroy`; the runtime owns the lifecycle, the host
    /// owns this record.
    pub running_services: std::collections::HashMap<String, ServiceRecord>,
    /// Live `bindService` bindings (fork milestone 18), keyed by
    /// the `ServiceConnection` object's key: the component it is
    /// bound to. `onServiceConnected` is delivered by the runtime
    /// when the binding is established.
    pub service_bindings: std::collections::HashMap<u32, String>,
    /// Notifications handed to `Service.startForeground` (fork
    /// milestone 18): `(notification id, notification object)`.
    /// There is no notification shade here; the record and the
    /// log line are the observable effect, exactly like toasts.
    pub foreground_notifications: Vec<(i32, Value)>,
    /// Dynamically registered broadcast receivers (fork milestone
    /// 18): `(receiver object, filter actions, registrant
    /// context)`. `sendBroadcast` queues into
    /// `pending_broadcasts`; the runtime delivers `onReceive`
    /// between batches to every receiver whose filter names the
    /// intent's action.
    pub broadcast_receivers: Vec<(Value, Vec<String>, Value)>,
    /// Broadcast intents waiting for delivery (fork milestone 18).
    pub pending_broadcasts: std::collections::VecDeque<Value>,
    /// Per-activity options menus (fork milestone 16), keyed by the
    /// activity object's handle: the `android.view.Menu` object the
    /// runtime built for that activity's `onCreateOptionsMenu`.
    /// Activities whose callback returned false (or was never
    /// overridden) have no entry — they show no menu.
    pub activity_menus: std::collections::HashMap<u32, Value>,
    /// The host's shared `android.view.MenuInflater` (fork
    /// milestone 16), handed out by `Activity.getMenuInflater()`.
    pub menu_inflater: Option<Value>,
    /// Monotonic identity source for menu items (fork milestone
    /// 16): every item added to any menu takes the next value as
    /// its `MenuItemData::uid`.
    pub next_menu_uid: u64,
    /// System services handed out by `Context.getSystemService`
    /// (fork milestone 16), one object per service name.
    pub system_services: std::collections::HashMap<String, Value>,
    /// The main Looper and main Thread singletons (fork
    /// milestone 16), allocated on first request.
    pub main_looper: Option<Value>,
    pub main_thread: Option<Value>,
    /// `java.lang.Enum` constant state (fork milestone 16), by
    /// object key: `(name, ordinal)` captured from the swallowed
    /// `Enum.<init>(String, int)` call. Enum fields are private
    /// and framework-owned, so they cannot ride the DEX field
    /// table; without this, `ordinal()` read 0 for every constant
    /// and the stubbed `compareTo` made every
    /// `Lifecycle.State.isAtLeast(...)` come out true.
    pub enum_info: std::collections::HashMap<u32, (String, i32)>,
    /// The `ThreadLocalRandom.current()` singleton (fork
    /// milestone 16).
    pub thread_local_random: Option<Value>,
    /// The default `Locale` (fork milestone 16): `en_US`, the
    /// emulated device's locale. Also what
    /// `Configuration.locale` reads (via `framework_field_value`,
    /// which is `&self` and so can only hand out an object
    /// allocated earlier — this is created alongside the shared
    /// Configuration).
    pub default_locale: Option<Value>,
    /// The session's `android.app.Application` object (fork
    /// milestone 16): what `Activity.getApplication()` and
    /// `Context.getApplicationContext()` return. ART attaches it
    /// before `onCreate`; AndroidX's `getViewModelStore()` throws
    /// when it is null, so the HLE hands out a real (plain
    /// instance) object from the start.
    pub application: Option<Value>,
    /// The `java.lang.Runtime` singleton (fork milestone 19).
    pub runtime_instance: Option<Value>,
    /// Per-activity `Window` objects (fork milestone 16), keyed
    /// by the activity object's key, like `activity_menus`.
    pub windows: std::collections::HashMap<u32, Value>,
    /// The `PackageManager` singleton (fork milestone 16).
    pub package_manager: Option<Value>,
    /// Per-activity framework `FragmentManager` objects (fork
    /// milestone 16), keyed like `windows`.
    pub framework_fragment_managers: std::collections::HashMap<u32, Value>,
    /// Per-WebView `WebSettings` objects (fork milestone 16),
    /// keyed by the view's object key.
    pub web_settings: std::collections::HashMap<u32, Value>,
    /// Paths the app created as directories / files through the
    /// `java.io.File` model (fork milestone 16): the runtime's
    /// only file-existence state (fresh-install semantics).
    pub file_dirs: std::collections::HashSet<String>,
    pub file_files: std::collections::HashSet<String>,
    /// The host's shared `java.lang.ClassLoader` (fork milestone
    /// 16): one app loader for the whole session, returned by
    /// `Class.getClassLoader()`; its `loadClass` resolves like
    /// `Class.forName`.
    pub app_class_loader: Option<Value>,
    /// An `invalidateOptionsMenu()` request waiting for the
    /// runtime (fork milestone 16): the activity whose menu must
    /// be rebuilt at the next host entry point. HLE methods cannot
    /// run the DEX callback synchronously, so — like navigation
    /// and runnables — it is drained by `AppRuntime`.
    pub pending_menu_refresh: Option<Value>,
    /// The manifest's `<application android:theme>` style
    /// resource ID (fork milestone 17), seeded by
    /// `AppRuntime::load`; 0 when the app declares none. The base
    /// style of every context's theme.
    pub app_theme: u32,
    /// Per-activity manifest `android:theme` style IDs (fork
    /// milestone 17), keyed by activity class descriptor: an
    /// activity with an entry starts with that theme instead of
    /// the application theme.
    pub manifest_activity_themes: std::collections::HashMap<String, u32>,
    /// Themes set imperatively with `Context.setTheme(int)`
    /// (fork milestone 17), keyed by the context object's key:
    /// they replace the manifest-derived theme for that context.
    pub theme_overrides: std::collections::HashMap<u32, u32>,
    /// `ContextThemeWrapper` state (fork milestone 17), keyed by
    /// the wrapper object's key: `(base context, theme style)`.
    /// A wrapper's theme is its base context's theme with its
    /// own style applied on top.
    pub wrapper_themes: std::collections::HashMap<u32, (Value, Vec<u32>)>,
    /// The `Resources$Theme` object handed out per context by
    /// `getTheme()` (fork milestone 17), keyed by the context
    /// object's key — Android returns the same Theme object for
    /// the same context every time.
    pub context_themes: std::collections::HashMap<u32, Value>,
    /// The shared `AssetManager` object (fork milestone 17).
    pub asset_manager: Option<Value>,
    /// Contents written into `android.util.TypedValue`
    /// out-parameters (fork milestone 17), keyed by the
    /// TypedValue object's key: `TypedArray.getValue` and
    /// `Theme.resolveAttribute` store here, and the interpreter's
    /// field hook (`framework_field_value`) serves the object's
    /// `type` / `data` / `string` / `resourceId` fields from it —
    /// TypedValue's fields are framework-owned, so they cannot
    /// ride the DEX field table.
    pub typed_values: std::collections::HashMap<u32, TypedVal>,
    /// Instance fields of host-modelled objects (fork milestone
    /// 17): objects whose state the host keeps in a dedicated
    /// variant (a `View` above all) have no room for the DEX
    /// instance fields their class declares — an
    /// AppCompatTextView converted to a host View by its
    /// `TextView.<init>` still stores its helper objects in real
    /// fields. Keyed by object key (see `obj_key`), then by DEX
    /// field index, exactly like `Instance`'s own field list.
    pub extra_fields: std::collections::HashMap<u32, Vec<(u32, Value)>>,
    /// The shared `WindowInsets.CONSUMED` instance (fork
    /// milestone 17), served for the framework static field —
    /// AndroidX reads it in class initialisers.
    pub window_insets_consumed: Option<Value>,
    /// The shared `Boolean.TRUE` / `Boolean.FALSE` singletons
    /// (fork milestone 18), served for the framework static
    /// fields: library code reads them with `sget-object`
    /// (FragmentManager's op generation stores `Boolean.FALSE`
    /// into a list it later unboxes), and the framework class
    /// initialiser that would set them never runs here.
    pub boolean_true: Option<Value>,
    pub boolean_false: Option<Value>,
    /// The loaded APK's `targetSdkVersion` (fork milestone 17),
    /// seeded from the manifest by the runtime: what
    /// `ApplicationInfo.targetSdkVersion` reports.
    pub target_sdk: u32,
    /// The shared `ApplicationInfo` object (fork milestone 17)
    /// handed out by `Context.getApplicationInfo` and the
    /// package manager; its public fields are served by
    /// `framework_field_value`.
    pub app_info: Option<Value>,
    /// Each window's content parent view (fork milestone 17),
    /// keyed by the window's object key. PhoneWindow keeps this
    /// as a field (`mContentParent`); it cannot be recovered by
    /// an ID search at `setContentView` time because AppCompat
    /// retires the group's `android.R.id.content` ID to -1
    /// before installing its sub-decor.
    pub window_content_parents: std::collections::HashMap<u32, Value>,
    /// `META-INF/services` discovery data (fork milestone 17),
    /// seeded by `AppRuntime::load`: interface binary name →
    /// provider class binary names, in file order.
    pub service_providers: std::collections::HashMap<String, Vec<String>>,
    /// The APK's bundled assets (fork milestone 17), seeded by
    /// `AppRuntime::load`: path inside `assets/` → bytes.
    pub assets: std::collections::HashMap<String, Vec<u8>>,
    /// Classpath resources (fork milestone 19), seeded by
    /// `AppRuntime::load`: full ZIP entry path → bytes, behind
    /// `Class.getResourceAsStream` and the ClassLoader lookups.
    pub classpath_resources: std::collections::HashMap<String, Vec<u8>>,
    /// The in-memory file store (fork milestone 17): file path →
    /// contents, behind the `java.io` stream surface. A fresh
    /// store is a fresh install — nothing persists across
    /// sessions. `file_files` / `file_dirs` remain the existence
    /// index; every store entry is also in `file_files`.
    pub file_store: std::collections::HashMap<String, Vec<u8>>,
    /// Constructor runs a host factory asked for (fork milestone
    /// 17, generalised in 18): `(class descriptor, instance,
    /// parameter descriptors, argument values)`. HLE methods
    /// cannot run DEX code, so the factory allocates the instance
    /// and queues its `<init>` here; the interpreter drains the
    /// queue synchronously right after the HLE invoke returns —
    /// before the calling DEX code can observe the object — which
    /// is the same re-entrant pattern `<clinit>` execution uses.
    /// Producers: `ServiceLoader` iteration (no-arg provider
    /// constructors) and `Constructor.newInstance` (fork milestone
    /// 18, arbitrary signatures).
    pub pending_sync_inits:
        std::collections::VecDeque<(String, Value, Vec<String>, Vec<Value>)>,
    /// Entropy state for `UUID.randomUUID` (fork milestone 18):
    /// a xorshift64* generator, seeded from the wall clock on
    /// first use (0 = unseeded). Not cryptographic — UUIDs here
    /// are identity tokens (fragment tags), not secrets.
    pub rng_state: u64,
    /// `Class.getModifiers()` answers (fork milestone 18):
    /// descriptor → access flags, filled by `Vm::new` from the
    /// DEX — the InnerClasses annotation's flags when present
    /// (a member class's `static` bit lives there), else the
    /// class def's own flags.
    pub dex_modifiers: std::collections::HashMap<String, u32>,
}

/// One stage of a `java.util.stream.Stream` pipeline (fork
/// milestone 19). Function-valued stages carry the function
/// object as a host `Value`: host-evaluable stages (distinct,
/// natural sort, skip, limit) apply in the HLE, while function
/// stages are applied by the VM at terminal time (see
/// `StreamTerminal`), which can call DEX function objects
/// synchronously.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamOp {
    Map(Value),
    Filter(Value),
    FlatMap(Value),
    Peek(Value),
    Distinct,
    /// `None` = natural ordering.
    Sorted(Option<Value>),
    Skip(i64),
    Limit(i64),
}

/// A stream terminal operation the HLE cannot finish on its
/// own because it must call DEX function objects (fork
/// milestone 19). The host records it in
/// `HleHost::pending_stream_terminal` and returns a placeholder;
/// the VM executes it inside the invoke (via
/// `call_dex_bounded`) and substitutes the real result.
#[derive(Debug, Clone)]
pub enum StreamTerminal {
    /// Apply the pipeline, then run the `Collector` protocol
    /// (a foreign/DEX collector, or a host collector whose
    /// pipeline had function stages).
    Collect { stream: Value, collector: Value },
    ForEach { stream: Value, consumer: Value },
    AnyMatch { stream: Value, predicate: Value },
    AllMatch { stream: Value, predicate: Value },
    NoneMatch { stream: Value, predicate: Value },
    Reduce {
        stream: Value,
        identity: Option<Value>,
        op: Value,
        /// The one-argument `reduce(op)` form answers an
        /// `Optional`; the identity forms answer the raw value.
        wrap_optional: bool,
    },
    Min { stream: Value, comparator: Value },
    Max { stream: Value, comparator: Value },
    /// Apply the pipeline and answer an iterator over the
    /// materialised elements.
    Iterator { stream: Value },
    /// Apply the pipeline and answer the elements as an array.
    ToArray { stream: Value },
    /// Apply the pipeline and answer its length (a `long`).
    Count { stream: Value },
    /// Apply the pipeline and answer its first element as an
    /// `Optional`.
    First { stream: Value },
    /// `Optional.ifPresent(consumer)`: run the consumer on the
    /// value when present; the invoke's own result stands.
    OptionalIfPresent { value: Value, consumer: Value },
    /// `Optional.orElseGet(supplier)`: answer the supplier's
    /// result.
    OptionalOrElseGet { supplier: Value },
}

/// One declared method of a DEX class, as reflection sees it
/// (fork milestone 19): filled by `Vm::new` from the class def
/// and the DEX method table, behind `Class.getDeclaredMethod`
/// and `Method.invoke`.
#[derive(Debug, Clone)]
pub struct DexMethodInfo {
    pub method_idx: u32,
    pub name: String,
    pub params: Vec<String>,
    pub ret: String,
    pub access_flags: u32,
}

/// A reflective invocation the VM must execute (fork milestone
/// 19): `Method.invoke` / `Constructor.newInstance` on a
/// DEX-implemented target. The host records it in
/// `HleHost::pending_reflect_invoke` with the target's method
/// index and the already-unboxed arguments (receiver first);
/// the VM runs it inside the invoke and substitutes the
/// result (for a constructor, the new instance).
#[derive(Debug, Clone)]
pub enum ReflectInvoke {
    Method {
        method_idx: u32,
        /// Return type descriptor, for boxing the raw result.
        ret: String,
        args: Vec<Value>,
    },
    Constructor {
        method_idx: u32,
        instance: Value,
        args: Vec<Value>,
    },
}

/// The host-implemented `java.util.stream.Collector` shapes
/// (fork milestone 19), produced by the `Collectors` factory
/// methods the HLE serves.
#[derive(Debug, Clone, PartialEq)]
pub enum HostCollector {
    ToList,
    ToSet,
    Joining {
        delimiter: String,
        prefix: String,
        suffix: String,
    },
    Counting,
}

/// One running service's record (fork milestone 18).
#[derive(Debug, Clone)]
pub struct ServiceRecord {
    /// The service instance (a DEX object of the service class).
    pub instance: Value,
    /// The most recent `startId` delivered to `onStartCommand`
    /// (0 when the service was only ever bound). `stopSelfResult`
    /// compares against this.
    pub last_start_id: i32,
    /// Whether the service is in the started state (a `startService`
    /// is outstanding). A bound-only service has this false and is
    /// destroyed when its last binding goes away.
    pub started: bool,
    /// Whether `startForeground` is in effect.
    pub foreground: bool,
    /// The `ServiceConnection` objects currently bound.
    pub bindings: Vec<Value>,
}

/// A service operation recorded by the HLE (fork milestone 18),
/// drained by `AppRuntime::drain_services`.
#[derive(Debug, Clone)]
pub enum ServiceOp {
    /// `startService` / `startForegroundService` for an explicit
    /// component intent.
    Start { intent: Value, foreground: bool },
    /// `stopService` for an explicit component intent.
    Stop { intent: Value },
    /// `bindService(intent, conn, flags)`.
    Bind {
        intent: Value,
        conn: Value,
        flags: i32,
    },
    /// `unbindService(conn)`.
    Unbind { conn: Value },
    /// `Service.stopSelf()` / `stopSelf(startId)` /
    /// `stopSelfResult(startId)` issued by the service instance
    /// itself.
    StopSelf {
        service: Value,
        start_id: Option<i32>,
    },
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

/// A resolved resource value (fork milestone 17): the payload
/// of one `TypedArray` slot or one `TypedValue` out-parameter.
/// `ty`/`data` are the raw `ResValue` type and data *after*
/// theme-attribute references (`?attr/…`) have been chased —
/// references (`@…`) are deliberately kept as references, since
/// `getResourceId` and friends must report them. `string` is the
/// materialised string for `TYPE_STRING` values; `string_obj` is
/// that string as an allocated object, filled when the value is
/// written into a `TypedValue` (whose `string` field the DEX
/// reads directly).
#[derive(Debug, Clone)]
pub struct TypedVal {
    pub ty: u8,
    pub data: u32,
    pub string: Option<String>,
    pub string_obj: Option<Value>,
    /// The resource ID this value was referenced by, when it
    /// came from a reference (`@…`) or an attribute chase that
    /// ended at one — what `TypedValue.resourceId` reports.
    /// 0 for values that were written literally.
    pub res_id: u32,
}

/// One event of a flattened compiled-XML document (fork
/// milestone 17), the stream an `XmlParser` walks. Attributes
/// keep their resource IDs and typed values, which is what both
/// `XmlResourceParser` getters and the `AttributeSet` form of
/// `obtainStyledAttributes` read.
#[derive(Debug, Clone)]
pub enum XmlEvent {
    Start {
        name: String,
        attrs: Vec<crate::apkrt::binxml::XmlAttr>,
    },
    End {
        name: String,
    },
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
    /// An `android.content.IntentFilter` (fork milestone 18):
    /// the action list is the only state broadcast delivery
    /// matches on; categories, data schemes and priorities are
    /// accepted by the setters and not modelled.
    IntentFilter { actions: Vec<String> },
    /// A `java.util.UUID` (fork milestone 18): the two 64-bit
    /// halves (most, least). Fragment identity is
    /// `UUID.randomUUID().toString()` (`Fragment.mWho`), so a
    /// stubbed null here NPEs every fragment construction.
    Uuid(u64, u64),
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
    /// A `java.util.LinkedHashSet` (fork milestone 17): the
    /// same insertion-ordered storage as `HashSet` (which is
    /// what this host's sets keep anyway), with its own class
    /// identity — commonmark's static factory tables are built
    /// in LinkedHashSets.
    LinkedHashSet(Vec<Value>),
    /// A `java.util.LinkedList` (fork milestone 14): a value vector
    /// used with deque discipline — the head is index 0, so
    /// `addFirst`/`pollLast` and friends are vector operations.
    /// Elements are VM `Value`s, like `ArrayList`.
    LinkedList(Vec<Value>),
    /// A `java.util.concurrent.CopyOnWriteArrayList` (fork
    /// milestone 16): the same value-vector storage as `ArrayList`
    /// (copy-on-write snapshot iteration is indistinguishable at
    /// this scale — iterators here snapshot anyway). AndroidX
    /// listener registries (`ContextAwareHelper`, FragmentManager)
    /// are built on it, so an unconverted instance was fatal to
    /// ComponentActivity construction.
    CopyOnWriteArrayList(Vec<Value>),
    /// A `java.util.concurrent.CopyOnWriteArraySet` (fork
    /// milestone 16): set semantics over the same vector storage
    /// as `HashSet`.
    CopyOnWriteArraySet(Vec<Value>),
    /// A `java.util.TreeMap` (fork milestone 14): key/value pairs
    /// kept sorted by the keys' natural ordering (`natural_cmp`) at
    /// insertion time, so `keySet`/`entrySet` iteration comes out
    /// sorted with no extra work. A `TreeMap(Comparator)` constructor
    /// is accepted but the comparator is not consulted — natural
    /// ordering is used (documented in MILESTONE.md).
    TreeMap(Vec<(Value, Value)>),
    /// A `java.util.LinkedHashMap` (fork milestone 16): the same
    /// insertion-ordered pair vector as `HashMap` — which is
    /// exactly LinkedHashMap's contract (iteration in insertion
    /// order). It is a separate variant so `class_of` reports the
    /// real class: Kotlin's `MapsKt.mapOf` builds one, and before
    /// this variant existed the object stayed a plain instance
    /// whose `Map.put` fell through to the stub and silently
    /// dropped every entry.
    LinkedHashMap(Vec<(Value, Value)>),
    /// A `java.util.WeakHashMap` (fork milestone 18): the same
    /// pair-vector storage, but keys compare by *identity* (the
    /// class's contract — it exists to key registries by object,
    /// e.g. AndroidX's SafeIterableMap iterator registry, whose
    /// `remove` iterates `keySet()` and NPE'd on the stubbed
    /// null). References are held strongly: entries are not
    /// expunged when a key would be garbage-collected on a real
    /// device (no GC exists here to observe it) — the documented
    /// simplification.
    WeakHashMap(Vec<(Value, Value)>),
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
    /// An `android.graphics.Typeface` (fork milestone 19):
    /// just the style bits — this host does not rasterise
    /// glyphs, but `createFromAsset` and friends must return a
    /// real object (uhabits' icon font load null-checks it).
    Typeface { style: i32 },
    /// An `android.view.WindowInsetsController` (fork milestone
    /// 19): a no-op handle — system-bar visibility calls land
    /// here and do nothing, as befits a host with no system UI.
    WindowInsetsController,
    /// An `android.animation` animator (fork milestone 19):
    /// `ValueAnimator` / `ObjectAnimator` / `AnimatorSet`.
    /// Animations never progress in this host (there is no
    /// frame clock); the object exists so construction-time
    /// wiring (listeners, durations, interpolators) works and
    /// `start()` is a no-op, matching how the host treats other
    /// time-based UI.
    Animator { class: String },
    /// A `java.util.concurrent.atomic.*FieldUpdater` (fork
    /// milestone 19): the target class + field it updates,
    /// resolved against the DEX field table at creation.
    /// `kind` is 0 = reference, 1 = int, 2 = long.
    FieldUpdater {
        field_idx: Option<u32>,
        type_desc: String,
        kind: u8,
    },
    /// A `java.lang.reflect.Method` handle (fork milestone 17),
    /// produced by `Class.getMethod` / `getDeclaredMethod` for
    /// the framework methods the host actually models (see
    /// `framework_reflect_method`). Carries the declaring class,
    /// name and parameter descriptors so `Method.invoke` can
    /// dispatch, plus the accessible flag `setAccessible` flips.
    ReflectMethod {
        class: String,
        name: String,
        params: Vec<String>,
        accessible: bool,
        /// The DEX method index when the method is implemented
        /// in the loaded DEX (fork milestone 19); 0 for a
        /// framework method the HLE dispatches directly.
        method_idx: u32,
        /// The method's return type descriptor.
        ret: String,
        /// DEX access flags (0 for framework entries).
        access_flags: u32,
    },
    /// A `java.lang.reflect.Constructor` handle (fork milestone
    /// 18), produced by `Class.getConstructor` /
    /// `getDeclaredConstructor` for a constructor the loaded DEX
    /// actually declares (see `HleHost::dex_constructors`).
    /// `newInstance` allocates the instance and queues the real
    /// DEX `<init>` on `pending_sync_inits`, so the object the
    /// caller receives is fully constructed before its next
    /// instruction — the mechanism AndroidX's `PreferenceInflater`
    /// (and every other reflective factory) depends on.
    ReflectConstructor {
        class: String,
        params: Vec<String>,
        accessible: bool,
    },
    /// A `java.lang.invoke.MethodType` produced by
    /// `const-method-type` (fork milestone 13): the proto it names,
    /// resolved at load. Exists so code can hold and pass method
    /// types; nothing in the current surface interprets it further.
    MethodType(crate::android::dex::ProtoId),
    /// A `java.lang.reflect.Field` handle (fork milestone 19),
    /// produced by `Class.getDeclaredFields` / `getField` from
    /// the DEX's declared fields (`dex_fields`). `field_idx` is
    /// the merged-DEX field index — the same key the VM's
    /// instance-field storage uses, so reflective `get`/`set`
    /// read and write the object's real fields.
    ReflectField {
        class: String,
        field_idx: u32,
        name: String,
        type_desc: String,
        access_flags: u32,
        accessible: bool,
    },
    /// A materialised annotation instance (fork milestone 19):
    /// the object `Field.getAnnotations()` hands out and app
    /// code invokes element methods on (`@Column.name()`).
    /// Elements stay in their resolved DEX form and are
    /// converted to host values at call time, where the element
    /// method's return type is known.
    AnnotationInstance {
        type_desc: String,
        elements: Vec<(String, DexAnnValue)>,
    },
    /// A `java.util.stream.Stream` (fork milestone 19): the
    /// source elements plus the pipeline stages recorded so
    /// far. Terminal operations either evaluate in the host
    /// (function-free pipelines) or are handed to the VM via
    /// `pending_stream_terminal`.
    Stream {
        elems: Vec<Value>,
        ops: Vec<StreamOp>,
    },
    /// A host-implemented `java.util.stream.Collector` (fork
    /// milestone 19), from the `Collectors` factories.
    StreamCollector(HostCollector),
    /// A `java.util.Optional` (fork milestone 19).
    OptionalVal(Option<Value>),
    /// A `java.util.TimeZone` (fork milestone 19): just the
    /// zone ID — this host models every zone as UTC-like
    /// (offset 0, no DST), which keeps date math deterministic
    /// in the sandbox.
    TimeZone { id: String },
    /// The `java.util.concurrent.atomic` scalar family (fork
    /// milestone 19): real values behind real CAS semantics —
    /// Kotlin's `ConstrainedOnceSequence` gates its single
    /// iteration on `AtomicBoolean.compareAndSet`, and a stub
    /// `false` makes the *first* use throw.
    AtomicInt(i32),
    AtomicLong(i64),
    AtomicBool(bool),
    AtomicRef(Value),
    /// An `android.app.AlertDialog` (fork milestone 12): the state
    /// an `AlertDialog$Builder` accumulated, copied at `create()`.
    /// `show()` records the dialog on the host (`current_dialog`);
    /// the runtime delivers button/item clicks and dismisses it.
    AlertDialog(DialogData),
    /// An `android.app.AlertDialog$Builder` (fork milestone 12):
    /// accumulates `DialogData`; its setters return the builder
    /// itself, as the fluent API requires.
    DialogBuilder(DialogData),
    /// An `android.view.Menu` (fork milestone 16): the options
    /// menu the runtime hands to `onCreateOptionsMenu`. See
    /// `MenuData`.
    Menu(MenuData),
    /// An `android.view.SubMenu` (fork milestone 16): a `Menu`
    /// owned by one item of another menu; its `MenuData` records
    /// the parent item for `SubMenu.getItem()`.
    SubMenu(MenuData),
    /// An `android.view.MenuItem` (fork milestone 16): a live
    /// handle on one item of a menu — the menu object plus the
    /// item's host-unique uid, resolved on every access, so
    /// handles handed out before a mutation (or held by app code
    /// across callbacks, as Editor holds its search item) always
    /// see current state. The uid, not the item ID, is the
    /// identity: sibling items routinely share one ID. The ID is
    /// kept alongside for `getItemId` without a lookup.
    MenuItem {
        menu: Value,
        id: i32,
        uid: u64,
    },
    /// An `android.view.MenuInflater` (fork milestone 16): a
    /// stateless handle; `inflate(int, Menu)` parses the compiled
    /// menu XML through the host's resource table.
    MenuInflater,
    /// The session's app `java.lang.ClassLoader` (fork milestone
    /// 16): a stateless handle whose `loadClass` resolves names
    /// exactly like `Class.forName`.
    ClassLoader,
    /// A `java.nio.charset.Charset` (fork milestone 16): the
    /// canonical name is the whole state — encoding itself never
    /// happens in the HLE paths that ask for charsets (menu
    /// building in Editor's `onPrepareOptionsMenu` reads the
    /// *names* out of `availableCharsets()`).
    Charset(String),
    /// A system service handed out by `Context.getSystemService`
    /// (fork milestone 16): the service name (`"layout_inflater"`,
    /// `"input_method"`, …). Stateless and inert, except the
    /// layout inflater, whose `inflate` really inflates. The
    /// generic invoke stub already answers calls on it with
    /// zero values, which is the right behaviour for the input
    /// method / clipboard / window managers' fire-and-forget
    /// surface.
    SystemService(String),
    /// The main `android.os.Looper` (fork milestone 16): a
    /// singleton handle. There is one thread in this runtime —
    /// the host drives everything — so the main looper and the
    /// current thread are constants, which is all framework code
    /// (AndroidX lifecycle checks) ever asks.
    Looper,
    /// An `android.view.ViewConfiguration` (fork milestone 18):
    /// a stateless handle — the scaled getters answer AOSP's
    /// standard values at the emulated density (see
    /// `try_invoke_view_configuration`). RecyclerView's
    /// constructor dereferences the object, so the stubbed
    /// null from `ViewConfiguration.get` was fatal to it.
    ViewConfiguration,
    /// A `java.lang.Thread` (fork milestone 16): just a name —
    /// the runtime's single thread is `"main"`.
    Thread(String),
    /// A `java.util.Random` (fork milestone 16): a SplitMix64
    /// state. `thread_local` marks the object as the
    /// `ThreadLocalRandom.current()` singleton (its class is
    /// `java.util.concurrent.ThreadLocalRandom`, a `Random`
    /// subclass); the arithmetic is identical.
    Random {
        state: u64,
        thread_local: bool,
    },
    /// A `java.util.Locale` (fork milestone 16): language /
    /// country / variant, the whole observable state for the
    /// `toLanguageTag` / `getLanguage` surface AppCompat's
    /// configuration code reads.
    Locale {
        language: String,
        country: String,
        variant: String,
    },
    /// An `android.os.LocaleList` (fork milestone 16): the
    /// locales in order.
    LocaleList(Vec<Value>),
    /// An `android.view.Window` (fork milestone 16): one per
    /// activity. Holds the window callback (ART's PhoneWindow
    /// starts with the activity itself as callback) and the
    /// decor view once asked for. This is a *handle*, not the
    /// PhoneWindow subsystem: no features, no layout params
    /// machinery, no decor hierarchy beyond an empty root.
    Window {
        activity: Value,
        callback: Option<Value>,
        decor: Option<Value>,
    },
    /// An `android.content.res.TypedArray` (fork milestones 16,
    /// 17): the result of `obtainStyledAttributes`, one slot per
    /// requested attribute. Since milestone 17 the slots carry
    /// **real resolved values** from theme/style resolution
    /// (style bags + parent chains in `resources.arsc`); `None`
    /// is a genuinely unstyled attribute, which reads as
    /// "absent" (defaults / null) to callers, as in Android.
    TypedArray {
        values: Vec<Option<TypedVal>>,
    },
    /// An `android.content.res.Resources$Theme` (fork milestone
    /// 17): a theme is an ordered list of styles whose bags are
    /// consulted for attribute values. A theme handed out by
    /// `Context.getTheme()` is *bound* to its context — its base
    /// styles are read live from the host's per-context theme
    /// state, so a later `setTheme()` is visible through it, as
    /// in Android. `applied` holds the styles `applyStyle` added
    /// on top, in application order (later = higher priority).
    Theme {
        context: Option<Value>,
        applied: Vec<u32>,
    },
    /// An `android.graphics.drawable.Drawable` handle (fork
    /// milestone 17): only the resource it was loaded from is
    /// kept. There is no rasteriser behind it — the handle
    /// exists so `TypedArray.getDrawable` and
    /// `Resources.getDrawable` return a non-null object whose
    /// class and identity behave, instead of the null that made
    /// AppCompat's drawable plumbing NPE.
    Drawable(u32),
    /// An `android.content.res.XmlResourceParser` (fork milestone
    /// 17): a pull parser over one compiled XML document from the
    /// APK (a layout, a menu, an `xml/` resource). The document
    /// is flattened to a start/end event stream at creation;
    /// `pos` is the current event index (-1 = before the first
    /// event, the START_DOCUMENT state). Text nodes are not
    /// modelled (compiled layouts carry none that apps read).
    XmlParser {
        events: Vec<XmlEvent>,
        pos: i32,
    },
    /// An `android.text.Layout` snapshot (fork milestone 17):
    /// the text a `TextView.getLayout()` was asked about. Lines
    /// are the text's hard lines (`\n`-separated) — the emulated
    /// view has no measured width, so no soft wrapping is
    /// modelled; line geometry uses a fixed 20px line height.
    /// Diary's cursor-position scrolling (`getLineForOffset` /
    /// `getLineBaseline`) is the consumer.
    TextLayout {
        text: String,
    },
    /// A `java.util.EnumSet` (fork milestone 17): the real enum
    /// constant objects of `enum_class`, deduplicated and kept in
    /// ordinal order. `universe_pending` marks an `allOf` set
    /// created before its enum class was initialised — the
    /// constant objects did not exist yet, so the universe is
    /// re-scanned lazily on first use (see `enum_universe`).
    EnumSet {
        enum_class: String,
        elems: Vec<Value>,
        universe_pending: bool,
    },
    /// A `java.util.ServiceLoader` (fork milestone 17): the
    /// service interface's descriptor and the provider class
    /// descriptors discovered in the APK's
    /// `META-INF/services/<interface>` file, in file order.
    /// Iterators over it live in `CollectionIter` like the other
    /// collections; provider instantiation is queued for the
    /// interpreter (see `pending_sync_inits`).
    ServiceLoader {
        service: String,
        providers: Vec<String>,
    },
    /// The `android.content.res.AssetManager` singleton (fork
    /// milestone 17): a stateless handle — the asset bytes live
    /// in the host's `assets` map.
    AssetManager,
    /// A `java.io.InputStream` over an in-memory byte source
    /// (fork milestone 17): a file-store snapshot or an asset's
    /// bytes. `mark` is the `mark()` position for
    /// `BufferedInputStream` / `ByteArrayInputStream` resets.
    /// `class` is the concrete stream class (`FileInputStream`,
    /// `BufferedInputStream`, …) `class_of` reports — wrappers
    /// delegate to the stream they wrap, which is not modelled
    /// as a separate object.
    InputStream {
        class: String,
        data: Vec<u8>,
        pos: usize,
        mark: Option<usize>,
    },
    /// A `java.io.OutputStream` accumulating bytes in memory
    /// (fork milestone 17): on `close()` (or `flush()` for file
    /// streams) the buffer lands in the host's file store under
    /// `path`; a `None` path is a pure `ByteArrayOutputStream`,
    /// whose contents `toByteArray()` reads back.
    OutputStream {
        class: String,
        path: Option<String>,
        buf: Vec<u8>,
        closed: bool,
        /// The stream a `BufferedOutputStream` wraps (fork
        /// milestone 17): `flush`/`close` push the buffer into
        /// it, so a `ByteArrayOutputStream` behind a buffered
        /// wrapper still fills. `None` for leaf streams.
        wrapped: Option<Value>,
    },
    /// A `java.io.Reader` over decoded text (fork milestone 17):
    /// the source bytes decoded as UTF-8 up front (the charset
    /// every stream in this runtime speaks), read by UTF-16 code
    /// unit index — Java's `char` granularity.
    Reader {
        class: String,
        text: Vec<u16>,
        pos: usize,
    },
    /// A `java.io.Writer` accumulating text (fork milestone 17):
    /// on close, a file-backed writer's text lands in the file
    /// store under `path` (UTF-8); a `None` path is a
    /// `StringWriter`, read back with `toString()`.
    Writer {
        class: String,
        path: Option<String>,
        buf: String,
        closed: bool,
        /// The writer/stream an `OutputStreamWriter` or
        /// `BufferedWriter` wraps (fork milestone 17), pushed
        /// into on `flush`/`close` like `OutputStream`'s.
        wrapped: Option<Value>,
    },
    /// The `android.content.pm.PackageManager` (fork milestone
    /// 16): a stateless handle; info queries answer with plain
    /// info objects whose fields read as defaults (which is how
    /// "no parent activity / no metadata" presents to callers
    /// like `NavUtils`).
    PackageManager,
    /// The framework `android.app.FragmentManager` (fork
    /// milestone 16): a lookup handle — no framework fragments
    /// are ever added through it in this runtime (AndroidX
    /// fragments live in the app's own FragmentManager), so
    /// finds answer null and transactions are inert.
    FrameworkFragmentManager,
    /// A `java.lang.ref.WeakReference` / `SoftReference` (fork
    /// milestone 16): the referent. Nothing is garbage-collected
    /// in this runtime, so the reference never clears on its
    /// own — `get()` returns the referent until `clear()` is
    /// called. (AndroidX holds every LifecycleOwner this way;
    /// a stubbed null `get()` reads as "owner already GC'd".)
    Reference {
        class: String,
        referent: Value,
    },
    /// An `android.os.Handler` (fork milestone 16): its looper.
    /// There is no message loop in this runtime — posted
    /// runnables/messages are accepted and never delivered
    /// (documented); what framework code actually *depends* on
    /// is `getLooper()` identity (`FragmentManager` compares it
    /// against `Looper.myLooper()`).
    Handler {
        looper: Value,
    },
    /// An `android.app.FragmentTransaction` (fork milestone
    /// 16): fluent no-ops ending in a dummy commit id.
    FragmentTransaction,
    /// A `java.lang.Package` (fork milestone 16): the package
    /// name, which is all `getName()` (and Kotlin's
    /// `javaClass.package.name` idiom) reads.
    Package(String),
    /// An `android.webkit.WebSettings` (fork milestone 16): a
    /// stateless handle — every setter is a no-op and getters
    /// answer defaults. There is no web engine behind the
    /// WebView in this runtime (a ranked architectural
    /// blocker); this only keeps the *configuration* surface
    /// apps drive at startup from faulting.
    WebSettings,
    /// A `java.text.DateFormat` / `SimpleDateFormat` (fork
    /// milestone 16): the resolved pattern string. Style-based
    /// factories resolve their style to a pattern at creation;
    /// formatting runs through `hle_calendar::format_pattern`.
    DateFormat(String),
    /// A `java.io.File` (fork milestone 16): its path. The
    /// runtime has no backing file store yet — existence is
    /// tracked only for paths the app itself created via
    /// `mkdirs`/`createNewFile` (fresh-install semantics), and
    /// stream I/O over real contents is a documented wall.
    FilePath(String),
    /// A `java.util.Calendar` (fork milestone 16): the instant
    /// as epoch milliseconds, interpreted in UTC (the runtime
    /// does not model time zones; `getTimeZone` answers UTC).
    Calendar(i64),
    /// A `java.util.Date` (fork milestone 16): epoch
    /// milliseconds.
    Date(i64),
    /// An `android.database.sqlite.SQLiteDatabase` handle (fork
    /// milestone 19): the database name; the tables live in the
    /// host's `databases` store, shared by every handle opened on
    /// the same name, as the file would be. `open` flips to false
    /// on `close()`; operations on a closed handle raise
    /// `IllegalStateException`, as Android's do.
    SqliteDatabase {
        name: String,
        open: bool,
    },
    /// An `android.database.Cursor` snapshot (fork milestone 19):
    /// the column names and rows a query produced, materialised
    /// at query time (a cursor does not see later writes, matching
    /// Android's windowed snapshot closely enough for app code),
    /// plus the current position (-1 = before first) and the
    /// closed flag.
    SqliteCursor {
        columns: Vec<String>,
        rows: Vec<Vec<crate::android::sqlite::DbValue>>,
        pos: i32,
        closed: bool,
    },
    /// An `android.content.ContentValues` (fork milestone 19):
    /// insertion-ordered key/value pairs, the shape `insert` /
    /// `update` consume and the `getAs*` accessors read.
    ContentValues(Vec<(String, crate::android::sqlite::DbValue)>),
    /// A compiled `android.database.sqlite.SQLiteStatement` (fork
    /// milestone 19): the database name, the SQL text, and the
    /// 1-based bindings accumulated by the `bind*` calls.
    SqliteStatement {
        db: String,
        sql: String,
        bindings: std::collections::BTreeMap<i32, crate::android::sqlite::DbValue>,
    },
    Null,
}

/// The recorded state of one `SQLiteOpenHelper` instance (fork
/// milestone 19), keyed in `HleHost::db_helpers` by the helper
/// object's slot: the name and version its constructor received,
/// and the database handle it has opened (the same handle is
/// returned by every `getWritableDatabase` / `getReadableDatabase`
/// call until `close()`, as in Android).
#[derive(Debug, Clone)]
pub struct DbHelperState {
    pub name: Option<String>,
    pub version: i32,
    pub db: Option<Value>,
}

/// A lifecycle callback a `SQLiteOpenHelper` subclass is owed
/// (fork milestone 19), queued by the HLE `getWritableDatabase`
/// and drained by the interpreter right after the call returns —
/// the `pending_sync_inits` pattern: HLE code cannot run DEX, but
/// the callback must have completed before the caller's next
/// instruction uses the database, which is exactly when the
/// drain runs.
#[derive(Debug, Clone)]
pub struct DbCallback {
    pub helper: Value,
    pub db: Value,
    pub kind: DbCallbackKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DbCallbackKind {
    Configure,
    Create,
    Upgrade(i32, i32),
    Downgrade(i32, i32),
    Open,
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
    /// The `Context` the builder was constructed with (fork
    /// milestone 16): `Builder.getContext()` is a real accessor
    /// apps use to reach services (Editor's go-to dialog pulls
    /// the layout inflater from it).
    pub context: Option<Value>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub buttons: Vec<DialogButton>,
    pub items: Option<Vec<String>>,
    pub items_listener: Option<Value>,
    pub cancelable: bool,
    /// The custom content view from `Builder.setView` (fork
    /// milestone 16): `Dialog.findViewById` searches this tree —
    /// Editor's go-to dialog finds its SeekBar in the inflated
    /// layout it installed.
    pub view: Option<Value>,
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

/// One options-menu item (fork milestone 16). Menus are real HLE
/// state: menu XML inflation (`MenuInflater.inflate`) and the
/// programmatic `Menu.add` family both land here, and an app's
/// `onPrepareOptionsMenu` mutations (`setVisible`, `setChecked`)
/// are exactly what the host-side menu listing then shows — the
/// same contract the dialog state has with `click_dialog`.
/// `submenu` is the `HleObject::SubMenu` object an item with a
/// nested `<menu>` (or an `addSubMenu` call) owns; `action_view`
/// is the materialised `actionViewClass` view (`getActionView`),
/// created lazily because apps like Editor's grab it in
/// `onPrepareOptionsMenu` and immediately use it as a SearchView.
#[derive(Debug, Clone)]
pub struct MenuItemData {
    /// Host-unique identity (fork milestone 16): item IDs are
    /// NOT unique in a real menu — apps add whole submenus of
    /// items sharing one ID (Editor adds 30 typeface entries all
    /// with `R.id.typeface`) — so `MenuItem` handles resolve
    /// through this uid, never through the ID alone.
    pub uid: u64,
    pub group_id: i32,
    pub id: i32,
    /// The `orderInCategory` sort key; items are kept sorted by
    /// it (stable for ties), as `MenuImpl` keeps them.
    pub order: i32,
    pub title: String,
    pub title_condensed: Option<String>,
    pub visible: bool,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
    /// The `android:showAsAction` flags; recorded, not rendered
    /// (there is no action bar layout to place items in).
    pub show_as_action: i32,
    pub action_view_class: Option<String>,
    pub action_view: Option<Value>,
    pub action_expanded: bool,
    /// A `MenuItem.OnMenuItemClickListener` registered on this
    /// item; the runtime delivers it before the activity's
    /// `onOptionsItemSelected`, as Android does.
    pub click_listener: Option<Value>,
    pub submenu: Option<Value>,
}

impl Default for MenuItemData {
    fn default() -> Self {
        Self {
            uid: 0,
            group_id: 0,
            id: 0,
            order: 0,
            title: String::new(),
            title_condensed: None,
            visible: true,
            enabled: true,
            checkable: false,
            checked: false,
            show_as_action: 0,
            action_view_class: None,
            action_view: None,
            action_expanded: false,
            click_listener: None,
            submenu: None,
        }
    }
}

/// The state of one `android.view.Menu` / `SubMenu` object (fork
/// milestone 16): its top-level items in display order, the
/// checkable behaviour recorded per group (`group id → (checkable,
/// exclusive)` — from `android:checkableBehavior` in XML or
/// `Menu.setGroupCheckable`), and, for a submenu, the parent item
/// that owns it (`SubMenu.getItem`).
#[derive(Debug, Clone, Default)]
pub struct MenuData {
    pub items: Vec<MenuItemData>,
    pub group_checkable: std::collections::HashMap<i32, (bool, bool)>,
    pub parent_item: Option<(Value, i32)>,
}

/// One row of the host-side options-menu listing (fork milestone
/// 16): what `AppRuntime::menu_items` and the demo's menu panel
/// show. Submenu children follow their parent at `depth + 1`.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuEntry {
    pub id: i32,
    pub title: String,
    pub checked: bool,
    pub has_submenu: bool,
    pub depth: usize,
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
    /// Over a `ServiceLoader`'s provider classes (fork milestone
    /// 17); `next()` allocates the provider instance and queues
    /// its constructor with the host (`pending_sync_inits`).
    ServiceProvidersOf(Value),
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
            | IterSource::MapEntriesOf(v)
            | IterSource::ServiceProvidersOf(v) => v,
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
            IterSource::ServiceProvidersOf(_) => {
                "Ljava/util/ServiceLoader$LazyIterator;"
            }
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
            HleObject::IntentFilter { .. } => {
                Some("Landroid/content/IntentFilter;".to_string())
            }
            HleObject::Uuid(..) => Some("Ljava/util/UUID;".to_string()),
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
            HleObject::Typeface { .. } => {
                Some("Landroid/graphics/Typeface;".to_string())
            }
            HleObject::Animator { class } => Some(class.clone()),
            HleObject::WindowInsetsController => {
                Some("Landroid/view/WindowInsetsController;".to_string())
            }
            HleObject::FieldUpdater { kind, .. } => Some(
                match kind {
                    1 => "Ljava/util/concurrent/atomic/AtomicIntegerFieldUpdater;",
                    2 => "Ljava/util/concurrent/atomic/AtomicLongFieldUpdater;",
                    _ => "Ljava/util/concurrent/atomic/AtomicReferenceFieldUpdater;",
                }
                .to_string(),
            ),
            HleObject::ReflectMethod { .. } => {
                Some("Ljava/lang/reflect/Method;".to_string())
            }
            HleObject::ReflectConstructor { .. } => {
                Some("Ljava/lang/reflect/Constructor;".to_string())
            }
            HleObject::ReflectField { .. } => {
                Some("Ljava/lang/reflect/Field;".to_string())
            }
            HleObject::AnnotationInstance { type_desc, .. } => {
                Some(type_desc.clone())
            }
            HleObject::Stream { .. } => {
                Some("Ljava/util/stream/Stream;".to_string())
            }
            HleObject::StreamCollector(_) => {
                Some("Ljava/util/stream/Collector;".to_string())
            }
            HleObject::OptionalVal(_) => {
                Some("Ljava/util/Optional;".to_string())
            }
            HleObject::TimeZone { .. } => {
                Some("Ljava/util/TimeZone;".to_string())
            }
            HleObject::AtomicInt(_) => {
                Some("Ljava/util/concurrent/atomic/AtomicInteger;".to_string())
            }
            HleObject::AtomicLong(_) => {
                Some("Ljava/util/concurrent/atomic/AtomicLong;".to_string())
            }
            HleObject::AtomicBool(_) => {
                Some("Ljava/util/concurrent/atomic/AtomicBoolean;".to_string())
            }
            HleObject::AtomicRef(_) => {
                Some("Ljava/util/concurrent/atomic/AtomicReference;".to_string())
            }
            HleObject::MethodType(_) => {
                Some("Ljava/lang/invoke/MethodType;".to_string())
            }
            HleObject::AlertDialog(_) => Some("Landroid/app/AlertDialog;".to_string()),
            HleObject::DialogBuilder(_) => {
                Some("Landroid/app/AlertDialog$Builder;".to_string())
            }
            HleObject::Menu(_) => Some("Landroid/view/Menu;".to_string()),
            HleObject::SubMenu(_) => Some("Landroid/view/SubMenu;".to_string()),
            HleObject::MenuItem { .. } => {
                Some("Landroid/view/MenuItem;".to_string())
            }
            HleObject::MenuInflater => {
                Some("Landroid/view/MenuInflater;".to_string())
            }
            HleObject::ClassLoader => {
                Some("Ljava/lang/ClassLoader;".to_string())
            }
            HleObject::Charset(_) => {
                Some("Ljava/nio/charset/Charset;".to_string())
            }
            HleObject::Looper => Some("Landroid/os/Looper;".to_string()),
            HleObject::Thread(_) => Some("Ljava/lang/Thread;".to_string()),
            HleObject::Random { thread_local, .. } => Some(if *thread_local {
                "Ljava/util/concurrent/ThreadLocalRandom;".to_string()
            } else {
                "Ljava/util/Random;".to_string()
            }),
            HleObject::Locale { .. } => Some("Ljava/util/Locale;".to_string()),
            HleObject::LocaleList(_) => {
                Some("Landroid/os/LocaleList;".to_string())
            }
            HleObject::Window { .. } => Some("Landroid/view/Window;".to_string()),
            HleObject::TypedArray { .. } => {
                Some("Landroid/content/res/TypedArray;".to_string())
            }
            HleObject::Theme { .. } => {
                Some("Landroid/content/res/Resources$Theme;".to_string())
            }
            HleObject::Drawable(id) => Some(self.drawable_class(*id)),
            HleObject::XmlParser { .. } => {
                Some("Landroid/content/res/XmlResourceParser;".to_string())
            }
            HleObject::EnumSet { .. } => {
                Some("Ljava/util/EnumSet;".to_string())
            }
            HleObject::TextLayout { .. } => {
                Some("Landroid/text/Layout;".to_string())
            }
            HleObject::ServiceLoader { .. } => {
                Some("Ljava/util/ServiceLoader;".to_string())
            }
            HleObject::AssetManager => {
                Some("Landroid/content/res/AssetManager;".to_string())
            }
            HleObject::InputStream { class, .. }
            | HleObject::OutputStream { class, .. }
            | HleObject::Reader { class, .. }
            | HleObject::Writer { class, .. } => Some(class.clone()),
            HleObject::PackageManager => {
                Some("Landroid/content/pm/PackageManager;".to_string())
            }
            HleObject::FrameworkFragmentManager => {
                Some("Landroid/app/FragmentManager;".to_string())
            }
            HleObject::Reference { class, .. } => Some(class.clone()),
            HleObject::Handler { .. } => {
                Some("Landroid/os/Handler;".to_string())
            }
            HleObject::FragmentTransaction => {
                Some("Landroid/app/FragmentTransaction;".to_string())
            }
            HleObject::Package(_) => Some("Ljava/lang/Package;".to_string()),
            HleObject::WebSettings => {
                Some("Landroid/webkit/WebSettings;".to_string())
            }
            HleObject::DateFormat(_) => {
                Some("Ljava/text/SimpleDateFormat;".to_string())
            }
            HleObject::FilePath(_) => Some("Ljava/io/File;".to_string()),
            HleObject::SqliteDatabase { .. } => {
                Some("Landroid/database/sqlite/SQLiteDatabase;".to_string())
            }
            HleObject::SqliteCursor { .. } => {
                Some("Landroid/database/sqlite/SQLiteCursor;".to_string())
            }
            HleObject::ContentValues(_) => {
                Some("Landroid/content/ContentValues;".to_string())
            }
            HleObject::SqliteStatement { .. } => {
                Some("Landroid/database/sqlite/SQLiteStatement;".to_string())
            }
            HleObject::Calendar(_) => Some("Ljava/util/Calendar;".to_string()),
            HleObject::Date(_) => Some("Ljava/util/Date;".to_string()),
            HleObject::SystemService(name) => Some(match name.as_str() {
                "layout_inflater" => "Landroid/view/LayoutInflater;".to_string(),
                "input_method" => {
                    "Landroid/view/inputmethod/InputMethodManager;".to_string()
                }
                "clipboard" => "Landroid/content/ClipboardManager;".to_string(),
                "window" => "Landroid/view/WindowManager;".to_string(),
                "activity" => "Landroid/app/ActivityManager;".to_string(),
                "search" => "Landroid/app/SearchManager;".to_string(),
                // Service names reachable through
                // `getSystemService(Class)` (fork milestone 17).
                "shortcut" => "Landroid/content/pm/ShortcutManager;".to_string(),
                "power" => "Landroid/os/PowerManager;".to_string(),
                "notification" => "Landroid/app/NotificationManager;".to_string(),
                "vibrator" => "Landroid/os/Vibrator;".to_string(),
                "connectivity" => "Landroid/net/ConnectivityManager;".to_string(),
                "location" => "Landroid/location/LocationManager;".to_string(),
                "alarm" => "Landroid/app/AlarmManager;".to_string(),
                "audio" => "Landroid/media/AudioManager;".to_string(),
                "phone" => "Landroid/telephony/TelephonyManager;".to_string(),
                "account" => "Landroid/accounts/AccountManager;".to_string(),
                "keyguard" => "Landroid/app/KeyguardManager;".to_string(),
                "jobscheduler" => "Landroid/app/job/JobScheduler;".to_string(),
                "display" => "Landroid/hardware/display/DisplayManager;".to_string(),
                "user" => "Landroid/os/UserManager;".to_string(),
                "launcherapps" => "Landroid/content/pm/LauncherApps;".to_string(),
                "appwidget" => "Landroid/appwidget/AppWidgetManager;".to_string(),
                "uimode" => "Landroid/app/UiModeManager;".to_string(),
                "device_policy" => {
                    "Landroid/app/admin/DevicePolicyManager;".to_string()
                }
                "bluetooth" => "Landroid/bluetooth/BluetoothManager;".to_string(),
                "wifi" => "Landroid/net/wifi/WifiManager;".to_string(),
                "appops" => "Landroid/app/AppOpsManager;".to_string(),
                "storage" => "Landroid/os/storage/StorageManager;".to_string(),
                "batterymanager" => "Landroid/os/BatteryManager;".to_string(),
                // Fork milestone 18: RecyclerView's constructor
                // casts the accessibility service to its class.
                "accessibility" => {
                    "Landroid/view/accessibility/AccessibilityManager;".to_string()
                }
                "sensor" => "Landroid/hardware/SensorManager;".to_string(),
                "download" => "Landroid/app/DownloadManager;".to_string(),
                "media_session" => {
                    "Landroid/media/session/MediaSessionManager;".to_string()
                }
                "textclassification" => {
                    "Landroid/view/textclassifier/TextClassificationManager;"
                        .to_string()
                }
                _ => "Ljava/lang/Object;".to_string(),
            }),
            HleObject::SharedPreferences { .. } => {
                Some("Landroid/content/SharedPreferences;".to_string())
            }
            HleObject::PrefsEditor { .. } => {
                Some("Landroid/content/SharedPreferences$Editor;".to_string())
            }
            HleObject::Boxed(b) => Some(b.class_desc().to_string()),
            HleObject::ViewConfiguration => {
                Some("Landroid/view/ViewConfiguration;".to_string())
            }
            HleObject::ArrayList(_) => Some("Ljava/util/ArrayList;".to_string()),
            HleObject::CopyOnWriteArrayList(_) => {
                Some("Ljava/util/concurrent/CopyOnWriteArrayList;".to_string())
            }
            HleObject::CopyOnWriteArraySet(_) => {
                Some("Ljava/util/concurrent/CopyOnWriteArraySet;".to_string())
            }
            HleObject::ArrayBackedList(_) => {
                Some("Ljava/util/Arrays$ArrayList;".to_string())
            }
            HleObject::HashMap(_) => Some("Ljava/util/HashMap;".to_string()),
            HleObject::LinkedHashMap(_) => {
                Some("Ljava/util/LinkedHashMap;".to_string())
            }
            HleObject::WeakHashMap(_) => {
                Some("Ljava/util/WeakHashMap;".to_string())
            }
            HleObject::HashSet(_) => Some("Ljava/util/HashSet;".to_string()),
            HleObject::LinkedHashSet(_) => {
                Some("Ljava/util/LinkedHashSet;".to_string())
            }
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
        // Canonical per descriptor (see `class_cache`).
        if let Some(v) = self.class_cache.get(&descriptor) {
            return *v;
        }
        self.objects.push(HleObject::Class(descriptor.clone()));
        let v = Value::Obj(self.objects.len() as u32);
        self.class_cache.insert(descriptor, v);
        v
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

    /// Bind an adapter to a view (the `RecyclerView.setAdapter`
    /// effect, recorded between batches by the runtime — fork
    /// milestone 18).
    pub fn set_view_adapter(&mut self, v: Value, adapter: Value) {
        if let Some(slot) = self.obj_slot(v) {
            if let HleObject::View { adapter: a, .. } = &mut self.objects[slot] {
                *a = Some(adapter);
            }
        }
    }

    /// Depth-first collection of every `RecyclerView` in the
    /// tree (fork milestone 18): preference screens render their
    /// rows through one, and the runtime snapshots its adapter
    /// between batches like a `ListView`'s.
    pub fn collect_recycler_views(&self, root: Value, out: &mut Vec<Value>) {
        let Some(slot) = self.obj_slot(root) else { return };
        if let HleObject::View {
            class, children, ..
        } = &self.objects[slot]
        {
            if class == "Landroidx/recyclerview/widget/RecyclerView;" {
                out.push(root);
            }
            let children = children.clone();
            for child in children {
                self.collect_recycler_views(child, out);
            }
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
            | HleObject::CopyOnWriteArrayList(elems)
            | HleObject::HashSet(elems)
            | HleObject::LinkedHashSet(elems)
            | HleObject::CopyOnWriteArraySet(elems)
            | HleObject::LinkedList(elems) => Some(elems.clone()),
            HleObject::EnumSet { elems, .. } => Some(elems.clone()),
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
        self.build_view_depth(el, res, 0)
    }

    fn build_view_depth(
        &mut self,
        el: &crate::apkrt::binxml::XmlElement,
        res: &crate::android::res::Resources,
        depth: usize,
    ) -> Value {
        use crate::apkrt::binxml::{TYPE_REFERENCE, TYPE_STRING};
        // `<include layout="@layout/…">` (fork milestone 17):
        // LayoutInflater splices the referenced layout's tree in
        // place of the include element (AppCompat's screen
        // layouts route the content frame through one). An
        // `android:id` on the include overrides the included
        // root's ID, as on a real device.
        if el.name == "include" && depth < 32 {
            let layout_ref = el
                .attrs
                .iter()
                .find(|a| a.name == "layout" && a.value.ty == TYPE_REFERENCE)
                .map(|a| a.value.data);
            if let Some(id) = layout_ref {
                if let Some(inner) = res.layout(id) {
                    let view = self.build_view_depth(&inner, res, depth + 1);
                    let own_id = el
                        .attrs
                        .iter()
                        .find(|a| a.name == "id" && a.value.ty == TYPE_REFERENCE)
                        .map(|a| a.value.data as i32);
                    if let (Some(own_id), Some(slot)) = (own_id, self.obj_slot(view)) {
                        if let HleObject::View { id: vid, .. } = &mut self.objects[slot] {
                            *vid = own_id;
                        }
                    }
                    return view;
                }
            }
        }
        // `<view class="…">`: the class comes from the attribute.
        let tag = if el.name == "view" {
            el.attrs
                .iter()
                .find(|a| a.name == "class")
                .and_then(|a| a.raw.clone())
                .unwrap_or_else(|| el.name.clone())
        } else {
            el.name.clone()
        };
        let view_class = view_class_for_tag(&tag);
        let view = self.alloc_view(&view_class);
        // A DEX-defined widget class (androidx or the app's own —
        // anything not in the framework packages) gets its
        // inflation constructor run by the interpreter (fork
        // milestone 17, see `pending_view_inits`). The
        // AttributeSet is a parser object positioned on this
        // element, so the constructor reads the element's real
        // compiled attributes.
        if !view_class.starts_with("Landroid/") {
            self.objects.push(HleObject::XmlParser {
                events: vec![XmlEvent::Start {
                    name: tag.clone(),
                    attrs: el.attrs.clone(),
                }],
                pos: 0,
            });
            let set = Value::Obj(self.objects.len() as u32);
            self.pending_view_inits.push((view, set));
        }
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
        if text.is_none() && is_text_view_class(&view_class_for_tag(&tag)) {
            text = Some(String::new());
        }
        let children: Vec<Value> = el
            .children
            .iter()
            .map(|child| self.build_view_depth(child, res, depth + 1))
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
        if let (Some(x), Some(y)) = (self.uuid_halves(a), self.uuid_halves(b)) {
            return x == y;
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
            HleObject::ArrayList(elems)
            | HleObject::CopyOnWriteArrayList(elems)
            | HleObject::LinkedList(elems) => Some(elems.clone()),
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
            | HleObject::CopyOnWriteArrayList(elems)
            | HleObject::HashSet(elems)
            | HleObject::LinkedHashSet(elems)
            | HleObject::CopyOnWriteArraySet(elems)
            | HleObject::LinkedList(elems) => Some(elems.clone()),
            HleObject::EnumSet { elems, .. } => Some(elems.clone()),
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
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) | HleObject::WeakHashMap(pairs) => {
                Some(pairs.iter().map(|(k, _)| *k).collect())
            }
            _ => None,
        }
    }

    /// The value list of a map object, cloned (insertion order for
    /// `HashMap`, key-sorted order for `TreeMap`).
    pub fn map_values(&self, v: Value) -> Option<Vec<Value>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) | HleObject::WeakHashMap(pairs) => {
                Some(pairs.iter().map(|(_, val)| *val).collect())
            }
            _ => None,
        }
    }

    /// The pair list of a map object, cloned (insertion order for
    /// `HashMap`, key-sorted order for `TreeMap`).
    pub fn map_pairs(&self, v: Value) -> Option<Vec<(Value, Value)>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) | HleObject::WeakHashMap(pairs) => {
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
            HleObject::ArrayList(e)
            | HleObject::CopyOnWriteArrayList(e)
            | HleObject::LinkedList(e) => {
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

    /// Allocate a `java.util.ArrayList` holding `elems` (fork
    /// milestone 18): the snapshot backing for iterators over
    /// DEX-implemented lists (see
    /// `Vm::snapshot_iterator_for_dex_list` in interp.rs).
    pub fn alloc_list_snapshot(&mut self, elems: Vec<Value>) -> Value {
        self.objects.push(HleObject::ArrayList(elems));
        Value::Obj(self.objects.len() as u32)
    }

    /// Set a collection iterator's cursor (fork milestone 18):
    /// the starting index of a `listIterator(int)` materialised
    /// for a DEX-implemented list.
    pub fn set_iterator_cursor(&mut self, it: Value, idx: usize) {
        if let Some(slot) = self.obj_slot(it) {
            if let HleObject::CollectionIter { cursor, .. } = &mut self.objects[slot] {
                *cursor = idx;
            }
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
        &mut self,
        obj: Value,
        class: &str,
        name: &str,
    ) -> Option<Value> {
        // `android.content.pm.ApplicationInfo` (fork milestone
        // 17): the loaded APK's own info. `targetSdkVersion` is
        // the manifest value version gates read (AppCompat's
        // ActionBarPolicy among them); the path fields describe
        // the emulated install — the APK lives in the host's
        // memory, so the conventional `/data/app/<pkg>` shape is
        // reported.
        if class == "Landroid/content/pm/ApplicationInfo;" {
            let pkg = self.package_name.clone();
            return Some(match name {
                "targetSdkVersion" => Value::Int(self.target_sdk as i32),
                "minSdkVersion" => Value::Int(0),
                "uid" => Value::Int(10_000),
                "flags" => Value::Int(0),
                "packageName" | "processName" => self.alloc_string(pkg),
                "sourceDir" | "publicSourceDir" => {
                    self.alloc_string(format!("/data/app/{pkg}/base.apk"))
                }
                "dataDir" => self.alloc_string(format!("/data/data/{pkg}")),
                "nativeLibraryDir" => {
                    self.alloc_string(format!("/data/app/{pkg}/lib"))
                }
                _ => return None,
            });
        }
        // `android.util.TypedValue` (fork milestone 17): the
        // out-parameter of `TypedArray.getValue` /
        // `Theme.resolveAttribute`. Its contents live in the
        // host's `typed_values` (written when the value was
        // produced); an object nobody wrote to reads as a fresh
        // TypedValue (type NULL / data 0), which is the JVM
        // default state anyway.
        // `android.database.Observable.mObservers` (fork
        // milestone 18): the field is initialised by the
        // framework class's own constructor, which never runs
        // for a DEX subclass instance (RecyclerView's
        // AdapterDataObservable is the classic case — its
        // `hasObservers()` reads the field directly). The
        // class's methods (`registerObserver`, `notify*`) are
        // framework-stubbed no-ops in this runtime, so the
        // observer list is always empty in practice; answering
        // the read with a live empty list matches that exactly.
        if class == "Landroid/database/Observable;" && name == "mObservers" {
            self.objects.push(HleObject::ArrayList(Vec::new()));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        // `android.util.DisplayMetrics` (fork milestone 18):
        // the emulated display — 1080×1920 at 320 dpi (density
        // 2.0), matching the Configuration's densityDpi. The
        // fields are public and read directly by widget code
        // (RecyclerView scales its snap distances by `density`).
        if class == "Landroid/util/DisplayMetrics;" {
            return Some(match name {
                "density" | "scaledDensity" => {
                    Value::Int(2.0f32.to_bits() as i32)
                }
                "densityDpi" => Value::Int(320),
                "widthPixels" => Value::Int(1080),
                "heightPixels" => Value::Int(1920),
                "xdpi" | "ydpi" => Value::Int(320.0f32.to_bits() as i32),
                _ => return None,
            });
        }
        if class == "Landroid/util/TypedValue;" {
            let key = self.obj_key(obj)?;
            let tv = self.typed_values.get(&key)?;
            return Some(match name {
                "type" => Value::Int(tv.ty as i32),
                "data" => Value::Int(tv.data as i32),
                "string" => tv.string_obj.unwrap_or(Value::Obj(0)),
                "resourceId" => Value::Int(tv.res_id as i32),
                "assetCookie" => Value::Int(0),
                "density" => Value::Int(0),
                "changingConfigurations" => Value::Int(0),
                _ => return None,
            });
        }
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
            // The device locale (fork milestone 16): allocated
            // alongside the shared Configuration (see
            // `default_locale`); reads before that fall back to
            // instance storage (unset → null), as before.
            "locale" => self.default_locale,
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
                // Host-modelled objects (fork milestone 17): a
                // DEX widget subclass converted to a host View by
                // its framework superclass constructor still owns
                // real instance fields (AppCompatTextView's helper
                // fields); they live in the side store.
                _ => self
                    .extra_fields
                    .get(&i)
                    .and_then(|fields| {
                        fields.iter().find(|(idx, _)| *idx == field_idx)
                    })
                    .map(|(_, v)| *v)
                    .unwrap_or(Value::Int(0)),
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
                // Host-modelled objects keep their DEX instance
                // fields in the side store (see `get_field`).
                Some(_) => {
                    let fields = self.extra_fields.entry(i).or_default();
                    if let Some(slot) = fields.iter_mut().find(|(idx, _)| *idx == field_idx)
                    {
                        slot.1 = val;
                    } else {
                        fields.push((field_idx, val));
                    }
                    true
                }
                None => false,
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
    pub(crate) fn obj_slot(&self, v: Value) -> Option<usize> {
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
                    HleObject::TimeZone { id } => id.clone(),
                    HleObject::FieldUpdater { .. } => {
                        format!("FieldUpdater@{:x}", slot + 1)
                    }
                    HleObject::Typeface { style } => {
                        format!("Typeface[style={style}]@{:x}", slot + 1)
                    }
                    HleObject::Animator { class } => {
                        format!("{}@{:x}", dotted_name(class), slot + 1)
                    }
                    HleObject::WindowInsetsController => {
                        format!("WindowInsetsController@{:x}", slot + 1)
                    }
                    HleObject::AtomicInt(n) => n.to_string(),
                    HleObject::AtomicLong(n) => n.to_string(),
                    HleObject::AtomicBool(b) => b.to_string(),
                    HleObject::AtomicRef(v) => match v {
                        Value::Obj(0) => "null".to_string(),
                        other => format!("ref@{:x}", other.as_int()),
                    },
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
                    HleObject::ArrayList(elems)
                    | HleObject::CopyOnWriteArrayList(elems) => {
                        self.collection_to_string(elems)
                    }
                    HleObject::ArrayBackedList(arr) => {
                        let elems = self.array_elems(*arr);
                        self.collection_to_string(&elems)
                    }
                    HleObject::HashSet(elems)
                    | HleObject::LinkedHashSet(elems)
                    | HleObject::CopyOnWriteArraySet(elems) => {
                        self.collection_to_string(elems)
                    }
                    HleObject::LinkedList(elems) => self.collection_to_string(elems),
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) | HleObject::WeakHashMap(pairs) => {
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
                    HleObject::ViewConfiguration => {
                        format!("ViewConfiguration@{:x}", slot + 1)
                    }
                    HleObject::MethodHandle { .. } => {
                        format!("MethodHandle@{:x}", slot + 1)
                    }
                    HleObject::ReflectMethod { name, .. } => {
                        format!("Method[{name}]@{:x}", slot + 1)
                    }
                    HleObject::ReflectConstructor { class, .. } => {
                        format!("Constructor[{}]@{:x}", dotted_name(class), slot + 1)
                    }
                    HleObject::IntentFilter { actions } => {
                        format!("IntentFilter[{}]@{:x}", actions.join(", "), slot + 1)
                    }
                    HleObject::Uuid(most, least) => format_uuid(*most, *least),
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
                    HleObject::Menu(data) => {
                        format!("Menu[{} items]@{:x}", data.items.len(), slot + 1)
                    }
                    HleObject::SubMenu(data) => {
                        format!("SubMenu[{} items]@{:x}", data.items.len(), slot + 1)
                    }
                    HleObject::MenuItem { id, .. } => {
                        format!("MenuItem[id={id}]@{:x}", slot + 1)
                    }
                    HleObject::MenuInflater => {
                        format!("MenuInflater@{:x}", slot + 1)
                    }
                    HleObject::ClassLoader => {
                        format!("ClassLoader@{:x}", slot + 1)
                    }
                    HleObject::Charset(name) => name.clone(),
                    HleObject::SystemService(name) => {
                        format!("SystemService[{name}]@{:x}", slot + 1)
                    }
                    HleObject::Looper => {
                        format!("Looper@{:x}", slot + 1)
                    }
                    HleObject::Thread(name) => {
                        format!("Thread[{name}]@{:x}", slot + 1)
                    }
                    HleObject::Random { .. } => {
                        format!("Random@{:x}", slot + 1)
                    }
                    HleObject::Locale {
                        language,
                        country,
                        ..
                    } => {
                        if country.is_empty() {
                            language.clone()
                        } else {
                            format!("{language}_{country}")
                        }
                    }
                    HleObject::LocaleList(locales) => {
                        format!("LocaleList[{}]@{:x}", locales.len(), slot + 1)
                    }
                    HleObject::Window { .. } => {
                        format!("Window@{:x}", slot + 1)
                    }
                    HleObject::TypedArray { values } => {
                        format!("TypedArray[{}]@{:x}", values.len(), slot + 1)
                    }
                    HleObject::Theme { applied, .. } => {
                        format!("Theme[{} styles]@{:x}", applied.len(), slot + 1)
                    }
                    HleObject::Drawable(res) => {
                        format!("Drawable@{res:x}@{:x}", slot + 1)
                    }
                    HleObject::XmlParser { events, pos } => {
                        format!("XmlParser[{}/{}]@{:x}", pos, events.len(), slot + 1)
                    }
                    HleObject::EnumSet { elems, .. } => {
                        format!("EnumSet[{}]@{:x}", elems.len(), slot + 1)
                    }
                    HleObject::ServiceLoader { providers, .. } => {
                        format!("ServiceLoader[{}]@{:x}", providers.len(), slot + 1)
                    }
                    HleObject::TextLayout { text } => {
                        format!("Layout[{} chars]@{:x}", text.len(), slot + 1)
                    }
                    HleObject::AssetManager => {
                        format!("AssetManager@{:x}", slot + 1)
                    }
                    HleObject::InputStream { pos, data, .. } => {
                        format!("InputStream[{}/{}]@{:x}", pos, data.len(), slot + 1)
                    }
                    HleObject::OutputStream { buf, .. } => {
                        format!("OutputStream[{}]@{:x}", buf.len(), slot + 1)
                    }
                    HleObject::Reader { pos, text, .. } => {
                        format!("Reader[{}/{}]@{:x}", pos, text.len(), slot + 1)
                    }
                    HleObject::Writer { buf, .. } => {
                        format!("Writer[{}]@{:x}", buf.len(), slot + 1)
                    }
                    HleObject::PackageManager => {
                        format!("PackageManager@{:x}", slot + 1)
                    }
                    HleObject::FrameworkFragmentManager => {
                        format!("FragmentManager@{:x}", slot + 1)
                    }
                    HleObject::Reference { class, .. } => {
                        format!("{}@{:x}", dotted_name(class), slot + 1)
                    }
                    HleObject::Handler { .. } => {
                        format!("Handler@{:x}", slot + 1)
                    }
                    HleObject::FragmentTransaction => {
                        format!("FragmentTransaction@{:x}", slot + 1)
                    }
                    HleObject::Package(name) => {
                        format!("package {name}")
                    }
                    HleObject::WebSettings => {
                        format!("WebSettings@{:x}", slot + 1)
                    }
                    HleObject::DateFormat(p) => {
                        format!("SimpleDateFormat@{:x}({p})", slot + 1)
                    }
                    HleObject::FilePath(p) => format!("File({p})"),
                    HleObject::ReflectField { name, .. } => {
                        format!("Field[{name}]@{:x}", slot + 1)
                    }
                    HleObject::AnnotationInstance { type_desc, .. } => {
                        format!("@{}@{:x}", dotted_name(type_desc), slot + 1)
                    }
                    HleObject::Stream { elems, ops } => {
                        format!(
                            "Stream[{} elems, {} ops]@{:x}",
                            elems.len(),
                            ops.len(),
                            slot + 1
                        )
                    }
                    HleObject::StreamCollector(_) => {
                        format!("Collector@{:x}", slot + 1)
                    }
                    HleObject::OptionalVal(v) => match v {
                        Some(inner) => {
                            format!("Optional[{}]", self.value_of_string(*inner))
                        }
                        None => "Optional.empty".to_string(),
                    },
                    HleObject::SqliteDatabase { name, .. } => {
                        format!("SQLiteDatabase[{name}]@{:x}", slot + 1)
                    }
                    HleObject::SqliteCursor { rows, pos, .. } => {
                        format!("SQLiteCursor[{}/{}]@{:x}", pos, rows.len(), slot + 1)
                    }
                    HleObject::ContentValues(entries) => {
                        format!("ContentValues[{} entries]", entries.len())
                    }
                    HleObject::SqliteStatement { sql, .. } => {
                        format!("SQLiteStatement[{sql}]@{:x}", slot + 1)
                    }
                    HleObject::Calendar(ms) => format!(
                        "{}",
                        crate::android::hle_calendar::format_date(*ms)
                    ),
                    HleObject::Date(ms) => format!(
                        "{}",
                        crate::android::hle_calendar::format_date(*ms)
                    ),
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

        // android.text.TextUtils statics (fork milestone 18):
        // pure functions over CharSequences. `equals` matters
        // most — AndroidX's PreferenceGroup.findPreference
        // compares keys with it, and the generic stub's constant
        // `false` made every key lookup miss.
        if method.class == "Landroid/text/TextUtils;" {
            if let Some(v) = self.try_invoke_text_utils(method, args) {
                return Some(v);
            }
        }

        // android.view.ViewConfiguration (fork milestone 18).
        if method.class == "Landroid/view/ViewConfiguration;" {
            if let Some(v) = self.try_invoke_view_configuration(method, args) {
                return Some(v);
            }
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

        // Theme/style resolution (milestone 17): Theme objects,
        // ContextThemeWrapper state, and the Context theme trio.
        // Must run before the framework surface below — its
        // Context handler used to answer obtainStyledAttributes
        // with an empty array.
        if let Some(v) = self.try_invoke_theme(method, args) {
            return Some(v);
        }

        // XmlPullParser surface (fork milestone 17): parser
        // objects from `Resources.getLayout`/`getXml`, driven
        // directly by app DEX (AppCompat's menu inflater).
        if let Some(v) = self.try_invoke_xml(method, args) {
            return Some(v);
        }

        // Drawable handles (fork milestone 17): platform-class
        // objects from `Resources.getDrawable`; drawing is a
        // no-op, state queries answer honestly.
        if let Some(v) = self.try_invoke_drawable(method, args) {
            return Some(v);
        }

        // WindowInsets / Insets (fork milestone 17): real
        // objects, zero insets — the emulated window has no
        // system bars.
        if let Some(v) = self.try_invoke_insets(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_shortcut(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_service_loader(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_io(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_text_layout(method, args) {
            return Some(v);
        }

        // Reflective Method handles (fork milestone 17).
        if let Some(v) = self.try_invoke_reflect(method, args) {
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

        // Options-menu surface (milestone 16): Menu / SubMenu /
        // MenuItem / MenuInflater objects. Must run before the
        // generic <init> stub below — a MenuInflater constructor
        // converts the fresh instance into the handle object.
        if let Some(v) = self.try_invoke_menu(method, args) {
            return Some(v);
        }

        // The layout inflater service (fork milestone 16).
        if let Some(v) = self.try_invoke_layout_inflater(method, args) {
            return Some(v);
        }

        // java.util.Random / ThreadLocalRandom (fork milestone 16).
        if let Some(v) = self.try_invoke_random(method, args) {
            return Some(v);
        }

        // java.util.Locale / LocaleList / Configuration.getLocales
        // (fork milestone 16).
        if let Some(v) = self.try_invoke_locale(method, args) {
            return Some(v);
        }

        // android.view.Window / TypedArray (fork milestone 16).
        if let Some(v) = self.try_invoke_window(method, args) {
            return Some(v);
        }

        // android.content.pm.PackageManager (fork milestone 16).
        if let Some(v) = self.try_invoke_package_manager(method, args) {
            return Some(v);
        }

        // Framework FragmentManager / FragmentTransaction
        // (fork milestone 16).
        if let Some(v) = self.try_invoke_framework_fragments(method, args) {
            return Some(v);
        }

        // java.lang.ref.WeakReference / SoftReference (fork
        // milestone 16).
        if let Some(v) = self.try_invoke_reference(method, args) {
            return Some(v);
        }

        // java.lang.Package (fork milestone 16).
        if let Some(v) = self.try_invoke_package(method, args) {
            return Some(v);
        }

        // java.util.Calendar / java.util.Date (fork milestone 16).
        if let Some(v) = self.try_invoke_calendar(method, args) {
            return Some(v);
        }

        // android.database.sqlite + ContentValues (fork
        // milestone 19): SQLiteOpenHelper / SQLiteDatabase /
        // Cursor / SQLiteStatement over the real SQL engine.
        if let Some(v) = self.try_invoke_sqlite(method, args) {
            return Some(v);
        }

        // java.lang.Runtime (fork milestone 19).
        if let Some(v) = self.try_invoke_runtime(method, args) {
            return Some(v);
        }

        // java.util.concurrent.TimeUnit (fork milestone 19): a
        // framework enum whose constants no DEX <clinit> will
        // ever create here.
        if let Some(v) = self.try_invoke_time_unit(method, args) {
            return Some(v);
        }

        // Annotation instances (fork milestone 19): element
        // methods on objects `Field.getAnnotations()` produced.
        if let Some(v) = self.try_invoke_annotation(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_stream(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_time_zone(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_atomic(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_field_updater(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_typeface(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_animator(method, args) {
            return Some(v);
        }
        if let Some(v) = self.try_invoke_insets_controller(method, args) {
            return Some(v);
        }

        // java.text.DateFormat / SimpleDateFormat (fork
        // milestone 16).
        if let Some(v) = self.try_invoke_date_format(method, args) {
            return Some(v);
        }

        // java.io.File (fork milestone 16).
        if let Some(v) = self.try_invoke_file(method, args) {
            return Some(v);
        }

        // `Object.getClass()` (fork milestone 16): final, so no
        // DEX override can exist; every receiver's runtime class
        // is known to the host. AppCompat's delegate constructor
        // keys its night-mode map by `context.getClass().getName()`
        // — a stubbed null there was fatal.
        if method.name == "getClass"
            && method.proto.parameters.is_empty()
            && method.proto.return_type == "Ljava/lang/Class;"
        {
            if let Some(recv) = args.first().copied() {
                if let Some(desc) = self.class_of(recv) {
                    return Some(self.alloc_class(desc));
                }
            }
        }

        // `Object.clone()` (fork milestone 16): enum `values()`
        // is `$VALUES.clone()`, so a stubbed clone made every
        // enum's values() return null. Arrays clone to a new
        // array with the same elements/component; plain instances
        // clone to a shallow field copy (the `Cloneable`
        // contract). Other HLE objects are shared handles whose
        // state lives in the host — cloning them returns the
        // same handle (documented approximation).
        if method.name == "clone"
            && method.proto.parameters.is_empty()
            && method.proto.return_type == "Ljava/lang/Object;"
        {
            if let Some(recv) = args.first().copied() {
                if let Some(slot) = self.obj_slot(recv) {
                    let cloned = match &self.objects[slot] {
                        HleObject::Array {
                            len,
                            elems,
                            component,
                        } => Some(HleObject::Array {
                            len: *len,
                            elems: elems.clone(),
                            component: component.clone(),
                        }),
                        HleObject::Instance { class, fields } => {
                            Some(HleObject::Instance {
                                class: class.clone(),
                                fields: fields.clone(),
                            })
                        }
                        _ => None,
                    };
                    if let Some(obj) = cloned {
                        self.objects.push(obj);
                        return Some(Value::Obj(self.objects.len() as u32));
                    }
                    return Some(recv);
                }
            }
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

        // `Object.equals` / `Object.hashCode` on host objects
        // (fork milestone 18): identity semantics, Object's own
        // contract. Specific handlers (String, collections,
        // boxed values, Class) run earlier in this chain and win;
        // what reaches here is a host object with no modelled
        // equality — Class objects among them, whose stubbed
        // `equals` made Kotlin's `Intrinsics.areEqual` report
        // a class unequal to itself. Plain DEX instances are
        // excluded: their own overrides dispatch in the VM.
        if class == "Ljava/lang/Object;"
            && (name == "equals" || name == "hashCode")
        {
            if let Some(recv) = args.first().copied() {
                if let Some(slot) = self.obj_slot(recv) {
                    if !matches!(self.objects[slot], HleObject::Instance { .. }) {
                        if name == "equals" {
                            let other =
                                args.get(1).copied().unwrap_or(Value::Obj(0));
                            return Some(Value::Int((recv == other) as i32));
                        }
                        return Some(Value::Int(slot as i32 + 1));
                    }
                }
            }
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
            "Landroid/content/IntentFilter;" => {
                return self.try_invoke_intent_filter(method, args)
            }
            "Landroid/app/Notification$Builder;" => {
                return self.try_invoke_notification_builder(method, args)
            }
            "Landroid/app/PendingIntent;" => {
                return self.try_invoke_pending_intent(method, args)
            }
            "Ljava/util/UUID;" => return self.try_invoke_uuid(method, args),
            "Ljava/lang/reflect/Modifier;" => {
                return self.try_invoke_modifier(method, args)
            }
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
            "Ljava/lang/ClassLoader;" => {
                return self.try_invoke_class_loader(method, args)
            }
            "Ljava/nio/charset/Charset;" => {
                return self.try_invoke_charset(method, args)
            }
            "Landroid/view/LayoutInflater;" if method.name == "from" => {
                return Some(self.system_service("layout_inflater"))
            }
            "Landroid/os/Looper;" | "Ljava/lang/Thread;" => {
                return self.try_invoke_looper(method, args)
            }
            "Landroid/os/Handler;" => {
                return self.try_invoke_handler(method, args)
            }
            "Ljava/lang/Enum;" => return self.try_invoke_enum(method, args),
            "Ljava/util/EnumSet;" => {
                return self.try_invoke_enum_set(method, args)
            }
            "Ljava/lang/Throwable;" => match method.name.as_str() {
                // ART never returns a null stack trace; code
                // that post-processes traces (Kotlin's
                // Intrinsics.sanitizeStackTrace) array-lengths
                // the result unconditionally (fork milestone 16).
                "getStackTrace" => {
                    return Some(self.alloc_array_elems_typed(
                        Vec::new(),
                        Some("Ljava/lang/StackTraceElement;".to_string()),
                    ))
                }
                "fillInStackTrace" => return Some(*args.first()?),
                _ => return None,
            },
            // Milestone 15: `PreferenceManager.getDefaultSharedPreferences`
            // is how most pre-AndroidX apps get their prefs. The
            // default store's name is `<package>_preferences`, the
            // same store `getSharedPreferences` with that name sees.
            // The AndroidX class's static has identical semantics
            // (fork milestone 18: Coffee's `Prefs` calls the
            // AndroidX one and null-checks the result).
            "Landroid/preference/PreferenceManager;"
            | "Landroidx/preference/PreferenceManager;"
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

    // ---- Options menus (fork milestone 16) ----

    /// Allocate an empty `android.view.Menu` object.
    pub fn alloc_menu(&mut self) -> Value {
        self.objects.push(HleObject::Menu(MenuData::default()));
        Value::Obj(self.objects.len() as u32)
    }

    /// Allocate the `android.view.SubMenu` owned by item `id` of
    /// `parent_menu`.
    pub fn alloc_submenu(&mut self, parent_menu: Value, id: i32) -> Value {
        self.objects.push(HleObject::SubMenu(MenuData {
            items: Vec::new(),
            group_checkable: std::collections::HashMap::new(),
            parent_item: Some((parent_menu, id)),
        }));
        Value::Obj(self.objects.len() as u32)
    }

    /// Allocate a live `android.view.MenuItem` handle on the
    /// item with host uid `uid` under `menu` (the handle resolves
    /// recursively from `menu`, so it may name an item of a
    /// nested submenu). `id` is the item's Android ID, carried
    /// for `getItemId`.
    pub fn alloc_menu_item(&mut self, menu: Value, id: i32, uid: u64) -> Value {
        self.objects.push(HleObject::MenuItem { menu, id, uid });
        Value::Obj(self.objects.len() as u32)
    }

    /// The menu object recorded for an activity (fork milestone
    /// 16), if its `onCreateOptionsMenu` produced one.
    pub fn menu_for_activity(&self, activity: Value) -> Option<Value> {
        let key = self.obj_key(activity)?;
        self.activity_menus.get(&key).copied()
    }

    fn menu_data(&self, v: Value) -> Option<&MenuData> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Menu(d) | HleObject::SubMenu(d) => Some(d),
            _ => None,
        }
    }

    fn menu_data_mut(&mut self, v: Value) -> Option<&mut MenuData> {
        let slot = self.obj_slot(v)?;
        match &mut self.objects[slot] {
            HleObject::Menu(d) | HleObject::SubMenu(d) => Some(d),
            _ => None,
        }
    }

    /// Every menu object reachable from `root` (itself plus all
    /// submenu objects, depth-first). Group operations and item
    /// removal span submenus in Android, so mutating callers first
    /// gather the objects read-only, then mutate them one by one.
    fn menu_tree(&self, root: Value) -> Vec<Value> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(m) = stack.pop() {
            if !out.contains(&m) {
                out.push(m);
            }
            if let Some(data) = self.menu_data(m) {
                for item in &data.items {
                    if let Some(sub) = item.submenu {
                        stack.push(sub);
                    }
                }
            }
        }
        out
    }

    /// Locate item `id` under `root`: the owning menu object and
    /// the item's index in it. Searches submenus recursively, like
    /// `Menu.findItem`.
    pub fn locate_menu_item(&self, root: Value, id: i32) -> Option<(Value, usize)> {
        for m in self.menu_tree(root) {
            let data = self.menu_data(m)?;
            if let Some(idx) = data.items.iter().position(|i| i.id == id) {
                return Some((m, idx));
            }
        }
        None
    }

    /// A snapshot of item `id`'s data under `root`, if it exists.
    pub fn menu_item_data(&self, root: Value, id: i32) -> Option<MenuItemData> {
        let (owner, idx) = self.locate_menu_item(root, id)?;
        self.menu_data(owner)?.items.get(idx).cloned()
    }

    fn menu_item_mut(&mut self, root: Value, id: i32) -> Option<&mut MenuItemData> {
        let (owner, idx) = self.locate_menu_item(root, id)?;
        self.menu_data_mut(owner)?.items.get_mut(idx)
    }

    /// Locate the item with host uid `uid` under `root`: the
    /// owning menu object and the item's index in it (fork
    /// milestone 16). Uids are unique across the whole menu tree,
    /// unlike item IDs.
    pub fn locate_menu_item_by_uid(
        &self,
        root: Value,
        uid: u64,
    ) -> Option<(Value, usize)> {
        for m in self.menu_tree(root) {
            let data = self.menu_data(m)?;
            if let Some(idx) = data.items.iter().position(|i| i.uid == uid) {
                return Some((m, idx));
            }
        }
        None
    }

    /// A snapshot of the data of the item with host uid `uid`.
    pub fn menu_item_data_by_uid(&self, root: Value, uid: u64) -> Option<MenuItemData> {
        let (owner, idx) = self.locate_menu_item_by_uid(root, uid)?;
        self.menu_data(owner)?.items.get(idx).cloned()
    }

    fn menu_item_mut_by_uid(
        &mut self,
        root: Value,
        uid: u64,
    ) -> Option<&mut MenuItemData> {
        let (owner, idx) = self.locate_menu_item_by_uid(root, uid)?;
        self.menu_data_mut(owner)?.items.get_mut(idx)
    }

    /// Insert an item into `menu`, keeping display order (sorted
    /// by `order`, stable for ties — `MenuImpl`'s rule) and
    /// applying the group's recorded checkable behaviour. Assigns
    /// the item's host uid and returns it.
    pub fn menu_add(&mut self, menu: Value, mut item: MenuItemData) -> u64 {
        self.next_menu_uid += 1;
        item.uid = self.next_menu_uid;
        let uid = item.uid;
        let behaviour = self
            .menu_data(menu)
            .and_then(|d| d.group_checkable.get(&item.group_id).copied());
        if let Some((checkable, _)) = behaviour {
            item.checkable = item.checkable || checkable;
        }
        if let Some(data) = self.menu_data_mut(menu) {
            let pos = data
                .items
                .iter()
                .position(|i| i.order > item.order)
                .unwrap_or(data.items.len());
            data.items.insert(pos, item);
        }
        uid
    }

    /// `MenuItem.setChecked` semantics (fork milestone 16): the
    /// addressed item — by host uid, since sibling IDs repeat —
    /// takes the new state; in an exclusive group
    /// (`checkableBehavior="single"` / `setGroupCheckable(…,
    /// true)`), checking it also unchecks its group siblings in
    /// the same menu.
    pub fn menu_set_checked(&mut self, root: Value, uid: u64, checked: bool) {
        let Some(item) = self.menu_item_data_by_uid(root, uid) else {
            return;
        };
        let (owner, _) = self.locate_menu_item_by_uid(root, uid).unwrap();
        let exclusive = checked
            && item.group_id != 0
            && self
                .menu_data(owner)
                .and_then(|d| d.group_checkable.get(&item.group_id).copied())
                .map(|(_, ex)| ex)
                .unwrap_or(false);
        if let Some(data) = self.menu_data_mut(owner) {
            for it in &mut data.items {
                if it.uid == uid {
                    it.checked = checked;
                } else if exclusive && it.group_id == item.group_id {
                    it.checked = false;
                }
            }
        }
    }

    /// The flattened host-side listing of a menu (fork milestone
    /// 16): items in display order, submenu children following
    /// their parent one level deeper. Invisible items are included
    /// — visibility is app state the listing consumer may filter;
    /// `onPrepareOptionsMenu` toggles it per state, as Editor does.
    pub fn menu_entries(&self, root: Value) -> Vec<MenuEntry> {
        fn walk(
            host: &HleHost,
            menu: Value,
            depth: usize,
            out: &mut Vec<MenuEntry>,
        ) {
            let Some(data) = host.menu_data(menu) else {
                return;
            };
            for item in &data.items {
                out.push(MenuEntry {
                    id: item.id,
                    title: item.title.clone(),
                    checked: item.checked,
                    has_submenu: item.submenu.is_some(),
                    depth,
                });
                if let Some(sub) = item.submenu {
                    walk(host, sub, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, root, 0, &mut out);
        out
    }

    /// Number of top-level items in a menu.
    pub fn menu_top_count(&self, root: Value) -> usize {
        self.menu_data(root).map(|d| d.items.len()).unwrap_or(0)
    }

    /// Parse a compiled menu resource and add its items to `menu`
    /// (fork milestone 16): `<item>` elements (id, title incl.
    /// `@string` references, checkable/checked, visible/enabled,
    /// `orderInCategory`, `showAsAction`, `actionViewClass`),
    /// `<group>` elements (id, `checkableBehavior`, visible/
    /// enabled defaults for their items) and nested `<menu>`
    /// submenus. Icons, shortcuts and action layouts are parsed
    /// by the AXML reader but not modelled. Returns false when
    /// the resource does not resolve to a menu file.
    pub fn inflate_menu(&mut self, menu: Value, res_id: u32) -> bool {
        let Some(res) = self.resources.clone() else {
            return false;
        };
        let Some(root) = res.menu(res_id) else {
            return false;
        };
        self.inflate_menu_children(menu, &root.children, &res, 0, true, true);
        true
    }

    fn inflate_menu_children(
        &mut self,
        menu: Value,
        children: &[crate::apkrt::binxml::XmlElement],
        res: &crate::android::res::Resources,
        group_id: i32,
        group_visible: bool,
        group_enabled: bool,
    ) {
        for el in children {
            match el.name.as_str() {
                "group" => {
                    let gid = menu_attr_ref(el, "id")
                        .map(|v| v as i32)
                        .unwrap_or(group_id);
                    let behaviour = menu_attr_int(el, "checkableBehavior").unwrap_or(0);
                    if behaviour != 0 {
                        if let Some(data) = self.menu_data_mut(menu) {
                            data.group_checkable
                                .insert(gid, (true, behaviour == 2));
                        }
                    }
                    let vis = menu_attr_bool(el, "visible").unwrap_or(true) && group_visible;
                    let en = menu_attr_bool(el, "enabled").unwrap_or(true) && group_enabled;
                    self.inflate_menu_children(menu, &el.children, res, gid, vis, en);
                }
                "item" => {
                    let mut item = MenuItemData {
                        group_id,
                        id: menu_attr_ref(el, "id").map(|v| v as i32).unwrap_or(0),
                        order: menu_attr_int(el, "orderInCategory").unwrap_or(0),
                        title: menu_attr_text(el, "title", res).unwrap_or_default(),
                        title_condensed: menu_attr_text(el, "titleCondensed", res),
                        visible: menu_attr_bool(el, "visible").unwrap_or(group_visible),
                        enabled: menu_attr_bool(el, "enabled").unwrap_or(group_enabled),
                        checkable: menu_attr_bool(el, "checkable").unwrap_or(false),
                        checked: menu_attr_bool(el, "checked").unwrap_or(false),
                        show_as_action: menu_attr_int(el, "showAsAction").unwrap_or(0),
                        action_view_class: menu_attr_raw(el, "actionViewClass"),
                        ..MenuItemData::default()
                    };
                    // A nested <menu> element is this item's submenu.
                    if let Some(sub_el) =
                        el.children.iter().find(|c| c.name == "menu")
                    {
                        let sub = self.alloc_submenu(menu, item.id);
                        item.submenu = Some(sub);
                        let sub_children = sub_el.children.clone();
                        self.inflate_menu_children(sub, &sub_children, res, 0, true, true);
                    }
                    self.menu_add(menu, item);
                }
                _ => {}
            }
        }
    }

    /// Resolve a class name for `Class.forName` /
    /// `ClassLoader.loadClass` (fork milestone 16): the dotted
    /// binary name becomes a descriptor; the class "exists" when
    /// the DEX defines it or it belongs to the framework the HLE
    /// itself models (`java.*`, `android.*`, `dalvik.*` — the
    /// emulated device ships those). A miss raises a catchable
    /// `ClassNotFoundException` through `pending_throw`, exactly
    /// what reflective bootstraps (Kotlin's `Reflection` factory
    /// probe, fragment factories) branch on; the returned value
    /// is then never used, because the interpreter dispatches the
    /// pending throw first.
    pub fn class_for_name(&mut self, dotted: &str) -> Value {
        let desc = if dotted.starts_with('L') && dotted.ends_with(';') {
            dotted.to_string()
        } else if dotted.starts_with('[') {
            dotted.replace('.', "/")
        } else {
            format!("L{};", dotted.replace('.', "/"))
        };
        let framework = desc.starts_with("Ljava/")
            || desc.starts_with("Landroid/")
            || desc.starts_with("Ldalvik/")
            || desc.starts_with("Lcom/android/internal/");
        if framework || self.dex_classes.contains(&desc) {
            self.alloc_class(desc)
        } else {
            self.raise_exception(
                "Ljava/lang/ClassNotFoundException;",
                dotted.to_string(),
            );
            Value::Int(0)
        }
    }

    /// The session's shared app `ClassLoader` object (fork
    /// milestone 16).
    pub fn app_class_loader(&mut self) -> Value {
        if let Some(loader) = self.app_class_loader {
            return loader;
        }
        self.objects.push(HleObject::ClassLoader);
        let loader = Value::Obj(self.objects.len() as u32);
        self.app_class_loader = Some(loader);
        loader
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
                let slot = self.as_builder(recv)?;
                // Remember the constructor's Context for
                // getContext() (fork milestone 16).
                if let Some(ctx) = args.get(1).copied() {
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.context = Some(ctx);
                    }
                }
                return Some(Value::Int(0));
            }
            let slot = self.as_builder(recv)?;
            match name {
                "getContext" => {
                    let ctx = match &self.objects[slot] {
                        HleObject::DialogBuilder(d) => d.context,
                        _ => None,
                    };
                    Some(ctx.unwrap_or_else(|| {
                        self.activity_stack
                            .last()
                            .map(|s| s.activity)
                            .unwrap_or(Value::Obj(0))
                    }))
                }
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
                "setView" => {
                    let view = args.get(1).copied().unwrap_or(Value::Obj(0));
                    if let HleObject::DialogBuilder(d) = &mut self.objects[slot] {
                        d.view = if Self::is_null_ref(view) {
                            None
                        } else {
                            Some(view)
                        };
                    }
                    Some(recv)
                }
                // Accepted and ignored, returning the builder so
                // chains keep working: no cancel/dismiss event
                // routing exists to deliver them to.
                "setOnCancelListener" | "setOnDismissListener" | "setIcon"
                | "setInverseBackgroundForced" => Some(recv),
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
                // Dialog.findViewById searches the custom view
                // installed with setView (fork milestone 16).
                "findViewById" => {
                    let id = args.get(1)?.as_int();
                    let root = match &self.objects[slot] {
                        HleObject::AlertDialog(d) => d.view,
                        _ => None,
                    };
                    Some(match root {
                        Some(root) => {
                            self.find_view_by_id(root, id).unwrap_or(Value::Obj(0))
                        }
                        None => Value::Obj(0),
                    })
                }
                _ => None,
            }
        }
    }

    /// Slot of `v` as a Bundle object, converting a not-yet-
    /// constructed `android.os.Bundle` instance on first use.
    /// `android.view.Menu` / `SubMenu` / `MenuItem` /
    /// `MenuInflater` (fork milestone 16). Menus are HLE objects
    /// end to end: the runtime creates the `Menu`, the app's
    /// `onCreateOptionsMenu` fills it (usually via
    /// `MenuInflater.inflate` on a compiled menu resource, whose
    /// items — submenus, checkable groups and all — land in
    /// `MenuData`), and `onPrepareOptionsMenu` mutates the same
    /// state the host later lists and selects from. Dispatch is
    /// by receiver object kind, so calls through the `Menu` /
    /// `MenuItem` interface references javac emits land here.
    fn try_invoke_menu(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();
        if class == "Landroid/view/MenuInflater;" {
            let recv = *args.first()?;
            if name == "<init>" {
                // `new MenuInflater(context)` — and the chained
                // framework constructor of a subclass — both just
                // need the handle to exist.
                self.convert_fresh_instance(recv, HleObject::MenuInflater);
                return Some(Value::Int(0));
            }
            let slot = self.obj_slot(recv)?;
            if !matches!(self.objects[slot], HleObject::MenuInflater) {
                return None;
            }
            if name == "inflate" {
                let res_id = args.get(1)?.as_int();
                let menu = *args.get(2)?;
                if self.menu_data(menu).is_some() {
                    self.inflate_menu(menu, res_id as u32);
                }
                return Some(Value::Int(0));
            }
            return None;
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        enum Target {
            Menu,
            Item,
        }
        let target = match &self.objects[slot] {
            HleObject::Menu(_) | HleObject::SubMenu(_) => Target::Menu,
            HleObject::MenuItem { .. } => Target::Item,
            _ => return None,
        };
        match target {
            Target::Menu => self.invoke_on_menu(method, args, recv),
            Target::Item => self.invoke_on_menu_item(method, args, recv),
        }
    }

    /// The `Menu` surface on a Menu/SubMenu object (fork milestone
    /// 16): the `add` family (which returns live `MenuItem`
    /// handles), `addSubMenu`, `findItem`/`getItem`, group
    /// operations, removal and clearing. Unknown methods fall
    /// through (`None`) — an app calling an unmodelled `Menu`
    /// method gets the generic stub, never a wrong answer.
    fn invoke_on_menu(
        &mut self,
        method: &MethodId,
        args: &[Value],
        recv: Value,
    ) -> Option<Value> {
        let name = method.name.as_str();
        let params = &method.proto.parameters;
        match name {
            "add" => {
                let (group_id, id, order, title) = match params.len() {
                    1 => (
                        0,
                        0,
                        0,
                        args.get(1).and_then(|v| self.string_content(*v))?,
                    ),
                    4 => {
                        let title = if params[3] == "I" {
                            let rid = args.get(4)?.as_int();
                            self.resources
                                .as_ref()
                                .and_then(|r| r.string(rid as u32))
                                .unwrap_or_default()
                        } else {
                            args.get(4).and_then(|v| self.string_content(*v))?
                        };
                        (
                            args.get(1)?.as_int(),
                            args.get(2)?.as_int(),
                            args.get(3)?.as_int(),
                            title,
                        )
                    }
                    _ => return None,
                };
                let uid = self.menu_add(
                    recv,
                    MenuItemData {
                        group_id,
                        id,
                        order,
                        title,
                        ..MenuItemData::default()
                    },
                );
                Some(self.alloc_menu_item(recv, id, uid))
            }
            "addSubMenu" => {
                let (group_id, id, order, title) = match params.len() {
                    1 => (
                        0,
                        0,
                        0,
                        args.get(1).and_then(|v| self.string_content(*v))?,
                    ),
                    4 => {
                        let title = if params[3] == "I" {
                            let rid = args.get(4)?.as_int();
                            self.resources
                                .as_ref()
                                .and_then(|r| r.string(rid as u32))
                                .unwrap_or_default()
                        } else {
                            args.get(4).and_then(|v| self.string_content(*v))?
                        };
                        (
                            args.get(1)?.as_int(),
                            args.get(2)?.as_int(),
                            args.get(3)?.as_int(),
                            title,
                        )
                    }
                    _ => return None,
                };
                let sub = self.alloc_submenu(recv, id);
                self.menu_add(
                    recv,
                    MenuItemData {
                        group_id,
                        id,
                        order,
                        title,
                        submenu: Some(sub),
                        ..MenuItemData::default()
                    },
                );
                Some(sub)
            }
            "findItem" => {
                let id = args.get(1)?.as_int();
                match self.menu_item_data(recv, id) {
                    Some(d) => Some(self.alloc_menu_item(recv, id, d.uid)),
                    None => Some(Value::Obj(0)),
                }
            }
            "getItem" => {
                if params.is_empty() {
                    // SubMenu.getItem(): the parent item — the
                    // item of the parent menu whose submenu this
                    // object is (resolved by identity, since
                    // sibling IDs repeat).
                    let parent_menu = self
                        .menu_data(recv)
                        .and_then(|d| d.parent_item)
                        .map(|(menu, _)| menu);
                    let found = parent_menu.and_then(|menu| {
                        self.menu_data(menu).and_then(|d| {
                            d.items
                                .iter()
                                .find(|i| i.submenu == Some(recv))
                                .map(|i| (menu, i.id, i.uid))
                        })
                    });
                    return Some(match found {
                        Some((menu, id, uid)) => {
                            self.alloc_menu_item(menu, id, uid)
                        }
                        None => Value::Obj(0),
                    });
                }
                let idx = args.get(1)?.as_int();
                let item = self
                    .menu_data(recv)
                    .and_then(|d| d.items.get(idx as usize))
                    .map(|i| (i.id, i.uid));
                match item {
                    Some((id, uid)) => Some(self.alloc_menu_item(recv, id, uid)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/IndexOutOfBoundsException;",
                            format!("menu item index {idx}"),
                        );
                        Some(Value::Int(0))
                    }
                }
            }
            "size" => Some(Value::Int(
                self.menu_data(recv)
                    .map(|d| d.items.len() as i32)
                    .unwrap_or(0),
            )),
            "hasVisibleItems" => Some(Value::Int(
                self.menu_data(recv)
                    .map(|d| d.items.iter().any(|i| i.visible) as i32)
                    .unwrap_or(0),
            )),
            "removeItem" => {
                let id = args.get(1)?.as_int();
                if let Some((owner, idx)) = self.locate_menu_item(recv, id) {
                    if let Some(data) = self.menu_data_mut(owner) {
                        data.items.remove(idx);
                    }
                }
                Some(Value::Int(0))
            }
            "removeGroup" => {
                let group = args.get(1)?.as_int();
                for m in self.menu_tree(recv) {
                    if let Some(data) = self.menu_data_mut(m) {
                        data.items.retain(|i| i.group_id != group);
                    }
                }
                Some(Value::Int(0))
            }
            "clear" => {
                if let Some(data) = self.menu_data_mut(recv) {
                    data.items.clear();
                }
                Some(Value::Int(0))
            }
            "setGroupCheckable" => {
                let group = args.get(1)?.as_int();
                let checkable = args.get(2)?.as_int() != 0;
                let exclusive = args.get(3).map(|v| v.as_int() != 0).unwrap_or(false);
                if let Some(data) = self.menu_data_mut(recv) {
                    data.group_checkable.insert(group, (checkable, exclusive));
                }
                for m in self.menu_tree(recv) {
                    if let Some(data) = self.menu_data_mut(m) {
                        for item in &mut data.items {
                            if item.group_id == group {
                                item.checkable = checkable;
                            }
                        }
                    }
                }
                Some(Value::Int(0))
            }
            "setGroupVisible" | "setGroupEnabled" => {
                let group = args.get(1)?.as_int();
                let flag = args.get(2)?.as_int() != 0;
                for m in self.menu_tree(recv) {
                    if let Some(data) = self.menu_data_mut(m) {
                        for item in &mut data.items {
                            if item.group_id == group {
                                if name == "setGroupVisible" {
                                    item.visible = flag;
                                } else {
                                    item.enabled = flag;
                                }
                            }
                        }
                    }
                }
                Some(Value::Int(0))
            }
            // SubMenu header/icon setters: the header is not
            // rendered; the calls chain on the submenu itself.
            "setHeaderTitle" | "setHeaderIcon" | "setIcon" if self.menu_data(recv).is_some() => {
                Some(Value::Int(0))
            }
            "close" | "setQwertyMode" => Some(Value::Int(0)),
            "isShortcutKey" | "performShortcut" | "performIdentifierAction" => {
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// The `MenuItem` surface on a live item handle (fork
    /// milestone 16): identity/order reads, the fluent state
    /// setters apps drive from `onPrepareOptionsMenu` and item
    /// handlers (`setVisible`, `setChecked`, …), submenu access,
    /// and the action-view surface (`getActionView` materialises
    /// the item's `actionViewClass` — Editor's SearchView — as a
    /// real view object; expand/collapse state is tracked).
    fn invoke_on_menu_item(
        &mut self,
        method: &MethodId,
        args: &[Value],
        recv: Value,
    ) -> Option<Value> {
        let (menu, id, uid) = match &self.objects[self.obj_slot(recv)?] {
            HleObject::MenuItem { menu, id, uid } => (*menu, *id, *uid),
            _ => return None,
        };
        let name = method.name.as_str();
        match name {
            "getItemId" => Some(Value::Int(id)),
            "getGroupId" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.group_id,
            )),
            "getOrder" => Some(Value::Int(self.menu_item_data_by_uid(menu, uid)?.order)),
            "getTitle" | "getTitleCondensed" => {
                let item = self.menu_item_data_by_uid(menu, uid)?;
                let title = if name == "getTitleCondensed" {
                    item.title_condensed.unwrap_or(item.title)
                } else {
                    item.title
                };
                Some(self.alloc_string(title))
            }
            "setTitle" => {
                let title = if method.proto.parameters.first().map(|s| s.as_str())
                    == Some("I")
                {
                    let rid = args.get(1)?.as_int();
                    self.resources
                        .as_ref()
                        .and_then(|r| r.string(rid as u32))
                        .unwrap_or_default()
                } else {
                    args.get(1).and_then(|v| self.string_content(*v))?
                };
                self.menu_item_mut_by_uid(menu, uid)?.title = title;
                Some(recv)
            }
            "setTitleCondensed" => {
                let title = args.get(1).and_then(|v| self.string_content(*v))?;
                self.menu_item_mut_by_uid(menu, uid)?.title_condensed = Some(title);
                Some(recv)
            }
            "isVisible" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.visible as i32,
            )),
            "setVisible" => {
                let flag = args.get(1)?.as_int() != 0;
                self.menu_item_mut_by_uid(menu, uid)?.visible = flag;
                Some(recv)
            }
            "isEnabled" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.enabled as i32,
            )),
            "setEnabled" => {
                let flag = args.get(1)?.as_int() != 0;
                self.menu_item_mut_by_uid(menu, uid)?.enabled = flag;
                Some(recv)
            }
            "isCheckable" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.checkable as i32,
            )),
            "setCheckable" => {
                let flag = args.get(1)?.as_int() != 0;
                self.menu_item_mut_by_uid(menu, uid)?.checkable = flag;
                Some(recv)
            }
            "isChecked" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.checked as i32,
            )),
            "setChecked" => {
                let flag = args.get(1)?.as_int() != 0;
                self.menu_set_checked(menu, uid, flag);
                Some(recv)
            }
            "hasSubMenu" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.submenu.is_some() as i32,
            )),
            "getSubMenu" => Some(
                self.menu_item_data_by_uid(menu, uid)?
                    .submenu
                    .unwrap_or(Value::Obj(0)),
            ),
            "getActionView" => {
                let item = self.menu_item_data_by_uid(menu, uid)?;
                if let Some(view) = item.action_view {
                    return Some(view);
                }
                let class_name = item.action_view_class?;
                let desc = format!("L{};", class_name.replace('.', "/"));
                let view = self.alloc_view(&desc);
                self.menu_item_mut_by_uid(menu, uid)?.action_view = Some(view);
                Some(view)
            }
            "setActionView" => {
                let view = if method.proto.parameters.first().map(|s| s.as_str())
                    == Some("I")
                {
                    let rid = args.get(1)?.as_int();
                    if rid > 0 {
                        self.inflate_layout(rid as u32)
                    } else {
                        None
                    }
                } else {
                    args.get(1).copied()
                };
                self.menu_item_mut_by_uid(menu, uid)?.action_view = view;
                Some(recv)
            }
            "expandActionView" => {
                self.menu_item_mut_by_uid(menu, uid)?.action_expanded = true;
                Some(Value::Int(1))
            }
            "collapseActionView" => {
                let item = self.menu_item_mut_by_uid(menu, uid)?;
                let was = item.action_expanded;
                item.action_expanded = false;
                Some(Value::Int(was as i32))
            }
            "isActionViewExpanded" => Some(Value::Int(
                self.menu_item_data_by_uid(menu, uid)?.action_expanded as i32,
            )),
            "setOnMenuItemClickListener" => {
                let listener = args.get(1).copied().unwrap_or(Value::Obj(0));
                self.menu_item_mut_by_uid(menu, uid)?.click_listener =
                    if Self::is_null_ref(listener) {
                        None
                    } else {
                        Some(listener)
                    };
                Some(recv)
            }
            "getMenuInfo" => Some(Value::Obj(0)),
            "getIntent" => Some(Value::Obj(0)),
            "getActionProvider" => Some(Value::Obj(0)),
            "getAlphabeticShortcut" | "getNumericShortcut" => Some(Value::Int(0)),
            // Fluent no-ops: icons, shortcuts and providers are
            // accepted and not modelled (no action-bar rendering).
            "setIcon" | "setIntent" | "setAlphabeticShortcut"
            | "setNumericShortcut" | "setShortcut" | "setActionProvider"
            | "setOnActionExpandListener" => Some(recv),
            "setShowAsAction" => Some(Value::Int(0)),
            "setShowAsActionFlags" => Some(recv),
            _ => None,
        }
    }

    /// `java.lang.ClassLoader` (fork milestone 16): `loadClass`
    /// resolves exactly like `Class.forName` (including the
    /// catchable `ClassNotFoundException`); the parent chain is
    /// not modelled — the bootstrap loader is null, as on Android.
    fn try_invoke_class_loader(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        // Static entry point: no receiver argument.
        if method.name == "getSystemClassLoader" {
            return Some(self.app_class_loader());
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::ClassLoader) {
            return None;
        }
        match method.name.as_str() {
            "loadClass" => {
                let name = self.string_content(*args.get(1)?)?;
                Some(self.class_for_name(&name))
            }
            "getResourceAsStream" => {
                let name = self.string_content(*args.get(1)?)?;
                let path = name.trim_start_matches('/').to_string();
                Some(self.open_classpath_resource(&path))
            }
            "getParent" => Some(Value::Obj(0)),
            _ => None,
        }
    }

    /// Open a classpath resource (fork milestone 19) as a real
    /// `InputStream` over the APK entry's bytes, or null when
    /// the archive has no such entry — the `getResourceAsStream`
    /// contract. `path` is the entry path with no leading slash.
    pub fn open_classpath_resource(&mut self, path: &str) -> Value {
        match self.classpath_resources.get(path).cloned() {
            Some(data) => {
                self.objects.push(HleObject::InputStream {
                    class: "Ljava/io/ByteArrayInputStream;".to_string(),
                    data,
                    pos: 0,
                    mark: None,
                });
                Value::Obj(self.objects.len() as u32)
            }
            None => Value::Obj(0),
        }
    }

    /// The shared `ApplicationInfo` for the loaded APK (fork
    /// milestone 17): one instance, handed out by both
    /// `Context.getApplicationInfo` and the package manager;
    /// its fields are served by `framework_field_value`.
    pub fn application_info(&mut self) -> Value {
        if let Some(v) = self.app_info {
            return v;
        }
        let v = self.alloc_instance(
            "Landroid/content/pm/ApplicationInfo;".to_string(),
        );
        self.app_info = Some(v);
        v
    }

    /// The session's `Application` object (fork milestone 16),
    /// allocated on first request.
    pub fn application(&mut self) -> Value {
        if let Some(v) = self.application {
            return v;
        }
        self.objects.push(HleObject::Instance {
            class: "Landroid/app/Application;".to_string(),
            fields: Vec::new(),
        });
        let v = Value::Obj(self.objects.len() as u32);
        self.application = Some(v);
        v
    }

    /// The shared object for system service `name` (fork
    /// milestone 16), allocated on first request.
    pub fn system_service(&mut self, name: &str) -> Value {
        if let Some(v) = self.system_services.get(name) {
            return *v;
        }
        self.objects
            .push(HleObject::SystemService(name.to_string()));
        let v = Value::Obj(self.objects.len() as u32);
        self.system_services.insert(name.to_string(), v);
        v
    }

    /// `android.view.LayoutInflater` (fork milestone 16): the
    /// object is the `"layout_inflater"` system service. `inflate`
    /// really inflates through the same resource path as
    /// `setContentView`; with `attachToRoot` and a non-null root
    /// Android returns the root, which is honoured. An
    /// unresolvable resource degrades to an empty `FrameLayout`
    /// rather than the `InflateException` ART would throw —
    /// dialog-building code (Editor's find dialogs) only needs a
    /// view tree to search with `findViewById`.
    fn try_invoke_layout_inflater(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        // Only `LayoutInflater`'s own methods: static binding
        // helpers (`ActivityMainBinding.inflate(inflater, …)`)
        // also carry the inflater as their first argument, and
        // claiming those returned a bare fallback view as the
        // "binding" (fork milestone 17, found on Coffee).
        if method.class != "Landroid/view/LayoutInflater;" {
            return None;
        }
        let recv = *args.first()?;
        let is_inflater = matches!(
            &self.objects[self.obj_slot(recv)?],
            HleObject::SystemService(name) if name == "layout_inflater"
        );
        if !is_inflater {
            return None;
        }
        match method.name.as_str() {
            // The host inflater is a single stateless service
            // object: a clone bound to another context is the
            // same handle (fork milestone 18 — Fragment's
            // `onGetLayoutInflater` dereferences the result, and
            // the stubbed null NPE'd fragment view creation).
            "cloneInContext" => return Some(recv),
            // Factories are not consulted by the host inflater
            // (it instantiates by class name itself), so the
            // setters are accepted and dropped.
            "setFactory" | "setFactory2" => return Some(Value::Int(0)),
            _ => {}
        }
        if method.name != "inflate" {
            return None;
        }
        let res_id = args.get(1)?.as_int();
        let root = args.get(2).copied().unwrap_or(Value::Obj(0));
        // The two-argument form attaches when a root is given
        // (that is its documented contract); only the
        // three-argument form carries an explicit flag.
        let attach = if method.proto.parameters.len() >= 3 {
            args.get(3).map(|v| v.as_int() != 0).unwrap_or(false)
        } else {
            !Self::is_null_ref(root)
        };
        let view = self
            .inflate_layout(res_id as u32)
            .unwrap_or_else(|| self.alloc_view("Landroid/widget/FrameLayout;"));
        if attach && !Self::is_null_ref(root) {
            // Attach for real (fork milestone 19): the inflated
            // root becomes a child of the given parent, and the
            // parent is the result — the two-argument
            // `inflate(res, parent)` form AppCompat's
            // `setContentView` uses. This previously returned
            // the parent without attaching, orphaning the whole
            // inflated tree (uhabits' intro layout inflated
            // fine, then `findViewById(R.id.indicator_container)`
            // on the activity rightly found nothing).
            if let Some(pslot) = self.obj_slot(root) {
                if let HleObject::View { children, .. } = &mut self.objects[pslot] {
                    children.push(view);
                }
            }
            return Some(root);
        }
        Some(view)
    }

    /// The main `Looper` singleton (fork milestone 16).
    pub fn main_looper(&mut self) -> Value {
        if let Some(v) = self.main_looper {
            return v;
        }
        self.objects.push(HleObject::Looper);
        let v = Value::Obj(self.objects.len() as u32);
        self.main_looper = Some(v);
        v
    }

    /// The main `Thread` singleton (fork milestone 16): the only
    /// thread this runtime has.
    pub fn main_thread(&mut self) -> Value {
        if let Some(v) = self.main_thread {
            return v;
        }
        self.objects.push(HleObject::Thread("main".to_string()));
        let v = Value::Obj(self.objects.len() as u32);
        self.main_thread = Some(v);
        v
    }

    /// `java.lang.Enum` (fork milestone 16): the constructor's
    /// `(name, ordinal)` are captured into `enum_info`, and the
    /// `final` accessors/comparison are answered from it —
    /// `name()`, `ordinal()` and `compareTo()` are final in
    /// `Enum`, so no DEX override can exist to shadow.
    /// (`toString()` is NOT final and is deliberately left to
    /// DEX dispatch / the stub.)
    fn try_invoke_enum(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        // `Enum.valueOf(Class, String)` (fork milestone 19):
        // the static every DEX enum's generated `valueOf`
        // delegates to. The constants are the class's instances
        // with `enum_info` entries (captured at `Enum.<init>`),
        // in ordinal order; an unknown name raises
        // IllegalArgumentException, as ART does — uhabits'
        // preference readers catch exactly that to fall back to
        // a default order.
        if method.name == "valueOf" && method.proto.parameters.len() == 2 {
            let class = self.class_descriptor(*args.first()?)?;
            let wanted = self.string_content(*args.get(1)?)?;
            for v in self.enum_universe(&class) {
                if let Some((n, _)) = self.enum_info.get(&self.obj_key(v)?) {
                    if *n == wanted {
                        return Some(v);
                    }
                }
            }
            self.raise_exception(
                "Ljava/lang/IllegalArgumentException;",
                format!("No enum constant {}.{}", dotted_name(&class), wanted),
            );
            return Some(Value::Obj(0));
        }
        match method.name.as_str() {
            "<init>" => {
                let recv = *args.first()?;
                let name = args.get(1).and_then(|v| self.string_content(*v))?;
                let ordinal = args.get(2)?.as_int();
                let key = self.obj_key(recv)?;
                self.enum_info.insert(key, (name, ordinal));
                Some(Value::Int(0))
            }
            "name" => {
                let recv = *args.first()?;
                let (name, _) = self.enum_info.get(&self.obj_key(recv)?)?.clone();
                Some(self.alloc_string(name))
            }
            "ordinal" => {
                let recv = *args.first()?;
                let (_, ordinal) = self.enum_info.get(&self.obj_key(recv)?)?;
                Some(Value::Int(*ordinal))
            }
            "compareTo" => {
                let recv = *args.first()?;
                let other = *args.get(1)?;
                let (_, a) = self.enum_info.get(&self.obj_key(recv)?)?;
                let (_, b) = self.enum_info.get(&self.obj_key(other)?)?;
                Some(Value::Int(a - b))
            }
            _ => None,
        }
    }

    /// All constants of an enum class known to the host, in
    /// ordinal order (fork milestone 17): the class's constants
    /// are the `Instance`s whose `Enum.<init>` captured an
    /// `enum_info` entry. Empty until the class initialises.
    fn enum_universe(&self, class: &str) -> Vec<Value> {
        let mut found: Vec<(i32, Value)> = Vec::new();
        for (i, obj) in self.objects.iter().enumerate() {
            if let HleObject::Instance { class: c, .. } = obj {
                if c == class {
                    let v = Value::Obj((i + 1) as u32);
                    if let Some((_, ord)) = self.enum_info.get(&((i + 1) as u32)) {
                        found.push((*ord, v));
                    }
                }
            }
        }
        found.sort_by_key(|(o, _)| *o);
        found.into_iter().map(|(_, v)| v).collect()
    }

    /// `java.util.EnumSet` (fork milestone 17): a real element
    /// store over the enum constants the host knows. The
    /// universe of an enum class is discovered by scanning for
    /// its constant instances (see `enum_universe`); `allOf` on
    /// a class whose `<clinit>` has not run yet records
    /// `universe_pending` and re-scans lazily on first read, so
    /// a set created early still fills in once the constants
    /// exist. Diary's markdown stack (commonmark/autolink)
    /// builds its link-type set with `EnumSet.of(...)` in a
    /// constructor — the milestone-16 wall was this class being
    /// a null stub.
    fn try_invoke_enum_set(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        if method.class == "Ljava/util/EnumSet;" {
            // ---- statics ----
            let class_arg = args
                .first()
                .and_then(|v| self.class_descriptor(*v));
            match name {
                "allOf" => {
                    let class = class_arg?;
                    let elems = self.enum_universe(&class);
                    let pending = elems.is_empty();
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems,
                        universe_pending: pending,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "noneOf" => {
                    let class = class_arg?;
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems: Vec::new(),
                        universe_pending: false,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "of" => {
                    // of(E), of(E,E), …, of(E, E[]): the element
                    // class comes from the first element.
                    let first = *args.first()?;
                    let class = self.class_of(first)?;
                    let mut elems = vec![first];
                    for a in &args[1..] {
                        if let Some(slot) = self.obj_slot(*a) {
                            if let HleObject::Array { elems: arr, .. } =
                                &self.objects[slot]
                            {
                                elems.extend(arr.iter().copied());
                                continue;
                            }
                        }
                        elems.push(*a);
                    }
                    elems.retain(|v| *v != Value::Obj(0));
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems,
                        universe_pending: false,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "copyOf" => {
                    let src = *args.first()?;
                    if let Some(slot) = self.obj_slot(src) {
                        if let HleObject::EnumSet {
                            enum_class,
                            elems,
                            universe_pending,
                        } = &self.objects[slot]
                        {
                            let (c, e, p) = (
                                enum_class.clone(),
                                elems.clone(),
                                *universe_pending,
                            );
                            self.objects.push(HleObject::EnumSet {
                                enum_class: c,
                                elems: e,
                                universe_pending: p,
                            });
                            return Some(Value::Obj(self.objects.len() as u32));
                        }
                    }
                    // copyOf(Collection): the element class comes
                    // from the first element (an empty collection
                    // is an IllegalArgumentException in the JDK;
                    // here it yields an untyped empty set).
                    let elems = self.collection_elements(src)?;
                    let class = elems
                        .first()
                        .and_then(|v| self.class_of(*v))
                        .unwrap_or_default();
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems,
                        universe_pending: false,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "complementOf" => {
                    let src = *args.first()?;
                    let slot = self.obj_slot(src)?;
                    let (class, elems) = match &self.objects[slot] {
                        HleObject::EnumSet {
                            enum_class, elems, ..
                        } => (enum_class.clone(), elems.clone()),
                        _ => return None,
                    };
                    let rest: Vec<Value> = self
                        .enum_universe(&class)
                        .into_iter()
                        .filter(|v| !elems.contains(v))
                        .collect();
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems: rest,
                        universe_pending: false,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "range" => {
                    let from = *args.first()?;
                    let to = *args.get(1)?;
                    let class = self.class_of(from)?;
                    let (_, lo) = self.enum_info.get(&self.obj_key(from)?)?.clone();
                    let (_, hi) = self.enum_info.get(&self.obj_key(to)?)?.clone();
                    let elems: Vec<Value> = self
                        .enum_universe(&class)
                        .into_iter()
                        .filter(|v| {
                            self.enum_info
                                .get(&self.obj_key(*v).unwrap_or(0))
                                .is_some_and(|(_, o)| *o >= lo && *o <= hi)
                        })
                        .collect();
                    self.objects.push(HleObject::EnumSet {
                        enum_class: class,
                        elems,
                        universe_pending: false,
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                _ => return None,
            }
        }

        // ---- instance methods ----
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::EnumSet { .. }) {
            return None;
        }
        // A pending universe resolves on first read.
        let pending = match &self.objects[slot] {
            HleObject::EnumSet {
                universe_pending, ..
            } => *universe_pending,
            _ => false,
        };
        if pending {
            let class = match &self.objects[slot] {
                HleObject::EnumSet { enum_class, .. } => enum_class.clone(),
                _ => unreachable!(),
            };
            let universe = self.enum_universe(&class);
            if !universe.is_empty() {
                if let HleObject::EnumSet {
                    elems,
                    universe_pending,
                    ..
                } = &mut self.objects[slot]
                {
                    *elems = universe;
                    *universe_pending = false;
                }
            }
        }
        match name {
            "add" => {
                let elem = *args.get(1)?;
                match &mut self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => {
                        if elems.contains(&elem) {
                            Some(Value::Int(0))
                        } else {
                            elems.push(elem);
                            Some(Value::Int(1))
                        }
                    }
                    _ => None,
                }
            }
            "addAll" => {
                let other = self.collection_elements(*args.get(1)?)?;
                match &mut self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => {
                        let mut changed = false;
                        for e in other {
                            if !elems.contains(&e) {
                                elems.push(e);
                                changed = true;
                            }
                        }
                        Some(Value::Int(changed as i32))
                    }
                    _ => None,
                }
            }
            "contains" => {
                let elem = *args.get(1)?;
                match &self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => {
                        Some(Value::Int(elems.contains(&elem) as i32))
                    }
                    _ => None,
                }
            }
            "containsAll" => {
                let other = self.collection_elements(*args.get(1)?)?;
                match &self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => Some(Value::Int(
                        other.iter().all(|e| elems.contains(e)) as i32,
                    )),
                    _ => None,
                }
            }
            "remove" => {
                let elem = *args.get(1)?;
                match &mut self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => {
                        let before = elems.len();
                        elems.retain(|e| *e != elem);
                        Some(Value::Int((elems.len() != before) as i32))
                    }
                    _ => None,
                }
            }
            "removeAll" | "retainAll" => {
                let other = self.collection_elements(*args.get(1)?)?;
                match &mut self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => {
                        let before = elems.len();
                        if name == "removeAll" {
                            elems.retain(|e| !other.contains(e));
                        } else {
                            elems.retain(|e| other.contains(e));
                        }
                        Some(Value::Int((elems.len() != before) as i32))
                    }
                    _ => None,
                }
            }
            "clear" => {
                if let HleObject::EnumSet { elems, .. } = &mut self.objects[slot] {
                    elems.clear();
                }
                Some(Value::Int(0))
            }
            "size" => match &self.objects[slot] {
                HleObject::EnumSet { elems, .. } => {
                    Some(Value::Int(elems.len() as i32))
                }
                _ => None,
            },
            "isEmpty" => match &self.objects[slot] {
                HleObject::EnumSet { elems, .. } => {
                    Some(Value::Int(elems.is_empty() as i32))
                }
                _ => None,
            },
            "iterator" => {
                // A snapshot list backs the iterator (its
                // `remove()` does not write back — documented).
                let elems = match &self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => elems.clone(),
                    _ => return None,
                };
                self.objects.push(HleObject::ArrayList(elems));
                let list = Value::Obj(self.objects.len() as u32);
                Some(self.alloc_iterator(IterSource::ListOf(list)))
            }
            "toArray" => {
                let elems = match &self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => elems.clone(),
                    _ => return None,
                };
                let class = match &self.objects[slot] {
                    HleObject::EnumSet { enum_class, .. } => {
                        Some(enum_class.clone())
                    }
                    _ => None,
                };
                Some(self.alloc_array_elems_typed(elems, class))
            }
            "equals" => {
                let other = *args.get(1)?;
                let mine = match &self.objects[slot] {
                    HleObject::EnumSet {
                        enum_class, elems, ..
                    } => (enum_class.clone(), elems.clone()),
                    _ => return None,
                };
                let theirs = self.obj_slot(other).and_then(|s| match &self.objects[s] {
                    HleObject::EnumSet {
                        enum_class, elems, ..
                    } => Some((enum_class.clone(), elems.clone())),
                    _ => None,
                });
                Some(Value::Int(match theirs {
                    Some((c, e)) => {
                        (c == mine.0
                            && e.len() == mine.1.len()
                            && e.iter().all(|v| mine.1.contains(v)))
                            as i32
                    }
                    None => 0,
                }))
            }
            "hashCode" => {
                // AbstractSet's contract: the sum of element
                // hash codes (identity hashes here).
                match &self.objects[slot] {
                    HleObject::EnumSet { elems, .. } => Some(Value::Int(
                        elems
                            .iter()
                            .map(|v| match v {
                                Value::Obj(i) => *i as i32,
                                _ => 0,
                            })
                            .sum(),
                    )),
                    _ => None,
                }
            }
            "clone" => {
                let copy = match &self.objects[slot] {
                    HleObject::EnumSet {
                        enum_class,
                        elems,
                        universe_pending,
                    } => HleObject::EnumSet {
                        enum_class: enum_class.clone(),
                        elems: elems.clone(),
                        universe_pending: *universe_pending,
                    },
                    _ => return None,
                };
                self.objects.push(copy);
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        }
    }

    /// The shared `AssetManager` object (fork milestone 17).
    pub fn asset_manager(&mut self) -> Value {
        if let Some(v) = self.asset_manager {
            return v;
        }
        self.objects.push(HleObject::AssetManager);
        let v = Value::Obj(self.objects.len() as u32);
        self.asset_manager = Some(v);
        v
    }

    /// Write `bytes` into the output stream `target` (fork
    /// milestone 17): the bytes land in the stream's own buffer
    /// only — a buffered stream forwards them to its wrapped
    /// stream at `flush`/`close` time (see `output_flush`), as
    /// on a real device. A leaf file stream also persists its
    /// buffer (the file's full content by construction) to the
    /// file store on every write, so a reader opening the file
    /// while the writer is still open sees the content.
    fn stream_write(&mut self, target: Value, bytes: &[u8]) {
        let Some(slot) = self.obj_slot(target) else {
            return;
        };
        let path = match &mut self.objects[slot] {
            HleObject::OutputStream {
                buf,
                wrapped: None,
                path,
                ..
            } => {
                buf.extend_from_slice(bytes);
                path.clone()
            }
            HleObject::OutputStream { buf, .. } => {
                buf.extend_from_slice(bytes);
                None
            }
            _ => return,
        };
        if let Some(p) = path {
            if let HleObject::OutputStream { buf, .. } = &self.objects[slot] {
                let content = buf.clone();
                self.file_store.insert(p.clone(), content);
                self.file_files.insert(p);
            }
        }
    }

    /// Flush a `Writer` (fork milestone 17): its buffered text
    /// goes to the wrapped stream/writer, or — for a file
    /// writer — is written to the file store as UTF-8. A file
    /// writer's buffer is the file's whole text (seeded at open
    /// when appending), so persisting replaces the entry.
    fn writer_flush(&mut self, target: Value) {
        let Some(slot) = self.obj_slot(target) else {
            return;
        };
        let (text, wrapped, path) = match &self.objects[slot] {
            HleObject::Writer {
                buf,
                wrapped,
                path,
                ..
            } => (buf.clone(), *wrapped, path.clone()),
            _ => return,
        };
        match wrapped {
            Some(w) => {
                let w_is_writer = self
                    .obj_slot(w)
                    .is_some_and(|s| matches!(self.objects[s], HleObject::Writer { .. }));
                if w_is_writer {
                    if let Some(ws) = self.obj_slot(w) {
                        if let HleObject::Writer { buf, .. } = &mut self.objects[ws] {
                            buf.push_str(&text);
                        }
                    }
                    self.writer_flush(w);
                } else {
                    self.stream_write(w, text.as_bytes());
                    self.output_flush(w);
                }
                // The text now lives downstream; clear our copy.
                if let HleObject::Writer { buf, .. } = &mut self.objects[slot] {
                    buf.clear();
                }
            }
            None => {
                if let Some(p) = path {
                    self.file_store.insert(p, text.into_bytes());
                }
            }
        }
    }

    /// Flush an `OutputStream` (fork milestone 17): a buffered
    /// stream pushes its buffer into its wrapped stream (which
    /// persists if it is a file leaf); a leaf file stream
    /// persists its buffer (the file's whole content) to the
    /// store.
    fn output_flush(&mut self, target: Value) {
        let Some(slot) = self.obj_slot(target) else {
            return;
        };
        let (buf, wrapped, path) = match &self.objects[slot] {
            HleObject::OutputStream {
                buf,
                wrapped,
                path,
                ..
            } => (buf.clone(), *wrapped, path.clone()),
            _ => return,
        };
        match wrapped {
            Some(w) => {
                self.stream_write(w, &buf);
                self.output_flush(w);
                if let HleObject::OutputStream { buf: b2, .. } =
                    &mut self.objects[slot]
                {
                    b2.clear();
                }
            }
            None => {
                if let Some(p) = path {
                    self.file_store.insert(p.clone(), buf);
                    self.file_files.insert(p);
                }
            }
        }
    }

    /// `java.io` streams/readers/writers + `AssetManager` (fork
    /// milestone 17): an honest in-memory byte layer. File
    /// contents live in the host's `file_store` (seeded empty;
    /// files appear when the app writes them, and `File` queries
    /// consult it), asset contents come from the APK's `assets/`
    /// tree. Stream constructors snapshot or adopt their source
    /// as documented per class; charsets are always UTF-8 (the
    /// charset every stream here speaks). This is the layer
    /// Diary's asset reading (`getAssets().open(...)` →
    /// `InputStreamReader` → `BufferedReader.readLine`) runs on.
    fn try_invoke_io(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let class = method.class.as_str();

        // ---- AssetManager ----
        if class == "Landroid/content/res/AssetManager;" {
            let recv = *args.first()?;
            if !matches!(
                self.objects[self.obj_slot(recv)?],
                HleObject::AssetManager
            ) {
                return None;
            }
            return match name {
                "open" => {
                    let asset = self.string_content(*args.get(1)?)?;
                    match self.assets.get(&asset).cloned() {
                        Some(data) => {
                            self.objects.push(HleObject::InputStream {
                                class: "Landroid/content/res/AssetManager$AssetInputStream;"
                                    .to_string(),
                                data,
                                pos: 0,
                                mark: None,
                            });
                            Some(Value::Obj(self.objects.len() as u32))
                        }
                        None => {
                            self.raise_exception(
                                "Ljava/io/FileNotFoundException;",
                                asset,
                            );
                            Some(Value::Obj(0))
                        }
                    }
                }
                "list" => {
                    let dir = self.string_content(*args.get(1)?)?;
                    let prefix = if dir.is_empty() {
                        String::new()
                    } else {
                        format!("{dir}/")
                    };
                    let mut names: Vec<String> = Vec::new();
                    for key in self.assets.keys() {
                        if let Some(rest) = key.strip_prefix(&prefix) {
                            let head = rest.split('/').next().unwrap_or(rest);
                            if !head.is_empty() && !names.iter().any(|n| n == head) {
                                names.push(head.to_string());
                            }
                        }
                    }
                    names.sort();
                    let elems: Vec<Value> = names
                        .into_iter()
                        .map(|n| self.alloc_string(n))
                        .collect();
                    Some(self.alloc_array_elems_typed(
                        elems,
                        Some("Ljava/lang/String;".to_string()),
                    ))
                }
                _ => None,
            };
        }

        // ---- constructors ----
        if name == "<init>" {
            let recv = *args.first()?;
            let params = &method.proto.parameters;
            let p0 = params.first().map(|s| s.as_str());
            let converted: Option<HleObject> = match class {
                "Ljava/io/FileInputStream;" => {
                    let path = match p0 {
                        Some("Ljava/io/File;") => {
                            self.file_path(*args.get(1)?)?
                        }
                        Some("Ljava/lang/String;") => {
                            self.string_content(*args.get(1)?)?
                        }
                        _ => return None,
                    };
                    match self.file_store.get(&path).cloned() {
                        Some(data) => Some(HleObject::InputStream {
                            class: class.to_string(),
                            data,
                            pos: 0,
                            mark: None,
                        }),
                        None => {
                            self.raise_exception(
                                "Ljava/io/FileNotFoundException;",
                                path,
                            );
                            return Some(Value::Int(0));
                        }
                    }
                }
                "Ljava/io/ByteArrayInputStream;" => {
                    let arr = *args.get(1)?;
                    let len = self.array_len(arr)?;
                    let mut data = Vec::with_capacity(len as usize);
                    for i in 0..len {
                        data.push(self.array_get(arr, i)?.as_int() as u8);
                    }
                    Some(HleObject::InputStream {
                        class: class.to_string(),
                        data,
                        pos: 0,
                        mark: None,
                    })
                }
                "Ljava/io/BufferedInputStream;" => {
                    // Snapshot the wrapped stream's remaining
                    // bytes (documented: later direct reads of
                    // the wrapped stream do not interleave).
                    let src = *args.get(1)?;
                    match &self.objects[self.obj_slot(src)?] {
                        HleObject::InputStream { data, pos, .. } => {
                            Some(HleObject::InputStream {
                                class: class.to_string(),
                                data: data.clone(),
                                pos: *pos,
                                mark: None,
                            })
                        }
                        _ => return None,
                    }
                }
                "Ljava/io/InputStreamReader;" => {
                    let src = *args.get(1)?;
                    match &self.objects[self.obj_slot(src)?] {
                        HleObject::InputStream { data, pos, .. } => {
                            let text = String::from_utf8_lossy(&data[*pos..])
                                .encode_utf16()
                                .collect();
                            Some(HleObject::Reader {
                                class: class.to_string(),
                                text,
                                pos: 0,
                            })
                        }
                        _ => return None,
                    }
                }
                "Ljava/io/BufferedReader;" => {
                    let src = *args.get(1)?;
                    match &self.objects[self.obj_slot(src)?] {
                        HleObject::Reader { text, pos, .. } => {
                            Some(HleObject::Reader {
                                class: class.to_string(),
                                text: text.clone(),
                                pos: *pos,
                            })
                        }
                        _ => return None,
                    }
                }
                "Ljava/io/StringReader;" => {
                    let s = self.string_content(*args.get(1)?)?;
                    Some(HleObject::Reader {
                        class: class.to_string(),
                        text: s.encode_utf16().collect(),
                        pos: 0,
                    })
                }
                "Ljava/io/FileReader;" => {
                    let path = match p0 {
                        Some("Ljava/io/File;") => {
                            self.file_path(*args.get(1)?)?
                        }
                        Some("Ljava/lang/String;") => {
                            self.string_content(*args.get(1)?)?
                        }
                        _ => return None,
                    };
                    match self.file_store.get(&path).cloned() {
                        Some(data) => Some(HleObject::Reader {
                            class: class.to_string(),
                            text: String::from_utf8_lossy(&data)
                                .encode_utf16()
                                .collect(),
                            pos: 0,
                        }),
                        None => {
                            self.raise_exception(
                                "Ljava/io/FileNotFoundException;",
                                path,
                            );
                            return Some(Value::Int(0));
                        }
                    }
                }
                "Ljava/io/FileOutputStream;" => {
                    let path = match p0 {
                        Some("Ljava/io/File;") => {
                            self.file_path(*args.get(1)?)?
                        }
                        Some("Ljava/lang/String;") => {
                            self.string_content(*args.get(1)?)?
                        }
                        _ => return None,
                    };
                    let append = params
                        .get(1)
                        .is_some_and(|p| p == "Z")
                        && args.get(2).is_some_and(|v| v.as_int() != 0);
                    // Opening truncates (or seeds, when appending)
                    // — the buffer is the file's content from
                    // here on.
                    let buf = if append {
                        self.file_store.get(&path).cloned().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    self.file_store.insert(path.clone(), buf.clone());
                    self.file_files.insert(path.clone());
                    Some(HleObject::OutputStream {
                        class: class.to_string(),
                        path: Some(path),
                        buf,
                        closed: false,
                        wrapped: None,
                    })
                }
                "Ljava/io/ByteArrayOutputStream;" => Some(HleObject::OutputStream {
                    class: class.to_string(),
                    path: None,
                    buf: Vec::new(),
                    closed: false,
                    wrapped: None,
                }),
                "Ljava/io/BufferedOutputStream;" => {
                    let src = *args.get(1)?;
                    match &self.objects[self.obj_slot(src)?] {
                        HleObject::OutputStream { .. } => {
                            Some(HleObject::OutputStream {
                                class: class.to_string(),
                                path: None,
                                buf: Vec::new(),
                                closed: false,
                                wrapped: Some(src),
                            })
                        }
                        _ => return None,
                    }
                }
                "Ljava/io/OutputStreamWriter;" => {
                    let src = *args.get(1)?;
                    if !matches!(
                        self.objects[self.obj_slot(src)?],
                        HleObject::OutputStream { .. }
                    ) {
                        return None;
                    }
                    Some(HleObject::Writer {
                        class: class.to_string(),
                        path: None,
                        buf: String::new(),
                        closed: false,
                        wrapped: Some(src),
                    })
                }
                "Ljava/io/FileWriter;" => {
                    let path = match p0 {
                        Some("Ljava/io/File;") => {
                            self.file_path(*args.get(1)?)?
                        }
                        Some("Ljava/lang/String;") => {
                            self.string_content(*args.get(1)?)?
                        }
                        _ => return None,
                    };
                    let append = params
                        .get(1)
                        .is_some_and(|p| p == "Z")
                        && args.get(2).is_some_and(|v| v.as_int() != 0);
                    let buf = if append {
                        self.file_store
                            .get(&path)
                            .map(|d| String::from_utf8_lossy(d).into_owned())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    self.file_files.insert(path.clone());
                    Some(HleObject::Writer {
                        class: class.to_string(),
                        path: Some(path),
                        buf,
                        closed: false,
                        wrapped: None,
                    })
                }
                "Ljava/io/StringWriter;" => Some(HleObject::Writer {
                    class: class.to_string(),
                    path: None,
                    buf: String::new(),
                    closed: false,
                    wrapped: None,
                }),
                "Ljava/io/BufferedWriter;" => {
                    let src = *args.get(1)?;
                    if !matches!(
                        self.objects[self.obj_slot(src)?],
                        HleObject::Writer { .. }
                    ) {
                        return None;
                    }
                    Some(HleObject::Writer {
                        class: class.to_string(),
                        path: None,
                        buf: String::new(),
                        closed: false,
                        wrapped: Some(src),
                    })
                }
                _ => None,
            };
            if let Some(obj) = converted {
                if self.convert_fresh_instance(recv, obj) {
                    return Some(Value::Int(0));
                }
            }
            return None;
        }

        // ---- instance methods ----
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        match &self.objects[slot] {
            HleObject::InputStream { .. } => self.invoke_input_stream(recv, method, args),
            HleObject::OutputStream { .. } => {
                self.invoke_output_stream(recv, method, args)
            }
            HleObject::Reader { .. } => self.invoke_reader(recv, method, args),
            HleObject::Writer { .. } => self.invoke_writer(recv, method, args),
            _ => None,
        }
    }

    /// `InputStream` instance methods over the in-memory bytes.
    fn invoke_input_stream(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        match name {
            "read" => {
                let params = &method.proto.parameters;
                if params.is_empty() {
                    match &mut self.objects[slot] {
                        HleObject::InputStream { data, pos, .. } => {
                            if *pos >= data.len() {
                                Some(Value::Int(-1))
                            } else {
                                let b = data[*pos] as i32;
                                *pos += 1;
                                Some(Value::Int(b))
                            }
                        }
                        _ => None,
                    }
                } else {
                    // read(byte[]) / read(byte[], off, len)
                    let arr = *args.get(1)?;
                    let (off, len) = if params.len() >= 3 {
                        (args.get(2)?.as_int(), args.get(3)?.as_int())
                    } else {
                        (0, self.array_len(arr)?)
                    };
                    let avail = match &self.objects[slot] {
                        HleObject::InputStream { data, pos, .. } => {
                            data.len().saturating_sub(*pos)
                        }
                        _ => return None,
                    };
                    if avail == 0 {
                        return Some(Value::Int(-1));
                    }
                    let n = (len.max(0) as usize).min(avail);
                    let start = match &self.objects[slot] {
                        HleObject::InputStream { pos, .. } => *pos,
                        _ => return None,
                    };
                    let bytes: Vec<i32> = match &self.objects[slot] {
                        HleObject::InputStream { data, .. } => data
                            [start..start + n]
                            .iter()
                            .map(|b| *b as i8 as i32)
                            .collect(),
                        _ => return None,
                    };
                    for (i, b) in bytes.iter().enumerate() {
                        self.array_set(arr, off + i as i32, Value::Int(*b));
                    }
                    if let HleObject::InputStream { pos, .. } =
                        &mut self.objects[slot]
                    {
                        *pos += n;
                    }
                    Some(Value::Int(n as i32))
                }
            }
            "available" => match &self.objects[slot] {
                HleObject::InputStream { data, pos, .. } => {
                    Some(Value::Int((data.len() - *pos) as i32))
                }
                _ => None,
            },
            "skip" => {
                let want = wide_pair(args, 1).max(0) as usize;
                match &mut self.objects[slot] {
                    HleObject::InputStream { data, pos, .. } => {
                        let n = want.min(data.len() - *pos);
                        *pos += n;
                        Some(Value::Wide(n as i64))
                    }
                    _ => None,
                }
            }
            "mark" => {
                if let HleObject::InputStream { pos, mark, .. } =
                    &mut self.objects[slot]
                {
                    *mark = Some(*pos);
                }
                Some(Value::Int(0))
            }
            "reset" => {
                match &mut self.objects[slot] {
                    HleObject::InputStream { pos, mark, .. } => {
                        match mark {
                            Some(m) => *pos = *m,
                            None => {
                                self.raise_exception(
                                    "Ljava/io/IOException;",
                                    "Resetting to invalid mark".to_string(),
                                );
                            }
                        }
                    }
                    _ => return None,
                }
                Some(Value::Int(0))
            }
            "markSupported" => Some(Value::Int(1)),
            "close" => Some(Value::Int(0)),
            "readAllBytes" => {
                let bytes: Vec<Value> = match &mut self.objects[slot] {
                    HleObject::InputStream { data, pos, .. } => {
                        let out = data[*pos..]
                            .iter()
                            .map(|b| Value::Int(*b as i8 as i32))
                            .collect();
                        *pos = data.len();
                        out
                    }
                    _ => return None,
                };
                Some(self.alloc_array_elems_typed(bytes, Some("B".to_string())))
            }
            _ => None,
        }
    }

    /// `OutputStream` instance methods (incl. the
    /// `ByteArrayOutputStream` read-backs).
    fn invoke_output_stream(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        match name {
            "write" => {
                let params = &method.proto.parameters;
                let bytes: Vec<u8> = if params.len() == 1 && params[0] == "I" {
                    vec![args.get(1)?.as_int() as u8]
                } else {
                    let arr = *args.get(1)?;
                    let (off, len) = if params.len() >= 3 {
                        (args.get(2)?.as_int(), args.get(3)?.as_int())
                    } else {
                        (0, self.array_len(arr)?)
                    };
                    let mut out = Vec::with_capacity(len.max(0) as usize);
                    for i in 0..len.max(0) {
                        out.push(self.array_get(arr, off + i)?.as_int() as u8);
                    }
                    out
                };
                self.stream_write(recv, &bytes);
                Some(Value::Int(0))
            }
            "flush" => {
                self.output_flush(recv);
                Some(Value::Int(0))
            }
            "close" => {
                self.output_flush(recv);
                if let HleObject::OutputStream { closed, .. } =
                    &mut self.objects[slot]
                {
                    *closed = true;
                }
                Some(Value::Int(0))
            }
            "toByteArray" => match &self.objects[slot] {
                HleObject::OutputStream { buf, .. } => {
                    let bytes: Vec<Value> = buf
                        .iter()
                        .map(|b| Value::Int(*b as i8 as i32))
                        .collect();
                    Some(self.alloc_array_elems_typed(bytes, Some("B".to_string())))
                }
                _ => None,
            },
            "toString" => match &self.objects[slot] {
                HleObject::OutputStream { buf, .. } => {
                    let s = String::from_utf8_lossy(buf).into_owned();
                    Some(self.alloc_string(s))
                }
                _ => None,
            },
            "size" => match &self.objects[slot] {
                HleObject::OutputStream { buf, .. } => {
                    Some(Value::Int(buf.len() as i32))
                }
                _ => None,
            },
            "reset" => {
                if let HleObject::OutputStream { buf, .. } =
                    &mut self.objects[slot]
                {
                    buf.clear();
                }
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// `Reader` instance methods (incl. `BufferedReader.readLine`).
    fn invoke_reader(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        match name {
            "read" => {
                let params = &method.proto.parameters;
                if params.is_empty() {
                    match &mut self.objects[slot] {
                        HleObject::Reader { text, pos, .. } => {
                            if *pos >= text.len() {
                                Some(Value::Int(-1))
                            } else {
                                let u = text[*pos] as i32;
                                *pos += 1;
                                Some(Value::Int(u))
                            }
                        }
                        _ => None,
                    }
                } else {
                    let arr = *args.get(1)?;
                    let (off, len) = if params.len() >= 3 {
                        (args.get(2)?.as_int(), args.get(3)?.as_int())
                    } else {
                        (0, self.array_len(arr)?)
                    };
                    let (units, new_pos) = match &self.objects[slot] {
                        HleObject::Reader { text, pos, .. } => {
                            let n = (len.max(0) as usize).min(text.len() - *pos);
                            (text[*pos..*pos + n].to_vec(), *pos + n)
                        }
                        _ => return None,
                    };
                    if units.is_empty() {
                        return Some(Value::Int(-1));
                    }
                    for (i, u) in units.iter().enumerate() {
                        self.array_set(arr, off + i as i32, Value::Int(*u as i32));
                    }
                    if let HleObject::Reader { pos, .. } = &mut self.objects[slot] {
                        *pos = new_pos;
                    }
                    Some(Value::Int(units.len() as i32))
                }
            }
            "readLine" => {
                // BufferedReader only — the class check keeps a
                // plain Reader from growing the method.
                let is_buffered = match &self.objects[slot] {
                    HleObject::Reader { class, .. } => {
                        class == "Ljava/io/BufferedReader;"
                    }
                    _ => false,
                };
                if !is_buffered {
                    return None;
                }
                match &mut self.objects[slot] {
                    HleObject::Reader { text, pos, .. } => {
                        if *pos >= text.len() {
                            return Some(Value::Obj(0));
                        }
                        let start = *pos;
                        let mut end = start;
                        while end < text.len()
                            && text[end] != b'\n' as u16
                            && text[end] != b'\r' as u16
                        {
                            end += 1;
                        }
                        let line: String =
                            char::decode_utf16(text[start..end].iter().copied())
                                .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                                .collect();
                        // Consume the terminator (\n, \r, \r\n).
                        let mut next = end;
                        if next < text.len() && text[next] == b'\r' as u16 {
                            next += 1;
                            if next < text.len() && text[next] == b'\n' as u16 {
                                next += 1;
                            }
                        } else if next < text.len() {
                            next += 1;
                        }
                        *pos = next;
                        Some(self.alloc_string(line))
                    }
                    _ => None,
                }
            }
            "ready" => match &self.objects[slot] {
                HleObject::Reader { text, pos, .. } => {
                    Some(Value::Int((*pos < text.len()) as i32))
                }
                _ => None,
            },
            "skip" => {
                let want = wide_pair(args, 1).max(0) as usize;
                match &mut self.objects[slot] {
                    HleObject::Reader { text, pos, .. } => {
                        let n = want.min(text.len() - *pos);
                        *pos += n;
                        Some(Value::Wide(n as i64))
                    }
                    _ => None,
                }
            }
            "mark" | "reset" => Some(Value::Int(0)),
            "markSupported" => Some(Value::Int(1)),
            "close" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `Writer` instance methods (incl. `StringWriter.toString`).
    fn invoke_writer(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        match name {
            "write" => {
                let params = &method.proto.parameters;
                let text: String = match params.first().map(|s| s.as_str()) {
                    Some("I") => {
                        let u = args.get(1)?.as_int() as u16;
                        char::decode_utf16([u])
                            .next()
                            .and_then(|r| r.ok())
                            .map(|c| c.to_string())
                            .unwrap_or_default()
                    }
                    Some("Ljava/lang/String;") => {
                        let s = self.string_content(*args.get(1)?)?;
                        if params.len() >= 3 {
                            let off = args.get(2)?.as_int().max(0) as usize;
                            let len = args.get(3)?.as_int().max(0) as usize;
                            utf16_substring(&s, off as i32, (off + len) as i32)
                        } else {
                            s
                        }
                    }
                    Some("[C") => {
                        let arr = *args.get(1)?;
                        let (off, len) = if params.len() >= 3 {
                            (args.get(2)?.as_int(), args.get(3)?.as_int())
                        } else {
                            (0, self.array_len(arr)?)
                        };
                        let mut units = Vec::with_capacity(len.max(0) as usize);
                        for i in 0..len.max(0) {
                            units.push(self.array_get(arr, off + i)?.as_int() as u16);
                        }
                        char::decode_utf16(units)
                            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                            .collect()
                    }
                    _ => return None,
                };
                if let HleObject::Writer { buf, .. } = &mut self.objects[slot] {
                    buf.push_str(&text);
                }
                Some(Value::Int(0))
            }
            "append" => {
                let text = args
                    .get(1)
                    .and_then(|v| self.string_content(*v))
                    .unwrap_or_default();
                if let HleObject::Writer { buf, .. } = &mut self.objects[slot] {
                    buf.push_str(&text);
                }
                Some(recv)
            }
            "flush" => {
                self.writer_flush(recv);
                Some(Value::Int(0))
            }
            "close" => {
                self.writer_flush(recv);
                if let HleObject::Writer { closed, .. } = &mut self.objects[slot] {
                    *closed = true;
                }
                Some(Value::Int(0))
            }
            "toString" => match &self.objects[slot] {
                HleObject::Writer { buf, .. } => {
                    let s = buf.clone();
                    Some(self.alloc_string(s))
                }
                _ => None,
            },
            "getBuffer" => match &self.objects[slot] {
                HleObject::Writer { buf, .. } => {
                    let s = buf.clone();
                    // StringBuffer is modelled by the builder
                    // variant; allocate one holding the text.
                    self.objects.push(HleObject::StringBuilder(s));
                    Some(Value::Obj(self.objects.len() as u32))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `android.text.Layout` (fork milestone 17): line geometry
    /// over the snapshot's hard lines. See the `TextLayout`
    /// variant for the model (no soft wrapping; 20px lines).
    fn try_invoke_text_layout(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        const LINE_HEIGHT: i32 = 20;
        const ASCENT: i32 = 16;
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let text = match &self.objects[slot] {
            HleObject::TextLayout { text } => text.clone(),
            _ => return None,
        };
        // Line start offsets (UTF-16 units, Java's indexing).
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut starts: Vec<usize> = vec![0];
        for (i, u) in units.iter().enumerate() {
            if *u == b'\n' as u16 && i + 1 < units.len() {
                starts.push(i + 1);
            }
        }
        let line_count = starts.len() as i32;
        let line_of = |offset: i32| -> i32 {
            let o = offset.max(0) as usize;
            let mut line = 0;
            for (i, s) in starts.iter().enumerate() {
                if *s <= o {
                    line = i;
                } else {
                    break;
                }
            }
            line as i32
        };
        let line_start = |line: i32| -> i32 {
            starts
                .get(line.max(0) as usize)
                .copied()
                .unwrap_or(units.len()) as i32
        };
        match method.name.as_str() {
            "getText" => Some(self.alloc_string(text)),
            "getLineCount" => Some(Value::Int(line_count)),
            "getLineForOffset" => Some(Value::Int(line_of(args.get(1)?.as_int()))),
            "getLineStart" => Some(Value::Int(line_start(args.get(1)?.as_int()))),
            "getLineEnd" => {
                let line = args.get(1)?.as_int();
                Some(Value::Int(if line + 1 < line_count {
                    line_start(line + 1)
                } else {
                    units.len() as i32
                }))
            }
            "getLineTop" => {
                Some(Value::Int(args.get(1)?.as_int().max(0) * LINE_HEIGHT))
            }
            "getLineBottom" => Some(Value::Int(
                (args.get(1)?.as_int().max(0) + 1) * LINE_HEIGHT,
            )),
            "getLineBaseline" => Some(Value::Int(
                args.get(1)?.as_int().max(0) * LINE_HEIGHT + ASCENT,
            )),
            "getLineAscent" => Some(Value::Int(-ASCENT)),
            "getLineDescent" => Some(Value::Int(LINE_HEIGHT - ASCENT)),
            "getLineWidth" | "getLineMax" => Some(Value::Int(0)),
            "getHeight" => Some(Value::Int(line_count * LINE_HEIGHT)),
            "getWidth" => Some(Value::Int(0)),
            "getParagraphDirection" => Some(Value::Int(1)),
            "getLineDirections" => Some(Value::Obj(0)),
            "getEllipsisCount" | "getEllipsisStart" => Some(Value::Int(0)),
            "isRtlCharAt" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `java.util.ServiceLoader` (fork milestone 17): discovery
    /// from the APK's `META-INF/services/<interface>` entries,
    /// which the loader extracts into `service_providers` (see
    /// `LoadedApk`). `load(Class)` / `load(Class, ClassLoader)` /
    /// `loadInstalled(Class)` return a loader over the named
    /// service's provider classes; iteration instantiates each
    /// provider through its no-arg constructor (queued in
    /// `pending_sync_inits` for the interpreter to run before
    /// the caller continues — see `IterSource::ServiceProvidersOf`).
    /// A service with no entries yields an empty loader, as on a
    /// device whose classpath lacks providers.
    fn try_invoke_service_loader(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.class != "Ljava/util/ServiceLoader;" {
            // Instance calls arrive with the loader as receiver
            // whatever the static type; statics need the class.
            if !matches!(method.name.as_str(), "iterator" | "reload") {
                return None;
            }
        }
        match method.name.as_str() {
            "load" | "loadInstalled" => {
                let desc = self.class_descriptor(*args.first()?)?;
                let binary = desc
                    .strip_prefix('L')
                    .and_then(|s| s.strip_suffix(';'))
                    .unwrap_or(&desc)
                    .replace('/', ".");
                let providers = self
                    .service_providers
                    .get(&binary)
                    .map(|names| {
                        names
                            .iter()
                            .map(|n| format!("L{};", n.replace('.', "/")))
                            .collect()
                    })
                    .unwrap_or_default();
                self.objects.push(HleObject::ServiceLoader {
                    service: binary,
                    providers,
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "iterator" => {
                let recv = *args.first()?;
                if !matches!(
                    self.objects[self.obj_slot(recv)?],
                    HleObject::ServiceLoader { .. }
                ) {
                    return None;
                }
                Some(self.alloc_iterator(IterSource::ServiceProvidersOf(recv)))
            }
            "reload" => {
                let recv = *args.first()?;
                if !matches!(
                    self.objects[self.obj_slot(recv)?],
                    HleObject::ServiceLoader { .. }
                ) {
                    return None;
                }
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// `android.os.Looper` / `java.lang.Thread` statics and the
    /// Looper's thread accessor (fork milestone 16). Everything
    /// runs on the host's single thread, so `myLooper()` is the
    /// main looper and `currentThread()` is the main thread —
    /// which makes AndroidX's `isMainThread()` checks come out
    /// true, as they are for code running in `onCreate`.
    fn try_invoke_looper(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();
        match (class, name) {
            ("Landroid/os/Looper;", "getMainLooper")
            | ("Landroid/os/Looper;", "myLooper") => Some(self.main_looper()),
            ("Landroid/os/Looper;", "getThread") => Some(self.main_thread()),
            ("Landroid/os/Looper;", "prepare")
            | ("Landroid/os/Looper;", "prepareMainLooper")
            | ("Landroid/os/Looper;", "loop")
            | ("Landroid/os/Looper;", "quit")
            | ("Landroid/os/Looper;", "quitSafely") => Some(Value::Int(0)),
            ("Landroid/os/Looper;", "isCurrentThread") => Some(Value::Int(1)),
            ("Ljava/lang/Thread;", "currentThread") => Some(self.main_thread()),
            ("Ljava/lang/Thread;", "getName") => {
                let recv = *args.first()?;
                match &self.objects[self.obj_slot(recv)?] {
                    HleObject::Thread(n) => {
                        let n = n.clone();
                        Some(self.alloc_string(n))
                    }
                    _ => None,
                }
            }
            ("Ljava/lang/Thread;", "getId") => Some(Value::Wide(1)),
            ("Ljava/lang/Thread;", "isAlive") => Some(Value::Int(1)),
            _ => None,
        }
    }

    /// `java.util.Random` / `ThreadLocalRandom` (fork milestone
    /// 16): a real SplitMix64 generator behind the `Random`
    /// surface. `ThreadLocalRandom.current()` returns a singleton
    /// (Kotlin's platform random unwraps it during
    /// `ActivityResultRegistry` key generation in ComponentActivity
    /// construction, so a stubbed null there is fatal).
    /// `Random`'s constructor converts the fresh instance;
    /// `nextInt(bound)` validates the bound like the JDK.
    fn try_invoke_random(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();
        if class == "Ljava/util/concurrent/ThreadLocalRandom;" && name == "current" {
            if let Some(v) = self.thread_local_random {
                return Some(v);
            }
            self.objects.push(HleObject::Random {
                state: 0x2545F4914F6CDD1D,
                thread_local: true,
            });
            let v = Value::Obj(self.objects.len() as u32);
            self.thread_local_random = Some(v);
            return Some(v);
        }
        if name == "<init>"
            && (class == "Ljava/util/Random;"
                || class == "Ljava/util/concurrent/ThreadLocalRandom;")
        {
            let recv = *args.first()?;
            let seed = match args.get(1) {
                Some(s) => (s.as_wide() as u64) ^ 0x9E3779B97F4A7C15,
                None => 0x2545F4914F6CDD1D,
            };
            if self.convert_fresh_instance(
                recv,
                HleObject::Random {
                    state: seed,
                    thread_local: class == "Ljava/util/concurrent/ThreadLocalRandom;",
                },
            ) {
                return Some(Value::Int(0));
            }
            return None;
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::Random { .. }) {
            return None;
        }
        // SplitMix64 step.
        fn next64(host: &mut HleHost, slot: usize) -> u64 {
            if let HleObject::Random { state, .. } = &mut host.objects[slot] {
                *state = state.wrapping_add(0x9E3779B97F4A7C15);
                let mut z = *state;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
                z ^ (z >> 31)
            } else {
                0
            }
        }
        match name {
            "nextInt" => {
                if method.proto.parameters.is_empty() {
                    Some(Value::Int(next64(self, slot) as u32 as i32))
                } else {
                    let bound = args.get(1)?.as_int();
                    if bound <= 0 {
                        self.raise_exception(
                            "Ljava/lang/IllegalArgumentException;",
                            "bound must be positive".to_string(),
                        );
                        return Some(Value::Int(0));
                    }
                    // JDK's power-of-two / rejection algorithm,
                    // simplified to a modulo — the distribution
                    // skew is irrelevant to every caller here.
                    let r = (next64(self, slot) >> 33) as u32;
                    Some(Value::Int((r % bound as u32) as i32))
                }
            }
            "nextLong" => Some(Value::Wide(next64(self, slot) as i64)),
            "nextDouble" => {
                let r = (next64(self, slot) >> 11) as f64 / (1u64 << 53) as f64;
                Some(Value::Wide(r.to_bits() as i64))
            }
            "nextFloat" => {
                let r = ((next64(self, slot) >> 40) as f32) / (1u64 << 24) as f32;
                Some(Value::Int(r.to_bits() as i32))
            }
            "nextBoolean" => Some(Value::Int((next64(self, slot) >> 63) as i32)),
            "nextBytes" => {
                let arr = *args.get(1)?;
                let len = self.array_len(arr).unwrap_or(0).max(0) as usize;
                let mut bytes = Vec::with_capacity(len);
                for _ in 0..len {
                    bytes.push(Value::Int((next64(self, slot) & 0xff) as i32));
                }
                if let Some(slot2) = self.obj_slot(arr) {
                    if let HleObject::Array { elems, .. } = &mut self.objects[slot2] {
                        *elems = bytes;
                    }
                }
                Some(Value::Int(0))
            }
            "setSeed" => {
                let seed = args.get(1)?.as_wide() as u64;
                if let HleObject::Random { state, .. } = &mut self.objects[slot] {
                    *state = seed ^ 0x9E3779B97F4A7C15;
                }
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// The default `Locale` (`en_US`), allocated on first
    /// request (fork milestone 16).
    pub fn default_locale(&mut self) -> Value {
        if let Some(v) = self.default_locale {
            return v;
        }
        self.objects.push(HleObject::Locale {
            language: "en".to_string(),
            country: "US".to_string(),
            variant: String::new(),
        });
        let v = Value::Obj(self.objects.len() as u32);
        self.default_locale = Some(v);
        v
    }

    /// Allocate a `Locale` object from parts.
    fn alloc_locale(&mut self, language: &str, country: &str, variant: &str) -> Value {
        self.objects.push(HleObject::Locale {
            language: language.to_string(),
            country: country.to_string(),
            variant: variant.to_string(),
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// `java.util.Locale` + `android.os.LocaleList` +
    /// `Configuration.getLocales` (fork milestone 16). AppCompat's
    /// configuration path reads the config's locale and converts
    /// it with `toLanguageTag()` unconditionally — a null locale
    /// was fatal there.
    fn try_invoke_locale(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        let name = method.name.as_str();
        if class == "Ljava/util/Locale;" {
            match name {
                "getDefault" => return Some(self.default_locale()),
                "forLanguageTag" => {
                    let tag = self.string_content(*args.first()?)?;
                    let mut parts = tag.split(['-', '_']);
                    let language = parts.next().unwrap_or("").to_lowercase();
                    let country = parts.next().unwrap_or("").to_uppercase();
                    let variant = parts.next().unwrap_or("").to_string();
                    return Some(self.alloc_locale(&language, &country, &variant));
                }
                "getAvailableLocales" => {
                    let loc = self.default_locale();
                    return Some(self.alloc_array_elems_typed(
                        vec![loc],
                        Some("Ljava/util/Locale;".to_string()),
                    ));
                }
                "<init>" => {
                    let recv = *args.first()?;
                    let language = args
                        .get(1)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default()
                        .to_lowercase();
                    let country = args
                        .get(2)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default()
                        .to_uppercase();
                    let variant = args
                        .get(3)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    if self.convert_fresh_instance(
                        recv,
                        HleObject::Locale {
                            language,
                            country,
                            variant,
                        },
                    ) {
                        return Some(Value::Int(0));
                    }
                    return None;
                }
                _ => {}
            }
            let recv = *args.first()?;
            let slot = self.obj_slot(recv)?;
            let (language, country, variant) = match &self.objects[slot] {
                HleObject::Locale {
                    language,
                    country,
                    variant,
                } => (language.clone(), country.clone(), variant.clone()),
                _ => return None,
            };
            return match name {
                "toLanguageTag" => {
                    let mut tag = language.clone();
                    if !country.is_empty() {
                        tag.push('-');
                        tag.push_str(&country);
                    }
                    if !variant.is_empty() {
                        tag.push('-');
                        tag.push_str(&variant);
                    }
                    Some(self.alloc_string(tag))
                }
                "getLanguage" => Some(self.alloc_string(language)),
                "getCountry" => Some(self.alloc_string(country)),
                "getVariant" => Some(self.alloc_string(variant)),
                "toString" | "getDisplayName" | "getDisplayLanguage"
                | "getDisplayCountry" => {
                    let mut s = language.clone();
                    if !country.is_empty() {
                        s.push('_');
                        s.push_str(&country);
                    }
                    if !variant.is_empty() {
                        s.push('_');
                        s.push_str(&variant);
                    }
                    Some(self.alloc_string(s))
                }
                "equals" => {
                    let other = *args.get(1)?;
                    let eq = match self.obj_slot(other)
                        .and_then(|s| self.objects.get(s))
                    {
                        Some(HleObject::Locale {
                            language: l2,
                            country: c2,
                            variant: v2,
                        }) => *l2 == language && *c2 == country && *v2 == variant,
                        _ => false,
                    };
                    Some(Value::Int(eq as i32))
                }
                "hashCode" => {
                    let h = language
                        .bytes()
                        .fold(country.bytes().fold(0i32, |a, b| {
                            a.wrapping_mul(31).wrapping_add(b as i32)
                        }), |a, b| a.wrapping_mul(31).wrapping_add(b as i32));
                    Some(Value::Int(h))
                }
                "clone" => Some(recv),
                _ => None,
            };
        }
        if class == "Landroid/os/LocaleList;" {
            let recv = *args.first()?;
            let slot = self.obj_slot(recv)?;
            if !matches!(self.objects[slot], HleObject::LocaleList(_)) {
                return None;
            }
            return match name {
                "get" => {
                    let idx = args.get(1)?.as_int();
                    match &self.objects[slot] {
                        HleObject::LocaleList(list) => list
                            .get(idx as usize)
                            .copied()
                            .or(Some(Value::Obj(0))),
                        _ => None,
                    }
                }
                "size" => match &self.objects[slot] {
                    HleObject::LocaleList(list) => {
                        Some(Value::Int(list.len() as i32))
                    }
                    _ => None,
                },
                "isEmpty" => match &self.objects[slot] {
                    HleObject::LocaleList(list) => {
                        Some(Value::Int(list.is_empty() as i32))
                    }
                    _ => None,
                },
                _ => None,
            };
        }
        if class == "Landroid/content/res/Configuration;" && name == "getLocales" {
            let loc = self.default_locale();
            self.objects.push(HleObject::LocaleList(vec![loc]));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        None
    }

    /// The `Window` belonging to `activity` (fork milestone 16),
    /// allocated on first request with the activity itself as
    /// the initial callback (PhoneWindow's arrangement).
    pub fn window_for_activity(&mut self, activity: Value) -> Option<Value> {
        let key = self.obj_key(activity)?;
        if let Some(w) = self.windows.get(&key) {
            return Some(*w);
        }
        self.objects.push(HleObject::Window {
            activity,
            callback: Some(activity),
            decor: None,
        });
        let w = Value::Obj(self.objects.len() as u32);
        self.windows.insert(key, w);
        Some(w)
    }

    /// `android.view.Window` + `TypedArray` (fork milestone 16),
    /// dispatched by receiver kind. The window surface is the
    /// callback hand-off AppCompat performs in `attachToWindow`,
    /// a decor root, and content installation through the same
    /// host path `Activity.setContentView` uses. The TypedArray
    /// surface answers every query with "no value" (see the
    /// variant's documentation).
    /// The window's decor view (fork milestone 17), materialised
    /// the way PhoneWindow's `installDecor` builds it: a root
    /// `FrameLayout` holding one content parent — a `FrameLayout`
    /// whose ID is `android.R.id.content` (0x01020002). AppCompat
    /// depends on that group existing before its own sub-decor is
    /// installed: `createSubDecor` finds it via
    /// `Window.findViewById`, moves its children into the
    /// AppCompat content frame, and retires its ID.
    fn window_decor(&mut self, slot: usize) -> Value {
        let existing = match &self.objects[slot] {
            HleObject::Window { decor, .. } => *decor,
            _ => None,
        };
        if let Some(d) = existing {
            return d;
        }
        let decor = self.alloc_view("Landroid/widget/FrameLayout;");
        let content = self.alloc_view("Landroid/widget/FrameLayout;");
        if let Some(cslot) = self.obj_slot(content) {
            if let HleObject::View { id, .. } = &mut self.objects[cslot] {
                *id = 0x0102_0002;
            }
        }
        self.window_content_parents
            .insert((slot + 1) as u32, content);
        if let Some(dslot) = self.obj_slot(decor) {
            if let HleObject::View { children, .. } = &mut self.objects[dslot] {
                *children = vec![content];
            }
        }
        if let HleObject::Window { decor: d, .. } = &mut self.objects[slot] {
            *d = Some(decor);
        }
        decor
    }

    fn try_invoke_window(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = method.name.as_str();
        match &self.objects[slot] {
            HleObject::Window { .. } => {}
            HleObject::TypedArray { values } => {
                // Real resolved values since milestone 17 (see the
                // variant): each getter interprets the slot's
                // TypedVal the way Android's does — a wrong-typed
                // or absent slot yields the caller's default.
                let values = values.clone();
                let idx = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                let slot_val = values.get(idx as usize).and_then(|v| v.as_ref());
                let def_int = args.get(2).map(|v| v.as_int()).unwrap_or(0);
                return match name {
                    "length" => Some(Value::Int(values.len() as i32)),
                    "getIndexCount" => Some(Value::Int(
                        values.iter().filter(|v| v.is_some()).count() as i32,
                    )),
                    "getIndex" => {
                        let at = idx.max(0) as usize;
                        let mut seen = 0usize;
                        let mut out = -1;
                        for (i, v) in values.iter().enumerate() {
                            if v.is_some() {
                                if seen == at {
                                    out = i as i32;
                                    break;
                                }
                                seen += 1;
                            }
                        }
                        Some(Value::Int(out))
                    }
                    "hasValue" | "hasValueOrEmpty" => {
                        Some(Value::Int(slot_val.is_some() as i32))
                    }
                    "getValue" => {
                        let out = *args.get(2)?;
                        match slot_val {
                            Some(tv) => {
                                let tv = tv.clone();
                                self.fill_typed_value(out, &tv);
                                Some(Value::Int(1))
                            }
                            None => Some(Value::Int(0)),
                        }
                    }
                    "getBoolean" => Some(Value::Int(match slot_val {
                        Some(tv) if tv.ty == 0x12 => (tv.data != 0) as i32,
                        Some(tv) if (0x10..=0x11).contains(&tv.ty) => {
                            (tv.data != 0) as i32
                        }
                        _ => def_int,
                    })),
                    "getInt" | "getInteger" => Some(Value::Int(match slot_val {
                        Some(tv) if (0x10..=0x11).contains(&tv.ty) => tv.data as i32,
                        Some(tv) if tv.ty == 0x12 => (tv.data != 0) as i32,
                        Some(tv) if tv.ty == 0x04 => f32::from_bits(tv.data) as i32,
                        _ => def_int,
                    })),
                    "getFloat" => Some(Value::Int(match slot_val {
                        Some(tv) if tv.ty == 0x04 => tv.data as i32,
                        Some(tv) if (0x10..=0x11).contains(&tv.ty) => {
                            (tv.data as i32 as f32).to_bits() as i32
                        }
                        _ => def_int,
                    })),
                    "getColor" => Some(Value::Int(match slot_val {
                        Some(tv) if (0x1c..=0x1f).contains(&tv.ty) => tv.data as i32,
                        Some(tv) if tv.ty == 0x01 => self
                            .resources
                            .as_ref()
                            .and_then(|r| {
                                let rv = r.resolve_value(ResValue {
                                    ty: tv.ty,
                                    data: tv.data,
                                });
                                if rv.is_color() {
                                    Some(rv.data as i32)
                                } else {
                                    None
                                }
                            })
                            .unwrap_or(def_int),
                        _ => def_int,
                    })),
                    "getDimension" => Some(Value::Int(match slot_val {
                        Some(tv) => self
                            .dimension_px(tv)
                            .map(|px| px.to_bits() as i32)
                            .unwrap_or(def_int),
                        None => def_int,
                    })),
                    "getDimensionPixelSize" => Some(Value::Int(match slot_val {
                        Some(tv) => self
                            .dimension_px(tv)
                            .map(|px| px.round() as i32)
                            .unwrap_or(def_int),
                        None => def_int,
                    })),
                    "getDimensionPixelOffset" => Some(Value::Int(match slot_val {
                        Some(tv) => self
                            .dimension_px(tv)
                            .map(|px| px as i32)
                            .unwrap_or(def_int),
                        None => def_int,
                    })),
                    "getLayoutDimension" => Some(Value::Int(match slot_val {
                        Some(tv) if tv.ty == 0x05 => self
                            .dimension_px(tv)
                            .map(|px| px.round() as i32)
                            .unwrap_or(def_int),
                        Some(tv) if (0x10..=0x11).contains(&tv.ty) => tv.data as i32,
                        _ => def_int,
                    })),
                    "getResourceId" => Some(Value::Int(match slot_val {
                        Some(tv) if tv.ty == 0x01 => tv.data as i32,
                        _ => def_int,
                    })),
                    "getString" => match slot_val.and_then(|tv| self.typed_string(tv)) {
                        Some(s) => {
                            Some(self.alloc_string(s))
                        }
                        None => {
                            Some(Value::Obj(0))
                        }
                    },
                    "getText" => match slot_val {
                        Some(tv) => match self.typed_string(tv) {
                            Some(s) => {
                                Some(self.alloc_string(s))
                            }
                            None => {
                                let f = crate::apkrt::arsc::format_value(ResValue {
                                    ty: tv.ty,
                                    data: tv.data,
                                });
                                Some(self.alloc_string(f))
                            }
                        },
                        None => {
                            Some(Value::Obj(0))
                        }
                    },
                    "getDrawable" | "getDrawableIfKnown" => match slot_val {
                        Some(tv) if tv.ty == 0x01 => {
                            self.objects.push(HleObject::Drawable(tv.data));
                            Some(Value::Obj(self.objects.len() as u32))
                        }
                        _ => Some(Value::Obj(0)),
                    },
                    "getFraction" => {
                        let base = args.get(2).map(|v| v.as_int()).unwrap_or(0);
                        let def = args.get(4).map(|v| v.as_int()).unwrap_or(0);
                        Some(Value::Int(match slot_val {
                            Some(tv) if tv.ty == 0x06 => {
                                let f = crate::apkrt::binxml::complex_to_float(tv.data);
                                (f * base as f32).to_bits() as i32
                            }
                            _ => def,
                        }))
                    }
                    "getColorStateList" | "getTextArray" | "getFont" => {
                        Some(Value::Obj(0))
                    }
                    "getChangingConfigurations" => Some(Value::Int(0)),
                    "recycle" => Some(Value::Int(0)),
                    _ => None,
                };
            }
            _ => return None,
        }
        match name {
            "getCallback" => match &self.objects[slot] {
                HleObject::Window { callback, .. } => {
                    Some(callback.unwrap_or(Value::Obj(0)))
                }
                _ => None,
            },
            "setCallback" => {
                let cb = args.get(1).copied().unwrap_or(Value::Obj(0));
                if let HleObject::Window { callback, .. } = &mut self.objects[slot] {
                    *callback = if Self::is_null_ref(cb) { None } else { Some(cb) };
                }
                Some(Value::Int(0))
            }
            "getDecorView" => Some(self.window_decor(slot)),
            // `Window.getInsetsController` (fork milestone 19):
            // a no-op controller object — AndroidX's
            // WindowInsetsControllerCompat calls straight into
            // it during activity setup (AppIntro's
            // `showStatusBar`), and the null was fatal there.
            "getInsetsController" => {
                self.objects.push(HleObject::WindowInsetsController);
                Some(Value::Obj(self.objects.len() as u32))
            }
            // `Window.findViewById` (fork milestone 17): searches
            // the decor tree, like the activity form but rooted
            // at the window — AppCompat's createSubDecor looks
            // the window's existing `android.R.id.content` group
            // up here to move its children into the AppCompat
            // content frame.
            "findViewById" => {
                let id = args.get(1).map(|v| v.as_int()).unwrap_or(-1);
                let decor = self.window_decor(slot);
                Some(self.find_view_by_id(decor, id).unwrap_or(Value::Obj(0)))
            }
            "getContext" => match &self.objects[slot] {
                HleObject::Window { activity, .. } => Some(*activity),
                _ => None,
            },
            "getAttributes" => Some(self.alloc_instance(
                "Landroid/view/WindowManager$LayoutParams;".to_string(),
            )),
            "setAttributes" | "setBackgroundDrawable" | "addFlags" | "clearFlags"
            | "setFlags" | "requestFeature" | "setType" | "setFormat"
            | "setSoftInputMode" | "setWindowAnimations" => Some(Value::Int(0)),
            "hasFeature" => Some(Value::Int(0)),
            "setContentView" => {
                // PhoneWindow semantics (fork milestone 17): the
                // view becomes the single child of the decor's
                // content parent (`android.R.id.content`), and
                // the host's installed content view is the decor
                // itself, so searches from the activity or the
                // window traverse the same tree a device has.
                let view = match args.get(1).copied() {
                    Some(v)
                        if self.obj_slot(v).is_some_and(|s| {
                            matches!(self.objects[s], HleObject::View { .. })
                        }) =>
                    {
                        Some(v)
                    }
                    Some(Value::Int(layout_id)) if layout_id > 0 => {
                        self.inflate_layout(layout_id as u32)
                    }
                    _ => None,
                };
                if let Some(view) = view {
                    let decor = self.window_decor(slot);
                    let parent = self
                        .window_content_parents
                        .get(&((slot + 1) as u32))
                        .copied()
                        .or_else(|| self.find_view_by_id(decor, 0x0102_0002));
                    if let Some(parent) = parent
                    {
                        if let Some(pslot) = self.obj_slot(parent) {
                            if let HleObject::View { children, .. } =
                                &mut self.objects[pslot]
                            {
                                *children = vec![view];
                            }
                        }
                    }
                    self.install_content_view(decor);
                }
                Some(Value::Int(0))
            }
            _ => None,
        }
    }

    /// The `PackageManager` singleton (fork milestone 16).
    pub fn package_manager(&mut self) -> Value {
        if let Some(v) = self.package_manager {
            return v;
        }
        self.objects.push(HleObject::PackageManager);
        let v = Value::Obj(self.objects.len() as u32);
        self.package_manager = Some(v);
        v
    }

    /// `android.content.pm.PackageManager` queries (fork
    /// milestone 16), dispatched by receiver kind. Info objects
    /// are plain instances of the framework info classes, so
    /// their public fields read as JVM defaults — "no parent
    /// activity, no metadata" — which callers like
    /// `NavUtils.getParentActivityName` handle by design.
    fn try_invoke_package_manager(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::PackageManager) {
            return None;
        }
        match method.name.as_str() {
            "getActivityInfo" => Some(self.alloc_instance(
                "Landroid/content/pm/ActivityInfo;".to_string(),
            )),
            "getApplicationInfo" => Some(self.application_info()),
            "getPackageInfo" => Some(self.alloc_instance(
                "Landroid/content/pm/PackageInfo;".to_string(),
            )),
            "getApplicationLabel" => {
                let pkg = self.package_name.clone();
                Some(self.alloc_string(pkg))
            }
            "queryIntentActivities" | "queryIntentServices"
            | "queryBroadcastReceivers" => {
                self.objects.push(HleObject::ArrayList(Vec::new()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "getLaunchIntentForPackage" | "getInstallerPackageName" => {
                Some(Value::Obj(0))
            }
            "hasSystemFeature" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// The framework `FragmentManager` belonging to `activity`
    /// (fork milestone 16), allocated on first request.
    pub fn framework_fragment_manager(
        &mut self,
        activity: Value,
    ) -> Option<Value> {
        let key = self.obj_key(activity)?;
        if let Some(m) = self.framework_fragment_managers.get(&key) {
            return Some(*m);
        }
        self.objects.push(HleObject::FrameworkFragmentManager);
        let m = Value::Obj(self.objects.len() as u32);
        self.framework_fragment_managers.insert(key, m);
        Some(m)
    }

    /// Framework `FragmentManager` / `FragmentTransaction`
    /// (fork milestone 16), dispatched by receiver kind: finds
    /// answer null (nothing is ever added through the framework
    /// manager here) and transactions are fluent no-ops.
    fn try_invoke_framework_fragments(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = method.name.as_str();
        match &self.objects[slot] {
            HleObject::FrameworkFragmentManager => match name {
                "findFragmentByTag" | "findFragmentById" => Some(Value::Obj(0)),
                "beginTransaction" => {
                    self.objects.push(HleObject::FragmentTransaction);
                    Some(Value::Obj(self.objects.len() as u32))
                }
                "executePendingTransactions" => Some(Value::Int(1)),
                "getBackStackEntryCount" | "getFragmentCount" => {
                    Some(Value::Int(0))
                }
                "popBackStack" | "popBackStackImmediate" => Some(Value::Int(0)),
                _ => None,
            },
            HleObject::FragmentTransaction => match name {
                "commit" | "commitAllowingStateLoss" => Some(Value::Int(-1)),
                "commitNow" | "commitNowAllowingStateLoss" | "runOnCommit"
                | "disallowAddToBackStack" => Some(Value::Int(0)),
                // The fluent transaction builders return `this`.
                _ => Some(recv),
            },
            _ => None,
        }
    }

    /// `java.lang.ref.WeakReference` / `SoftReference` (fork
    /// milestone 16): the constructor captures the referent;
    /// `get()` returns it (nothing is collected here). Only
    /// exact-class instances convert — a subclass keeps its DEX
    /// identity and fields.
    fn try_invoke_reference(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let class = method.class.as_str();
        if class != "Ljava/lang/ref/WeakReference;"
            && class != "Ljava/lang/ref/SoftReference;"
            && class != "Ljava/lang/ref/Reference;"
        {
            return None;
        }
        let recv = *args.first()?;
        if method.name == "<init>" {
            let referent = args.get(1).copied().unwrap_or(Value::Obj(0));
            let exact = matches!(
                &self.objects[self.obj_slot(recv)?],
                HleObject::Instance { class: c, .. }
                    if c == "Ljava/lang/ref/WeakReference;"
                        || c == "Ljava/lang/ref/SoftReference;"
            );
            if exact {
                let class = self.class_of(recv)?;
                if self.convert_fresh_instance(
                    recv,
                    HleObject::Reference {
                        class,
                        referent,
                    },
                ) {
                    return Some(Value::Int(0));
                }
            }
            return None;
        }
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::Reference { .. }) {
            return None;
        }
        match method.name.as_str() {
            "get" => match &self.objects[slot] {
                HleObject::Reference { referent, .. } => Some(*referent),
                _ => None,
            },
            "clear" => {
                if let HleObject::Reference { referent, .. } =
                    &mut self.objects[slot]
                {
                    *referent = Value::Obj(0);
                }
                Some(Value::Int(0))
            }
            "enqueue" | "isEnqueued" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `android.os.Handler` (fork milestone 16): construction
    /// captures the looper (defaulting to the main looper, as
    /// the deprecated no-arg constructor does on the main
    /// thread); posts are accepted and dropped — there is no
    /// message loop to deliver them (see the variant docs).
    fn try_invoke_handler(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        if method.class != "Landroid/os/Handler;" {
            return None;
        }
        // The static factories (fork milestone 19): the first
        // argument is the looper (these are statics — no
        // receiver precedes it).
        if method.name == "createAsync" || method.name == "create" {
            let looper = *args.first()?;
            self.objects.push(HleObject::Handler { looper });
            return Some(Value::Obj(self.objects.len() as u32));
        }
        let recv = *args.first()?;
        if method.name == "<init>" {
            // The looper is whichever Looper-typed argument was
            // passed; absent one, the current (main) looper.
            let looper = args
                .iter()
                .skip(1)
                .find(|v| {
                    self.obj_slot(**v).is_some_and(|s| {
                        matches!(self.objects[s], HleObject::Looper)
                    })
                })
                .copied()
                .unwrap_or_else(|| self.main_looper());
            if self.convert_fresh_instance(recv, HleObject::Handler { looper }) {
                return Some(Value::Int(0));
            }
            return None;
        }
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::Handler { .. }) {
            return None;
        }
        match method.name.as_str() {
            "getLooper" => match &self.objects[slot] {
                HleObject::Handler { looper } => Some(*looper),
                _ => None,
            },
            "post" | "postDelayed" | "postAtFrontOfQueue" | "sendMessage"
            | "sendMessageDelayed" | "sendEmptyMessage"
            | "sendEmptyMessageDelayed" | "sendEmptyMessageAtTime"
            | "postAtTime" | "sendMessageAtFrontOfQueue" => Some(Value::Int(1)),
            "obtainMessage" => Some(
                self.alloc_instance("Landroid/os/Message;".to_string()),
            ),
            "removeCallbacks" | "removeMessages" | "removeCallbacksAndMessages" => {
                Some(Value::Int(0))
            }
            "hasMessages" | "hasCallbacks" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `java.lang.Package` accessors (fork milestone 16).
    fn try_invoke_package(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        if method.class != "Ljava/lang/Package;" {
            return None;
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = match &self.objects[slot] {
            HleObject::Package(n) => n.clone(),
            _ => return None,
        };
        match method.name.as_str() {
            "getName" => Some(self.alloc_string(name)),
            "toString" => Some(self.alloc_string(format!("package {name}"))),
            "getImplementationTitle" | "getImplementationVendor"
            | "getImplementationVersion" | "getSpecificationTitle"
            | "getSpecificationVendor" | "getSpecificationVersion" => {
                Some(Value::Obj(0))
            }
            "isSealed" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// `java.text.DateFormat` / `SimpleDateFormat` (fork
    /// milestone 16): style factories resolve to patterns
    /// (en-US defaults — the runtime's locale is en_US),
    /// `SimpleDateFormat(pattern)` keeps its pattern, and
    /// `format(...)` runs the `hle_calendar` pattern engine.
    /// Parsing is best-effort (answers "now": the strings this
    /// runtime formats are dates the app just produced).
    fn try_invoke_date_format(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        use crate::android::hle_calendar as cal;
        let is_df = matches!(
            method.class.as_str(),
            "Ljava/text/DateFormat;"
                | "Ljava/text/SimpleDateFormat;"
                | "Ljava/text/Format;"
        );
        if !is_df {
            return None;
        }
        let name = method.name.as_str();
        let date_pattern = |style: i32| -> String {
            match style {
                0 => "EEEE, MMMM d, yyyy", // FULL
                1 => "MMMM d, yyyy",       // LONG
                3 => "M/d/yy",             // SHORT
                _ => "MMM d, yyyy",        // MEDIUM / DEFAULT
            }
            .to_string()
        };
        let time_pattern = |style: i32| -> String {
            match style {
                0 | 1 => "h:mm:ss a z",
                3 => "h:mm a",
                _ => "h:mm:ss a",
            }
            .to_string()
        };
        // Static factories (receiver is a Class object).
        if matches!(
            name,
            "getDateInstance" | "getTimeInstance" | "getDateTimeInstance"
                | "getInstance"
        ) {
            let style = args
                .iter()
                .find_map(|v| match v {
                    Value::Int(i) => Some(*i),
                    _ => None,
                })
                .unwrap_or(2);
            let pattern = match name {
                "getTimeInstance" => time_pattern(style),
                "getDateTimeInstance" => {
                    format!("{} {}", date_pattern(style), time_pattern(style))
                }
                _ => date_pattern(style),
            };
            self.objects.push(HleObject::DateFormat(pattern));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if name == "<init>" {
            if !matches!(self.objects[slot], HleObject::Instance { .. }) {
                return Some(Value::Int(0));
            }
            // SimpleDateFormat(String[, ...]): the pattern is the
            // first string argument; the no-arg DateFormat()
            // constructor gets the MEDIUM date pattern.
            let pattern = args
                .iter()
                .skip(1)
                .find_map(|v| self.string_content(*v))
                .unwrap_or_else(|| date_pattern(2));
            self.objects[slot] = HleObject::DateFormat(pattern);
            return Some(Value::Int(0));
        }
        let pattern = match &self.objects[slot] {
            HleObject::DateFormat(p) => p.clone(),
            _ => return None,
        };
        let arg_millis = |v: Value| -> i64 {
            self.date_millis(v)
                .or_else(|| self.calendar_millis(v))
                .unwrap_or_else(|| v.as_wide())
        };
        Some(match name {
            "format" => {
                // format(Date) / format(Object) -> String;
                // format(Date, StringBuffer, FieldPosition)
                // appends to the buffer and returns it.
                let target = args.get(1).copied().unwrap_or(Value::Obj(0));
                let ms = arg_millis(target);
                let text = cal::format_pattern(ms, &pattern);
                if method.proto.parameters.len() >= 3 {
                    let buf = args.get(2).copied().unwrap_or(Value::Obj(0));
                    if let Some(bslot) = self.obj_slot(buf) {
                        if let HleObject::StringBuilder(s) =
                            &mut self.objects[bslot]
                        {
                            s.push_str(&text);
                        }
                    }
                    buf
                } else {
                    self.alloc_string(text)
                }
            }
            "parse" => {
                self.objects.push(HleObject::Date(cal::now_millis()));
                Value::Obj(self.objects.len() as u32)
            }
            "applyPattern" | "applyLocalizedPattern" => {
                if let Some(p) = args.get(1).and_then(|v| self.string_content(*v))
                {
                    self.objects[slot] = HleObject::DateFormat(p);
                }
                Value::Int(0)
            }
            "toPattern" | "toLocalizedPattern" => self.alloc_string(pattern),
            "setTimeZone" | "setCalendar" | "setLenient" | "setNumberFormat" => {
                Value::Int(0)
            }
            "isLenient" => Value::Int(1),
            "getCalendar" => {
                self.objects
                    .push(HleObject::Calendar(cal::now_millis()));
                Value::Obj(self.objects.len() as u32)
            }
            "clone" => {
                self.objects.push(HleObject::DateFormat(pattern));
                Value::Obj(self.objects.len() as u32)
            }
            _ => return None,
        })
    }

    /// `java.util.Calendar` / `GregorianCalendar` /
    /// `java.util.Date` (fork milestone 16): a real instant
    /// model over epoch milliseconds in UTC (see
    /// `hle_calendar`). Time zones are not modelled — the
    /// default zone answers UTC, which is what the field math
    /// assumes.
    fn try_invoke_calendar(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        use crate::android::hle_calendar as cal;
        let is_calendar_class = matches!(
            method.class.as_str(),
            "Ljava/util/Calendar;" | "Ljava/util/GregorianCalendar;"
        );
        let is_date_class = method.class == "Ljava/util/Date;";
        if !is_calendar_class && !is_date_class {
            return None;
        }
        let name = method.name.as_str();
        // Static factories first (receiver is a Class object).
        if is_calendar_class && name == "getInstance" {
            self.objects.push(HleObject::Calendar(cal::now_millis()));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        // Constructor conversion: a plain Instance of Calendar /
        // Date (or a subclass instance allocated by new-instance)
        // becomes the value handle.
        if name == "<init>" {
            let is_instance = matches!(self.objects[slot], HleObject::Instance { .. });
            if !is_instance {
                return Some(Value::Int(0));
            }
            if is_date_class {
                let ms = if method.proto.parameters.first().map(|s| s.as_str())
                    == Some("J")
                {
                    args.get(1).map(|v| v.as_wide()).unwrap_or(0)
                } else {
                    cal::now_millis()
                };
                self.objects[slot] = HleObject::Date(ms);
                return Some(Value::Int(0));
            }
            // Calendar (III)/(IIIIII) constructors set fields;
            // the no-arg and (TimeZone, Locale) ones mean "now".
            let ints: Vec<i64> = args[1..]
                .iter()
                .filter(|v| matches!(v, Value::Int(_)))
                .map(|v| v.as_int() as i64)
                .collect();
            let ms = if ints.len() >= 3 {
                let mut p = cal::parts_from_millis(0);
                p.year = ints[0];
                p.month0 = ints[1];
                p.day = ints[2];
                p.hour = ints.get(3).copied().unwrap_or(0);
                p.minute = ints.get(4).copied().unwrap_or(0);
                p.second = ints.get(5).copied().unwrap_or(0);
                p.millis = 0;
                p.day_of_week = 0;
                p.day_of_year = 0;
                cal::millis_from_parts(&p)
            } else {
                cal::now_millis()
            };
            self.objects[slot] = HleObject::Calendar(ms);
            return Some(Value::Int(0));
        }
        if is_date_class {
            let ms = match &self.objects[slot] {
                HleObject::Date(ms) => *ms,
                _ => return None,
            };
            return Some(match name {
                "getTime" => Value::Wide(ms),
                "setTime" => {
                    let v = args.get(1).map(|v| v.as_wide()).unwrap_or(0);
                    self.objects[slot] = HleObject::Date(v);
                    Value::Int(0)
                }
                "before" => {
                    let other = args
                        .get(1)
                        .and_then(|v| self.date_millis(*v))
                        .unwrap_or(ms);
                    Value::Int((ms < other) as i32)
                }
                "after" => {
                    let other = args
                        .get(1)
                        .and_then(|v| self.date_millis(*v))
                        .unwrap_or(ms);
                    Value::Int((ms > other) as i32)
                }
                "compareTo" => {
                    let other = args
                        .get(1)
                        .and_then(|v| self.date_millis(*v))
                        .unwrap_or(ms);
                    Value::Int(ms.cmp(&other) as i32)
                }
                "equals" => {
                    let other = args.get(1).and_then(|v| self.date_millis(*v));
                    Value::Int((other == Some(ms)) as i32)
                }
                "hashCode" => Value::Int((ms ^ (ms >> 32)) as i32),
                "toString" => self.alloc_string(cal::format_date(ms)),
                "clone" => {
                    self.objects.push(HleObject::Date(ms));
                    Value::Obj(self.objects.len() as u32)
                }
                _ => return None,
            });
        }
        // Calendar instance methods.
        let ms = match &self.objects[slot] {
            HleObject::Calendar(ms) => *ms,
            _ => return None,
        };
        let field_value = |field: i32, ms: i64| -> i64 {
            let p = cal::parts_from_millis(ms);
            match field {
                0 => 1, // ERA = AD
                1 => p.year,
                2 => p.month0,
                3 => (p.day_of_year - 1) / 7 + 1, // WEEK_OF_YEAR (approx)
                4 => (p.day - 1) / 7 + 1,         // WEEK_OF_MONTH
                5 => p.day,                       // DAY_OF_MONTH
                6 => p.day_of_year,
                7 => p.day_of_week,
                8 => (p.day - 1) / 7 + 1, // DAY_OF_WEEK_IN_MONTH
                9 => (p.hour >= 12) as i64, // AM_PM
                10 => p.hour % 12,        // HOUR
                11 => p.hour,             // HOUR_OF_DAY
                12 => p.minute,
                13 => p.second,
                14 => p.millis,
                15 | 16 => 0, // ZONE_OFFSET / DST_OFFSET (UTC)
                _ => 0,
            }
        };
        let apply_field = |ms: i64, field: i32, value: i64, add: bool| -> i64 {
            let mut p = cal::parts_from_millis(ms);
            let cur = field_value(field, ms);
            let v = if add { cur + value } else { value };
            match field {
                1 => p.year = v,
                2 => p.month0 = v,
                3 | 4 => {
                    // Week fields: shift by whole weeks.
                    return ms + (v - cur) * 7 * cal::DAY_MS;
                }
                5 => p.day = v,
                6 => {
                    let jan1 =
                        cal::days_from_civil(p.year, 1, 1) * cal::DAY_MS;
                    return jan1 + (v - 1) * cal::DAY_MS
                        + (ms.rem_euclid(cal::DAY_MS));
                }
                7 => return ms + (v - cur) * cal::DAY_MS,
                9 => {
                    let pm = v != 0;
                    p.hour = (p.hour % 12) + if pm { 12 } else { 0 };
                }
                10 => {
                    let pm = p.hour >= 12;
                    p.hour = v.rem_euclid(12) + if pm { 12 } else { 0 };
                }
                11 => p.hour = v,
                12 => p.minute = v,
                13 => p.second = v,
                14 => p.millis = v,
                _ => return ms,
            }
            cal::millis_from_parts(&p)
        };
        Some(match name {
            "get" => {
                let f = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                Value::Int(field_value(f, ms) as i32)
            }
            "set" => {
                let ints: Vec<i64> = args[1..]
                    .iter()
                    .filter(|v| matches!(v, Value::Int(_)))
                    .map(|v| v.as_int() as i64)
                    .collect();
                let new_ms = if ints.len() == 2 {
                    apply_field(ms, ints[0] as i32, ints[1], false)
                } else if ints.len() >= 3 {
                    let mut p = cal::parts_from_millis(ms);
                    p.year = ints[0];
                    p.month0 = ints[1];
                    p.day = ints[2];
                    if ints.len() >= 5 {
                        p.hour = ints[3];
                        p.minute = ints[4];
                    }
                    if ints.len() >= 6 {
                        p.second = ints[5];
                    }
                    cal::millis_from_parts(&p)
                } else {
                    ms
                };
                self.objects[slot] = HleObject::Calendar(new_ms);
                Value::Int(0)
            }
            "add" => {
                let f = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                let amt = args.get(2).map(|v| v.as_int() as i64).unwrap_or(0);
                let new_ms = match f {
                    // Day-based fields add directly; month/year
                    // go through the field machinery (which
                    // carries into the year).
                    5 | 6 | 7 | 3 | 4 => ms + amt * cal::DAY_MS,
                    10 | 11 => ms + amt * 3_600_000,
                    12 => ms + amt * 60_000,
                    13 => ms + amt * 1_000,
                    14 => ms + amt,
                    _ => apply_field(ms, f, amt, true),
                };
                self.objects[slot] = HleObject::Calendar(new_ms);
                Value::Int(0)
            }
            "roll" => {
                let f = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                let amt = args.get(2).map(|v| v.as_int() as i64).unwrap_or(0);
                // Approximation: roll == add for the fields
                // apps roll in practice.
                let new_ms = apply_field(ms, f, amt, true);
                self.objects[slot] = HleObject::Calendar(new_ms);
                Value::Int(0)
            }
            "getTime" => {
                self.objects.push(HleObject::Date(ms));
                Value::Obj(self.objects.len() as u32)
            }
            "setTime" => {
                if let Some(d) = args.get(1).and_then(|v| self.date_millis(*v)) {
                    self.objects[slot] = HleObject::Calendar(d);
                }
                Value::Int(0)
            }
            "getTimeInMillis" => Value::Wide(ms),
            "setTimeInMillis" => {
                let v = args.get(1).map(|v| v.as_wide()).unwrap_or(0);
                self.objects[slot] = HleObject::Calendar(v);
                Value::Int(0)
            }
            "clear" => {
                self.objects[slot] = HleObject::Calendar(0);
                Value::Int(0)
            }
            "isSet" => Value::Int(1),
            "getFirstDayOfWeek" => Value::Int(1),
            "getMinimalDaysInFirstWeek" => Value::Int(1),
            "setFirstDayOfWeek" | "setMinimalDaysInFirstWeek" | "setLenient"
            | "setTimeZone" => Value::Int(0),
            "isLenient" => Value::Int(1),
            "getTimeZone" => {
                self.alloc_instance("Ljava/util/TimeZone;".to_string())
            }
            "getActualMaximum" => {
                let f = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                let p = cal::parts_from_millis(ms);
                let v = match f {
                    2 => 11,
                    5 => cal::days_in_month(p.year, p.month0 + 1),
                    6 => {
                        if cal::is_leap(p.year) {
                            366
                        } else {
                            365
                        }
                    }
                    7 => 7,
                    10 => 11,
                    11 => 23,
                    12 | 13 => 59,
                    14 => 999,
                    _ => field_value(f, ms),
                };
                Value::Int(v as i32)
            }
            "getActualMinimum" => Value::Int(0),
            "before" => {
                let other = args
                    .get(1)
                    .and_then(|v| self.calendar_millis(*v))
                    .unwrap_or(ms);
                Value::Int((ms < other) as i32)
            }
            "after" => {
                let other = args
                    .get(1)
                    .and_then(|v| self.calendar_millis(*v))
                    .unwrap_or(ms);
                Value::Int((ms > other) as i32)
            }
            "compareTo" => {
                let other = args
                    .get(1)
                    .and_then(|v| self.calendar_millis(*v))
                    .unwrap_or(ms);
                Value::Int(ms.cmp(&other) as i32)
            }
            "equals" => {
                let other = args.get(1).and_then(|v| self.calendar_millis(*v));
                Value::Int((other == Some(ms)) as i32)
            }
            "hashCode" => Value::Int((ms ^ (ms >> 32)) as i32),
            "toString" => self.alloc_string(cal::format_date(ms)),
            "clone" => {
                self.objects.push(HleObject::Calendar(ms));
                Value::Obj(self.objects.len() as u32)
            }
            _ => return None,
        })
    }

    /// The string of a `android.net.Uri` handle, if `v` is one.
    fn uri_text(&self, v: Value) -> Option<String> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Uri(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// The path of a `java.io.File` handle, if `v` is one.
    fn file_path(&self, v: Value) -> Option<String> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::FilePath(p) => Some(p.clone()),
            _ => None,
        }
    }

    fn alloc_file(&mut self, path: String) -> Value {
        self.objects.push(HleObject::FilePath(path));
        Value::Obj(self.objects.len() as u32)
    }

    /// `java.io.File` (fork milestone 16): a path model with
    /// fresh-install existence semantics — nothing exists until
    /// the app creates it with `mkdirs`/`createNewFile` (both
    /// tracked host-side). Directory listings are empty and
    /// lengths/timestamps zero, matching an empty folder; byte
    /// streams over file contents are the documented wall
    /// behind this model.
    /// `java.lang.Runtime` (fork milestone 19): the singleton and
    /// the queries startup code actually makes — coroutines and
    /// WorkManager ask `availableProcessors()` while initializing,
    /// and a null `getRuntime()` used to NPE whole applications.
    /// Memory figures are plausible constants; `exit`/`halt` are
    /// deliberately no-ops (a guest asking to die must not kill
    /// the host page), and `exec` raises IOException like a device
    /// that cannot spawn the process.
    fn try_invoke_runtime(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        if method.class != "Ljava/lang/Runtime;" {
            return None;
        }
        let name = method.name.as_str();
        Some(match name {
            "getRuntime" => {
                if self.runtime_instance.is_none() {
                    let v = self.alloc_instance("Ljava/lang/Runtime;".to_string());
                    self.runtime_instance = Some(v);
                }
                self.runtime_instance.unwrap()
            }
            "<init>" => Value::Int(0),
            "availableProcessors" => Value::Int(4),
            "maxMemory" => Value::Wide(256 * 1024 * 1024),
            "totalMemory" => Value::Wide(64 * 1024 * 1024),
            "freeMemory" => Value::Wide(32 * 1024 * 1024),
            "gc" | "runFinalization" | "traceInstructions" | "traceMethodCalls" => {
                Value::Int(0)
            }
            "exit" | "halt" => Value::Int(0),
            "addShutdownHook" => Value::Int(0),
            "removeShutdownHook" => Value::Int(1),
            "exec" => {
                self.raise_exception(
                    "Ljava/io/IOException;",
                    "Cannot run program in the NekoDroid sandbox".to_string(),
                );
                Value::Obj(0)
            }
            _ => return None,
        })
    }

    /// `java.util.concurrent.TimeUnit` (fork milestone 19): the
    /// seven constants as host-created enum instances (registered
    /// in `enum_info`, so `name()`/`ordinal()`/`compareTo` work
    /// through the generic Enum path), `valueOf`/`values`, and
    /// the conversion family with the JDK's saturating
    /// arithmetic. Coroutines, WorkManager and OkHttp all reach
    /// for TimeUnit during startup; the generic stub answered
    /// null and NPE'd whole applications.
    fn try_invoke_time_unit(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        const CLASS: &str = "Ljava/util/concurrent/TimeUnit;";
        const NAMES: [&str; 7] = [
            "NANOSECONDS",
            "MICROSECONDS",
            "MILLISECONDS",
            "SECONDS",
            "MINUTES",
            "HOURS",
            "DAYS",
        ];
        /// Nanoseconds per unit, indexed by ordinal.
        const NANOS: [i64; 7] = [
            1,
            1_000,
            1_000_000,
            1_000_000_000,
            60_000_000_000,
            3_600_000_000_000,
            86_400_000_000_000,
        ];
        fn convert(value: i64, from: usize, to: usize) -> i64 {
            let f = NANOS[from];
            let t = NANOS[to];
            if f >= t {
                value.saturating_mul(f / t)
            } else {
                value / (t / f)
            }
        }
        if method.class != CLASS {
            return None;
        }
        let name = method.name.as_str();
        match name {
            "valueOf" => {
                let wanted = self.string_content(*args.first()?)?;
                let ord = NAMES.iter().position(|n| *n == wanted)?;
                Some(self.time_unit_constant(ord))
            }
            "values" => {
                let all: Vec<Value> = (0..7).map(|o| self.time_unit_constant(o)).collect();
                Some(self.alloc_array_elems_typed(all, Some(CLASS.to_string())))
            }
            "toNanos" | "toMicros" | "toMillis" | "toSeconds" | "toMinutes" | "toHours"
            | "toDays" => {
                let recv = *args.first()?;
                let (_, ord) = self.enum_info.get(&self.obj_key(recv)?)?.clone();
                let v = wide_pair(args, 1);
                let target = match name {
                    "toNanos" => 0,
                    "toMicros" => 1,
                    "toMillis" => 2,
                    "toSeconds" => 3,
                    "toMinutes" => 4,
                    "toHours" => 5,
                    _ => 6,
                };
                Some(Value::Wide(convert(v, ord as usize, target)))
            }
            "convert" => {
                let recv = *args.first()?;
                let (_, dest) = self.enum_info.get(&self.obj_key(recv)?)?.clone();
                let v = wide_pair(args, 1);
                let src_obj = *args.get(3)?;
                let (_, src) = self.enum_info.get(&self.obj_key(src_obj)?)?.clone();
                Some(Value::Wide(convert(v, src as usize, dest as usize)))
            }
            "sleep" | "timedWait" | "timedJoin" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// Get-or-create the `TimeUnit` constant with the given
    /// ordinal (fork milestone 19), registered in `enum_info`
    /// like a DEX-created enum constant.
    fn time_unit_constant(&mut self, ordinal: usize) -> Value {
        const CLASS: &str = "Ljava/util/concurrent/TimeUnit;";
        const NAMES: [&str; 7] = [
            "NANOSECONDS",
            "MICROSECONDS",
            "MILLISECONDS",
            "SECONDS",
            "MINUTES",
            "HOURS",
            "DAYS",
        ];
        for (i, obj) in self.objects.iter().enumerate() {
            if let HleObject::Instance { class, .. } = obj {
                if class == CLASS {
                    let v = Value::Obj((i + 1) as u32);
                    if let Some((_, o)) = self.enum_info.get(&((i + 1) as u32)) {
                        if *o == ordinal as i32 {
                            return v;
                        }
                    }
                }
            }
        }
        let v = self.alloc_instance(CLASS.to_string());
        if let Some(key) = self.obj_key(v) {
            self.enum_info
                .insert(key, (NAMES[ordinal].to_string(), ordinal as i32));
        }
        v
    }

    /// Annotation instances (fork milestone 19): the objects
    /// behind `Field.getAnnotations()`. Element methods answer
    /// from the stored element values, converted to the called
    /// method's return type, falling back to the annotation
    /// type's declared defaults (`AnnotationDefault` metadata,
    /// parsed by the DEX layer); `annotationType` and the
    /// `Object` basics behave as the JDK specifies.
    fn try_invoke_annotation(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let (type_desc, elements) = match &self.objects[slot] {
            HleObject::AnnotationInstance {
                type_desc,
                elements,
            } => (type_desc.clone(), elements.clone()),
            _ => return None,
        };
        match method.name.as_str() {
            "annotationType" => Some(self.alloc_class(type_desc)),
            "toString" => {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|(n, _)| format!("{n}=…"))
                    .collect();
                Some(self.alloc_string(format!(
                    "@{}({})",
                    dotted_name(&type_desc),
                    parts.join(", ")
                )))
            }
            "hashCode" => Some(Value::Int(slot as i32 + 1)),
            "equals" => {
                let other = *args.get(1)?;
                Some(Value::Int((recv == other) as i32))
            }
            name => {
                // The element the use site set wins; otherwise
                // the annotation type's declared default applies
                // (the `AnnotationDefault` metadata).
                let v = elements
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
                    .or_else(|| {
                        self.annotation_defaults
                            .get(&type_desc)
                            .and_then(|defs| {
                                defs.iter().find(|(n, _)| n == name)
                            })
                            .map(|(_, v)| v.clone())
                    })?;
                Some(self.ann_value_to_host(&v, &method.proto.return_type))
            }
        }
    }

    /// Convert a resolved annotation element value to the host
    /// value an element method with return type `ret` returns.
    fn ann_value_to_host(&mut self, v: &DexAnnValue, ret: &str) -> Value {
        match v {
            DexAnnValue::Str(s) => self.alloc_string(s.clone()),
            DexAnnValue::Int(i) => match ret {
                "J" => Value::Wide(*i),
                _ => Value::Int(*i as i32),
            },
            DexAnnValue::Bool(b) => Value::Int(*b as i32),
            DexAnnValue::Double(d) => Value::Wide(d.to_bits() as i64),
            DexAnnValue::Float(f) => Value::Int(f.to_bits() as i32),
            DexAnnValue::Class(desc) => self.alloc_class(desc.clone()),
            DexAnnValue::Enum(class, name) => self.ann_enum_constant(class, name),
            DexAnnValue::Array(vals) => {
                let component = ret.strip_prefix('[').unwrap_or("Ljava/lang/Object;");
                let elems: Vec<Value> = vals
                    .iter()
                    .map(|x| self.ann_value_to_host(x, component))
                    .collect();
                self.alloc_array_elems_typed(elems, Some(component.to_string()))
            }
            DexAnnValue::Annotation(a) => {
                self.objects.push(HleObject::AnnotationInstance {
                    type_desc: a.type_desc.clone(),
                    elements: a.elements.clone(),
                });
                Value::Obj(self.objects.len() as u32)
            }
            DexAnnValue::Null => Value::Obj(0),
        }
    }

    /// The enum constant an annotation element names (fork
    /// milestone 19): the same host-created-constant pattern as
    /// `TimeUnit` — an instance of the enum class registered in
    /// `enum_info` with the constant's name and its ordinal
    /// among the class's own-type static fields.
    fn ann_enum_constant(&mut self, class: &str, name: &str) -> Value {
        for (i, obj) in self.objects.iter().enumerate() {
            if let HleObject::Instance { class: c, .. } = obj {
                if c == class {
                    let v = Value::Obj((i + 1) as u32);
                    if let Some((n, _)) = self.enum_info.get(&((i + 1) as u32)) {
                        if n == name {
                            return v;
                        }
                    }
                }
            }
        }
        let ordinal = self
            .dex_fields
            .get(class)
            .map(|fields| {
                fields
                    .iter()
                    .filter(|f| f.is_static && f.type_desc == class)
                    .position(|f| f.name == name)
                    .unwrap_or(0) as i32
            })
            .unwrap_or(0);
        let v = self.alloc_instance(class.to_string());
        if let Some(key) = self.obj_key(v) {
            self.enum_info.insert(key, (name.to_string(), ordinal));
        }
        v
    }

    fn try_invoke_file(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        if method.class != "Ljava/io/File;" {
            return None;
        }
        let name = method.name.as_str();
        let recv = *args.first()?;
        if name == "<init>" {
            let slot = self.obj_slot(recv)?;
            if !matches!(self.objects[slot], HleObject::Instance { .. }) {
                return Some(Value::Int(0));
            }
            let params = &method.proto.parameters;
            // File(String): the single-argument path; the
            // two-argument and URI forms are computed below.
            let path = if params.len() == 1
                && params[0] == "Ljava/lang/String;"
            {
                self.string_content(*args.get(1)?).unwrap_or_default()
            } else {
                String::new()
            };
            let path = if params.len() == 2 {
                let parent = if params[0] == "Ljava/io/File;" {
                    self.file_path(*args.get(1)?).unwrap_or_default()
                } else {
                    self.string_content(*args.get(1)?).unwrap_or_default()
                };
                let child = self
                    .string_content(*args.get(2)?)
                    .unwrap_or_default();
                join_path(&parent, &child)
            } else if params.first().map(|s| s.as_str())
                == Some("Landroid/net/Uri;")
            {
                let uri = args
                    .get(1)
                    .and_then(|v| self.uri_text(*v))
                    .unwrap_or_default();
                uri_path(&uri).unwrap_or_default()
            } else {
                path
            };
            self.objects[slot] = HleObject::FilePath(path);
            return Some(Value::Int(0));
        }
        let path = self.file_path(recv)?;
        Some(match name {
            "getPath" | "getAbsolutePath" | "getCanonicalPath" | "toString" => {
                self.alloc_string(path.clone())
            }
            "getName" => {
                let n = path.rsplit('/').next().unwrap_or("").to_string();
                self.alloc_string(n)
            }
            "getParent" => {
                match parent_path(&path) {
                    Some(p) => self.alloc_string(p),
                    None => Value::Obj(0),
                }
            }
            "getParentFile" => match parent_path(&path) {
                Some(p) => self.alloc_file(p),
                None => Value::Obj(0),
            },
            "getAbsoluteFile" | "getCanonicalFile" => self.alloc_file(path.clone()),
            "exists" => Value::Int(
                (self.file_dirs.contains(&path)
                    || self.file_files.contains(&path)
                    || self.file_store.contains_key(&path))
                    as i32,
            ),
            "isDirectory" => {
                Value::Int(self.file_dirs.contains(&path) as i32)
            }
            "isFile" => Value::Int(
                (self.file_files.contains(&path)
                    || self.file_store.contains_key(&path))
                    as i32,
            ),
            "isHidden" => Value::Int(
                path.rsplit('/').next().is_some_and(|n| n.starts_with('.'))
                    as i32,
            ),
            "canRead" | "canWrite" | "canExecute" => Value::Int(0),
            // The in-memory file store (fork milestone 17) gives
            // real lengths for files the app has written.
            "length" => Value::Wide(
                self.file_store
                    .get(&path)
                    .map(|d| d.len() as i64)
                    .unwrap_or(0),
            ),
            "lastModified" => Value::Wide(0),
            "mkdir" | "mkdirs" => {
                self.file_dirs.insert(path.clone());
                Value::Int(1)
            }
            "createNewFile" => {
                if self.file_files.contains(&path)
                    || self.file_store.contains_key(&path)
                {
                    Value::Int(0)
                } else {
                    self.file_files.insert(path.clone());
                    self.file_store.insert(path.clone(), Vec::new());
                    Value::Int(1)
                }
            }
            "delete" => {
                let a = self.file_dirs.remove(&path);
                let b = self.file_files.remove(&path);
                let c = self.file_store.remove(&path).is_some();
                Value::Int((a || b || c) as i32)
            }
            "renameTo" => {
                let dest = args.get(1).and_then(|v| self.file_path(*v))?;
                if self.file_dirs.remove(&path) {
                    self.file_dirs.insert(dest);
                } else if self.file_files.remove(&path) {
                    self.file_files.insert(dest);
                }
                Value::Int(1)
            }
            "list" => {
                self.objects.push(HleObject::Array {
                    len: 0,
                    elems: Vec::new(),
                    component: Some("Ljava/lang/String;".to_string()),
                });
                Value::Obj(self.objects.len() as u32)
            }
            "listFiles" => {
                self.objects.push(HleObject::Array {
                    len: 0,
                    elems: Vec::new(),
                    component: Some("Ljava/io/File;".to_string()),
                });
                Value::Obj(self.objects.len() as u32)
            }
            "toURI" => {
                let absolute = if path.starts_with('/') {
                    path.clone()
                } else {
                    format!("/{path}")
                };
                self.objects
                    .push(HleObject::Uri(format!("file://{absolute}")));
                Value::Obj(self.objects.len() as u32)
            }
            "equals" => {
                let other = args.get(1).and_then(|v| self.file_path(*v));
                Value::Int((other.as_deref() == Some(path.as_str())) as i32)
            }
            "hashCode" => Value::Int(path_hash(&path)),
            "compareTo" => {
                let other = args
                    .get(1)
                    .and_then(|v| self.file_path(*v))
                    .unwrap_or_default();
                Value::Int(path.cmp(&other) as i32)
            }
            "setLastModified" | "setReadOnly" | "setWritable" | "setReadable"
            | "setExecutable" => Value::Int(1),
            _ => return None,
        })
    }

    /// The epoch millis of a Date handle, if `v` is one.
    fn date_millis(&self, v: Value) -> Option<i64> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Date(ms) => Some(*ms),
            _ => None,
        }
    }

    /// The epoch millis of a Calendar handle, if `v` is one.
    fn calendar_millis(&self, v: Value) -> Option<i64> {
        let slot = self.obj_slot(v)?;
        match &self.objects[slot] {
            HleObject::Calendar(ms) => Some(*ms),
            _ => None,
        }
    }

    /// `java.nio.charset.Charset` (fork milestone 16).
    /// `availableCharsets()` returns a real sorted map (a
    /// `TreeMap` HLE object) from canonical name to `Charset`
    /// object — apps iterate its key set to *build UI* (Editor's
    /// charset submenu), so the names must be genuine even though
    /// no byte encoding ever happens here. The list is the
    /// standard charsets every Android runtime guarantees plus
    /// the common legacy ones; it is not ICU's full registry.
    /// `forName` on an unknown name raises the catchable
    /// `UnsupportedCharsetException`, as ART does.
    fn try_invoke_charset(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        const CHARSET_NAMES: &[&str] = &[
            "Big5", "EUC-JP", "EUC-KR", "GBK", "ISO-2022-JP", "ISO-8859-1",
            "ISO-8859-2", "KOI8-R", "Shift_JIS", "US-ASCII", "UTF-16",
            "UTF-16BE", "UTF-16LE", "UTF-32", "UTF-32BE", "UTF-32LE",
            "UTF-8", "windows-1250", "windows-1252",
        ];
        match method.name.as_str() {
            "availableCharsets" => {
                let mut pairs = Vec::new();
                for name in CHARSET_NAMES {
                    let key = self.alloc_string(name.to_string());
                    self.objects.push(HleObject::Charset(name.to_string()));
                    let val = Value::Obj(self.objects.len() as u32);
                    pairs.push((key, val));
                }
                // TreeMap storage is kept sorted by natural key
                // order; the constant list above is already in
                // Java String order.
                self.objects.push(HleObject::TreeMap(pairs));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "forName" => {
                let name = self.string_content(*args.first()?)?;
                if CHARSET_NAMES.contains(&name.as_str()) {
                    self.objects.push(HleObject::Charset(name));
                    Some(Value::Obj(self.objects.len() as u32))
                } else {
                    self.raise_exception(
                        "Ljava/nio/charset/UnsupportedCharsetException;",
                        name,
                    );
                    Some(Value::Int(0))
                }
            }
            "defaultCharset" => {
                self.objects.push(HleObject::Charset("UTF-8".to_string()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            "name" | "toString" => {
                let recv = *args.first()?;
                match &self.objects[self.obj_slot(recv)?] {
                    HleObject::Charset(name) => {
                        let name = name.clone();
                        Some(self.alloc_string(name))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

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
    /// `android.content.IntentFilter` (fork milestone 18): the
    /// action list only — it exists so `registerReceiver` can
    /// record what a receiver subscribes to and `sendBroadcast`
    /// delivery can match on it. Categories / data / priority
    /// setters are accepted and ignored.
    fn try_invoke_intent_filter(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let name = method.name.as_str();
        if name == "<init>" {
            let mut actions = Vec::new();
            if method.proto.parameters.first().map(|s| s.as_str())
                == Some("Ljava/lang/String;")
            {
                if let Some(a) = args.get(1).and_then(|v| self.string_content(*v)) {
                    actions.push(a);
                }
            }
            return if self.convert_fresh_instance(recv, HleObject::IntentFilter { actions }) {
                Some(Value::Int(0))
            } else {
                None
            };
        }
        let slot = self.obj_slot(recv)?;
        let actions = match &self.objects[slot] {
            HleObject::IntentFilter { actions } => actions.clone(),
            _ => return None,
        };
        match name {
            "addAction" => {
                let a = args.get(1).and_then(|v| self.string_content(*v))?;
                if let HleObject::IntentFilter { actions } = &mut self.objects[slot] {
                    if !actions.contains(&a) {
                        actions.push(a);
                    }
                }
                Some(Value::Int(0))
            }
            "getAction" => {
                let idx = args.get(1)?.as_int();
                match actions.get(idx as usize) {
                    Some(a) => Some(self.alloc_string(a.clone())),
                    None => Some(Value::Obj(0)),
                }
            }
            "countActions" => Some(Value::Int(actions.len() as i32)),
            "hasAction" => {
                let a = args.get(1).and_then(|v| self.string_content(*v));
                Some(Value::Int(
                    a.is_some_and(|a| actions.iter().any(|x| *x == a)) as i32,
                ))
            }
            _ => None,
        }
    }

    /// `android.app.Notification$Builder` (fork milestone 18):
    /// the fluent builder AndroidX's `NotificationCompat` drives
    /// when an app builds a notification (Coffee's foreground
    /// service does, in `onCreate`). The builder carries no state
    /// the renderer needs — notifications are recorded, not
    /// rendered — so the model is the *protocol*: constructors
    /// return the instance, every `set*`/`add*` returns `this`
    /// for chaining (returning null here is what NPE'd
    /// `NotificationCompatBuilder.<init>` on `setSmallIcon`), and
    /// `build()` hands back a plain `Notification` instance whose
    /// fields read as defaults.
    fn try_invoke_notification_builder(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        match method.name.as_str() {
            "<init>" => Some(recv),
            "build" | "getNotification" => {
                Some(self.alloc_instance("Landroid/app/Notification;".to_string()))
            }
            name if name.starts_with("set") || name.starts_with("add") => Some(recv),
            _ => None,
        }
    }

    /// `java.lang.reflect.Modifier` (fork milestone 18): the
    /// `is*` statics are pure bit tests on the modifiers int —
    /// stubbing them to 0 made every class look non-public,
    /// which is what tripped AndroidX's fragment check once
    /// `Class.getModifiers` started answering honestly.
    /// `toString(int)` renders the keywords in Java's order.
    fn try_invoke_modifier(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let mods = args.first()?.as_int();
        let bit = |b: i32| Value::Int((mods & b != 0) as i32);
        match method.name.as_str() {
            "isPublic" => Some(bit(0x0001)),
            "isPrivate" => Some(bit(0x0002)),
            "isProtected" => Some(bit(0x0004)),
            "isStatic" => Some(bit(0x0008)),
            "isFinal" => Some(bit(0x0010)),
            "isSynchronized" => Some(bit(0x0020)),
            "isVolatile" => Some(bit(0x0040)),
            "isTransient" => Some(bit(0x0080)),
            "isNative" => Some(bit(0x0100)),
            "isInterface" => Some(bit(0x0200)),
            "isAbstract" => Some(bit(0x0400)),
            "isStrict" => Some(bit(0x0800)),
            "toString" => {
                const WORDS: [(i32, &str); 12] = [
                    (0x0001, "public"),
                    (0x0004, "protected"),
                    (0x0002, "private"),
                    (0x0400, "abstract"),
                    (0x0008, "static"),
                    (0x0010, "final"),
                    (0x0080, "transient"),
                    (0x0040, "volatile"),
                    (0x0020, "synchronized"),
                    (0x0100, "native"),
                    (0x0200, "interface"),
                    (0x0800, "strictfp"),
                ];
                let text = WORDS
                    .iter()
                    .filter(|(b, _)| mods & b != 0)
                    .map(|(_, w)| *w)
                    .collect::<Vec<_>>()
                    .join(" ");
                Some(self.alloc_string(text))
            }
            _ => None,
        }
    }

    /// The next 64 bits of the host's xorshift64* generator
    /// (fork milestone 18), seeded from the wall clock on first
    /// use. Only `UUID.randomUUID` consumes it today.
    fn next_random_u64(&mut self) -> u64 {
        if self.rng_state == 0 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9e37_79b9_7f4a_7c15);
            self.rng_state = nanos ^ 0x9e37_79b9_7f4a_7c15;
        }
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Allocate a `java.util.UUID` object with the given halves
    /// (fork milestone 18).
    fn alloc_uuid(&mut self, most: u64, least: u64) -> Value {
        self.objects.push(HleObject::Uuid(most, least));
        Value::Obj(self.objects.len() as u32)
    }

    /// The halves of a UUID object (fork milestone 18).
    fn uuid_halves(&self, v: Value) -> Option<(u64, u64)> {
        match self.obj_slot(v).map(|s| &self.objects[s]) {
            Some(HleObject::Uuid(m, l)) => Some((*m, *l)),
            _ => None,
        }
    }

    /// `java.util.UUID` (fork milestone 18): real value
    /// semantics — `randomUUID` (version-4 bits set per RFC
    /// 4122), `fromString` (canonical form; malformed input
    /// raises `IllegalArgumentException`), the `(long, long)`
    /// constructor, `toString`, the half getters, and
    /// value-based `equals`/`hashCode`/`compareTo`.
    /// `nameUUIDFromBytes` (MD5) is not modelled.
    fn try_invoke_uuid(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        match method.name.as_str() {
            "randomUUID" => {
                let most = self.next_random_u64();
                let least = self.next_random_u64();
                // RFC 4122 version 4 / variant 1 bit layout.
                let most = (most & 0xffff_ffff_ffff_0fff) | 0x4000;
                let least = (least & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
                Some(self.alloc_uuid(most, least))
            }
            "fromString" => {
                let text = self.string_content(*args.first()?)?;
                let parts: Vec<&str> = text.split('-').collect();
                let parsed = (|| {
                    if parts.len() != 5 {
                        return None;
                    }
                    let g = |i: usize| u64::from_str_radix(parts[i], 16).ok();
                    let most = (g(0)? << 32) | (g(1)? << 16) | g(2)?;
                    let least = (g(3)? << 48) | g(4)?;
                    Some((most, least))
                })();
                match parsed {
                    Some((most, least)) => Some(self.alloc_uuid(most, least)),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/IllegalArgumentException;",
                            format!("Invalid UUID string: {text}"),
                        );
                        Some(Value::Obj(0))
                    }
                }
            }
            "<init>" => {
                // (long, long): wide arguments arrive as (lo, hi)
                // register pairs at the HLE boundary.
                let recv = *args.first()?;
                let most = wide_pair(args, 1) as u64;
                let least = wide_pair(args, 3) as u64;
                let slot = self.obj_slot(recv)?;
                self.objects[slot] = HleObject::Uuid(most, least);
                Some(recv)
            }
            "toString" => {
                let (most, least) = self.uuid_halves(*args.first()?)?;
                Some(self.alloc_string(format_uuid(most, least)))
            }
            "getMostSignificantBits" => {
                let (most, _) = self.uuid_halves(*args.first()?)?;
                Some(Value::Wide(most as i64))
            }
            "getLeastSignificantBits" => {
                let (_, least) = self.uuid_halves(*args.first()?)?;
                Some(Value::Wide(least as i64))
            }
            "version" => {
                let (most, _) = self.uuid_halves(*args.first()?)?;
                Some(Value::Int(((most >> 12) & 0xf) as i32))
            }
            "variant" => {
                let (_, least) = self.uuid_halves(*args.first()?)?;
                let v = if least & 0x8000_0000_0000_0000 == 0 {
                    0
                } else if least & 0x4000_0000_0000_0000 == 0 {
                    2
                } else if least & 0x2000_0000_0000_0000 == 0 {
                    6
                } else {
                    7
                };
                Some(Value::Int(v))
            }
            "equals" => {
                let a = self.uuid_halves(*args.first()?);
                let b = args.get(1).and_then(|v| self.uuid_halves(*v));
                Some(Value::Int((a.is_some() && a == b) as i32))
            }
            "hashCode" => {
                let (most, least) = self.uuid_halves(*args.first()?)?;
                let hilo = (most ^ least) as i64;
                Some(Value::Int(((hilo >> 32) as i32) ^ (hilo as i32)))
            }
            "compareTo" => {
                let (am, al) = self.uuid_halves(*args.first()?)?;
                let (bm, bl) = self.uuid_halves(*args.get(1)?)?;
                let ord = (am as i64)
                    .cmp(&(bm as i64))
                    .then_with(|| (al as i64).cmp(&(bl as i64)));
                Some(Value::Int(match ord {
                    std::cmp::Ordering::Less => -1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                }))
            }
            _ => None,
        }
    }

    /// `android.app.PendingIntent` (fork milestone 18): the
    /// static factories hand back a real (inert) PendingIntent
    /// object — apps null-check the result (Kotlin's
    /// `Intrinsics.checkNotNull` in Coffee's
    /// `getPendingIntentForService` threw on the stub's null).
    /// `send`/`cancel` are no-ops: nothing here can deliver a
    /// PendingIntent, and no app in scope observes the send.
    fn try_invoke_pending_intent(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        match method.name.as_str() {
            "getActivity" | "getService" | "getForegroundService" | "getBroadcast"
            | "getActivities" => {
                Some(self.alloc_instance("Landroid/app/PendingIntent;".to_string()))
            }
            "send" | "cancel" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// The actions an `IntentFilter` object subscribes to (fork
    /// milestone 18); empty for anything that is not a filter.
    pub fn intent_filter_actions(&self, v: Value) -> Vec<String> {
        match self.obj_slot(v).map(|s| &self.objects[s]) {
            Some(HleObject::IntentFilter { actions }) => actions.clone(),
            _ => Vec::new(),
        }
    }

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
            // The flag setters are fluent (fork milestone 17):
            // Kotlin chains `Intent(...).addFlags(...)` and
            // null-checks the result. The flags themselves are
            // not modelled (nothing in the runtime routes on
            // them), so `getFlags` answers 0.
            "addFlags" | "setFlags" => Some(recv),
            "getFlags" => Some(Value::Int(0)),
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
        if name == "fromFile" {
            // Uri.fromFile(File) -> "file://" + absolute path
            // (fork milestone 16; Diary builds its WebView base
            // URL from it).
            let f = *args.first()?;
            let path = self.file_path(f).unwrap_or_default();
            let absolute = if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            };
            self.objects
                .push(HleObject::Uri(format!("file://{absolute}")));
            return Some(Value::Obj(self.objects.len() as u32));
        }
        if name == "fromParts" {
            let scheme = args
                .first()
                .and_then(|v| self.string_content(*v))
                .unwrap_or_default();
            let ssp = args
                .get(1)
                .and_then(|v| self.string_content(*v))
                .unwrap_or_default();
            let frag = args
                .get(2)
                .and_then(|v| self.string_content(*v));
            let mut uri = format!("{scheme}:{ssp}");
            if let Some(f) = frag {
                uri.push('#');
                uri.push_str(&f);
            }
            self.objects.push(HleObject::Uri(uri));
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
        // `Class.forName(...)` is static: its first argument is
        // the class-name String, not a Class object (fork
        // milestone 16). Resolution is honest — a name the DEX
        // and the framework do not provide raises a catchable
        // `ClassNotFoundException` (see `class_for_name`).
        if method.name == "forName" {
            let name = self.string_content(*args.first()?)?;
            return Some(self.class_for_name(&name));
        }
        let recv = *args.first()?;
        let desc = self.class_descriptor(recv)?;
        match method.name.as_str() {
            // `Class` does not override equals/hashCode: they are
            // Object's identity semantics, which — Class objects
            // being canonical per descriptor (see `class_cache`)
            // — reduce to descriptor equality here (fork
            // milestone 18). The generic stub's constant false
            // broke Kotlin's `Intrinsics.areEqual(clazz, clazz)`
            // inside AndroidX's InitializerViewModelFactory.
            "equals" => {
                let other = *args.get(1)?;
                let eq = self
                    .class_descriptor(other)
                    .map(|d| d == desc)
                    .unwrap_or(false);
                Some(Value::Int(eq as i32))
            }
            "hashCode" => Some(Value::Int(
                self.obj_slot(recv).map(|s| s as i32 + 1).unwrap_or(0),
            )),
            "getName" => Some(self.alloc_string(dotted_name(&desc))),
            // The app class loader (fork milestone 16): a real
            // handle whose loadClass resolves like forName.
            "getClassLoader" => Some(self.app_class_loader()),
            // Classpath resources (fork milestone 19): a leading
            // '/' makes the name absolute; otherwise it resolves
            // against the class's own package, per the Javadoc.
            // uhabits' MigrationHelper reads its migration SQL
            // exactly this way (`/migrations/09.sql`).
            "getResourceAsStream" => {
                let raw = self.string_content(*args.get(1)?)?;
                let path = if let Some(abs) = raw.strip_prefix('/') {
                    abs.to_string()
                } else {
                    let pkg = desc
                        .trim_start_matches('L')
                        .trim_end_matches(';')
                        .rsplit_once('/')
                        .map(|(p, _)| p.to_string())
                        .unwrap_or_default();
                    if pkg.is_empty() {
                        raw.clone()
                    } else {
                        format!("{pkg}/{raw}")
                    }
                };
                Some(self.open_classpath_resource(&path))
            }
            "getSimpleName" => {
                let dotted = dotted_name(&desc);
                let simple = dotted
                    .rsplit(['.', '$'])
                    .next()
                    .unwrap_or(&dotted)
                    .to_string();
                Some(self.alloc_string(simple))
            }
            // Fork milestone 16: ViewModelProvider rejects a
            // class whose canonical name is null ("Local and
            // anonymous classes can not be ViewModels") — the
            // stubbed null made *every* class look anonymous.
            // Canonical names nest with '.' instead of '$';
            // anonymous classes (a trailing all-digits `$N`
            // segment) genuinely have none.
            "getCanonicalName" => {
                if is_anonymous_class(&desc) {
                    return Some(Value::Obj(0));
                }
                let canonical = dotted_name(&desc).replace('$', ".");
                Some(self.alloc_string(canonical))
            }
            "isAnonymousClass" => {
                Some(Value::Int(is_anonymous_class(&desc) as i32))
            }
            // Reflection method lookup (fork milestone 17):
            // resolved against the framework methods the host
            // models (see `framework_reflect_method`). Anything
            // else keeps the long-standing stub answer (null) —
            // full reflection over DEX classes is not modelled,
            // and callers that probe optionally (AndroidX's
            // ViewUtils) treat a found method as authoritative.
            // `getEnumConstants` (fork milestone 17): the
            // class's constants in ordinal order, or null when
            // the class is not an enum (or has not initialised
            // yet — the JDK answers the real array only after
            // the constants exist).
            "getEnumConstants" => {
                let target = self.class_descriptor(recv)?;
                let universe = self.enum_universe(&target);
                if universe.is_empty() {
                    Some(Value::Obj(0))
                } else {
                    Some(self.alloc_array_elems_typed(universe, Some(target)))
                }
            }
            "isEnum" => {
                let target = self.class_descriptor(recv)?;
                Some(Value::Int(!self.enum_universe(&target).is_empty() as i32))
            }
            "getMethod" | "getDeclaredMethod" => {
                let declared_only = method.name == "getDeclaredMethod";
                let name = self.string_content(*args.get(1)?)?;
                let params = self.class_array_descriptors(*args.get(2)?);
                // DEX-implemented methods first (fork milestone
                // 19): the loaded DEX's own table, walking the
                // superclass chain for the non-declared form.
                let mut cur = Some(desc.clone());
                while let Some(c) = cur {
                    if let Some(infos) = self.dex_methods.get(&c).cloned() {
                        if let Some(info) = infos.iter().find(|m| {
                            m.name == name
                                && m.params == params
                                && (declared_only || m.access_flags & 0x1 != 0)
                        }) {
                            self.objects.push(HleObject::ReflectMethod {
                                class: c.clone(),
                                name: info.name.clone(),
                                params: info.params.clone(),
                                accessible: false,
                                method_idx: info.method_idx,
                                ret: info.ret.clone(),
                                access_flags: info.access_flags,
                            });
                            return Some(Value::Obj(self.objects.len() as u32));
                        }
                    }
                    if declared_only {
                        break;
                    }
                    cur = self.dex_parents.get(&c).cloned();
                }
                match framework_reflect_method(&desc, &name, &params) {
                    Some((declaring, params, ret)) => {
                        self.objects.push(HleObject::ReflectMethod {
                            class: declaring.to_string(),
                            name,
                            params,
                            accessible: false,
                            method_idx: 0,
                            ret: ret.to_string(),
                            access_flags: 0x1,
                        });
                        Some(Value::Obj(self.objects.len() as u32))
                    }
                    None => Some(Value::Obj(0)),
                }
            }
            "getMethods" | "getDeclaredMethods" => {
                let declared_only = method.name == "getDeclaredMethods";
                let mut elems = Vec::new();
                let mut cur = Some(desc.clone());
                while let Some(c) = cur {
                    if let Some(infos) = self.dex_methods.get(&c).cloned() {
                        for info in &infos {
                            if info.name == "<init>" || info.name == "<clinit>" {
                                continue;
                            }
                            if !declared_only && info.access_flags & 0x1 == 0 {
                                continue;
                            }
                            self.objects.push(HleObject::ReflectMethod {
                                class: c.clone(),
                                name: info.name.clone(),
                                params: info.params.clone(),
                                accessible: false,
                                method_idx: info.method_idx,
                                ret: info.ret.clone(),
                                access_flags: info.access_flags,
                            });
                            elems.push(Value::Obj(self.objects.len() as u32));
                        }
                    }
                    if declared_only {
                        break;
                    }
                    cur = self.dex_parents.get(&c).cloned();
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/reflect/Method;".to_string()),
                ))
            }
            // Constructor reflection over DEX classes (fork
            // milestone 18): resolved against the constructors
            // the DEX actually declares (`dex_constructors`,
            // filled by `Vm::new`). A miss raises a catchable
            // `NoSuchMethodException`, exactly as ART does —
            // the previous behaviour (falling through to the
            // generic stub, which answers null for object
            // returns) is what NPE'd AndroidX's
            // `PreferenceInflater.createItem` on
            // `Constructor.setAccessible`. `getConstructor`
            // sees only public constructors;
            // `getDeclaredConstructor` sees them all.
            "getConstructor" | "getDeclaredConstructor" => {
                let declared_only = method.name == "getDeclaredConstructor";
                let params = self.class_array_descriptors(*args.get(1)?);
                let found = self
                    .dex_constructors
                    .get(&desc)
                    .and_then(|ctors| {
                        ctors.iter().find(|(p, public)| {
                            *p == params && (declared_only || *public)
                        })
                    })
                    .map(|(p, _)| p.clone());
                match found {
                    Some(params) => {
                        self.objects.push(HleObject::ReflectConstructor {
                            class: desc.clone(),
                            params,
                            accessible: false,
                        });
                        Some(Value::Obj(self.objects.len() as u32))
                    }
                    None => {
                        self.raise_exception(
                            "Ljava/lang/NoSuchMethodException;",
                            format!(
                                "{}<init>({})",
                                dotted_name(&desc),
                                params.join(",")
                            ),
                        );
                        Some(Value::Obj(0))
                    }
                }
            }
            "getConstructors" | "getDeclaredConstructors" => {
                let declared_only = method.name == "getDeclaredConstructors";
                let ctors = self
                    .dex_constructors
                    .get(&desc)
                    .cloned()
                    .unwrap_or_default();
                let mut elems = Vec::new();
                for (params, public) in ctors {
                    if !declared_only && !public {
                        continue;
                    }
                    self.objects.push(HleObject::ReflectConstructor {
                        class: desc.clone(),
                        params,
                        accessible: false,
                    });
                    elems.push(Value::Obj(self.objects.len() as u32));
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/reflect/Constructor;".to_string()),
                ))
            }
            "isMemberClass" => Some(Value::Int(
                (desc.contains('$') && !is_anonymous_class(&desc)) as i32,
            )),
            // Field reflection over DEX classes (fork milestone
            // 19): `getDeclaredFields` returns every field the
            // class declares (from `dex_fields`, filled by
            // `Vm::new`); `getFields` walks the superclass chain
            // keeping public fields, subclass first, shadowed
            // names dropped. Classes the DEX does not define
            // answer empty arrays (framework fields are not
            // tabulated). `getField`/`getDeclaredField` raise a
            // catchable `NoSuchFieldException` on a miss, as ART
            // does.
            "getDeclaredFields" => {
                let infos = self
                    .dex_fields
                    .get(&desc)
                    .cloned()
                    .unwrap_or_default();
                let mut elems = Vec::with_capacity(infos.len());
                for info in &infos {
                    elems.push(self.reflect_field(&desc, info));
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/reflect/Field;".to_string()),
                ))
            }
            "getFields" => {
                let mut elems = Vec::new();
                let mut seen: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut cur = Some(desc.clone());
                while let Some(c) = cur {
                    if let Some(infos) = self.dex_fields.get(&c).cloned() {
                        for info in &infos {
                            if info.access_flags & 0x1 != 0
                                && seen.insert(info.name.clone())
                            {
                                elems.push(self.reflect_field(&c, info));
                            }
                        }
                    }
                    cur = self.dex_parents.get(&c).cloned();
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/reflect/Field;".to_string()),
                ))
            }
            "getDeclaredField" | "getField" => {
                let declared_only = method.name == "getDeclaredField";
                let wanted = self.string_content(*args.get(1)?)?;
                let mut found: Option<Value> = None;
                let mut cur = Some(desc.clone());
                while let Some(c) = cur {
                    if let Some(infos) = self.dex_fields.get(&c).cloned() {
                        if let Some(info) = infos.iter().find(|f| {
                            f.name == wanted && (declared_only || f.access_flags & 0x1 != 0)
                        }) {
                            found = Some(self.reflect_field(&c, info));
                            break;
                        }
                    }
                    if declared_only {
                        break;
                    }
                    cur = self.dex_parents.get(&c).cloned();
                }
                match found {
                    Some(v) => Some(v),
                    None => {
                        self.raise_exception(
                            "Ljava/lang/NoSuchFieldException;",
                            format!("{}: {}", dotted_name(&desc), wanted),
                        );
                        Some(Value::Obj(0))
                    }
                }
            }
            // Class-level annotations (fork milestone 19):
            // `@Table` and friends on the class itself, behind
            // `Repository.getTableName` and similar reflective
            // readers.
            "getAnnotations" | "getDeclaredAnnotations" => {
                let anns = self
                    .class_annotations
                    .get(&desc)
                    .cloned()
                    .unwrap_or_default();
                let mut elems = Vec::new();
                for ann in &anns {
                    elems.push(self.reflect_annotation(ann));
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/annotation/Annotation;".to_string()),
                ))
            }
            "getAnnotation" | "getDeclaredAnnotation" => {
                let want = self.class_descriptor(*args.get(1)?)?;
                let found = self
                    .class_annotations
                    .get(&desc)
                    .and_then(|anns| {
                        anns.iter().find(|a| a.type_desc == want).cloned()
                    });
                match found {
                    Some(ann) => Some(self.reflect_annotation(&ann)),
                    None => Some(Value::Obj(0)),
                }
            }
            "isAnnotationPresent" => {
                let want = self.class_descriptor(*args.get(1)?)?;
                let present = self
                    .class_annotations
                    .get(&desc)
                    .map(|anns| anns.iter().any(|a| a.type_desc == want))
                    .unwrap_or(false);
                Some(Value::Int(present as i32))
            }
            // `Class.getModifiers()` (fork milestone 18): the
            // DEX-recorded flags (InnerClasses annotation first,
            // class def second — see `HleHost::dex_modifiers`).
            // Classes the DEX does not define are framework
            // classes, whose flags the host does not tabulate;
            // they answer public (0x1), plus abstract+final for
            // arrays and primitives, which is ART's shape for
            // those. AndroidX's fragment check
            // (`Modifier.isPublic`/`isStatic` in
            // `FragmentTransaction.doAddOp`) is the consumer
            // that made this load-bearing.
            "getModifiers" => {
                let target = self.class_descriptor(recv)?;
                let mods = if target.starts_with('[')
                    || (target.len() == 1 && "VZBCSIJFD".contains(target.as_str()))
                {
                    0x0411 // public | abstract | final
                } else {
                    self.dex_modifiers
                        .get(&target)
                        .copied()
                        .unwrap_or(0x0001)
                };
                Some(Value::Int(mods as i32))
            }
            "isArray" => Some(Value::Int(desc.starts_with('[') as i32)),
            "isPrimitive" => Some(Value::Int(
                (desc.len() == 1 && "VZBCSIJFD".contains(desc.as_str())) as i32,
            )),
            // The class's package (fork milestone 16): derived
            // from the descriptor — the dotted name minus its
            // last segment. The default package yields a null
            // Package in ART; every app class has one.
            "getPackage" => {
                let dotted = dotted_name(&desc);
                match dotted.rfind('.') {
                    Some(i) => {
                        self.objects.push(HleObject::Package(dotted[..i].to_string()));
                        Some(Value::Obj(self.objects.len() as u32))
                    }
                    None => Some(Value::Obj(0)),
                }
            }
            _ => None,
        }
    }

    /// The descriptors named by a `Class[]` argument (fork
    /// milestone 17): the parameter-types array of a reflective
    /// lookup. A null array (the common no-arg call shape at the
    /// DEX level passes an empty array, but be lenient) reads as
    /// no parameters.
    fn class_array_descriptors(&self, v: Value) -> Vec<String> {
        let Some(slot) = self.obj_slot(v) else {
            return Vec::new();
        };
        match &self.objects[slot] {
            HleObject::Array { elems, .. } => elems
                .iter()
                .filter_map(|e| self.class_descriptor(*e))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `java.lang.reflect.Method` handles (fork milestone 17):
    /// the small surface AndroidX's reflective probes use —
    /// `isAccessible` / `setAccessible`, `getName`,
    /// `getDeclaringClass`, and `invoke`. Invocation dispatches
    /// to the host's model of the framework method; the methods
    /// in the table are internal-state-only on a real device
    /// (the decor fits-system-windows flag), so a no-op invoke
    /// is the honest observable behaviour here.
    // ---------- java.util.stream / Optional (fork milestone 19) ----------

    fn alloc_stream(&mut self, elems: Vec<Value>, ops: Vec<StreamOp>) -> Value {
        self.objects.push(HleObject::Stream { elems, ops });
        Value::Obj(self.objects.len() as u32)
    }

    pub(crate) fn alloc_optional(&mut self, v: Option<Value>) -> Value {
        self.objects.push(HleObject::OptionalVal(v));
        Value::Obj(self.objects.len() as u32)
    }

    pub(crate) fn stream_parts(&self, v: Value) -> Option<(Vec<Value>, Vec<StreamOp>)> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Stream { elems, ops } => Some((elems.clone(), ops.clone())),
            _ => None,
        }
    }

    pub(crate) fn is_host_collector(&self, v: Value) -> Option<HostCollector> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::StreamCollector(c) => Some(c.clone()),
            _ => None,
        }
    }

    /// Whether a pipeline contains a stage only the VM can
    /// apply (a DEX function object).
    fn stream_ops_need_vm(ops: &[StreamOp]) -> bool {
        ops.iter().any(|op| {
            matches!(
                op,
                StreamOp::Map(_)
                    | StreamOp::Filter(_)
                    | StreamOp::FlatMap(_)
                    | StreamOp::Peek(_)
                    | StreamOp::Sorted(Some(_))
            )
        })
    }

    /// Apply the host-evaluable stages of a pipeline. Returns
    /// `None` when a stage needs the VM (a function object).
    pub(crate) fn apply_host_stream_ops(
        &self,
        elems: Vec<Value>,
        ops: &[StreamOp],
    ) -> Option<Vec<Value>> {
        let mut out = elems;
        for op in ops {
            match op {
                StreamOp::Distinct => {
                    let mut seen: Vec<Value> = Vec::new();
                    out.retain(|v| {
                        if seen.iter().any(|s| self.values_equal(*s, *v)) {
                            false
                        } else {
                            seen.push(*v);
                            true
                        }
                    });
                }
                StreamOp::Sorted(None) => {
                    out.sort_by(|a, b| self.natural_cmp(*a, *b));
                }
                StreamOp::Skip(n) => {
                    let n = (*n).max(0) as usize;
                    out = out.into_iter().skip(n).collect();
                }
                StreamOp::Limit(n) => {
                    let n = (*n).max(0) as usize;
                    out.truncate(n);
                }
                _ => return None,
            }
        }
        Some(out)
    }

    /// Finish a host `Collector` over materialised elements.
    pub(crate) fn finish_host_collect(
        &mut self,
        collector: &HostCollector,
        elems: Vec<Value>,
    ) -> Option<Value> {
        match collector {
            HostCollector::ToList => Some(self.alloc_list_snapshot(elems)),
            HostCollector::ToSet => {
                let mut uniq: Vec<Value> = Vec::new();
                for e in elems {
                    if !uniq.iter().any(|u| self.values_equal(*u, e)) {
                        uniq.push(e);
                    }
                }
                self.objects.push(HleObject::LinkedHashSet(uniq));
                Some(Value::Obj(self.objects.len() as u32))
            }
            HostCollector::Joining {
                delimiter,
                prefix,
                suffix,
            } => {
                let parts: Vec<String> = elems
                    .iter()
                    .map(|v| match v {
                        Value::Obj(0) => "null".to_string(),
                        _ => self.value_of_string(*v),
                    })
                    .collect();
                Some(self.alloc_string(format!(
                    "{}{}{}",
                    prefix,
                    parts.join(delimiter),
                    suffix
                )))
            }
            HostCollector::Counting => Some(Value::Wide(elems.len() as i64)),
        }
    }

    /// `java.util.TimeZone` (fork milestone 19): every zone is
    /// modelled as UTC-like (raw offset 0, no daylight saving),
    /// so `getDefault()` never returns the null that Kotlin's
    /// null-checks reject. Zone IDs are carried verbatim.
    fn try_invoke_time_zone(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        if method.class == "Ljava/util/TimeZone;" {
            match name {
                "getDefault" => {
                    self.objects.push(HleObject::TimeZone {
                        id: "UTC".to_string(),
                    });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "getTimeZone" => {
                    let id = self
                        .string_content(*args.first()?)
                        .unwrap_or_else(|| "UTC".to_string());
                    self.objects.push(HleObject::TimeZone { id });
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "getAvailableIDs" => {
                    let utc = self.alloc_string("UTC".to_string());
                    return Some(self.alloc_array_elems_typed(
                        vec![utc],
                        Some("Ljava/lang/String;".to_string()),
                    ));
                }
                "setDefault" => return Some(Value::Int(0)),
                _ => {}
            }
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let HleObject::TimeZone { id } = &self.objects[slot] else {
            return None;
        };
        let id = id.clone();
        match name {
            "getID" => Some(self.alloc_string(id)),
            "getRawOffset" => Some(Value::Int(0)),
            "getOffset" => Some(Value::Int(0)),
            "useDaylightTime" | "observesDaylightTime" | "inDaylightTime" => {
                Some(Value::Int(0))
            }
            "getDSTSavings" => Some(Value::Int(0)),
            "getDisplayName" => Some(self.alloc_string(id)),
            "setID" => {
                let new_id = self
                    .string_content(*args.get(1)?)
                    .unwrap_or_else(|| "UTC".to_string());
                if let HleObject::TimeZone { id } = &mut self.objects[slot] {
                    *id = new_id;
                }
                Some(Value::Int(0))
            }
            "clone" => {
                self.objects.push(HleObject::TimeZone { id });
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        }
    }

    /// The `java.util.concurrent.atomic` scalar family (fork
    /// milestone 19): constructors morph the freshly allocated
    /// instance into the atomic variant, and the operations run
    /// with real single-threaded CAS semantics (this VM is
    /// single-threaded, so CAS is exact). The function-taking
    /// operations (`getAndUpdate`, `accumulateAndGet`, …) are
    /// not modelled and fall through.
    fn try_invoke_atomic(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let kind = match method.class.as_str() {
            "Ljava/util/concurrent/atomic/AtomicInteger;" => 0,
            "Ljava/util/concurrent/atomic/AtomicLong;" => 1,
            "Ljava/util/concurrent/atomic/AtomicBoolean;" => 2,
            "Ljava/util/concurrent/atomic/AtomicReference;" => 3,
            _ => return None,
        };
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let name = method.name.as_str();
        if name == "<init>" {
            let initial = match kind {
                0 => HleObject::AtomicInt(
                    args.get(1).map(|v| v.as_int()).unwrap_or(0),
                ),
                1 => HleObject::AtomicLong(wide_pair(args, 1)),
                2 => HleObject::AtomicBool(
                    args.get(1).map(|v| v.as_int()).unwrap_or(0) != 0,
                ),
                _ => HleObject::AtomicRef(
                    args.get(1).copied().unwrap_or(Value::Obj(0)),
                ),
            };
            self.objects[slot] = initial;
            return Some(Value::Int(0));
        }
        // An atomic whose <init> was stubbed (or a subclass
        // instance) still behaves as its default value.
        let morph = match (&self.objects[slot], kind) {
            (HleObject::AtomicInt(_), 0)
            | (HleObject::AtomicLong(_), 1)
            | (HleObject::AtomicBool(_), 2)
            | (HleObject::AtomicRef(_), 3) => None,
            _ => Some(match kind {
                0 => HleObject::AtomicInt(0),
                1 => HleObject::AtomicLong(0),
                2 => HleObject::AtomicBool(false),
                _ => HleObject::AtomicRef(Value::Obj(0)),
            }),
        };
        if let Some(m) = morph {
            self.objects[slot] = m;
        }
        if name == "toString" {
            let text = match &self.objects[slot] {
                HleObject::AtomicInt(n) => n.to_string(),
                HleObject::AtomicLong(n) => n.to_string(),
                HleObject::AtomicBool(b) => b.to_string(),
                HleObject::AtomicRef(v) => self.value_of_string(*v),
                _ => return None,
            };
            return Some(self.alloc_string(text));
        }
        match &mut self.objects[slot] {
            HleObject::AtomicInt(cur) => {
                let expect = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                let update = args.get(2).map(|v| v.as_int()).unwrap_or(0);
                match name {
                    "get" | "intValue" => Some(Value::Int(*cur)),
                    "longValue" => Some(Value::Wide(*cur as i64)),
                    "set" | "lazySet" => {
                        *cur = expect;
                        Some(Value::Int(0))
                    }
                    "getAndSet" => {
                        let old = *cur;
                        *cur = expect;
                        Some(Value::Int(old))
                    }
                    "compareAndSet" | "weakCompareAndSet"
                    | "compareAndSetPlain" | "weakCompareAndSetPlain" => {
                        if *cur == expect {
                            *cur = update;
                            Some(Value::Int(1))
                        } else {
                            Some(Value::Int(0))
                        }
                    }
                    "getAndIncrement" => {
                        let old = *cur;
                        *cur = old.wrapping_add(1);
                        Some(Value::Int(old))
                    }
                    "getAndDecrement" => {
                        let old = *cur;
                        *cur = old.wrapping_sub(1);
                        Some(Value::Int(old))
                    }
                    "incrementAndGet" => {
                        *cur = cur.wrapping_add(1);
                        Some(Value::Int(*cur))
                    }
                    "decrementAndGet" => {
                        *cur = cur.wrapping_sub(1);
                        Some(Value::Int(*cur))
                    }
                    "getAndAdd" => {
                        let old = *cur;
                        *cur = old.wrapping_add(expect);
                        Some(Value::Int(old))
                    }
                    "addAndGet" => {
                        *cur = cur.wrapping_add(expect);
                        Some(Value::Int(*cur))
                    }
                    _ => None,
                }
            }
            HleObject::AtomicLong(cur) => {
                let expect = wide_pair(args, 1);
                let update = wide_pair(args, 3);
                match name {
                    "get" | "longValue" => Some(Value::Wide(*cur)),
                    "intValue" => Some(Value::Int(*cur as i32)),
                    "set" | "lazySet" => {
                        *cur = expect;
                        Some(Value::Int(0))
                    }
                    "getAndSet" => {
                        let old = *cur;
                        *cur = expect;
                        Some(Value::Wide(old))
                    }
                    "compareAndSet" | "weakCompareAndSet"
                    | "compareAndSetPlain" | "weakCompareAndSetPlain" => {
                        if *cur == expect {
                            *cur = update;
                            Some(Value::Int(1))
                        } else {
                            Some(Value::Int(0))
                        }
                    }
                    "getAndIncrement" => {
                        let old = *cur;
                        *cur = old.wrapping_add(1);
                        Some(Value::Wide(old))
                    }
                    "getAndDecrement" => {
                        let old = *cur;
                        *cur = old.wrapping_sub(1);
                        Some(Value::Wide(old))
                    }
                    "incrementAndGet" => {
                        *cur = cur.wrapping_add(1);
                        Some(Value::Wide(*cur))
                    }
                    "decrementAndGet" => {
                        *cur = cur.wrapping_sub(1);
                        Some(Value::Wide(*cur))
                    }
                    "getAndAdd" => {
                        let old = *cur;
                        *cur = old.wrapping_add(expect);
                        Some(Value::Wide(old))
                    }
                    "addAndGet" => {
                        *cur = cur.wrapping_add(expect);
                        Some(Value::Wide(*cur))
                    }
                    _ => None,
                }
            }
            HleObject::AtomicBool(cur) => {
                let expect = args.get(1).map(|v| v.as_int()).unwrap_or(0) != 0;
                let update = args.get(2).map(|v| v.as_int()).unwrap_or(0) != 0;
                match name {
                    "get" | "booleanValue" => Some(Value::Int(*cur as i32)),
                    "set" | "lazySet" => {
                        *cur = expect;
                        Some(Value::Int(0))
                    }
                    "getAndSet" => {
                        let old = *cur;
                        *cur = expect;
                        Some(Value::Int(old as i32))
                    }
                    "compareAndSet" | "weakCompareAndSet"
                    | "compareAndSetPlain" | "weakCompareAndSetPlain" => {
                        if *cur == expect {
                            *cur = update;
                            Some(Value::Int(1))
                        } else {
                            Some(Value::Int(0))
                        }
                    }
                    _ => None,
                }
            }
            HleObject::AtomicRef(cur) => {
                let expect = args.get(1).copied().unwrap_or(Value::Obj(0));
                let update = args.get(2).copied().unwrap_or(Value::Obj(0));
                match name {
                    "get" => Some(*cur),
                    "set" | "lazySet" => {
                        *cur = expect;
                        Some(Value::Int(0))
                    }
                    "getAndSet" => {
                        let old = *cur;
                        *cur = expect;
                        Some(old)
                    }
                    "compareAndSet" | "weakCompareAndSet"
                    | "compareAndSetPlain" | "weakCompareAndSetPlain" => {
                        if *cur == expect {
                            *cur = update;
                            Some(Value::Int(1))
                        } else {
                            Some(Value::Int(0))
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The `java.util.concurrent.atomic.*FieldUpdater` family
    /// (fork milestone 19): `newUpdater` resolves the named
    /// field against the DEX field table, and the operations
    /// read/write the target object's instance storage through
    /// the same helpers field reflection uses. kotlinx-
    /// coroutines' `JobSupport` gates parent-handle wiring on
    /// these updaters, so a null updater was fatal there.
    fn try_invoke_field_updater(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let kind: u8 = match method.class.as_str() {
            "Ljava/util/concurrent/atomic/AtomicReferenceFieldUpdater;" => 0,
            "Ljava/util/concurrent/atomic/AtomicIntegerFieldUpdater;" => 1,
            "Ljava/util/concurrent/atomic/AtomicLongFieldUpdater;" => 2,
            _ => {
                // Instance calls route by receiver kind below.
                let recv = *args.first()?;
                let slot = self.obj_slot(recv)?;
                match &self.objects[slot] {
                    HleObject::FieldUpdater { kind, .. } => *kind,
                    _ => return None,
                }
            }
        };
        let name = method.name.as_str();
        if name == "newUpdater" {
            // (Class, [Class,] String): the class and field name
            // are the first and last arguments in every form.
            let class = self.class_descriptor(*args.first()?)?;
            let field_name = self.string_content(*args.last()?)?;
            let (field_idx, type_desc) = self
                .dex_fields
                .get(&class)
                .and_then(|infos| {
                    infos.iter().find(|i| i.name == field_name).map(|i| {
                        (Some(i.field_idx), i.type_desc.clone())
                    })
                })
                .unwrap_or((
                    None,
                    match kind {
                        1 => "I".to_string(),
                        2 => "J".to_string(),
                        _ => "Ljava/lang/Object;".to_string(),
                    },
                ));
            self.objects.push(HleObject::FieldUpdater {
                field_idx,
                type_desc,
                kind,
            });
            return Some(Value::Obj(self.objects.len() as u32));
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let HleObject::FieldUpdater {
            field_idx,
            type_desc,
            ..
        } = &self.objects[slot]
        else {
            return None;
        };
        let (field_idx, type_desc) = (*field_idx, type_desc.clone());
        let Some(field_idx) = field_idx else {
            // Unresolvable field: answer defaults rather than
            // faulting (the updater's class metadata was not in
            // the DEX — a framework class's field).
            return match name {
                "get" | "getAndSet" => Some(match kind {
                    2 => Value::Wide(0),
                    1 => Value::Int(0),
                    _ => Value::Obj(0),
                }),
                "compareAndSet" | "weakCompareAndSet" => Some(Value::Int(1)),
                _ => Some(Value::Int(0)),
            };
        };
        let target = *args.get(1)?;
        match name {
            "get" => Some(self.reflect_read(field_idx, false, &type_desc, target)),
            "set" | "lazySet" => {
                let v = match kind {
                    2 => Value::Wide(wide_pair(args, 2)),
                    _ => *args.get(2)?,
                };
                self.reflect_write(field_idx, false, target, v);
                Some(Value::Int(0))
            }
            "compareAndSet" | "weakCompareAndSet" => {
                let cur = self.reflect_read(field_idx, false, &type_desc, target);
                let (expect, update) = match kind {
                    2 => (
                        Value::Wide(wide_pair(args, 2)),
                        Value::Wide(wide_pair(args, 4)),
                    ),
                    _ => (*args.get(2)?, *args.get(3)?),
                };
                if cur == expect {
                    self.reflect_write(field_idx, false, target, update);
                    Some(Value::Int(1))
                } else {
                    Some(Value::Int(0))
                }
            }
            "getAndSet" => {
                let cur = self.reflect_read(field_idx, false, &type_desc, target);
                let v = match kind {
                    2 => Value::Wide(wide_pair(args, 2)),
                    _ => *args.get(2)?,
                };
                self.reflect_write(field_idx, false, target, v);
                Some(cur)
            }
            "getAndIncrement" | "getAndDecrement" | "incrementAndGet"
            | "decrementAndGet" | "getAndAdd" | "addAndGet" => {
                let cur = self.reflect_read(field_idx, false, &type_desc, target);
                let delta = match name {
                    "getAndIncrement" | "incrementAndGet" => 1,
                    "getAndDecrement" | "decrementAndGet" => -1,
                    _ => match kind {
                        2 => wide_pair(args, 2),
                        _ => args.get(2).map(|v| v.as_int() as i64).unwrap_or(0),
                    },
                };
                let (old, new) = match kind {
                    2 => {
                        let o = match cur {
                            Value::Wide(w) => w,
                            v => v.as_int() as i64,
                        };
                        (Value::Wide(o), Value::Wide(o.wrapping_add(delta)))
                    }
                    _ => {
                        let o = cur.as_int();
                        (
                            Value::Int(o),
                            Value::Int(o.wrapping_add(delta as i32)),
                        )
                    }
                };
                self.reflect_write(field_idx, false, target, new);
                Some(if name.starts_with("get") { old } else { new })
            }
            _ => None,
        }
    }

    /// `android.graphics.Typeface` (fork milestone 19): the
    /// factories answer real Typeface objects carrying style
    /// bits; there is no glyph rasterisation behind them.
    fn try_invoke_typeface(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        if method.class != "Landroid/graphics/Typeface;" {
            // Instance calls route by receiver kind.
            let recv = *args.first()?;
            let slot = self.obj_slot(recv)?;
            if !matches!(self.objects[slot], HleObject::Typeface { .. }) {
                return None;
            }
        }
        let name = method.name.as_str();
        match name {
            "createFromAsset" | "createFromFile" => {
                self.objects.push(HleObject::Typeface { style: 0 });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "create" => {
                // create(String, int) / create(Typeface, int):
                // the style is the last argument in both forms.
                let style = args.last().map(|v| v.as_int()).unwrap_or(0);
                self.objects.push(HleObject::Typeface { style });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "defaultFromStyle" => {
                let style = args.first().map(|v| v.as_int()).unwrap_or(0);
                self.objects.push(HleObject::Typeface { style });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "getStyle" => {
                let recv = *args.first()?;
                match &self.objects[self.obj_slot(recv)?] {
                    HleObject::Typeface { style } => Some(Value::Int(*style)),
                    _ => None,
                }
            }
            "isBold" | "isItalic" => {
                let recv = *args.first()?;
                match &self.objects[self.obj_slot(recv)?] {
                    HleObject::Typeface { style } => {
                        let bit = if name == "isBold" { 1 } else { 2 };
                        Some(Value::Int((*style & bit != 0) as i32))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `android.animation` (fork milestone 19): animator
    /// factories answer real animator objects; playback never
    /// progresses (no frame clock), so listeners never fire and
    /// `isRunning` stays false — construction-time wiring is
    /// what apps like uhabits' charts depend on.
    fn try_invoke_animator(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let class = method.class.as_str();
        let is_animator_class = matches!(
            class,
            "Landroid/animation/ValueAnimator;"
                | "Landroid/animation/ObjectAnimator;"
                | "Landroid/animation/AnimatorSet;"
                | "Landroid/animation/Animator;"
        );
        if !is_animator_class {
            let recv = *args.first()?;
            let slot = self.obj_slot(recv)?;
            if !matches!(self.objects[slot], HleObject::Animator { .. }) {
                return None;
            }
        }
        let name = method.name.as_str();
        match name {
            "ofFloat" | "ofInt" | "ofObject" | "ofArgb" | "ofPropertyValuesHolder" => {
                let cls = if class == "Landroid/animation/Animator;" {
                    "Landroid/animation/ValueAnimator;".to_string()
                } else {
                    class.to_string()
                };
                self.objects.push(HleObject::Animator { class: cls });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "<init>" => {
                let recv = *args.first()?;
                if self.convert_fresh_instance(
                    recv,
                    HleObject::Animator {
                        class: class.to_string(),
                    },
                ) {
                    return Some(Value::Int(0));
                }
                None
            }
            "start" | "cancel" | "end" | "pause" | "resume" | "reverse"
            | "addUpdateListener" | "removeUpdateListener" | "addListener"
            | "removeListener" | "removeAllListeners" | "removeAllUpdateListeners"
            | "addPauseListener" | "removePauseListener" | "setTarget"
            | "setFloatValues" | "setIntValues" | "setObjectValues"
            | "setValues" | "setEvaluator" | "setKeyframes" | "play"
            | "playTogether" | "playSequentially" | "setupStartValues"
            | "setupEndValues" => Some(Value::Int(0)),
            "setDuration" | "setStartDelay" => {
                let recv = *args.first()?;
                Some(recv)
            }
            "getDuration" | "getStartDelay" => Some(Value::Wide(0)),
            "setInterpolator" | "setRepeatCount" | "setRepeatMode"
            | "setCurrentFraction" | "setCurrentPlayTime" => Some(Value::Int(0)),
            "getCurrentPlayTime" => Some(Value::Wide(0)),
            "isRunning" | "isStarted" | "isPaused" => Some(Value::Int(0)),
            "getAnimatedValue" | "getAnimatedFraction" => {
                Some(Value::Int(0))
            }
            "getInterpolator" => Some(Value::Obj(0)),
            "clone" => {
                let recv = *args.first()?;
                let cls = match &self.objects[self.obj_slot(recv)?] {
                    HleObject::Animator { class } => class.clone(),
                    _ => return None,
                };
                self.objects.push(HleObject::Animator { class: cls });
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        }
    }

    /// `android.view.WindowInsetsController` (fork milestone
    /// 19): every call is a no-op — there is no system UI whose
    /// bars could be shown, hidden or styled.
    fn try_invoke_insets_controller(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::WindowInsetsController) {
            return None;
        }
        match method.name.as_str() {
            "getSystemBarsBehavior" | "getSystemBarsAppearance" => {
                Some(Value::Int(0))
            }
            _ => Some(Value::Int(0)),
        }
    }

    /// `java.util.stream` + `java.util.Optional` (fork milestone
    /// 19). Pipelines are recorded as (source elements, stages);
    /// function-free pipelines evaluate in the host, everything
    /// else is handed to the VM through
    /// `pending_stream_terminal`, which can call the DEX
    /// function objects (lambdas, method references, collector
    /// implementations like commons-lang3's `LangCollectors`)
    /// synchronously. `IntStream`/`LongStream`/`DoubleStream`
    /// and `Spliterator` plumbing are not modelled.
    fn try_invoke_stream(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let class = method.class.as_str();
        // ---- statics and factories ----
        match (class, name) {
            ("Ljava/util/stream/Stream;", "of") => {
                let first = *args.first()?;
                let elems = if method
                    .proto
                    .parameters
                    .first()
                    .map(|p| p.starts_with('['))
                    .unwrap_or(false)
                {
                    self.array_elems(first)
                } else {
                    vec![first]
                };
                return Some(self.alloc_stream(elems, Vec::new()));
            }
            ("Ljava/util/stream/Stream;", "empty") => {
                return Some(self.alloc_stream(Vec::new(), Vec::new()));
            }
            ("Ljava/util/stream/Stream;", "concat") => {
                let (e1, o1) = self.stream_parts(*args.first()?)?;
                let (e2, o2) = self.stream_parts(*args.get(1)?)?;
                if !o1.is_empty() || !o2.is_empty() {
                    return None;
                }
                let mut elems = e1;
                elems.extend(e2);
                return Some(self.alloc_stream(elems, Vec::new()));
            }
            ("Ljava/util/Arrays;", "stream") => {
                let arr = *args.first()?;
                let mut elems = self.array_elems(arr);
                if method.proto.parameters.len() >= 3 {
                    let from = args.get(1)?.as_int().max(0) as usize;
                    let to = args.get(2)?.as_int().max(0) as usize;
                    elems = elems
                        .into_iter()
                        .enumerate()
                        .filter(|(i, _)| *i >= from && *i < to)
                        .map(|(_, v)| v)
                        .collect();
                }
                return Some(self.alloc_stream(elems, Vec::new()));
            }
            ("Ljava/util/stream/Collectors;", _) => {
                let collector = match name {
                    "toList" => HostCollector::ToList,
                    "toSet" => HostCollector::ToSet,
                    "counting" => HostCollector::Counting,
                    "joining" => {
                        let text = |i: usize| -> String {
                            args.get(i)
                                .map(|v| self.value_of_string(*v))
                                .unwrap_or_default()
                        };
                        match method.proto.parameters.len() {
                            0 => HostCollector::Joining {
                                delimiter: String::new(),
                                prefix: String::new(),
                                suffix: String::new(),
                            },
                            1 => HostCollector::Joining {
                                delimiter: text(0),
                                prefix: String::new(),
                                suffix: String::new(),
                            },
                            _ => HostCollector::Joining {
                                delimiter: text(0),
                                prefix: text(1),
                                suffix: text(2),
                            },
                        }
                    }
                    _ => return None,
                };
                self.objects.push(HleObject::StreamCollector(collector));
                return Some(Value::Obj(self.objects.len() as u32));
            }
            ("Ljava/util/Optional;", "of") => {
                let v = *args.first()?;
                if v == Value::Obj(0) {
                    self.raise_exception(
                        "Ljava/lang/NullPointerException;",
                        String::new(),
                    );
                    return Some(Value::Obj(0));
                }
                return Some(self.alloc_optional(Some(v)));
            }
            ("Ljava/util/Optional;", "ofNullable") => {
                let v = *args.first()?;
                return Some(self.alloc_optional(if v == Value::Obj(0) {
                    None
                } else {
                    Some(v)
                }));
            }
            ("Ljava/util/Optional;", "empty") => {
                return Some(self.alloc_optional(None));
            }
            _ => {}
        }
        let recv = *args.first()?;
        // ---- Optional instance methods ----
        if let Some(slot) = self.obj_slot(recv) {
            if let HleObject::OptionalVal(inner) = &self.objects[slot] {
                let inner = *inner;
                return match name {
                    "get" => match inner {
                        Some(v) => Some(v),
                        None => {
                            self.raise_exception(
                                "Ljava/util/NoSuchElementException;",
                                "No value present".to_string(),
                            );
                            Some(Value::Obj(0))
                        }
                    },
                    "isPresent" => Some(Value::Int(inner.is_some() as i32)),
                    "isEmpty" => Some(Value::Int(inner.is_none() as i32)),
                    "orElse" => Some(inner.unwrap_or(*args.get(1)?)),
                    "orElseGet" => match inner {
                        Some(v) => Some(v),
                        None => {
                            self.pending_stream_terminal =
                                Some(StreamTerminal::OptionalOrElseGet {
                                    supplier: *args.get(1)?,
                                });
                            Some(Value::Obj(0))
                        }
                    },
                    "ifPresent" => {
                        if let Some(v) = inner {
                            self.pending_stream_terminal =
                                Some(StreamTerminal::OptionalIfPresent {
                                    value: v,
                                    consumer: *args.get(1)?,
                                });
                        }
                        Some(Value::Int(0))
                    }
                    "equals" => {
                        let other = *args.get(1)?;
                        let eq = match self.obj_slot(other) {
                            Some(s2) => match &self.objects[s2] {
                                HleObject::OptionalVal(o) => match (inner, *o) {
                                    (None, None) => true,
                                    (Some(a), Some(b)) => {
                                        self.values_equal(a, b)
                                    }
                                    _ => false,
                                },
                                _ => false,
                            },
                            None => false,
                        };
                        Some(Value::Int(eq as i32))
                    }
                    "hashCode" => Some(Value::Int(match inner {
                        Some(v) => self.value_hash(v),
                        None => 0,
                    })),
                    "toString" => Some(self.alloc_string(match inner {
                        Some(v) => {
                            format!("Optional[{}]", self.value_of_string(v))
                        }
                        None => "Optional.empty".to_string(),
                    })),
                    _ => None,
                };
            }
        }
        // ---- Stream instance methods ----
        let (elems, ops) = self.stream_parts(recv)?;
        let needs_vm = Self::stream_ops_need_vm(&ops);
        let mut with_op = |op: StreamOp| {
            let mut ops = ops.clone();
            ops.push(op);
            self.alloc_stream(elems.clone(), ops)
        };
        match name {
            "map" => Some(with_op(StreamOp::Map(*args.get(1)?))),
            "filter" => Some(with_op(StreamOp::Filter(*args.get(1)?))),
            "flatMap" => Some(with_op(StreamOp::FlatMap(*args.get(1)?))),
            "peek" => Some(with_op(StreamOp::Peek(*args.get(1)?))),
            "distinct" => Some(with_op(StreamOp::Distinct)),
            "sorted" => {
                let cmp = if method.proto.parameters.is_empty() {
                    None
                } else {
                    Some(*args.get(1)?)
                };
                Some(with_op(StreamOp::Sorted(cmp)))
            }
            "skip" => Some(with_op(StreamOp::Skip(wide_pair(args, 1)))),
            "limit" => Some(with_op(StreamOp::Limit(wide_pair(args, 1)))),
            "sequential" | "parallel" | "unordered" | "onClose" => Some(recv),
            "close" => Some(Value::Int(0)),
            "isParallel" => Some(Value::Int(0)),
            "iterator" => {
                if needs_vm {
                    self.pending_stream_terminal =
                        Some(StreamTerminal::Iterator { stream: recv });
                    Some(Value::Obj(0))
                } else {
                    let applied = self.apply_host_stream_ops(elems, &ops)?;
                    let list = self.alloc_list_snapshot(applied);
                    Some(self.alloc_iterator(IterSource::ListOf(list)))
                }
            }
            "count" => {
                if needs_vm {
                    self.pending_stream_terminal =
                        Some(StreamTerminal::Count { stream: recv });
                    Some(Value::Wide(0))
                } else {
                    let applied = self.apply_host_stream_ops(elems, &ops)?;
                    Some(Value::Wide(applied.len() as i64))
                }
            }
            "toArray" => {
                if method.proto.parameters.is_empty() {
                    if needs_vm {
                        self.pending_stream_terminal =
                            Some(StreamTerminal::ToArray { stream: recv });
                        Some(Value::Obj(0))
                    } else {
                        let applied = self.apply_host_stream_ops(elems, &ops)?;
                        Some(self.alloc_array_elems_typed(
                            applied,
                            Some("Ljava/lang/Object;".to_string()),
                        ))
                    }
                } else {
                    // toArray(IntFunction): the generator is a DEX
                    // function; not modelled.
                    None
                }
            }
            "collect" => {
                let collector = *args.get(1)?;
                if !needs_vm {
                    if let Some(hc) = self.is_host_collector(collector) {
                        let applied = self.apply_host_stream_ops(elems, &ops)?;
                        return self.finish_host_collect(&hc, applied);
                    }
                }
                self.pending_stream_terminal = Some(StreamTerminal::Collect {
                    stream: recv,
                    collector,
                });
                Some(Value::Obj(0))
            }
            "forEach" | "forEachOrdered" => {
                if elems.is_empty() && !needs_vm {
                    return Some(Value::Int(0));
                }
                self.pending_stream_terminal = Some(StreamTerminal::ForEach {
                    stream: recv,
                    consumer: *args.get(1)?,
                });
                Some(Value::Int(0))
            }
            "anyMatch" | "allMatch" | "noneMatch" => {
                if elems.is_empty() && !needs_vm {
                    return Some(Value::Int(match name {
                        "anyMatch" => 0,
                        _ => 1,
                    }));
                }
                let predicate = *args.get(1)?;
                self.pending_stream_terminal = Some(match name {
                    "anyMatch" => StreamTerminal::AnyMatch {
                        stream: recv,
                        predicate,
                    },
                    "allMatch" => StreamTerminal::AllMatch {
                        stream: recv,
                        predicate,
                    },
                    _ => StreamTerminal::NoneMatch {
                        stream: recv,
                        predicate,
                    },
                });
                Some(Value::Int(0))
            }
            "reduce" => {
                let n = method.proto.parameters.len();
                let (identity, op, wrap) = match n {
                    1 => (None, *args.get(1)?, true),
                    _ => (Some(*args.get(1)?), *args.get(2)?, false),
                };
                self.pending_stream_terminal = Some(StreamTerminal::Reduce {
                    stream: recv,
                    identity,
                    op,
                    wrap_optional: wrap,
                });
                Some(Value::Obj(0))
            }
            "findFirst" | "findAny" => {
                if needs_vm {
                    self.pending_stream_terminal =
                        Some(StreamTerminal::First { stream: recv });
                    Some(Value::Obj(0))
                } else {
                    let applied = self.apply_host_stream_ops(elems, &ops)?;
                    Some(self.alloc_optional(applied.into_iter().next()))
                }
            }
            "min" | "max" => {
                self.pending_stream_terminal = Some(if name == "min" {
                    StreamTerminal::Min {
                        stream: recv,
                        comparator: *args.get(1)?,
                    }
                } else {
                    StreamTerminal::Max {
                        stream: recv,
                        comparator: *args.get(1)?,
                    }
                });
                Some(Value::Obj(0))
            }
            _ => None,
        }
    }

    /// Allocate a `java.lang.reflect.Field` handle for one
    /// DEX-declared field (fork milestone 19).
    fn reflect_field(&mut self, class: &str, info: &DexFieldInfo) -> Value {
        self.objects.push(HleObject::ReflectField {
            class: class.to_string(),
            field_idx: info.field_idx,
            name: info.name.clone(),
            type_desc: info.type_desc.clone(),
            access_flags: info.access_flags,
            accessible: false,
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// Materialise one field annotation as an annotation
    /// instance object (fork milestone 19).
    fn reflect_annotation(&mut self, ann: &DexAnnotation) -> Value {
        self.objects.push(HleObject::AnnotationInstance {
            type_desc: ann.type_desc.clone(),
            elements: ann.elements.clone(),
        });
        Value::Obj(self.objects.len() as u32)
    }

    /// The annotations recorded for one DEX field.
    fn dex_field_annotations(&self, class: &str, field_idx: u32) -> Vec<DexAnnotation> {
        self.dex_fields
            .get(class)
            .and_then(|infos| infos.iter().find(|i| i.field_idx == field_idx))
            .map(|i| i.annotations.clone())
            .unwrap_or_default()
    }

    /// Read a field reflectively (fork milestone 19): statics
    /// come from the host's static store, instance fields from
    /// the target's `(field_idx, value)` pairs — the same
    /// storage the VM's iget/sget read. An unset field answers
    /// its type's default, as a freshly allocated object's
    /// would.
    fn reflect_read(
        &self,
        field_idx: u32,
        is_static: bool,
        type_desc: &str,
        target: Value,
    ) -> Value {
        if is_static {
            return self.get_static(field_idx);
        }
        if let Some(slot) = self.obj_slot(target) {
            if let HleObject::Instance { fields, .. } = &self.objects[slot] {
                if let Some((_, v)) = fields.iter().find(|(idx, _)| *idx == field_idx)
                {
                    return *v;
                }
            }
        }
        match type_desc {
            "J" | "D" => Value::Wide(0),
            "Z" | "B" | "C" | "S" | "I" | "F" => Value::Int(0),
            _ => Value::Obj(0),
        }
    }

    /// Write a field reflectively (fork milestone 19), the
    /// counterpart of `reflect_read`. A non-instance target
    /// (a host object) drops the write: host objects have no
    /// DEX field storage to write into.
    fn reflect_write(&mut self, field_idx: u32, is_static: bool, target: Value, v: Value) {
        if is_static {
            self.set_static(field_idx, v);
            return;
        }
        if let Some(slot) = self.obj_slot(target) {
            if let HleObject::Instance { fields, .. } = &mut self.objects[slot] {
                if let Some(pair) = fields.iter_mut().find(|(idx, _)| *idx == field_idx)
                {
                    pair.1 = v;
                } else {
                    fields.push((field_idx, v));
                }
            }
        }
    }

    /// Box a raw field value for `Field.get` when the field's
    /// type is primitive (fork milestone 19).
    pub(crate) fn box_for_type(&mut self, type_desc: &str, raw: Value) -> Value {
        match type_desc {
            "Z" => self.alloc_boxed(BoxedValue::Bool(raw.as_int() != 0)),
            "B" => self.alloc_boxed(BoxedValue::Byte(raw.as_int() as i8)),
            "C" => self.alloc_boxed(BoxedValue::Char(raw.as_int() as u16)),
            "S" => self.alloc_boxed(BoxedValue::Short(raw.as_int() as i16)),
            "I" => self.alloc_boxed(BoxedValue::Int(raw.as_int())),
            "J" => self.alloc_boxed(BoxedValue::Long(match raw {
                Value::Wide(w) => w,
                v => v.as_int() as i64,
            })),
            "F" => self.alloc_boxed(BoxedValue::Float(f32::from_bits(
                raw.as_int() as u32,
            ))),
            "D" => self.alloc_boxed(BoxedValue::Double(f64::from_bits(match raw {
                Value::Wide(w) => w as u64,
                v => (v.as_int() as f64).to_bits(),
            }))),
            _ => raw,
        }
    }

    /// Unbox an argument for a reflective call (fork milestone
    /// 19): primitive parameter types unbox, reference types
    /// pass through.
    fn unbox_for_param(&self, type_desc: &str, v: Value) -> Value {
        match type_desc {
            "Z" | "B" | "C" | "S" | "I" | "J" | "F" | "D" => self.unbox_value(v),
            _ => v,
        }
    }

    /// Unbox a boxed primitive for `Field.set` (fork milestone
    /// 19); anything else passes through unchanged.
    fn unbox_value(&self, v: Value) -> Value {
        if let Some(slot) = self.obj_slot(v) {
            if let HleObject::Boxed(b) = &self.objects[slot] {
                return match b {
                    BoxedValue::Bool(x) => Value::Int(*x as i32),
                    BoxedValue::Byte(x) => Value::Int(*x as i32),
                    BoxedValue::Char(x) => Value::Int(*x as i32),
                    BoxedValue::Short(x) => Value::Int(*x as i32),
                    BoxedValue::Int(x) => Value::Int(*x),
                    BoxedValue::Long(x) => Value::Wide(*x),
                    BoxedValue::Float(x) => Value::Int(x.to_bits() as i32),
                    BoxedValue::Double(x) => Value::Wide(x.to_bits() as i64),
                };
            }
        }
        v
    }

    fn try_invoke_reflect(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        // `java.lang.reflect.Constructor` handles (fork milestone
        // 18): `newInstance` is the load-bearing method — it
        // allocates the instance and queues the real DEX `<init>`
        // on `pending_sync_inits`, which the interpreter drains
        // synchronously before the caller continues, so the
        // returned object is fully constructed (the contract
        // AndroidX's PreferenceInflater relies on). A constructor
        // that itself throws surfaces through the drain's halt
        // path rather than an `InvocationTargetException` wrapper;
        // that simplification is documented in MILESTONE.md.
        if let HleObject::ReflectConstructor {
            class,
            params,
            accessible,
        } = &self.objects[slot]
        {
            let (class, params, accessible) =
                (class.clone(), params.clone(), *accessible);
            return match method.name.as_str() {
                "isAccessible" => Some(Value::Int(accessible as i32)),
                "setAccessible" => {
                    let flag = args.get(1).map(|v| v.as_int() != 0).unwrap_or(false);
                    if let HleObject::ReflectConstructor { accessible, .. } =
                        &mut self.objects[slot]
                    {
                        *accessible = flag;
                    }
                    Some(Value::Int(0))
                }
                "getDeclaringClass" => Some(self.alloc_class(class.clone())),
                "getName" => Some(self.alloc_string(dotted_name(&class))),
                "getParameterTypes" => {
                    let mut elems = Vec::with_capacity(params.len());
                    for p in &params {
                        elems.push(self.alloc_class(p.clone()));
                    }
                    Some(self.alloc_array_elems_typed(
                        elems,
                        Some("Ljava/lang/Class;".to_string()),
                    ))
                }
                "getParameterCount" => Some(Value::Int(params.len() as i32)),
                "newInstance" => {
                    // newInstance(Object... args): the varargs
                    // arrive as one Object[] (or null for none).
                    let init_args = match args.get(1) {
                        Some(v) => match self.obj_slot(*v) {
                            Some(s) => match &self.objects[s] {
                                HleObject::Array { elems, .. } => elems.clone(),
                                _ => Vec::new(),
                            },
                            None => Vec::new(),
                        },
                        None => Vec::new(),
                    };
                    if init_args.len() != params.len() {
                        self.raise_exception(
                            "Ljava/lang/IllegalArgumentException;",
                            format!(
                                "wrong number of arguments for {}<init>: {} for {}",
                                dotted_name(&class),
                                init_args.len(),
                                params.len()
                            ),
                        );
                        return Some(Value::Obj(0));
                    }
                    let instance = self.alloc_instance(class.clone());
                    self.pending_sync_inits.push_back((
                        class,
                        instance,
                        params,
                        init_args,
                    ));
                    Some(instance)
                }
                _ => None,
            };
        }
        // `java.lang.reflect.Field` handles (fork milestone
        // 19): metadata from the DEX declaration, annotations
        // materialised from it, and `get`/`set` wired to the
        // object's real field storage (instance fields keyed by
        // the same field index the VM's iget/iput use; statics
        // through the host's static store).
        if let HleObject::ReflectField {
            class,
            field_idx,
            name,
            type_desc,
            access_flags,
            accessible,
        } = &self.objects[slot]
        {
            let (class, field_idx, name, type_desc, access_flags, accessible) = (
                class.clone(),
                *field_idx,
                name.clone(),
                type_desc.clone(),
                *access_flags,
                *accessible,
            );
            let is_static = self
                .dex_fields
                .get(&class)
                .and_then(|infos| {
                    infos.iter().find(|i| i.field_idx == field_idx)
                })
                .map(|i| i.is_static)
                .unwrap_or(access_flags & 0x8 != 0);
            return match method.name.as_str() {
                "isAccessible" => Some(Value::Int(accessible as i32)),
                "setAccessible" => {
                    let flag = args.get(1).map(|v| v.as_int() != 0).unwrap_or(false);
                    if let HleObject::ReflectField { accessible, .. } =
                        &mut self.objects[slot]
                    {
                        *accessible = flag;
                    }
                    Some(Value::Int(0))
                }
                "getName" => Some(self.alloc_string(name.clone())),
                "getDeclaringClass" => Some(self.alloc_class(class.clone())),
                "getType" | "getGenericType" => {
                    Some(self.alloc_class(type_desc.clone()))
                }
                "getModifiers" => Some(Value::Int(access_flags as i32)),
                "isEnumConstant" => Some(Value::Int(
                    (access_flags & 0x4000 != 0) as i32,
                )),
                "isSynthetic" => {
                    Some(Value::Int((access_flags & 0x1000 != 0) as i32))
                }
                "getAnnotation" => {
                    let wanted = self.class_descriptor(*args.get(1)?)?;
                    let ann = self
                        .dex_field_annotations(&class, field_idx)
                        .into_iter()
                        .find(|a| a.type_desc == wanted);
                    Some(match ann {
                        Some(a) => self.reflect_annotation(&a),
                        None => Value::Obj(0),
                    })
                }
                "getAnnotations" | "getDeclaredAnnotations" => {
                    let anns = self.dex_field_annotations(&class, field_idx);
                    let mut elems = Vec::with_capacity(anns.len());
                    for a in &anns {
                        elems.push(self.reflect_annotation(a));
                    }
                    Some(self.alloc_array_elems_typed(
                        elems,
                        Some("Ljava/lang/annotation/Annotation;".to_string()),
                    ))
                }
                "get" => {
                    let target = *args.get(1)?;
                    let raw = self.reflect_read(field_idx, is_static, &type_desc, target);
                    Some(self.box_for_type(&type_desc, raw))
                }
                "set" => {
                    let target = *args.get(1)?;
                    let v = self.unbox_value(*args.get(2)?);
                    self.reflect_write(field_idx, is_static, target, v);
                    Some(Value::Int(0))
                }
                "getInt" | "getLong" | "getBoolean" | "getDouble" | "getFloat"
                | "getShort" | "getByte" | "getChar" => {
                    let target = *args.get(1)?;
                    let raw = self.reflect_read(field_idx, is_static, &type_desc, target);
                    Some(match method.name.as_str() {
                        "getLong" => match raw {
                            Value::Wide(w) => Value::Wide(w),
                            v => Value::Wide(v.as_int() as i64),
                        },
                        "getDouble" => match raw {
                            Value::Wide(w) => Value::Wide(w),
                            v => Value::Wide(
                                (v.as_int() as f64).to_bits() as i64,
                            ),
                        },
                        // Float fields are Int-carried in this
                        // VM (raw bits), so they pass through.
                        "getFloat" => raw,
                        "getChar" => Value::Int(raw.as_int() & 0xffff),
                        "getBoolean" => Value::Int((raw.as_int() != 0) as i32),
                        _ => Value::Int(raw.as_int()),
                    })
                }
                "setInt" | "setBoolean" | "setShort" | "setByte" | "setChar"
                | "setFloat" => {
                    let target = *args.get(1)?;
                    let v = *args.get(2)?;
                    self.reflect_write(field_idx, is_static, target, v);
                    Some(Value::Int(0))
                }
                "setLong" => {
                    let target = *args.get(1)?;
                    let v = Value::Wide(wide_pair(args, 2));
                    self.reflect_write(field_idx, is_static, target, v);
                    Some(Value::Int(0))
                }
                "setDouble" => {
                    let target = *args.get(1)?;
                    let v = Value::Wide(wide_pair(args, 2));
                    self.reflect_write(field_idx, is_static, target, v);
                    Some(Value::Int(0))
                }
                _ => None,
            };
        }
        let (class, name, params, accessible, method_idx, ret, access_flags) =
            match &self.objects[slot] {
                HleObject::ReflectMethod {
                    class,
                    name,
                    params,
                    accessible,
                    method_idx,
                    ret,
                    access_flags,
                } => (
                    class.clone(),
                    name.clone(),
                    params.clone(),
                    *accessible,
                    *method_idx,
                    ret.clone(),
                    *access_flags,
                ),
                _ => return None,
            };
        match method.name.as_str() {
            "isAccessible" => Some(Value::Int(accessible as i32)),
            "setAccessible" => {
                let flag = args.get(1).map(|v| v.as_int() != 0).unwrap_or(false);
                if let HleObject::ReflectMethod { accessible, .. } =
                    &mut self.objects[slot]
                {
                    *accessible = flag;
                }
                Some(Value::Int(0))
            }
            "getName" => Some(self.alloc_string(name.clone())),
            "getDeclaringClass" => Some(self.alloc_class(class.clone())),
            "getParameterTypes" => {
                let mut elems = Vec::with_capacity(params.len());
                for p in &params {
                    elems.push(self.alloc_class(p.clone()));
                }
                Some(self.alloc_array_elems_typed(
                    elems,
                    Some("Ljava/lang/Class;".to_string()),
                ))
            }
            "getParameterCount" => Some(Value::Int(params.len() as i32)),
            "getReturnType" => Some(self.alloc_class(ret.clone())),
            "getModifiers" => Some(Value::Int(access_flags as i32)),
            "invoke" => {
                // `Method.invoke` (fork milestone 19): unbox the
                // argument array against the parameter types,
                // then either hand the call to the VM (a
                // DEX-implemented method, executed inside this
                // invoke via `pending_reflect_invoke`) or
                // re-dispatch through the HLE (a framework
                // method). The result is boxed, as the JDK
                // contract requires.
                let target = *args.get(1)?;
                let raw: Vec<Value> = match args.get(2) {
                    Some(v) if *v != Value::Obj(0) => self.array_elems(*v),
                    _ => Vec::new(),
                };
                let mut call_args: Vec<Value> = Vec::new();
                if access_flags & 0x8 == 0 {
                    call_args.push(target);
                }
                for (i, p) in params.iter().enumerate() {
                    let v = raw.get(i).copied().unwrap_or(Value::Obj(0));
                    call_args.push(self.unbox_for_param(p, v));
                }
                if method_idx != 0 {
                    self.pending_reflect_invoke = Some(ReflectInvoke::Method {
                        method_idx,
                        ret: ret.clone(),
                        args: call_args,
                    });
                    Some(Value::Obj(0))
                } else {
                    let mid = MethodId {
                        class: class.clone(),
                        proto: crate::android::dex::ProtoId {
                            shorty: String::new(),
                            return_type: ret.clone(),
                            parameters: params.clone(),
                        },
                        name: name.clone(),
                    };
                    let mut hle_args: Vec<Value> = Vec::new();
                    for a in &call_args {
                        match a {
                            Value::Wide(w) => {
                                hle_args.push(Value::Int(*w as i32));
                                hle_args.push(Value::Int((*w >> 32) as i32));
                            }
                            v => hle_args.push(*v),
                        }
                    }
                    match self.try_invoke(&mid, &hle_args) {
                        Some(v) => Some(self.box_for_type(&ret, v)),
                        None => Some(Value::Obj(0)),
                    }
                }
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
            // `getResourceName` (fork milestone 17):
            // `package:type/name` from the table — generated
            // ViewBinding code reads it to name a missing view in
            // its exception. An unknown ID formats as its hex
            // value instead of throwing (the lenient convention
            // of this surface; see `getString`).
            "getResourceName"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let text = match self.resources.as_ref().and_then(|r| r.name_of(id)) {
                    Some((ty, name)) => {
                        format!("{}:{ty}/{name}", self.package_name)
                    }
                    None => format!("@0x{id:08x}"),
                };
                Some(self.alloc_string(text))
            }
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
            // `getDisplayMetrics` (fork milestone 18): a real
            // DisplayMetrics instance whose public fields are
            // answered by `framework_field_value` (density 2.0 /
            // 320 dpi / 1080×1920, matching the Configuration).
            // RecyclerView's constructor dereferences it, and
            // the stubbed null was fatal there.
            "getDisplayMetrics" => Some(
                self.alloc_instance("Landroid/util/DisplayMetrics;".to_string()),
            ),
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
                // The Configuration's `locale` field reads the
                // host's default locale (fork milestone 16);
                // allocate it now, since `framework_field_value`
                // cannot allocate through `&self`.
                let _ = self.default_locale();
                Some(cfg)
            }
            // Milestone 15 (third-party APKs): `getStringArray` /
            // `getTextArray` resolve a `<string-array>` entry through
            // the resource table into a real `String[]`. An unknown
            // ID yields an empty array (real Android throws
            // NotFoundException; see getString above).
            // Compiled layouts / XML documents (fork milestone
            // 17): a real pull parser over the document tree —
            // AppCompat's menu inflater and layout inflater paths
            // drive it directly. A missing document reads null,
            // as a resource miss would.
            "getLayout" | "getXml" | "getAnimation"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let root = self.resources.as_ref().and_then(|r| r.xml(id));
                match root {
                    Some(root) => Some(self.alloc_xml_parser(&root)),
                    None => Some(Value::Obj(0)),
                }
            }
            // A fresh, unbound theme (fork milestone 17).
            "newTheme" => {
                self.objects.push(HleObject::Theme {
                    context: None,
                    applied: Vec::new(),
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            // TypedValue out-parameter fill (fork milestone 17):
            // resolves the entry (following references when the
            // caller asks) and reports whether it exists.
            "getValue"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let out = *args.get(2)?;
                let resolve = args.get(3).map(|v| v.as_int() != 0).unwrap_or(false);
                let simple = self.resources.as_ref().and_then(|r| {
                    match r.entry_value(id) {
                        Some(crate::apkrt::arsc::EntryValue::Simple(v)) => {
                            Some(if resolve { r.resolve_value(v) } else { v })
                        }
                        _ => None,
                    }
                });
                match simple {
                    Some(v) => {
                        let tv = self.materialise_typed(&[], v, 0);
                        self.fill_typed_value(out, &tv);
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            // Drawable handle (fork milestone 17): an object
            // carrying the resource ID; draw operations on it are
            // no-ops, so windows can hold and query it.
            "getDrawable"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let known = self
                    .resources
                    .as_ref()
                    .map(|r| r.name_of(id).is_some())
                    .unwrap_or(false);
                if known {
                    self.objects.push(HleObject::Drawable(id));
                    Some(Value::Obj(self.objects.len() as u32))
                } else {
                    Some(Value::Obj(0))
                }
            }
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

    // -----------------------------------------------------------------
    // XmlResourceParser (fork milestone 17)
    //
    // A pull parser over a compiled XML document, flattened to a
    // start/end event stream. This is what `Resources.getLayout`
    // and `Resources.getXml` hand out — and what AppCompat's own
    // DEX code (SupportMenuInflater, the layout inflater's parser
    // path) drives directly, checking `instanceof XmlPullParser`
    // and reading attributes off the current element. The same
    // object doubles as the `AttributeSet` for
    // `obtainStyledAttributes` (see `attr_set_of`).
    // -----------------------------------------------------------------

    /// The platform class a drawable resource inflates to
    /// (fork milestone 17). On a real device,
    /// `Resources.getDrawable` inflates the resource: a compiled
    /// XML document's root element picks the class (`<vector>`
    /// → `android.graphics.drawable.VectorDrawable`, `<shape>`
    /// → GradientDrawable, …), a raster file becomes a
    /// BitmapDrawable, a colour value a ColorDrawable. The
    /// host's Drawable handles report exactly that class, which
    /// is what AppCompat's `isVectorDrawable` (an instanceof /
    /// class-name check) and similar app code consult. Drawing
    /// itself is not modelled — the handle's methods are the
    /// no-op surface in `try_invoke_drawable`.
    fn drawable_class(&self, id: u32) -> String {
        const D: &str = "Landroid/graphics/drawable/Drawable;";
        let Some(res) = self.resources.as_ref() else {
            return D.to_string();
        };
        if let Some(root) = res.xml(id) {
            return match root.name.as_str() {
                "vector" => "Landroid/graphics/drawable/VectorDrawable;",
                "animated-vector" => {
                    "Landroid/graphics/drawable/AnimatedVectorDrawable;"
                }
                "shape" => "Landroid/graphics/drawable/GradientDrawable;",
                "selector" => "Landroid/graphics/drawable/StateListDrawable;",
                "layer-list" => "Landroid/graphics/drawable/LayerDrawable;",
                "bitmap" => "Landroid/graphics/drawable/BitmapDrawable;",
                "ripple" => "Landroid/graphics/drawable/RippleDrawable;",
                "inset" => "Landroid/graphics/drawable/InsetDrawable;",
                "clip" => "Landroid/graphics/drawable/ClipDrawable;",
                "rotate" => "Landroid/graphics/drawable/RotateDrawable;",
                "scale" => "Landroid/graphics/drawable/ScaleDrawable;",
                "transition" => "Landroid/graphics/drawable/TransitionDrawable;",
                "color" => "Landroid/graphics/drawable/ColorDrawable;",
                _ => D,
            }
            .to_string();
        }
        if res.file_path(id).is_some() {
            return "Landroid/graphics/drawable/BitmapDrawable;".to_string();
        }
        if let Some(crate::apkrt::arsc::EntryValue::Simple(v)) = res.entry_value(id) {
            if (0x1c..=0x1f).contains(&v.ty) {
                return "Landroid/graphics/drawable/ColorDrawable;".to_string();
            }
        }
        D.to_string()
    }

    /// Framework static fields whose value is an object (fork
    /// milestone 17): framework classes have no DEX storage
    /// here, so singletons the platform guarantees are served
    /// (and cached) by the host. `None` for anything else — the
    /// caller falls back to DEX static storage.
    pub fn framework_static_object(&mut self, class: &str, name: &str) -> Option<Value> {
        match (class, name) {
            ("Landroid/view/WindowInsets;", "CONSUMED") => {
                if self.window_insets_consumed.is_none() {
                    let v = self
                        .alloc_instance("Landroid/view/WindowInsets;".to_string());
                    self.window_insets_consumed = Some(v);
                }
                self.window_insets_consumed
            }
            // `java.util.Collections`' empty constants (fork
            // milestone 17): framework statics whose class
            // initialiser never runs here; each is a real empty
            // collection of the matching kind, allocated once.
            ("Ljava/util/Collections;", "EMPTY_LIST") => {
                self.objects.push(HleObject::ArrayList(Vec::new()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            ("Ljava/util/Collections;", "EMPTY_SET") => {
                self.objects.push(HleObject::HashSet(Vec::new()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            ("Ljava/util/Collections;", "EMPTY_MAP") => {
                self.objects.push(HleObject::HashMap(Vec::new()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            // `Typeface` family constants (fork milestone 19).
            ("Landroid/graphics/Typeface;", "DEFAULT")
            | ("Landroid/graphics/Typeface;", "SANS_SERIF") => {
                self.objects.push(HleObject::Typeface { style: 0 });
                Some(Value::Obj(self.objects.len() as u32))
            }
            ("Landroid/graphics/Typeface;", "DEFAULT_BOLD") => {
                self.objects.push(HleObject::Typeface { style: 1 });
                Some(Value::Obj(self.objects.len() as u32))
            }
            ("Landroid/graphics/Typeface;", "SERIF")
            | ("Landroid/graphics/Typeface;", "MONOSPACE") => {
                self.objects.push(HleObject::Typeface { style: 0 });
                Some(Value::Obj(self.objects.len() as u32))
            }
            // `Boolean.TRUE` / `Boolean.FALSE` (fork milestone
            // 18): the boxed singletons, allocated once — code
            // stores them in collections and unboxes them later
            // (FragmentManager's pending-op lists), so a null
            // here surfaces as an NPE far from the cause.
            ("Ljava/lang/Boolean;", "TRUE") => {
                if self.boolean_true.is_none() {
                    self.boolean_true =
                        Some(self.alloc_boxed(BoxedValue::Bool(true)));
                }
                self.boolean_true
            }
            ("Ljava/lang/Boolean;", "FALSE") => {
                if self.boolean_false.is_none() {
                    self.boolean_false =
                        Some(self.alloc_boxed(BoxedValue::Bool(false)));
                }
                self.boolean_false
            }
            // The primitive `TYPE` Class objects (fork milestone
            // 18): `Integer.TYPE` and friends are how reflection
            // names primitive parameter types (Kotlin's
            // intrinsics and every JSON/reflective mapper read
            // them). Each read allocates a fresh Class object,
            // like the host's other Class answers.
            ("Ljava/lang/Boolean;", "TYPE") => Some(self.alloc_class("Z".to_string())),
            ("Ljava/lang/Byte;", "TYPE") => Some(self.alloc_class("B".to_string())),
            ("Ljava/lang/Character;", "TYPE") => {
                Some(self.alloc_class("C".to_string()))
            }
            ("Ljava/lang/Short;", "TYPE") => Some(self.alloc_class("S".to_string())),
            ("Ljava/lang/Integer;", "TYPE") => Some(self.alloc_class("I".to_string())),
            ("Ljava/lang/Long;", "TYPE") => Some(self.alloc_class("J".to_string())),
            ("Ljava/lang/Float;", "TYPE") => Some(self.alloc_class("F".to_string())),
            ("Ljava/lang/Double;", "TYPE") => Some(self.alloc_class("D".to_string())),
            ("Ljava/lang/Void;", "TYPE") => Some(self.alloc_class("V".to_string())),
            // `TimeUnit` constants (fork milestone 19): enum
            // statics are read with `sget-object` all over
            // library code (coroutines, WorkManager); the class
            // initialiser never runs here, so the host serves
            // the same singletons `valueOf` returns.
            ("Ljava/util/concurrent/TimeUnit;", name) => {
                let ord = match name {
                    "NANOSECONDS" => 0,
                    "MICROSECONDS" => 1,
                    "MILLISECONDS" => 2,
                    "SECONDS" => 3,
                    "MINUTES" => 4,
                    "HOURS" => 5,
                    "DAYS" => 6,
                    _ => return None,
                };
                Some(self.time_unit_constant(ord))
            }
            _ => None,
        }
    }

    /// `android.view.WindowInsets` + its `Builder` (fork
    /// milestone 17). The emulated window has no system bars or
    /// cutout, so every inset reads zero — the consistent value
    /// for this host's window model — but the objects are real:
    /// `WindowInsetsCompat`'s static initialiser builds one via
    /// `Builder.build()` and null-checks the result, and
    /// AppCompat's overlay layout stores and re-reads them.
    /// `android.graphics.Insets` values are plain instances
    /// whose fields default to 0 for the same reason.
    /// `android.content.pm.ShortcutInfo` and its Builder (fork
    /// milestone 17): AndroidX's ShortcutManagerCompat builds
    /// shortcuts through the platform builder during activity
    /// setup (Coffee publishes its dynamic shortcuts in
    /// onCreate). The builder is fluent — every setter returns
    /// the builder — and `build()` yields a ShortcutInfo
    /// instance. The shortcut's contents are not modelled (the
    /// ShortcutManager service itself is an inert handle), only
    /// the object graph is real.
    fn try_invoke_shortcut(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        match method.class.as_str() {
            "Landroid/content/pm/ShortcutInfo$Builder;" => {
                if method.name == "<init>" || method.name == "build" {
                    if method.name == "<init>" {
                        return Some(Value::Int(0));
                    }
                    return Some(self.alloc_instance(
                        "Landroid/content/pm/ShortcutInfo;".to_string(),
                    ));
                }
                // Every other Builder method is a fluent setter.
                Some(recv)
            }
            "Landroid/content/pm/ShortcutInfo;" => match method.name.as_str() {
                "getId" => Some(self.alloc_string(String::new())),
                _ => None,
            },
            _ => None,
        }
    }

    fn try_invoke_insets(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        match method.class.as_str() {
            "Landroid/view/WindowInsets$Builder;" => match method.name.as_str() {
                "build" => Some(self.alloc_instance(
                    "Landroid/view/WindowInsets;".to_string(),
                )),
                // All `set…` builder methods return the builder.
                _ if method.proto.return_type == "Landroid/view/WindowInsets$Builder;" => {
                    Some(recv)
                }
                _ => None,
            },
            "Landroid/view/WindowInsets;" => match method.name.as_str() {
                "getSystemWindowInsets"
                | "getStableInsets"
                | "getMandatorySystemGestureInsets"
                | "getSystemGestureInsets"
                | "getTappableElementInsets" => {
                    Some(self.alloc_instance("Landroid/graphics/Insets;".to_string()))
                }
                "getInsets" | "getInsetsIgnoringVisibility" => {
                    Some(self.alloc_instance("Landroid/graphics/Insets;".to_string()))
                }
                "getSystemWindowInsetLeft" | "getSystemWindowInsetTop"
                | "getSystemWindowInsetRight" | "getSystemWindowInsetBottom"
                | "getStableInsetLeft" | "getStableInsetTop"
                | "getStableInsetRight" | "getStableInsetBottom" | "isConsumed"
                | "isRound" | "hasSystemWindowInsets" | "hasStableInsets" => {
                    Some(Value::Int(0))
                }
                "consumeSystemWindowInsets" | "consumeStableInsets"
                | "consumeDisplayCutout" => Some(recv),
                "replaceSystemWindowInsets" => Some(
                    self.alloc_instance("Landroid/view/WindowInsets;".to_string()),
                ),
                "getDisplayCutout" | "getRootWindowInsets" => Some(Value::Obj(0)),
                _ => None,
            },
            "Landroid/graphics/Insets;" => match method.name.as_str() {
                "of" => Some(self.alloc_instance(
                    "Landroid/graphics/Insets;".to_string(),
                )),
                _ => None,
            },
            _ => None,
        }
    }

    /// The `android.graphics.drawable.Drawable` method surface
    /// on Drawable handles (fork milestone 17): state mutators
    /// are no-ops (nothing is rasterised), queries answer the
    /// values an uninflated-but-real drawable would give.
    fn try_invoke_drawable(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let id = match &self.objects[slot] {
            HleObject::Drawable(id) => *id,
            _ => return None,
        };
        let this = recv;
        Some(match method.name.as_str() {
            "draw" | "setBounds" | "setAlpha" | "setColorFilter"
            | "clearColorFilter" | "setTint" | "setTintList" | "setTintMode"
            | "setHotspot" | "setHotspotBounds" | "jumpToCurrentState"
            | "invalidateSelf" | "scheduleSelf" | "unscheduleSelf"
            | "setChangingConfigurations" | "setDither" | "setFilterBitmap"
            | "setAutoMirrored" | "setLayoutDirection" | "onLayoutDirectionChanged"
            | "applyTheme" | "copyBounds" | "getOutline" | "setCallback"
            | "setVisible" => Value::Int(0),
            "mutate" => this,
            "getCallback" | "getConstantState" | "getColorFilter" => Value::Obj(0),
            "getAlpha" => Value::Int(255),
            "getOpacity" => Value::Int(-3),
            "getChangingConfigurations" => Value::Int(0),
            "getIntrinsicWidth" | "getIntrinsicHeight" => Value::Int(-1),
            "getMinimumWidth" | "getMinimumHeight" => Value::Int(0),
            "getLevel" => Value::Int(0),
            "setLevel" | "setState" | "isStateful" | "hasFocusStateSpecified"
            | "canApplyTheme" | "isAutoMirrored" | "isProjected" => Value::Int(0),
            "getState" => self.alloc_array_elems_typed(Vec::new(), None),
            "getBounds" => self.alloc_instance("Landroid/graphics/Rect;".to_string()),
            "getTransparentRegion" => Value::Obj(0),
            "getColor" => {
                let c = self
                    .resources
                    .as_ref()
                    .and_then(|r| match r.entry_value(id) {
                        Some(crate::apkrt::arsc::EntryValue::Simple(v))
                            if (0x1c..=0x1f).contains(&v.ty) =>
                        {
                            Some(v.data as i32)
                        }
                        _ => None,
                    })
                    .unwrap_or(0);
                Value::Int(c)
            }
            "getCurrent" => this,
            _ => return None,
        })
    }

    /// Allocate a parser over a compiled XML tree.
    fn alloc_xml_parser(&mut self, root: &crate::apkrt::binxml::XmlElement) -> Value {
        fn flatten(
            el: &crate::apkrt::binxml::XmlElement,
            out: &mut Vec<XmlEvent>,
        ) {
            out.push(XmlEvent::Start {
                name: el.name.clone(),
                attrs: el.attrs.clone(),
            });
            for child in &el.children {
                flatten(child, out);
            }
            out.push(XmlEvent::End {
                name: el.name.clone(),
            });
        }
        let mut events = Vec::new();
        flatten(root, &mut events);
        self.objects.push(HleObject::XmlParser { events, pos: -1 });
        Value::Obj(self.objects.len() as u32)
    }

    /// The string form of one compiled-XML attribute value, as
    /// `XmlResourceParser.getAttributeValue` reports it: the raw
    /// string when the document carries one, a resolved string
    /// for references to strings, the table format otherwise.
    fn xml_attr_string(&self, a: &crate::apkrt::binxml::XmlAttr) -> String {
        use crate::apkrt::binxml::{TYPE_REFERENCE, TYPE_STRING};
        if let Some(raw) = &a.raw {
            return raw.clone();
        }
        match a.value.ty {
            TYPE_STRING => String::new(),
            TYPE_REFERENCE => self
                .resources
                .as_ref()
                .and_then(|r| r.string(a.value.data))
                .unwrap_or_else(|| format!("@{}", a.value.data)),
            _ => crate::apkrt::arsc::format_value(a.value),
        }
    }

    /// `org.xmlpull.v1.XmlPullParser` / `XmlResourceParser`
    /// methods on parser objects, plus the `android.util.Xml`
    /// statics that produce or wrap parsers.
    fn try_invoke_xml(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        // android.util.Xml statics.
        if method.class == "Landroid/util/Xml;" {
            return match method.name.as_str() {
                "asAttributeSet" => Some(*args.first()?),
                "newPullParser" => {
                    self.objects.push(HleObject::XmlParser {
                        events: Vec::new(),
                        pos: -1,
                    });
                    Some(Value::Obj(self.objects.len() as u32))
                }
                _ => None,
            };
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        let (events, pos) = match &self.objects[slot] {
            HleObject::XmlParser { events, pos } => (events.clone(), *pos),
            _ => return None,
        };
        let cur: Option<&XmlEvent> = if pos < 0 {
            None
        } else {
            events.get(pos as usize)
        };
        let event_type = |e: Option<&XmlEvent>| -> i32 {
            match e {
                None if pos < 0 => 0,        // START_DOCUMENT
                None => 1,                   // END_DOCUMENT
                Some(XmlEvent::Start { .. }) => 2,
                Some(XmlEvent::End { .. }) => 3,
            }
        };
        let cur_attrs = |e: Option<&XmlEvent>| -> Option<Vec<crate::apkrt::binxml::XmlAttr>> {
            match e {
                Some(XmlEvent::Start { attrs, .. }) => Some(attrs.clone()),
                _ => None,
            }
        };
        let attr_at = |i: i32| -> Option<crate::apkrt::binxml::XmlAttr> {
            cur_attrs(cur)?.get(i as usize).cloned()
        };
        let find_attr = |ns: &str, name: &str| -> Option<crate::apkrt::binxml::XmlAttr> {
            let _ = ns;
            cur_attrs(cur)?
                .iter()
                .find(|a| a.name == name)
                .cloned()
        };
        match method.name.as_str() {
            "getEventType" => Some(Value::Int(event_type(cur))),
            "next" | "nextToken" => {
                let new_pos = (pos + 1).min(events.len() as i32);
                if let HleObject::XmlParser { pos: p, .. } = &mut self.objects[slot] {
                    *p = new_pos;
                }
                let e = events.get(new_pos as usize);
                Some(Value::Int(event_type(e)))
            }
            "nextTag" => {
                // All modelled events are tags, so nextTag is
                // next() with the END_DOCUMENT contract.
                let new_pos = (pos + 1).min(events.len() as i32);
                if let HleObject::XmlParser { pos: p, .. } = &mut self.objects[slot] {
                    *p = new_pos;
                }
                let e = events.get(new_pos as usize);
                Some(Value::Int(event_type(e)))
            }
            "nextText" => {
                // No text events are modelled: from a start tag,
                // step onto its end tag and report empty text.
                if matches!(cur, Some(XmlEvent::Start { .. })) {
                    if let HleObject::XmlParser { pos: p, .. } = &mut self.objects[slot] {
                        *p = (pos + 1).min(events.len() as i32);
                    }
                }
                Some(self.alloc_string(String::new()))
            }
            "getName" => match cur {
                Some(XmlEvent::Start { name, .. }) | Some(XmlEvent::End { name, .. }) => {
                    Some(self.alloc_string(name.clone()))
                }
                _ => Some(Value::Obj(0)),
            },
            "getText" => Some(Value::Obj(0)),
            "getDepth" => {
                let mut depth = 0i32;
                for e in events.iter().take((pos.max(0) as usize).min(events.len())) {
                    match e {
                        XmlEvent::Start { .. } => depth += 1,
                        XmlEvent::End { .. } => depth -= 1,
                    }
                }
                if matches!(cur, Some(XmlEvent::Start { .. })) {
                    depth += 1;
                }
                Some(Value::Int(depth))
            }
            "getLineNumber" | "getColumnNumber" => Some(Value::Int(-1)),
            "isWhitespace" => Some(Value::Int(0)),
            "getPositionDescription" => {
                Some(self.alloc_string("parser position".to_string()))
            }
            "getNamespace" => Some(self.alloc_string(String::new())),
            "getPrefix" => Some(Value::Obj(0)),
            "getNamespaceCount" | "getNamespaceDepth" => Some(Value::Int(0)),
            "getNamespacePrefix" | "getNamespaceUri" => Some(Value::Obj(0)),
            "isEmptyElementTag" => Some(Value::Int(0)),
            "getAttributeCount" => Some(Value::Int(
                cur_attrs(cur).map(|a| a.len() as i32).unwrap_or(-1),
            )),
            "getAttributeName" => {
                let i = args.get(1)?.as_int();
                match attr_at(i) {
                    Some(a) => Some(self.alloc_string(a.name.clone())),
                    None => Some(Value::Obj(0)),
                }
            }
            "getAttributeNamespace" => {
                let i = args.get(1)?.as_int();
                match attr_at(i) {
                    Some(a) => {
                        let ns = if a.res_id >> 24 == 0x01 {
                            "http://schemas.android.com/apk/res/android"
                        } else if a.res_id != 0 {
                            "http://schemas.android.com/apk/res-auto"
                        } else {
                            ""
                        };
                        Some(self.alloc_string(ns.to_string()))
                    }
                    None => Some(Value::Obj(0)),
                }
            }
            "getAttributePrefix" => Some(Value::Obj(0)),
            "getAttributeType" => Some(self.alloc_string("CDATA".to_string())),
            "isAttributeDefault" => Some(Value::Int(0)),
            "getAttributeValue" => {
                // (int) and (String namespace, String name) forms.
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                    let i = args.get(1)?.as_int();
                    match attr_at(i) {
                        Some(a) => {
                            let s = self.xml_attr_string(&a);
                            Some(self.alloc_string(s))
                        }
                        None => Some(Value::Obj(0)),
                    }
                } else {
                    let name = args
                        .get(2)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    match find_attr("", &name) {
                        Some(a) => {
                            let s = self.xml_attr_string(&a);
                            Some(self.alloc_string(s))
                        }
                        None => Some(Value::Obj(0)),
                    }
                }
            }
            "getAttributeListValue" => {
                let i = args.get(1)?.as_int();
                match attr_at(i) {
                    Some(a) => {
                        let s = self.xml_attr_string(&a);
                        Some(self.alloc_string(s))
                    }
                    None => Some(Value::Obj(0)),
                }
            }
            "getAttributeNameResource" => {
                let i = args.get(1)?.as_int();
                Some(Value::Int(attr_at(i).map(|a| a.res_id as i32).unwrap_or(0)))
            }
            "getAttributeResourceValue" => {
                use crate::apkrt::binxml::TYPE_REFERENCE;
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                    let i = args.get(1)?.as_int();
                    let def = args.get(2).map(|v| v.as_int()).unwrap_or(0);
                    match attr_at(i) {
                        Some(a) if a.value.ty == TYPE_REFERENCE => {
                            Some(Value::Int(a.value.data as i32))
                        }
                        _ => Some(Value::Int(def)),
                    }
                } else {
                    let name = args
                        .get(2)
                        .and_then(|v| self.string_content(*v))
                        .unwrap_or_default();
                    let def = args.get(3).map(|v| v.as_int()).unwrap_or(0);
                    match find_attr("", &name) {
                        Some(a) if a.value.ty == TYPE_REFERENCE => {
                            Some(Value::Int(a.value.data as i32))
                        }
                        _ => Some(Value::Int(def)),
                    }
                }
            }
            "getAttributeBooleanValue" => {
                let (a, def) =
                    if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                        (
                            attr_at(args.get(1)?.as_int()),
                            args.get(2).map(|v| v.as_int() != 0).unwrap_or(false),
                        )
                    } else {
                        let name = args
                            .get(2)
                            .and_then(|v| self.string_content(*v))
                            .unwrap_or_default();
                        (
                            find_attr("", &name),
                            args.get(3).map(|v| v.as_int() != 0).unwrap_or(false),
                        )
                    };
                let val = match a {
                    Some(a) if a.value.ty == 0x12 => a.value.data != 0,
                    Some(a) => self
                        .xml_attr_string(&a)
                        .parse::<bool>()
                        .unwrap_or(def),
                    None => def,
                };
                Some(Value::Int(val as i32))
            }
            "getAttributeIntValue" | "getAttributeUnsignedIntValue" => {
                let (a, def) =
                    if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                        (
                            attr_at(args.get(1)?.as_int()),
                            args.get(2).map(|v| v.as_int()).unwrap_or(0),
                        )
                    } else {
                        let name = args
                            .get(2)
                            .and_then(|v| self.string_content(*v))
                            .unwrap_or_default();
                        (
                            find_attr("", &name),
                            args.get(3).map(|v| v.as_int()).unwrap_or(0),
                        )
                    };
                let val = match a {
                    Some(a) if (0x10..=0x11).contains(&a.value.ty) => a.value.data as i32,
                    Some(a) => self
                        .xml_attr_string(&a)
                        .parse::<i32>()
                        .unwrap_or(def),
                    None => def,
                };
                Some(Value::Int(val))
            }
            "getAttributeFloatValue" => {
                let (a, def) =
                    if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") {
                        (
                            attr_at(args.get(1)?.as_int()),
                            args.get(2).map(|v| v.as_int()).unwrap_or(0),
                        )
                    } else {
                        let name = args
                            .get(2)
                            .and_then(|v| self.string_content(*v))
                            .unwrap_or_default();
                        (
                            find_attr("", &name),
                            args.get(3).map(|v| v.as_int()).unwrap_or(0),
                        )
                    };
                let val = match a {
                    Some(a) if a.value.ty == 0x04 => a.value.data as i32,
                    Some(a) => self
                        .xml_attr_string(&a)
                        .parse::<f32>()
                        .map(|f| f.to_bits() as i32)
                        .unwrap_or(def),
                    None => def,
                };
                Some(Value::Int(val))
            }
            "getIdAttribute" => match find_attr("", "id") {
                Some(a) => {
                    let s = self.xml_attr_string(&a);
                    Some(self.alloc_string(s))
                }
                None => Some(Value::Obj(0)),
            },
            "getIdAttributeResourceValue" => {
                let def = args.get(1).map(|v| v.as_int()).unwrap_or(0);
                match find_attr("", "id") {
                    Some(a) if a.value.ty == crate::apkrt::binxml::TYPE_REFERENCE => {
                        Some(Value::Int(a.value.data as i32))
                    }
                    _ => Some(Value::Int(def)),
                }
            }
            "getStyleAttribute" => match find_attr("", "style") {
                Some(a) if a.value.ty == crate::apkrt::binxml::TYPE_REFERENCE => {
                    Some(Value::Int(a.value.data as i32))
                }
                _ => Some(Value::Int(0)),
            },
            "getClassAttribute" => match find_attr("", "class") {
                Some(a) => {
                    let s = self.xml_attr_string(&a);
                    Some(self.alloc_string(s))
                }
                None => Some(Value::Obj(0)),
            },
            "require" => Some(Value::Int(0)),
            "close" | "setInput" | "setFeature" | "setProperty" => {
                Some(Value::Int(0))
            }
            "getFeature" | "defineEntityReplacementText" => Some(Value::Int(0)),
            "getProperty" => Some(Value::Obj(0)),
            _ => None,
        }
    }

    // -----------------------------------------------------------------
    // Theme / style resolution (fork milestone 17)
    //
    // The machinery AppCompat's theme check — and every
    // `obtainStyledAttributes` call behind it — actually consults:
    // style bags from `resources.arsc` (attribute → typed value,
    // with declared parents), parent chains completed by the
    // dotted-name rule, `?attr/…` references chased against the
    // resolving theme, and per-context themes seeded from the
    // manifest (`<application android:theme>`, per-activity
    // overrides) and mutable through `setTheme` /
    // `ContextThemeWrapper`. What is NOT modelled: configuration
    // variants of a style (the resource table's best-config pick
    // is used, as elsewhere), theme overlays applied by
    // `Resources.Theme.applyStyle` with `force=false` merging
    // semantics (styles simply stack), and `android:` framework
    // styles, which live in the framework's own resource table —
    // an APK does not carry them, so a chain that walks into a
    // `0x0103…` (framework style) ID ends there.
    // -----------------------------------------------------------------

    /// Whether `recv` may receive `Context` method handling: an
    /// instance that is a live activity, the Application, a
    /// recorded `ContextThemeWrapper`, or — while no activity
    /// stack exists (bare-VM fixtures) — any instance. Mirrors the
    /// guard `try_invoke_context` applies.
    fn is_context_receiver(&self, recv: Value) -> bool {
        let Some(slot) = self.obj_slot(recv) else {
            return false;
        };
        if !matches!(self.objects[slot], HleObject::Instance { .. }) {
            return false;
        }
        let on_stack = self.activity_stack.iter().any(|s| s.activity == recv);
        let is_application = self.application == Some(recv);
        let is_wrapper = self
            .obj_key(recv)
            .is_some_and(|k| self.wrapper_themes.contains_key(&k));
        on_stack || is_application || is_wrapper || self.activity_stack.is_empty()
    }

    /// The style list a context's theme resolves against, in
    /// application order (lowest priority first): a wrapper
    /// contributes its base context's styles plus its own; a
    /// `setTheme` override replaces the context's own style; the
    /// manifest supplies the activity's own style, or the
    /// application theme when the activity declares none.
    fn context_styles(&self, ctx: Value) -> Vec<u32> {
        let mut styles: Vec<u32> = Vec::new();
        let key = self.obj_key(ctx);
        if let Some(k) = key {
            if let Some((base, own)) = self.wrapper_themes.get(&k) {
                styles = self.context_styles(*base);
                if let Some(res) = self.theme_overrides.get(&k) {
                    if *res != 0 {
                        styles.push(*res);
                    }
                    return styles;
                }
                styles.extend(own.iter().copied().filter(|r| *r != 0));
                return styles;
            }
            if let Some(res) = self.theme_overrides.get(&k) {
                if *res != 0 {
                    styles.push(*res);
                }
                return styles;
            }
        }
        if let Some(class) = self.class_of(ctx) {
            if let Some(t) = self.manifest_activity_themes.get(&class) {
                if *t != 0 {
                    styles.push(*t);
                    return styles;
                }
            }
        }
        if self.app_theme != 0 {
            styles.push(self.app_theme);
        }
        styles
    }

    /// The style list a `Theme` object resolves against: its
    /// bound context's styles (read live, so `setTheme` shows
    /// through) plus the styles `applyStyle` stacked on top.
    fn theme_styles(&self, theme: Value) -> Vec<u32> {
        let Some(slot) = self.obj_slot(theme) else {
            return Vec::new();
        };
        let HleObject::Theme { context, applied } = &self.objects[slot] else {
            return Vec::new();
        };
        let (context, applied) = (*context, applied.clone());
        let mut styles = context.map(|c| self.context_styles(c)).unwrap_or_default();
        styles.extend(applied);
        styles
    }

    /// The raw value `attr` has in `style`'s own bag or the
    /// nearest ancestor's — one style's parent chain, child
    /// first. `None` when no bag in the chain defines it.
    fn style_chain_attr(&self, style: u32, attr: u32) -> Option<ResValue> {
        let res = self.resources.as_ref()?;
        for s in res.style_chain(style) {
            if let Some(bag) = res.style_bag(s) {
                if let Some((_, v)) = bag.entries.iter().find(|(a, _)| *a == attr) {
                    return Some(*v);
                }
            }
        }
        None
    }

    /// Resolve `attr` against a whole theme (a style list in
    /// application order): the last-applied style whose chain
    /// defines the attribute wins, and `?attr/…` references in
    /// the found value are chased against the same theme.
    fn resolve_theme_attr(&self, styles: &[u32], attr: u32) -> Option<TypedVal> {
        for style in styles.iter().rev() {
            if let Some(v) = self.style_chain_attr(*style, attr) {
                return Some(self.materialise_typed(styles, v, 0));
            }
        }
        None
    }

    /// Turn a raw resource value found during theme resolution
    /// into a `TypedVal`: theme-attribute references are chased
    /// (depth-capped; an unresolvable one stays an attribute
    /// value, as an unresolved `?attr` does in a real
    /// TypedValue), references stay references (with `res_id`
    /// recording what they point at), strings are materialised
    /// from the pool.
    fn materialise_typed(&self, styles: &[u32], v: ResValue, depth: u32) -> TypedVal {
        use crate::apkrt::binxml::{TYPE_ATTRIBUTE, TYPE_REFERENCE, TYPE_STRING};
        match v.ty {
            TYPE_ATTRIBUTE => {
                if depth < 8 {
                    if let Some(tv) = self.resolve_theme_attr(styles, v.data) {
                        return tv;
                    }
                }
                TypedVal {
                    ty: TYPE_ATTRIBUTE,
                    data: v.data,
                    string: None,
                    string_obj: None,
                    res_id: 0,
                }
            }
            TYPE_REFERENCE => TypedVal {
                ty: TYPE_REFERENCE,
                data: v.data,
                string: None,
                string_obj: None,
                res_id: v.data,
            },
            TYPE_STRING => {
                let string = self
                    .resources
                    .as_ref()
                    .and_then(|r| r.pool_string(v.data));
                TypedVal {
                    ty: TYPE_STRING,
                    data: v.data,
                    string,
                    string_obj: None,
                    res_id: 0,
                }
            }
            _ => TypedVal {
                ty: v.ty,
                data: v.data,
                string: None,
                string_obj: None,
                res_id: 0,
            },
        }
    }

    /// The elements of an `int[]` object — the shape a styleable
    /// array (`R$styleable.…`) has when `obtainStyledAttributes`
    /// receives it.
    fn int_array_elems(&self, v: Value) -> Option<Vec<i32>> {
        match &self.objects[self.obj_slot(v)?] {
            HleObject::Array { elems, .. } => {
                Some(elems.iter().map(|e| e.as_int()).collect())
            }
            _ => None,
        }
    }

    /// The `AttributeSet` contents of an XML parser object: the
    /// attributes of the element the parser is positioned on, as
    /// (attribute ID, typed value, literal string) triples, plus
    /// the element's `style` attribute reference when it carries
    /// one. The literal string matters (fork milestone 18): a
    /// compiled document's string attribute indexes the
    /// *document's* string pool, which the binxml parser already
    /// resolved into `XmlAttr::raw` — the resource table's pool
    /// that `materialise_typed` consults knows nothing of it, so
    /// without the raw string a preference's `android:key`
    /// (a literal in the XML) materialised as an unrelated
    /// table string and `findPreference` found nothing.
    fn attr_set_of(
        &self,
        v: Value,
    ) -> Option<(Vec<(u32, ResValue, Option<String>)>, u32)> {
        let slot = self.obj_slot(v)?;
        let HleObject::XmlParser { events, pos } = &self.objects[slot] else {
            return None;
        };
        let idx = if *pos < 0 { return None } else { *pos as usize };
        let XmlEvent::Start { attrs, .. } = events.get(idx)? else {
            return None;
        };
        let mut values = Vec::with_capacity(attrs.len());
        let mut style = 0;
        for a in attrs {
            if a.name == "style" && a.value.ty == crate::apkrt::binxml::TYPE_REFERENCE {
                style = a.value.data;
            }
            if a.res_id != 0 {
                let literal = if a.value.ty == crate::apkrt::binxml::TYPE_STRING {
                    a.raw.clone()
                } else {
                    None
                };
                values.push((a.res_id, a.value, literal));
            }
        }
        Some((values, style))
    }

    /// Build the `TypedArray` for one `obtainStyledAttributes`
    /// call, with Android's resolution order per attribute:
    /// the AttributeSet's own value, the AttributeSet's `style`,
    /// the style `def_style_attr` names in the theme,
    /// `def_style_res`, and finally the theme itself.
    fn obtain_styled(
        &mut self,
        styles: &[u32],
        set: Option<(Vec<(u32, ResValue, Option<String>)>, u32)>,
        attrs: &[i32],
        def_style_attr: i32,
        def_style_res: i32,
    ) -> Value {
        let mut values: Vec<Option<TypedVal>> = Vec::with_capacity(attrs.len());
        for &attr in attrs {
            let attr = attr as u32;
            let mut found: Option<TypedVal> = None;
            if let Some((set_values, set_style)) = &set {
                if let Some((_, v, literal)) =
                    set_values.iter().find(|(a, _, _)| *a == attr)
                {
                    let mut tv = self.materialise_typed(styles, *v, 0);
                    // A document-literal string (fork milestone
                    // 18): the document pool's resolution wins
                    // over the table pool's (see `attr_set_of`).
                    if let Some(lit) = literal {
                        tv.string = Some(lit.clone());
                    }
                    found = Some(tv);
                } else if *set_style != 0 {
                    if let Some(v) = self.style_chain_attr(*set_style, attr) {
                        found = Some(self.materialise_typed(styles, v, 0));
                    }
                }
            }
            if found.is_none() && def_style_attr != 0 {
                if let Some(tv) = self.resolve_theme_attr(styles, def_style_attr as u32) {
                    if tv.ty == crate::apkrt::binxml::TYPE_REFERENCE && tv.data != 0 {
                        if let Some(v) = self.style_chain_attr(tv.data, attr) {
                            found = Some(self.materialise_typed(styles, v, 0));
                        }
                    }
                }
            }
            if found.is_none() && def_style_res != 0 {
                if let Some(v) = self.style_chain_attr(def_style_res as u32, attr) {
                    found = Some(self.materialise_typed(styles, v, 0));
                }
            }
            if found.is_none() {
                found = self.resolve_theme_attr(styles, attr);
            }
            values.push(found);
        }
        self.objects.push(HleObject::TypedArray { values });
        Value::Obj(self.objects.len() as u32)
    }

    /// The shared `Theme` object for a context (Android returns
    /// the same object for repeated `getTheme()` calls).
    fn theme_for_context(&mut self, ctx: Value) -> Option<Value> {
        let key = self.obj_key(ctx)?;
        if let Some(t) = self.context_themes.get(&key) {
            return Some(*t);
        }
        self.objects.push(HleObject::Theme {
            context: Some(ctx),
            applied: Vec::new(),
        });
        let t = Value::Obj(self.objects.len() as u32);
        self.context_themes.insert(key, t);
        Some(t)
    }

    /// Store a resolved value into a `TypedValue` out-parameter:
    /// the value lands in `typed_values`, and its `string` field
    /// object is allocated now (the field hook that serves the
    /// object's fields cannot allocate through `&self`).
    fn fill_typed_value(&mut self, out: Value, tv: &TypedVal) {
        let Some(key) = self.obj_key(out) else {
            return;
        };
        let mut tv = tv.clone();
        if tv.string_obj.is_none() {
            if let Some(s) = &tv.string {
                tv.string_obj = Some(self.alloc_string(s.clone()));
            }
        }
        self.typed_values.insert(key, tv);
    }

    /// Parse the argument shapes of the `obtainStyledAttributes`
    /// overload family against a base style list and run the
    /// resolution. `args` includes the receiver at index 0.
    fn obtain_styled_dispatch(
        &mut self,
        base_styles: &[u32],
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let params = &method.proto.parameters;
        let first = params.first().map(|s| s.as_str());
        match first {
            Some("[I") => {
                let attrs = self.int_array_elems(*args.get(1)?)?;
                Some(self.obtain_styled(base_styles, None, &attrs, 0, 0))
            }
            Some("I") => {
                // (styleRes, attrs): the style applies on top of
                // the theme for this call.
                let extra = args.get(1)?.as_int() as u32;
                let attrs = self.int_array_elems(*args.get(2)?)?;
                let mut styles = base_styles.to_vec();
                if extra != 0 {
                    styles.push(extra);
                }
                Some(self.obtain_styled(&styles, None, &attrs, 0, 0))
            }
            Some("Landroid/util/AttributeSet;") => {
                let set_arg = *args.get(1)?;
                let set = if Self::is_null_ref(set_arg) {
                    None
                } else {
                    self.attr_set_of(set_arg)
                };
                let attrs = self.int_array_elems(*args.get(2)?)?;
                let def_style_attr = args.get(3).map(|v| v.as_int()).unwrap_or(0);
                let def_style_res = args.get(4).map(|v| v.as_int()).unwrap_or(0);
                Some(self.obtain_styled(
                    base_styles,
                    set,
                    &attrs,
                    def_style_attr,
                    def_style_res,
                ))
            }
            _ => None,
        }
    }

    /// Theme surface (fork milestone 17): `Resources$Theme`
    /// methods on Theme objects, `ContextThemeWrapper`
    /// construction and accessors, and the `Context` theme trio
    /// (`getTheme` / `setTheme` / `obtainStyledAttributes`) on
    /// context receivers. Runs before the generic Context handler
    /// so wrappers — which are never on the activity stack — and
    /// Theme objects resolve here.
    fn try_invoke_theme(&mut self, method: &MethodId, args: &[Value]) -> Option<Value> {
        let name = method.name.as_str();
        let recv = *args.first()?;

        // Resources$Theme methods, dispatched by receiver kind.
        if let Some(slot) = self.obj_slot(recv) {
            if matches!(self.objects[slot], HleObject::Theme { .. }) {
                let styles = self.theme_styles(recv);
                return match name {
                    "obtainStyledAttributes" => {
                        self.obtain_styled_dispatch(&styles, method, args)
                    }
                    "resolveAttribute" => {
                        let attr = args.get(1)?.as_int() as u32;
                        let out = *args.get(2)?;
                        let resolve_refs =
                            args.get(3).map(|v| v.as_int() != 0).unwrap_or(true);
                        match self.resolve_theme_attr(&styles, attr) {
                            Some(mut tv) => {
                                if resolve_refs
                                    && tv.ty == crate::apkrt::binxml::TYPE_REFERENCE
                                {
                                    if let Some(res) = self.resources.as_ref() {
                                        let resolved = res.resolve_value(ResValue {
                                            ty: tv.ty,
                                            data: tv.data,
                                        });
                                        let keep_res = tv.res_id;
                                        tv = self.materialise_typed(&styles, resolved, 0);
                                        tv.res_id = keep_res;
                                    }
                                }
                                self.fill_typed_value(out, &tv);
                                Some(Value::Int(1))
                            }
                            None => Some(Value::Int(0)),
                        }
                    }
                    "applyStyle" => {
                        let res = args.get(1)?.as_int() as u32;
                        if let HleObject::Theme { applied, .. } =
                            &mut self.objects[slot]
                        {
                            if res != 0 {
                                applied.push(res);
                            }
                        }
                        Some(Value::Int(0))
                    }
                    "setTo" => {
                        let other = *args.get(1)?;
                        let other_styles = match self.obj_slot(other) {
                            Some(os) => match &self.objects[os] {
                                HleObject::Theme { context, applied } => {
                                    Some((*context, applied.clone()))
                                }
                                _ => None,
                            },
                            None => None,
                        };
                        if let Some((ctx, applied)) = other_styles {
                            if let HleObject::Theme {
                                context,
                                applied: mine,
                            } = &mut self.objects[slot]
                            {
                                *context = ctx;
                                *mine = applied;
                            }
                        }
                        Some(Value::Int(0))
                    }
                    "getChangingConfigurations" => Some(Value::Int(0)),
                    _ => None,
                };
            }
        }

        // ContextThemeWrapper / ContextWrapper construction:
        // record the wrapped base and theme so the wrapper's own
        // theme queries resolve. Only the exact framework classes
        // are recorded — an Activity under construction chains
        // through these constructors too, and its receiver class
        // is the app's activity, never the wrapper class itself.
        if name == "<init>"
            && (method.class == "Landroid/view/ContextThemeWrapper;"
                || method.class == "Landroid/content/ContextWrapper;")
        {
            let recv_class = self.class_of(recv)?;
            if recv_class == method.class {
                let base = *args.get(1)?;
                let params = &method.proto.parameters;
                let styles: Vec<u32> = match params.get(1).map(|s| s.as_str()) {
                    Some("I") => vec![args.get(2).map(|v| v.as_int() as u32).unwrap_or(0)],
                    Some("Landroid/content/res/Resources$Theme;") => {
                        let theme_obj = *args.get(2)?;
                        self.theme_styles(theme_obj)
                    }
                    _ => Vec::new(),
                };
                if let Some(key) = self.obj_key(recv) {
                    self.wrapper_themes.insert(key, (base, styles));
                }
            }
            return Some(Value::Int(0));
        }

        // The Context theme trio, by name on context receivers.
        if !self.is_context_receiver(recv) {
            return None;
        }
        match name {
            "getTheme" => self.theme_for_context(recv),
            "setTheme" => {
                let res = args.get(1)?.as_int() as u32;
                if let Some(key) = self.obj_key(recv) {
                    self.theme_overrides.insert(key, res);
                }
                Some(Value::Int(0))
            }
            "getBaseContext" => {
                let key = self.obj_key(recv)?;
                self.wrapper_themes.get(&key).map(|(base, _)| *base)
            }
            "obtainStyledAttributes" => {
                let styles = self.context_styles(recv);
                self.obtain_styled_dispatch(&styles, method, args)
            }
            _ => None,
        }
    }

    /// A dimension value in physical pixels (fork milestone
    /// 17): the table's dp conversion scaled by the emulated
    /// device density — the shared `Configuration` reports
    /// `densityDpi = 320`, i.e. 2 px per dp. References to
    /// dimension resources are followed. `None` for non-dimension
    /// values (the caller answers with its default).
    fn dimension_px(&self, tv: &TypedVal) -> Option<f32> {
        use crate::apkrt::binxml::{TYPE_DIMENSION, TYPE_REFERENCE};
        let v = match tv.ty {
            TYPE_DIMENSION => ResValue {
                ty: tv.ty,
                data: tv.data,
            },
            TYPE_REFERENCE => self.resources.as_ref()?.resolve_value(ResValue {
                ty: tv.ty,
                data: tv.data,
            }),
            _ => return None,
        };
        if v.ty != TYPE_DIMENSION {
            return None;
        }
        Some(crate::apkrt::binxml::dimension_to_dp(v.data) * 2.0)
    }

    /// The string a `TypedArray` slot reads as (fork milestone
    /// 17): its own string for string values, or the string a
    /// reference chain ends at. `None` for anything else —
    /// `getString` returns null there, as Android's does.
    fn typed_string(&self, tv: &TypedVal) -> Option<String> {
        use crate::apkrt::binxml::{TYPE_REFERENCE, TYPE_STRING};
        match tv.ty {
            TYPE_STRING => tv.string.clone(),
            TYPE_REFERENCE => {
                let res = self.resources.as_ref()?;
                let rv = res.resolve_value(ResValue {
                    ty: tv.ty,
                    data: tv.data,
                });
                if rv.ty == TYPE_STRING {
                    res.pool_string(rv.data)
                } else {
                    None
                }
            }
            // AOSP `TypedValue.coerceToString` (fork milestone
            // 18): `TypedArray.getString` on a scalar slot formats
            // it rather than returning null — a preference's
            // `android:defaultValue="0"` compiles to an int-typed
            // value, and ListPreference reads its default through
            // getString.
            0x10 => Some((tv.data as i32).to_string()),
            0x11 => Some(format!("0x{:x}", tv.data)),
            0x12 => Some(if tv.data != 0 { "true" } else { "false" }.to_string()),
            0x04 => Some(java_float_string(f32::from_bits(tv.data))),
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
        // The Application object is a context too (fork milestone
        // 16): AppCompat asks `getApplicationContext().getResources()`
        // during delegate setup, and the application is never on
        // the activity stack.
        let is_application = self.application == Some(recv);
        // A running service is a context too (fork milestone 18):
        // services call `getApplicationContext()`,
        // `registerReceiver(...)`, `stopSelf()` and friends on
        // themselves, and none of that works if the surface only
        // recognises activities.
        let is_service = self
            .running_services
            .values()
            .any(|r| r.instance == recv);
        if !on_stack && !is_application && !is_service && !self.activity_stack.is_empty() {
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
            // Milestone 16: the options-menu surface on Activity.
            // One shared inflater per session; invalidation is
            // recorded and drained by the runtime, which re-runs
            // the activity's menu callbacks between batches.
            // `Context.getDrawable(int)` (fork milestone 17):
            // the platform convenience modern AndroidX calls
            // (ContextCompat delegates here on API 21+) — it is
            // `getResources().getDrawable(id, getTheme())`, so it
            // yields the same platform-class Drawable handle.
            "getDrawable"
                if method.proto.parameters.first().map(|s| s.as_str()) == Some("I") =>
            {
                let id = args.get(1)?.as_int() as u32;
                let known = self
                    .resources
                    .as_ref()
                    .map(|r| r.name_of(id).is_some())
                    .unwrap_or(false);
                if known {
                    self.objects.push(HleObject::Drawable(id));
                    Some(Value::Obj(self.objects.len() as u32))
                } else {
                    Some(Value::Obj(0))
                }
            }
            "getMenuInflater" => {
                if let Some(inf) = self.menu_inflater {
                    return Some(inf);
                }
                self.objects.push(HleObject::MenuInflater);
                let inf = Value::Obj(self.objects.len() as u32);
                self.menu_inflater = Some(inf);
                Some(inf)
            }
            "invalidateOptionsMenu" => {
                self.pending_menu_refresh = Some(recv);
                Some(Value::Int(0))
            }
            "openOptionsMenu" | "closeOptionsMenu" => Some(Value::Int(0)),
            // The attached Application (fork milestone 16): ART
            // sets it before onCreate, and AndroidX refuses to
            // hand out a ViewModelStore while it is null.
            "getApplication" | "getApplicationContext" => {
                Some(self.application())
            }
            // The activity's Window (fork milestone 16).
            "getWindow" => self.window_for_activity(recv),
            "getPackageManager" => Some(self.package_manager()),
            // `Context.getApplicationInfo` (fork milestone 17):
            // the loaded APK's own info object — AppCompat's
            // ActionBarPolicy reads `targetSdkVersion` off it
            // during action-bar setup.
            "getApplicationInfo" => Some(self.application_info()),
            // `Context.getAssets` (fork milestone 17): the
            // shared AssetManager over the APK's assets.
            "getAssets" => Some(self.asset_manager()),
            "getFragmentManager" => self.framework_fragment_manager(recv),
            // The activity's layout inflater is the
            // "layout_inflater" system service (fork milestone
            // 16) — ViewBinding's generated `inflate` calls it
            // unconditionally.
            "getLayoutInflater" => Some(self.system_service("layout_inflater")),
            // Styled attributes are resolved for real by
            // `try_invoke_theme` (fork milestone 17), which runs
            // earlier in the dispatch chain.
            // One inert-but-real object per service name (fork
            // milestone 16). Android returns null for unknown
            // names; an inert Object handle is returned instead
            // so a call chain on an unmodelled service degrades
            // to stub answers rather than an NPE cascade.
            "getSystemService" => {
                // Both forms (fork milestone 17): by name, and by
                // class — `ContextCompat.getSystemService(ctx,
                // ShortcutManager.class)` is how AndroidX asks.
                // The class form resolves through the same
                // registry names Android's SystemServiceRegistry
                // uses, so the returned handle carries the
                // requested class and check-casts pass.
                let name = match args.get(1) {
                    Some(v) => match self.string_content(*v) {
                        Some(s) => s,
                        None => match self.obj_slot(*v).map(|s| &self.objects[s]) {
                            Some(HleObject::Class(desc)) => {
                                service_name_for_class(desc).to_string()
                            }
                            _ => String::new(),
                        },
                    },
                    None => String::new(),
                };
                Some(self.system_service(&name))
            }
            "getPackageName" => {
                let pkg = self.package_name.clone();
                Some(self.alloc_string(pkg))
            }
            // The app's class loader (fork milestone 19):
            // PreferenceInflater and friends call
            // `context.getClassLoader().loadClass(...)` while
            // inflating; the stub's null NPE'd them.
            "getClassLoader" => Some(self.app_class_loader()),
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
            // Databases on the Context surface (fork milestone
            // 19): the helper-less open path and its neighbours,
            // implemented in `hle_db` over the same stores the
            // SQLiteOpenHelper surface uses.
            "openOrCreateDatabase" => self.context_open_database(args),
            "getDatabasePath" => self.context_database_path(args),
            "deleteDatabase" => self.context_delete_database(args),
            "databaseList" => self.context_database_list(),
            // App-private directories (fork milestone 19): real
            // `File` objects at the paths a device would use, so
            // startup code chaining `getFilesDir().getPath()` (or
            // building child files) works instead of NPE-ing on a
            // null the old stub returned.
            "getFilesDir" => {
                let p = format!("/data/data/{}/files", self.package_name);
                Some(self.alloc_file(p))
            }
            "getCacheDir" => {
                let p = format!("/data/data/{}/cache", self.package_name);
                Some(self.alloc_file(p))
            }
            "getCodeCacheDir" => {
                let p = format!("/data/data/{}/code_cache", self.package_name);
                Some(self.alloc_file(p))
            }
            "getDataDir" => {
                let p = format!("/data/data/{}", self.package_name);
                Some(self.alloc_file(p))
            }
            "getNoBackupFilesDir" => {
                let p = format!("/data/data/{}/no_backup", self.package_name);
                Some(self.alloc_file(p))
            }
            "getExternalFilesDir" => {
                let kind = args
                    .get(1)
                    .and_then(|v| self.string_content(*v))
                    .unwrap_or_default();
                let base = format!("/sdcard/Android/data/{}/files", self.package_name);
                let p = if kind.is_empty() {
                    base
                } else {
                    format!("{base}/{kind}")
                };
                Some(self.alloc_file(p))
            }
            "getExternalCacheDir" => {
                let p = format!("/sdcard/Android/data/{}/cache", self.package_name);
                Some(self.alloc_file(p))
            }
            "getObbDir" => {
                let p = format!("/sdcard/Android/obb/{}", self.package_name);
                Some(self.alloc_file(p))
            }
            "getDir" => {
                let dir = self.string_content(*args.get(1)?).unwrap_or_default();
                let p = format!("/data/data/{}/app_{dir}", self.package_name);
                Some(self.alloc_file(p))
            }
            "getFileStreamPath" => {
                let file = self.string_content(*args.get(1)?).unwrap_or_default();
                let p = format!("/data/data/{}/files/{file}", self.package_name);
                Some(self.alloc_file(p))
            }
            // ---------------------------------------------------------------
            // Services and broadcasts (fork milestone 18). Like
            // startActivity, these are recorded, not executed: HLE
            // methods cannot run DEX code, so the runtime drains
            // `pending_service_ops` / `pending_broadcasts` between
            // host entry points (`AppRuntime::drain_services`),
            // which is also Android's shape — a started service's
            // onCreate runs after the caller's current callback.
            // Only explicit-component intents are honoured;
            // implicit service intents have been illegal on real
            // Android since API 21 and answer null/false here.
            // ---------------------------------------------------------------
            "startService" | "startForegroundService" => {
                let intent = *args.get(1)?;
                let islot = self.obj_slot(intent)?;
                if !matches!(self.objects[islot], HleObject::Intent { .. }) {
                    return None;
                }
                let foreground = name == "startForegroundService";
                match self.intent_target(intent) {
                    Some(target) => {
                        self.log_line(format!(
                            "{}: -> {}",
                            if foreground {
                                "startForegroundService"
                            } else {
                                "startService"
                            },
                            dotted_name(&target)
                        ));
                        self.pending_service_ops.push_back(ServiceOp::Start {
                            intent,
                            foreground,
                        });
                        let pkg = self.package_name.clone();
                        Some(self.alloc_component_name(pkg, dotted_name(&target)))
                    }
                    None => {
                        self.log_line(format!(
                            "{}: implicit service intent is not supported",
                            if foreground {
                                "startForegroundService"
                            } else {
                                "startService"
                            }
                        ));
                        Some(Value::Obj(0))
                    }
                }
            }
            "stopService" => {
                let intent = *args.get(1)?;
                match self.intent_target(intent) {
                    Some(target) => {
                        let live = self.running_services.contains_key(&target)
                            || self.pending_service_ops.iter().any(|op| matches!(
                                op,
                                ServiceOp::Start { intent: i, .. }
                                    if self.intent_target(*i).as_deref()
                                        == Some(target.as_str())
                            ));
                        self.log_line(format!(
                            "stopService: -> {}",
                            dotted_name(&target)
                        ));
                        self.pending_service_ops
                            .push_back(ServiceOp::Stop { intent });
                        Some(Value::Int(live as i32))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            "bindService" => {
                let intent = *args.get(1)?;
                let conn = *args.get(2)?;
                let flags = args.get(3).map(|v| v.as_int()).unwrap_or(0);
                match self.intent_target(intent) {
                    Some(target) => {
                        self.log_line(format!(
                            "bindService: -> {} (flags={flags})",
                            dotted_name(&target)
                        ));
                        self.pending_service_ops.push_back(ServiceOp::Bind {
                            intent,
                            conn,
                            flags,
                        });
                        Some(Value::Int(1))
                    }
                    None => Some(Value::Int(0)),
                }
            }
            "unbindService" => {
                let conn = *args.get(1)?;
                self.pending_service_ops
                    .push_back(ServiceOp::Unbind { conn });
                Some(Value::Int(0))
            }
            "registerReceiver" => {
                // Overloads: (receiver, filter), (receiver,
                // filter, int), (receiver, filter, String,
                // Handler[, int]). The receiver is the first
                // argument; the filter is whichever argument is
                // an IntentFilter object. A null receiver is the
                // sticky-broadcast query form — no registration,
                // and no sticky intent is modelled, so it answers
                // null like the rest.
                let receiver = *args.get(1)?;
                if Self::is_null_ref(receiver) {
                    return Some(Value::Obj(0));
                }
                let filter = args
                    .iter()
                    .skip(2)
                    .find(|v| {
                        self.obj_slot(**v).is_some_and(|s| {
                            matches!(self.objects[s], HleObject::IntentFilter { .. })
                        })
                    })
                    .copied();
                let actions = filter
                    .map(|f| self.intent_filter_actions(f))
                    .unwrap_or_default();
                self.log_line(format!(
                    "registerReceiver: {} for [{}]",
                    self.class_of(receiver)
                        .map(|c| dotted_name(&c))
                        .unwrap_or_else(|| "?".to_string()),
                    actions.join(", ")
                ));
                self.broadcast_receivers.push((receiver, actions, recv));
                Some(Value::Obj(0))
            }
            "unregisterReceiver" => {
                let receiver = *args.get(1)?;
                self.broadcast_receivers
                    .retain(|(r, _, _)| *r != receiver);
                Some(Value::Int(0))
            }
            "sendBroadcast" | "sendOrderedBroadcast" => {
                let intent = *args.get(1)?;
                let islot = self.obj_slot(intent)?;
                if !matches!(self.objects[islot], HleObject::Intent { .. }) {
                    return None;
                }
                let action = self
                    .intent_action(intent)
                    .unwrap_or_else(|| "(no action)".to_string());
                self.log_line(format!("sendBroadcast: {action}"));
                self.pending_broadcasts.push_back(intent);
                Some(Value::Int(0))
            }
            // `Service.startForeground(int, Notification[, int])`
            // (fork milestone 18): the notification is recorded
            // and logged — there is no shade to post it to — and
            // the service's record is marked foreground.
            "startForeground" => {
                let id = args.get(1)?.as_int();
                let notification = args.get(2).copied().unwrap_or(Value::Obj(0));
                if let Some(rec) = self
                    .running_services
                    .values_mut()
                    .find(|r| r.instance == recv)
                {
                    rec.foreground = true;
                }
                self.foreground_notifications.retain(|(n, _)| *n != id);
                self.foreground_notifications.push((id, notification));
                self.log_line(format!("service: startForeground(id={id})"));
                Some(Value::Int(0))
            }
            "stopForeground" => {
                if let Some(rec) = self
                    .running_services
                    .values_mut()
                    .find(|r| r.instance == recv)
                {
                    rec.foreground = false;
                }
                self.log_line("service: stopForeground".to_string());
                Some(Value::Int(0))
            }
            // `Service.stopSelf()` / `stopSelf(int)` (fork
            // milestone 18): recorded like every other service
            // operation; the runtime destroys the service at the
            // next drain.
            "stopSelf" => {
                let start_id = args.get(1).map(|v| v.as_int());
                self.pending_service_ops.push_back(ServiceOp::StopSelf {
                    service: recv,
                    start_id,
                });
                Some(Value::Int(0))
            }
            "stopSelfResult" => {
                let start_id = args.get(1)?.as_int();
                let matches_latest = self
                    .running_services
                    .values()
                    .find(|r| r.instance == recv)
                    .is_some_and(|r| r.last_start_id == start_id);
                if matches_latest {
                    self.pending_service_ops.push_back(ServiceOp::StopSelf {
                        service: recv,
                        start_id: Some(start_id),
                    });
                }
                Some(Value::Int(matches_latest as i32))
            }
            // `ContextWrapper.getBaseContext` (fork milestone
            // 18): the base context of every runtime-created
            // component is the application context in this model.
            "getBaseContext" => Some(self.application()),
            // `Context.getApplicationContext()` (fork milestone
            // 18): every context in an app process — activity,
            // service, or the application itself — reaches the
            // one Application object. A *service* receiver lands
            // here (the activity handler has its own arm), and
            // Coffee's `ForegroundService.onDestroy` null-checks
            // the result: "getApplicationContext(...) must not
            // be null" was the fault when this fell through.
            "getApplicationContext" | "getApplication" => Some(self.application()),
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
            // `View.getContext` (fork milestone 17): views do
            // not carry their creating context in this host; the
            // context a view tree belongs to is the activity it
            // was inflated for — the top of the activity stack —
            // or the Application before any activity exists.
            // AppCompat's ToolbarWidgetWrapper pulls the themed
            // context from its Toolbar exactly here.
            "getContext" => Some(
                self.activity_stack
                    .last()
                    .map(|s| s.activity)
                    .or(self.application)
                    .unwrap_or(Value::Obj(0)),
            ),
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
            // `TextView.getLayout` (fork milestone 17): a
            // Layout snapshot over the view's current text.
            "getLayout" => {
                let text = self.view_text(recv).unwrap_or_default();
                self.objects.push(HleObject::TextLayout { text });
                Some(Value::Obj(self.objects.len() as u32))
            }
            // `View.getResources` (fork milestone 17): the app's
            // shared resources, as `getContext().getResources()`
            // would answer.
            "getResources" => {
                self.objects.push(HleObject::AndroidResources);
                Some(Value::Obj(self.objects.len() as u32))
            }
            // The compound-drawable slots (fork milestone 17):
            // a real four-element array (entries null until set),
            // never null itself — MaterialButton's constructor
            // indexes it unconditionally.
            "getCompoundDrawables" | "getCompoundDrawablesRelative" => {
                Some(self.alloc_array_elems_typed(
                    vec![Value::Obj(0); 4],
                    Some("Landroid/graphics/drawable/Drawable;".to_string()),
                ))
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
                let found = self.find_view_by_id(recv, id).unwrap_or(Value::Obj(0));
                Some(found)
            }
            "setOrientation" | "setVisibility" | "setTextSize" | "setTextColor"
            | "setBackgroundColor" | "setLayoutParams" | "setGravity" | "setPadding" => {
                Some(Value::Int(0))
            }
            // android.widget.SearchView (fork milestone 16): a
            // menu item's action view (Editor's search item) is a
            // real view object of this class, and the app drives
            // it from onPrepareOptionsMenu. The query lives in the
            // view's text, like an EditText's; the configuration
            // setters and listener registrations are inert (there
            // is no search UI to submit through).
            "setSubmitButtonEnabled" | "setImeOptions" | "setOnQueryTextListener"
            | "setOnCloseListener" | "setOnSearchClickListener" | "setQueryHint"
            | "setIconifiedByDefault" => Some(Value::Int(0)),
            "getQuery" => {
                let text = self.view_text(recv).unwrap_or_default();
                Some(self.alloc_string(text))
            }
            "setQuery" => {
                if let Some(q) = args.get(1).and_then(|v| self.string_content(*v)) {
                    self.set_view_text_value(recv, &q);
                }
                Some(Value::Int(0))
            }
            "isIconified" => Some(Value::Int(0)),
            // android.webkit.WebView (fork milestone 16): the
            // settings object is real (apps configure it
            // unconditionally at startup); navigation calls are
            // accepted and dropped — there is no web engine
            // behind this view (architectural blocker, see
            // MILESTONE.md). `getUrl` answers the last URL a
            // load call named, so state reads stay plausible.
            "getSettings" => {
                // Only WebView has this method (the return type
                // identifies it); the receiver may be an app
                // subclass of WebView (Diary's MarkdownView),
                // whose exact class the host cannot hierarchy-
                // check — the signature is the discriminator.
                if method.proto.return_type != "Landroid/webkit/WebSettings;" {
                    return None;
                }
                let key = self.obj_key(recv)?;
                if let Some(s) = self.web_settings.get(&key) {
                    return Some(*s);
                }
                self.objects.push(HleObject::WebSettings);
                let s = Value::Obj(self.objects.len() as u32);
                self.web_settings.insert(key, s);
                Some(s)
            }
            "loadUrl" | "loadData" | "loadDataWithBaseURL" => {
                if name == "loadUrl" {
                    if let Some(url) = args.get(1).and_then(|v| self.string_content(*v))
                    {
                        self.set_view_text_value(recv, &url);
                    }
                }
                Some(Value::Int(0))
            }
            "getUrl" | "getOriginalUrl" => {
                let url = self.view_text(recv).unwrap_or_default();
                if url.is_empty() {
                    Some(Value::Obj(0))
                } else {
                    Some(self.alloc_string(url))
                }
            }
            "setWebViewClient" | "setWebChromeClient" | "evaluateJavascript"
            | "reload" | "stopLoading" | "clearHistory" | "clearCache"
            | "onResume" | "onPause" | "destroy" => Some(Value::Int(0)),
            "canGoBack" | "canGoForward" => Some(Value::Int(0)),
            "goBack" | "goForward" => Some(Value::Int(0)),
            _ => None,
        }
    }

    /// Convert a fresh `new-instance` allocation for a view class into
    /// a view object. A chained superclass `<init>` (the object is
    /// already a view) is left untouched.
    fn init_view(&mut self, recv: Value) {
        let Some(slot) = self.obj_slot(recv) else { return };
        if let HleObject::Instance { class, fields, .. } = &self.objects[slot] {
            let class = class.clone();
            // Fields written before the framework superclass
            // constructor ran survive the conversion in the side
            // store (fork milestone 17); fields written after it
            // land there too via `set_field`.
            if !fields.is_empty() {
                if let Value::Obj(i) = recv {
                    self.extra_fields.insert(i, fields.clone());
                }
            }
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

    /// `android.view.ViewConfiguration` (fork milestone 18):
    /// `get(Context)` hands out a real handle; the scaled
    /// getters answer AOSP's standard values at the emulated
    /// density (320 dpi ⇒ density 2.0, the density this
    /// runtime's `Configuration` reports): touch slop 8dp,
    /// paging slop twice that, double-tap slop 100dp, fling
    /// velocities 50/8000 dp-scaled. The timeouts are AOSP's
    /// named constants.
    fn try_invoke_view_configuration(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        // Statics first (no receiver object).
        match name {
            "get" => {
                self.objects.push(HleObject::ViewConfiguration);
                return Some(Value::Obj(self.objects.len() as u32));
            }
            "getTapTimeout" => return Some(Value::Int(100)),
            "getDoubleTapTimeout" => return Some(Value::Int(300)),
            "getDoubleTapMinTime" => return Some(Value::Int(40)),
            "getLongPressTimeout" => return Some(Value::Int(400)),
            "getKeyRepeatTimeout" => return Some(Value::Int(500)),
            "getKeyRepeatDelay" => return Some(Value::Int(50)),
            "getGlobalActionKeyTimeout" => return Some(Value::Int(500)),
            "getZoomControlsTimeout" => return Some(Value::Int(1000)),
            "getScrollFriction" => {
                return Some(Value::Int(0.015f32.to_bits() as i32))
            }
            _ => {}
        }
        let recv = *args.first()?;
        let slot = self.obj_slot(recv)?;
        if !matches!(self.objects[slot], HleObject::ViewConfiguration) {
            return None;
        }
        let scaled = match name {
            "getScaledTouchSlop" => 16,
            "getScaledPagingTouchSlop" => 32,
            "getScaledDoubleTapSlop" => 200,
            "getScaledEdgeSlop" => 24,
            "getScaledWindowTouchSlop" => 16,
            "getScaledFadingEdgeLength" => 24,
            "getScaledMinimumFlingVelocity" => 100,
            "getScaledMaximumFlingVelocity" => 16000,
            "getScaledHoverSlop" => 8,
            "hasPermanentMenuKey" => 0,
            "getScaledHorizontalScrollFactor" => {
                return Some(Value::Int(128f32.to_bits() as i32))
            }
            "getScaledVerticalScrollFactor" => {
                return Some(Value::Int(128f32.to_bits() as i32))
            }
            _ => return None,
        };
        Some(Value::Int(scaled))
    }

    /// `android.text.TextUtils` statics (fork milestone 18):
    /// pure functions over CharSequences, answered exactly.
    /// `equals` is the load-bearing one (preference key lookup);
    /// the rest are the small deterministic members of the same
    /// family. Anything else keeps the generic stub.
    fn try_invoke_text_utils(
        &mut self,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let content = |v: Value| self.string_content(v);
        match method.name.as_str() {
            "equals" => {
                let a = args.first().copied().unwrap_or(Value::Obj(0));
                let b = args.get(1).copied().unwrap_or(Value::Obj(0));
                let eq = match (content(a), content(b)) {
                    (Some(x), Some(y)) => x == y,
                    (None, None) => {
                        Self::is_null_ref(a) && Self::is_null_ref(b)
                    }
                    _ => false,
                };
                Some(Value::Int(eq as i32))
            }
            "isEmpty" => {
                let a = args.first().copied().unwrap_or(Value::Obj(0));
                let empty = match content(a) {
                    Some(s) => s.is_empty(),
                    None => true,
                };
                Some(Value::Int(empty as i32))
            }
            "isDigitsOnly" => {
                let a = args.first().copied().unwrap_or(Value::Obj(0));
                let digits = content(a)
                    .map(|s| s.chars().all(|c| c.is_ascii_digit()))
                    .unwrap_or(false);
                Some(Value::Int(digits as i32))
            }
            "nullIfEmpty" => {
                let a = *args.first()?;
                match content(a) {
                    Some(s) if s.is_empty() => Some(Value::Obj(0)),
                    _ => Some(a),
                }
            }
            "getTrimmedLength" => {
                let a = args.first().copied().unwrap_or(Value::Obj(0));
                let len = content(a).map(|s| s.trim().len()).unwrap_or(0);
                Some(Value::Int(len as i32))
            }
            "concat" => {
                // Varargs of CharSequence, concatenated in order;
                // a null element contributes nothing.
                let mut out = String::new();
                if let Some(arr) = args.first() {
                    for e in self.array_elems(*arr) {
                        if let Some(s) = content(e) {
                            out.push_str(&s);
                        }
                    }
                }
                Some(self.alloc_string(out))
            }
            "join" => {
                // join(CharSequence delimiter, Iterable|Object[]).
                let delim = args
                    .first()
                    .and_then(|v| content(*v))
                    .unwrap_or_default();
                let mut elems: Vec<Value> = Vec::new();
                if let Some(v) = args.get(1) {
                    elems = self.array_elems(*v);
                    if elems.is_empty() {
                        if let Some(slot) = self.obj_slot(*v) {
                            if let HleObject::ArrayList(items) =
                                &self.objects[slot]
                            {
                                elems = items.clone();
                            }
                        }
                    }
                }
                let parts: Vec<String> = elems
                    .iter()
                    .filter_map(|e| content(*e))
                    .collect();
                Some(self.alloc_string(parts.join(&delim)))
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
                // The singleton / empty factories (fork
                // milestone 17): Kotlin's `listOf(x)` lowers to
                // `singletonList` and null-checks the result, so
                // the stubbed null was fatal. The JDK's are
                // immutable; ours are ordinary mutable
                // collections with the same contents (documented
                // leniency — mutation of one is a programming
                // error the JDK would throw on).
                "emptyList" => {
                    self.objects.push(HleObject::ArrayList(Vec::new()));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "emptySet" => {
                    self.objects.push(HleObject::HashSet(Vec::new()));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "emptyMap" => {
                    self.objects.push(HleObject::HashMap(Vec::new()));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "singletonList" => {
                    let elem = *args.first()?;
                    self.objects.push(HleObject::ArrayList(vec![elem]));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "singleton" => {
                    let elem = *args.first()?;
                    self.objects.push(HleObject::HashSet(vec![elem]));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "singletonMap" => {
                    let key = *args.first()?;
                    let val = *args.get(1)?;
                    self.objects.push(HleObject::HashMap(vec![(key, val)]));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "nCopies" => {
                    let n = args.first()?.as_int().max(0) as usize;
                    let elem = *args.get(1)?;
                    self.objects.push(HleObject::ArrayList(vec![elem; n]));
                    return Some(Value::Obj(self.objects.len() as u32));
                }
                "emptyIterator" => {
                    self.objects.push(HleObject::ArrayList(Vec::new()));
                    let list = Value::Obj(self.objects.len() as u32);
                    return Some(self.alloc_iterator(IterSource::ListOf(list)));
                }
                // The `unmodifiable*` views (fork milestone 17):
                // the JDK wraps the backing collection in a view
                // that throws on mutation. Here the backing
                // collection itself is returned — reads behave
                // identically; only the mutation-throws contract
                // is not enforced (documented leniency, the same
                // one the singleton factories above take).
                "unmodifiableList" | "unmodifiableSet" | "unmodifiableMap"
                | "unmodifiableCollection" | "unmodifiableSortedMap"
                | "unmodifiableSortedSet" | "unmodifiableNavigableMap"
                | "unmodifiableNavigableSet" => {
                    return Some(*args.first()?);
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

        // `Arrays.copyOf` / `copyOfRange` (fork milestone 16):
        // Kotlin's `ArraysKt.copyOf` null-checks the result, so
        // the stubbed null was fatal inside AppCompat preload.
        // The copy keeps the source array's component type and
        // pads with zero/null, as the JDK does.
        if class == "Ljava/util/Arrays;" && (name == "copyOf" || name == "copyOfRange") {
            let arr = *args.first()?;
            let slot = self.obj_slot(arr)?;
            let (elems, component) = match &self.objects[slot] {
                HleObject::Array {
                    elems, component, ..
                } => (elems.clone(), component.clone()),
                _ => return None,
            };
            let (from, to) = if name == "copyOf" {
                (0usize, args.get(1)?.as_int().max(0) as usize)
            } else {
                (
                    args.get(1)?.as_int().max(0) as usize,
                    args.get(2)?.as_int().max(0) as usize,
                )
            };
            if from > elems.len() || (name == "copyOfRange" && from > to) {
                self.raise_exception(
                    "Ljava/lang/ArrayIndexOutOfBoundsException;",
                    format!("copyOfRange from={from} to={to} len={}", elems.len()),
                );
                return Some(Value::Int(0));
            }
            let mut out: Vec<Value> = elems
                .iter()
                .skip(from)
                .take(to - from)
                .copied()
                .collect();
            out.resize(to - from, Value::Int(0));
            // A `copyOf(array, len, NewType.class)` overload names
            // the new component type explicitly.
            let component = match args.last().and_then(|v| self.class_descriptor(*v)) {
                Some(d) if d.starts_with('[') => Some(d[1..].to_string()),
                _ => component,
            };
            let len = out.len() as i32;
            self.objects.push(HleObject::Array {
                len,
                elems: out,
                component,
            });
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
                | HleObject::CopyOnWriteArrayList(_)
                | HleObject::CopyOnWriteArraySet(_)
                | HleObject::ArrayBackedList(_)
                | HleObject::HashMap(_)
                | HleObject::LinkedHashMap(_)
                | HleObject::WeakHashMap(_)
                | HleObject::HashSet(_)
                | HleObject::LinkedHashSet(_)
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
                    HleObject::HashSet(e)
                    | HleObject::LinkedHashSet(e)
                    | HleObject::CopyOnWriteArraySet(e) => {
                        match self.obj_slot(other) {
                            Some(os) => match &self.objects[os] {
                                HleObject::HashSet(o)
                                | HleObject::LinkedHashSet(o)
                                | HleObject::CopyOnWriteArraySet(o) => {
                                    e.len() == o.len()
                                        && e.iter().all(|a| {
                                            o.iter()
                                                .any(|b| self.values_equal(*a, *b))
                                        })
                                }
                                _ => false,
                            },
                            None => false,
                        }
                    }
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) => match self.map_pairs(other) {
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
                    HleObject::ArrayList(e)
                    | HleObject::CopyOnWriteArrayList(e)
                    | HleObject::LinkedList(e) => e.iter().fold(1i32, |acc, v| {
                        acc.wrapping_mul(31).wrapping_add(self.value_hash(*v))
                    }),
                    HleObject::ArrayBackedList(arr) => {
                        let elems = self.array_elems(*arr);
                        elems.iter().fold(1i32, |acc, v| {
                            acc.wrapping_mul(31).wrapping_add(self.value_hash(*v))
                        })
                    }
                    HleObject::HashSet(e)
                    | HleObject::LinkedHashSet(e)
                    | HleObject::CopyOnWriteArraySet(e) => e
                        .iter()
                        .fold(0i32, |acc, v| acc.wrapping_add(self.value_hash(*v))),
                    HleObject::HashMap(pairs) | HleObject::TreeMap(pairs) | HleObject::LinkedHashMap(pairs) => pairs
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
            HleObject::CopyOnWriteArrayList(_) => {
                self.invoke_array_list(recv, method, args)
            }
            HleObject::ArrayBackedList(_) => {
                self.invoke_array_backed_list(recv, method, args)
            }
            HleObject::HashSet(_) | HleObject::LinkedHashSet(_) => {
                self.invoke_hash_set(recv, method, args)
            }
            HleObject::CopyOnWriteArraySet(_) => {
                self.invoke_hash_set(recv, method, args)
            }
            HleObject::HashMap(_) => self.invoke_hash_map(recv, method, args),
            HleObject::LinkedHashMap(_) => self.invoke_hash_map(recv, method, args),
            HleObject::WeakHashMap(_) => self.invoke_weak_map(recv, method, args),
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
            "Ljava/util/concurrent/CopyOnWriteArrayList;" => {
                let elems = match p0 {
                    None => Vec::new(),
                    Some("Ljava/util/Collection;") => {
                        self.collection_elements(*args.get(1)?)?
                    }
                    Some("[Ljava/lang/Object;") => {
                        self.array_elems(*args.get(1)?)
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(
                    recv,
                    class,
                    HleObject::CopyOnWriteArrayList(elems),
                ) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/concurrent/CopyOnWriteArraySet;" => {
                let elems = match p0 {
                    None => Vec::new(),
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
                if self.convert_exact_instance(
                    recv,
                    class,
                    HleObject::CopyOnWriteArraySet(elems),
                ) {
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
            "Ljava/util/LinkedHashSet;" => {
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
                if self.convert_exact_instance(
                    recv,
                    class,
                    HleObject::LinkedHashSet(elems),
                ) {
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
            "Ljava/util/WeakHashMap;" => {
                let pairs = match p0 {
                    None | Some("I") | Some("IF") => Vec::new(),
                    Some("Ljava/util/Map;") => {
                        self.map_pairs(*args.get(1)?)?
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(
                    recv,
                    class,
                    HleObject::WeakHashMap(pairs),
                ) {
                    Some(Value::Int(0))
                } else {
                    None
                }
            }
            "Ljava/util/LinkedHashMap;" => {
                let pairs = match p0 {
                    None | Some("I") | Some("IF") | Some("IFZ") => Vec::new(),
                    Some("Ljava/util/Map;") => {
                        self.map_pairs(*args.get(1)?)?
                    }
                    _ => return None,
                };
                if self.convert_exact_instance(
                    recv,
                    class,
                    HleObject::LinkedHashMap(pairs),
                ) {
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
        let (mut elems, is_cow_list) = match &self.objects[slot] {
            HleObject::ArrayList(e) => (e.clone(), false),
            HleObject::CopyOnWriteArrayList(e) => (e.clone(), true),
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
                self.objects.push(if is_cow_list {
                    HleObject::CopyOnWriteArrayList(elems.clone())
                } else {
                    HleObject::ArrayList(elems.clone())
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            "ensureCapacity" | "trimToSize" => Some(Value::Int(0)),
            _ => None,
        };
        match &mut self.objects[slot] {
            HleObject::ArrayList(e) | HleObject::CopyOnWriteArrayList(e) => *e = elems,
            _ => {}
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
        let (mut elems, is_cow_set, is_linked_set) = match &self.objects[slot] {
            HleObject::HashSet(e) => (e.clone(), false, false),
            HleObject::LinkedHashSet(e) => (e.clone(), false, true),
            HleObject::CopyOnWriteArraySet(e) => (e.clone(), true, false),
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
                self.objects.push(if is_cow_set {
                    HleObject::CopyOnWriteArraySet(elems.clone())
                } else if is_linked_set {
                    HleObject::LinkedHashSet(elems.clone())
                } else {
                    HleObject::HashSet(elems.clone())
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        match &mut self.objects[slot] {
            HleObject::HashSet(e)
            | HleObject::LinkedHashSet(e)
            | HleObject::CopyOnWriteArraySet(e) => *e = elems,
            _ => {}
        }
        result
    }

    /// `java.util.WeakHashMap` methods (fork milestone 18): the
    /// Map surface with *identity* key comparison — the class's
    /// defining trait (it does not consult `equals`/`hashCode`).
    /// The views delegate to the same live view objects the
    /// HashMap family uses.
    fn invoke_weak_map(
        &mut self,
        recv: Value,
        method: &MethodId,
        args: &[Value],
    ) -> Option<Value> {
        let name = method.name.as_str();
        let slot = self.obj_slot(recv)?;
        let HleObject::WeakHashMap(p) = &self.objects[slot] else {
            return None;
        };
        let mut pairs = p.clone();
        let same = |a: Value, b: Value| a == b;
        let result = match name {
            "put" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter_mut().find(|(k, _)| same(*k, key)) {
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
                        .find(|(k, _)| same(*k, key))
                        .map(|(_, v)| *v)
                        .unwrap_or(Value::Obj(0)),
                )
            }
            "getOrDefault" => {
                let key = *args.get(1)?;
                let def = *args.get(2)?;
                match pairs.iter().find(|(k, _)| same(*k, key)) {
                    Some((_, v)) => Some(*v),
                    None => Some(def),
                }
            }
            "putIfAbsent" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter().find(|(k, _)| same(*k, key)) {
                    Some((_, v)) if *v != Value::Obj(0) => Some(*v),
                    _ => {
                        match pairs.iter_mut().find(|(k, _)| same(*k, key)) {
                            Some((_, old)) => *old = val,
                            None => pairs.push((key, val)),
                        }
                        Some(Value::Obj(0))
                    }
                }
            }
            "containsKey" => {
                let key = *args.get(1)?;
                Some(Value::Int(
                    pairs.iter().any(|(k, _)| same(*k, key)) as i32,
                ))
            }
            "containsValue" => {
                let target = *args.get(1)?;
                let found = pairs.iter().any(|(_, v)| self.values_equal(*v, target));
                Some(Value::Int(found as i32))
            }
            "remove" => {
                let key = *args.get(1)?;
                if method.proto.parameters.len() == 2 {
                    let val = *args.get(2)?;
                    match pairs.iter().position(|(k, v)| {
                        same(*k, key) && self.values_equal(*v, val)
                    }) {
                        Some(i) => {
                            pairs.remove(i);
                            Some(Value::Int(1))
                        }
                        None => Some(Value::Int(0)),
                    }
                } else {
                    match pairs.iter().position(|(k, _)| same(*k, key)) {
                        Some(i) => Some(pairs.remove(i).1),
                        None => Some(Value::Obj(0)),
                    }
                }
            }
            "replace" => {
                let key = *args.get(1)?;
                let val = *args.get(2)?;
                match pairs.iter_mut().find(|(k, _)| same(*k, key)) {
                    Some((_, old)) => Some(std::mem::replace(old, val)),
                    None => Some(Value::Obj(0)),
                }
            }
            "putAll" => {
                let src = self.map_pairs(*args.get(1)?)?;
                for (k, v) in src {
                    match pairs.iter_mut().find(|(ek, _)| same(*ek, k)) {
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
            "isEmpty" => Some(Value::Int(pairs.is_empty() as i32)),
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
                self.objects.push(HleObject::WeakHashMap(pairs.clone()));
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        if let HleObject::WeakHashMap(p) = &mut self.objects[slot] {
            *p = pairs;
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
        // HashMap and LinkedHashMap share this implementation
        // (fork milestone 16); the variant is preserved on
        // write-back and clone.
        let (mut pairs, is_linked) = match &self.objects[slot] {
            HleObject::HashMap(p) => (p.clone(), false),
            HleObject::LinkedHashMap(p) => (p.clone(), true),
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
                self.objects.push(if is_linked {
                    HleObject::LinkedHashMap(pairs.clone())
                } else {
                    HleObject::HashMap(pairs.clone())
                });
                Some(Value::Obj(self.objects.len() as u32))
            }
            _ => None,
        };
        match &mut self.objects[slot] {
            HleObject::HashMap(p) | HleObject::LinkedHashMap(p) => *p = pairs,
            _ => {}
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
                    if let HleObject::HashMap(p) | HleObject::LinkedHashMap(p) = &mut self.objects[ms] {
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
                            if let HleObject::HashMap(p) | HleObject::LinkedHashMap(p) = &mut self.objects[ms] {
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
                    if let HleObject::HashMap(p) | HleObject::LinkedHashMap(p) = &mut self.objects[ms] {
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
            HleObject::ArrayList(e)
            | HleObject::CopyOnWriteArrayList(e)
            | HleObject::HashSet(e)
            | HleObject::LinkedHashSet(e)
            | HleObject::CopyOnWriteArraySet(e)
            | HleObject::LinkedList(e) => e.len(),
            HleObject::ArrayBackedList(arr) => {
                self.array_len(*arr).unwrap_or(0) as usize
            }
            HleObject::HashMap(p) | HleObject::TreeMap(p) | HleObject::LinkedHashMap(p) => p.len(),
            HleObject::ServiceLoader { providers, .. } => providers.len(),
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
                    | HleObject::CopyOnWriteArrayList(e)
                    | HleObject::HashSet(e)
                    | HleObject::LinkedHashSet(e)
                    | HleObject::CopyOnWriteArraySet(e)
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
            IterSource::ServiceProvidersOf(_) => {
                // Instantiate the provider (fork milestone 17):
                // the instance is allocated now and its no-arg
                // constructor is queued for the interpreter to
                // run synchronously — `ServiceLoader`'s contract
                // is a fully-constructed provider per `next()`.
                let class = match &self.objects[self.obj_slot(backing)?] {
                    HleObject::ServiceLoader { providers, .. } => {
                        providers.get(idx)?.clone()
                    }
                    _ => return None,
                };
                let instance = self.alloc_instance(class.clone());
                self.pending_sync_inits
                    .push_back((class, instance, Vec::new(), Vec::new()));
                Some(instance)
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
            HleObject::ArrayList(e)
            | HleObject::CopyOnWriteArrayList(e)
            | HleObject::HashSet(e)
            | HleObject::LinkedHashSet(e)
            | HleObject::CopyOnWriteArraySet(e)
            | HleObject::LinkedList(e) => {
                if idx < e.len() {
                    e.remove(idx);
                }
            }
            HleObject::HashMap(p) | HleObject::TreeMap(p) | HleObject::LinkedHashMap(p) => {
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
/// The `Context` service name for a system-service class —
/// the subset of Android's SystemServiceRegistry table that
/// `getSystemService(Class)` callers in app code use (fork
/// milestone 17). Unknown classes map to the empty name, whose
/// handle is a plain Object (the registry returns null on a
/// real device; the lenient handle keeps call chains alive).
fn service_name_for_class(desc: &str) -> &'static str {
    match desc {
        "Landroid/view/LayoutInflater;" => "layout_inflater",
        "Landroid/view/WindowManager;" => "window",
        "Landroid/view/inputmethod/InputMethodManager;" => "input_method",
        "Landroid/app/ActivityManager;" => "activity",
        "Landroid/content/ClipboardManager;" => "clipboard",
        "Landroid/app/SearchManager;" => "search",
        "Landroid/content/pm/ShortcutManager;" => "shortcut",
        "Landroid/os/PowerManager;" => "power",
        "Landroid/app/NotificationManager;" => "notification",
        "Landroid/os/Vibrator;" => "vibrator",
        "Landroid/net/ConnectivityManager;" => "connectivity",
        "Landroid/location/LocationManager;" => "location",
        "Landroid/app/AlarmManager;" => "alarm",
        "Landroid/media/AudioManager;" => "audio",
        "Landroid/telephony/TelephonyManager;" => "phone",
        "Landroid/accounts/AccountManager;" => "account",
        "Landroid/app/KeyguardManager;" => "keyguard",
        "Landroid/app/job/JobScheduler;" => "jobscheduler",
        "Landroid/hardware/display/DisplayManager;" => "display",
        "Landroid/os/UserManager;" => "user",
        "Landroid/content/pm/LauncherApps;" => "launcherapps",
        "Landroid/appwidget/AppWidgetManager;" => "appwidget",
        "Landroid/app/UiModeManager;" => "uimode",
        "Landroid/app/admin/DevicePolicyManager;" => "device_policy",
        "Landroid/bluetooth/BluetoothManager;" => "bluetooth",
        "Landroid/net/wifi/WifiManager;" => "wifi",
        "Landroid/app/AppOpsManager;" => "appops",
        "Landroid/os/storage/StorageManager;" => "storage",
        "Landroid/os/BatteryManager;" => "batterymanager",
        "Landroid/view/accessibility/AccessibilityManager;" => "accessibility",
        "Landroid/hardware/SensorManager;" => "sensor",
        "Landroid/app/DownloadManager;" => "download",
        _ => "",
    }
}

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
/// The framework methods `Class.getMethod` can resolve (fork
/// milestone 17): `(name, parameter descriptors) → declaring
/// class`. Deliberately a small table — these are the framework
/// methods libraries probe for reflectively on the paths this
/// runtime models (AndroidX's `ViewUtils` looks up
/// `View.makeOptionalFitsSystemWindows`, a public View method
/// since API 16, and invokes it on the decor view). The lookup
/// does not walk the target class's supertypes: a name in the
/// table resolves for any target class, which is exact for the
/// View subclasses the probe is used with and a documented
/// approximation elsewhere.
fn framework_reflect_method(
    _target: &str,
    name: &str,
    params: &[String],
) -> Option<(&'static str, Vec<String>, &'static str)> {
    match (name, params.len()) {
        ("makeOptionalFitsSystemWindows", 0) => {
            Some(("Landroid/view/View;", Vec::new(), "Z"))
        }
        // `Handler.createAsync(Looper)` (API 28+): looked up
        // reflectively by kotlinx-coroutines-android's
        // HandlerDispatcher clinit (fork milestone 19).
        ("createAsync", 1) => Some((
            "Landroid/os/Handler;",
            vec!["Landroid/os/Looper;".to_string()],
            "Landroid/os/Handler;",
        )),
        ("create", 1) => Some((
            "Landroid/os/Handler;",
            vec!["Landroid/os/Looper;".to_string()],
            "Landroid/os/Handler;",
        )),
        _ => None,
    }
}

fn view_class_for_tag(tag: &str) -> String {
    // A fully-qualified tag IS the view class (fork milestone
    // 17): AAPT keeps the class name as written, and
    // LayoutInflater instantiates exactly it. Mapping by simple
    // name instead turned `androidx.appcompat.widget.Toolbar`
    // into the framework's `android.widget.Toolbar`, which
    // AppCompat's `instanceof` checks then rightly rejected.
    if tag.contains('.') {
        return format!("L{};", tag.replace('.', "/"));
    }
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
        // The rest of the android.widget family (fork milestone
        // 16): a layout tag the table doesn't know inflates as a
        // plain View, and the app's check-cast to the real widget
        // class then fails — Editor's go-to dialog casts its
        // inflated SeekBar exactly that way.
        "SeekBar" => Some("Landroid/widget/SeekBar;"),
        "CheckBox" => Some("Landroid/widget/CheckBox;"),
        "RadioButton" => Some("Landroid/widget/RadioButton;"),
        "RadioGroup" => Some("Landroid/widget/RadioGroup;"),
        "Spinner" => Some("Landroid/widget/Spinner;"),
        "ProgressBar" => Some("Landroid/widget/ProgressBar;"),
        "Switch" => Some("Landroid/widget/Switch;"),
        "ToggleButton" => Some("Landroid/widget/ToggleButton;"),
        "ImageButton" => Some("Landroid/widget/ImageButton;"),
        "AutoCompleteTextView" => Some("Landroid/widget/AutoCompleteTextView;"),
        "GridView" => Some("Landroid/widget/GridView;"),
        "GridLayout" => Some("Landroid/widget/GridLayout;"),
        "TableLayout" => Some("Landroid/widget/TableLayout;"),
        "TableRow" => Some("Landroid/widget/TableRow;"),
        "HorizontalScrollView" => Some("Landroid/widget/HorizontalScrollView;"),
        "NumberPicker" => Some("Landroid/widget/NumberPicker;"),
        "DatePicker" => Some("Landroid/widget/DatePicker;"),
        "TimePicker" => Some("Landroid/widget/TimePicker;"),
        "RatingBar" => Some("Landroid/widget/RatingBar;"),
        "SearchView" => Some("Landroid/widget/SearchView;"),
        "Toolbar" => Some("Landroid/widget/Toolbar;"),
        "Space" => Some("Landroid/widget/Space;"),
        "WebView" => Some("Landroid/webkit/WebView;"),
        "ViewSwitcher" => Some("Landroid/widget/ViewSwitcher;"),
        "ViewFlipper" => Some("Landroid/widget/ViewFlipper;"),
        "ViewAnimator" => Some("Landroid/widget/ViewAnimator;"),
        "AdapterView" => Some("Landroid/widget/AdapterView;"),
        "AbsListView" => Some("Landroid/widget/AbsListView;"),
        "ExpandableListView" => Some("Landroid/widget/ExpandableListView;"),
        "CheckedTextView" => Some("Landroid/widget/CheckedTextView;"),
        "TextClock" => Some("Landroid/widget/TextClock;"),
        "CalendarView" => Some("Landroid/widget/CalendarView;"),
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
    // The framework's view classes: when a DEX widget subclass's
    // constructor chain reaches one of these `<init>`s, the fresh
    // instance becomes a host View (milestone 5). The list is the
    // View-derived widget family — non-view `android.widget`
    // classes (Toast, adapters, …) are deliberately absent: their
    // constructors must not convert the object. Extended in
    // milestone 17 when AppCompat's Toolbar built its nav button
    // through `AppCompatImageButton` — an unconverted instance
    // answered `View.getContext()` with the null stub.
    matches!(
        class,
        "Landroid/view/View;"
            | "Landroid/view/ViewGroup;"
            | "Landroid/view/ViewStub;"
            | "Landroid/widget/TextView;"
            | "Landroid/widget/Button;"
            | "Landroid/widget/EditText;"
            | "Landroid/widget/ImageView;"
            | "Landroid/widget/ImageButton;"
            | "Landroid/widget/LinearLayout;"
            | "Landroid/widget/FrameLayout;"
            | "Landroid/widget/RelativeLayout;"
            | "Landroid/widget/ScrollView;"
            | "Landroid/widget/ListView;"
            | "Landroid/widget/CompoundButton;"
            | "Landroid/widget/CheckBox;"
            | "Landroid/widget/RadioButton;"
            | "Landroid/widget/RadioGroup;"
            | "Landroid/widget/Spinner;"
            | "Landroid/widget/AbsSpinner;"
            | "Landroid/widget/ProgressBar;"
            | "Landroid/widget/SeekBar;"
            | "Landroid/widget/RatingBar;"
            | "Landroid/widget/Switch;"
            | "Landroid/widget/ToggleButton;"
            | "Landroid/widget/AutoCompleteTextView;"
            | "Landroid/widget/MultiAutoCompleteTextView;"
            | "Landroid/widget/GridView;"
            | "Landroid/widget/GridLayout;"
            | "Landroid/widget/TableLayout;"
            | "Landroid/widget/TableRow;"
            | "Landroid/widget/HorizontalScrollView;"
            | "Landroid/widget/NumberPicker;"
            | "Landroid/widget/DatePicker;"
            | "Landroid/widget/TimePicker;"
            | "Landroid/widget/CalendarView;"
            | "Landroid/widget/SearchView;"
            | "Landroid/widget/Toolbar;"
            | "Landroid/widget/Space;"
            | "Landroid/widget/Chronometer;"
            | "Landroid/widget/CheckedTextView;"
            | "Landroid/widget/TextClock;"
            | "Landroid/widget/ViewSwitcher;"
            | "Landroid/widget/ViewFlipper;"
            | "Landroid/widget/ViewAnimator;"
            | "Landroid/widget/ImageSwitcher;"
            | "Landroid/widget/TextSwitcher;"
            | "Landroid/widget/AdapterView;"
            | "Landroid/widget/AbsListView;"
            | "Landroid/widget/ExpandableListView;"
            | "Landroid/widget/MediaController;"
            | "Landroid/widget/VideoView;"
            | "Landroid/webkit/WebView;"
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
            | "Landroid/database/SQLException;"
            | "Landroid/database/CursorIndexOutOfBoundsException;"
            | "Landroid/database/sqlite/SQLiteException;"
            | "Landroid/database/sqlite/SQLiteConstraintException;"
            | "Landroid/database/sqlite/SQLiteDoneException;"
            | "Landroid/database/sqlite/SQLiteCantOpenDatabaseException;"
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
/// Join a parent path and a child name the way `java.io.File`
/// does (fork milestone 16): an absolute child wins, an empty
/// parent yields the child, otherwise a single `/` joins them.
fn join_path(parent: &str, child: &str) -> String {
    if child.starts_with('/') || parent.is_empty() {
        child.to_string()
    } else if parent.ends_with('/') {
        format!("{parent}{child}")
    } else {
        format!("{parent}/{child}")
    }
}

/// The parent directory of a path, if it has one.
fn parent_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    let idx = trimmed.rfind('/')?;
    if idx == 0 {
        Some("/".to_string())
    } else {
        Some(trimmed[..idx].to_string())
    }
}

/// `java.io.File.hashCode`: a simple stable mix of the path
/// (the real one hashes the path string with a separator
/// scramble; equality is what apps depend on).
fn path_hash(path: &str) -> i32 {
    let mut h: i64 = 0;
    for b in path.bytes() {
        h = h.wrapping_mul(31).wrapping_add(b as i64);
    }
    (h ^ (h >> 32)) as i32
}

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

pub(crate) fn wide_pair(args: &[Value], start: usize) -> i64 {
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
/// The canonical `java.util.UUID.toString()` form (fork
/// milestone 18): 8-4-4-4-12 lowercase hex groups taken from the
/// two 64-bit halves, most-significant first.
fn format_uuid(most: u64, least: u64) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (most >> 32) as u32,
        (most >> 16) as u16,
        most as u16,
        (least >> 48) as u16,
        least & 0xffff_ffff_ffff
    )
}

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
/// Whether a class descriptor names an anonymous class
/// (`…$1`, `…$2`, …): the segment after the last `$` is all
/// digits (fork milestone 16).
fn is_anonymous_class(desc: &str) -> bool {
    match desc.rsplit('$').next() {
        Some(tail) => {
            let tail = tail.trim_end_matches(';');
            !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())
        }
        None => false,
    }
}

pub fn dotted_name(desc: &str) -> String {
    let core = desc
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
        .unwrap_or(desc);
    core.replace('/', ".")
}

/// Compiled-XML attribute readers for menu inflation (fork
/// milestone 16). Attribute names arrive namespace-stripped from
/// the AXML reader (`id`, `title`, `checkableBehavior`, …), the
/// same convention layout inflation uses. Value types follow the
/// resource format: 0x01 reference, 0x03 string, 0x10 int-dec,
/// 0x12 int-boolean.
fn menu_attr_ref(el: &crate::apkrt::binxml::XmlElement, name: &str) -> Option<u32> {
    let attr = el.attrs.iter().find(|a| a.name == name)?;
    (attr.value.ty == 0x01).then_some(attr.value.data)
}

fn menu_attr_int(el: &crate::apkrt::binxml::XmlElement, name: &str) -> Option<i32> {
    let attr = el.attrs.iter().find(|a| a.name == name)?;
    match attr.value.ty {
        0x10 | 0x11 => Some(attr.value.data as i32),
        0x12 => Some((attr.value.data != 0) as i32),
        _ => None,
    }
}

fn menu_attr_bool(el: &crate::apkrt::binxml::XmlElement, name: &str) -> Option<bool> {
    let attr = el.attrs.iter().find(|a| a.name == name)?;
    match attr.value.ty {
        0x12 => Some(attr.value.data != 0),
        0x10 => Some(attr.value.data != 0),
        _ => None,
    }
}

fn menu_attr_text(
    el: &crate::apkrt::binxml::XmlElement,
    name: &str,
    res: &crate::android::res::Resources,
) -> Option<String> {
    let attr = el.attrs.iter().find(|a| a.name == name)?;
    if attr.value.ty == 0x01 {
        res.string(attr.value.data)
    } else if attr.value.ty == 0x03 {
        attr.raw.clone()
    } else {
        attr.raw.clone().filter(|r| !r.starts_with('@'))
    }
}

fn menu_attr_raw(el: &crate::apkrt::binxml::XmlElement, name: &str) -> Option<String> {
    let attr = el.attrs.iter().find(|a| a.name == name)?;
    attr.raw.clone().filter(|r| !r.is_empty())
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
            | "Ljava/util/concurrent/CopyOnWriteArrayList;"
            | "Ljava/util/concurrent/CopyOnWriteArraySet;"
            | "Ljava/util/HashMap;"
            | "Ljava/util/LinkedHashMap;"
            | "Ljava/util/WeakHashMap;"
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
    #[test]
    fn weak_hash_map_identity_semantics() {
        // Fork milestone 18: WeakHashMap is modelled with
        // identity key comparison (its defining trait) — AndroidX
        // SafeIterableMap's iterator registry is one, and its
        // `remove` iterates `keySet()` when non-empty.
        let mut host = HleHost::default();
        let map = host.alloc_instance("Ljava/util/WeakHashMap;".to_string());
        let init = mid("Ljava/util/WeakHashMap;", "<init>", "V", &[]);
        assert_eq!(host.try_invoke(&init, &[map]), Some(Value::Int(0)));
        let key = host.alloc_string("k".to_string());
        let val = host.alloc_string("v".to_string());
        let put = mid(
            "Ljava/util/WeakHashMap;",
            "put",
            "Ljava/lang/Object;",
            &["Ljava/lang/Object;", "Ljava/lang/Object;"],
        );
        assert_eq!(
            host.try_invoke(&put, &[map, key, val]),
            Some(Value::Obj(0)),
            "first put returns null"
        );
        let get = mid(
            "Ljava/util/WeakHashMap;",
            "get",
            "Ljava/lang/Object;",
            &["Ljava/lang/Object;"],
        );
        assert_eq!(host.try_invoke(&get, &[map, key]), Some(val));
        // An equal-but-distinct key object must NOT match:
        // WeakHashMap compares by identity, not equals().
        let key2 = host.alloc_string("k".to_string());
        assert_eq!(
            host.try_invoke(&get, &[map, key2]),
            Some(Value::Obj(0)),
            "identity semantics: an equal twin key misses"
        );
        let is_empty = mid("Ljava/util/WeakHashMap;", "isEmpty", "Z", &[]);
        assert_eq!(host.try_invoke(&is_empty, &[map]), Some(Value::Int(0)));
        let ks = mid("Ljava/util/WeakHashMap;", "keySet", "Ljava/util/Set;", &[]);
        let view = host.try_invoke(&ks, &[map]).expect("keySet view");
        assert_ne!(view, Value::Obj(0), "keySet is a real view object");
        let remove = mid(
            "Ljava/util/WeakHashMap;",
            "remove",
            "Ljava/lang/Object;",
            &["Ljava/lang/Object;"],
        );
        assert_eq!(host.try_invoke(&remove, &[map, key]), Some(val));
        assert_eq!(host.try_invoke(&is_empty, &[map]), Some(Value::Int(1)));
    }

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

    #[test]
    fn menu_model_add_find_check_groups() {
        // Fork milestone 16: the HLE Menu/MenuItem model behind
        // onCreateOptionsMenu — programmatic add with ordering,
        // findItem, and checkable groups (exclusive unchecks the
        // rest of the group), driven through try_invoke exactly
        // as DEX code calls it.
        const MENU: &str = "Landroid/view/Menu;";
        const ITEM: &str = "Landroid/view/MenuItem;";
        let mut host = HleHost::default();
        let menu = host.alloc_menu();
        let add = |host: &mut HleHost, group: i32, id: i32, order: i32, title: &str| {
            let t = host.alloc_string(title.to_string());
            host.try_invoke(
                &mid(
                    MENU,
                    "add",
                    ITEM,
                    &["I", "I", "I", "Ljava/lang/CharSequence;"],
                ),
                &[menu, Value::Int(group), Value::Int(id), Value::Int(order), t],
            )
            .expect("Menu.add returns the item")
        };
        // Added out of order; the menu keeps them order-sorted.
        let beta = add(&mut host, 7, 102, 20, "Beta");
        let alpha = add(&mut host, 7, 101, 10, "Alpha");
        let entries = host.menu_entries(menu);
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            vec!["Alpha", "Beta"]
        );
        // findItem resolves by ID to the same underlying item
        // (handles are allocated per call; the item's state is
        // what is shared).
        let found = host
            .try_invoke(&mid(MENU, "findItem", ITEM, &["I"]), &[menu, Value::Int(101)])
            .expect("findItem");
        let found_id = host
            .try_invoke(&mid(ITEM, "getItemId", "I", &[]), &[found])
            .expect("getItemId");
        assert_eq!(found_id, Value::Int(101));
        let found_title = host
            .try_invoke(
                &mid(ITEM, "getTitle", "Ljava/lang/CharSequence;", &[]),
                &[found],
            )
            .expect("getTitle");
        assert_eq!(host.get_string(found_title), Some("Alpha"));
        // An exclusive checkable group: checking Beta unchecks
        // Alpha.
        host.try_invoke(
            &mid(
                MENU,
                "setGroupCheckable",
                "V",
                &["I", "Z", "Z"],
            ),
            &[menu, Value::Int(7), Value::Int(1), Value::Int(1)],
        );
        host.try_invoke(
            &mid(ITEM, "setChecked", ITEM, &["Z"]),
            &[alpha, Value::Int(1)],
        );
        host.try_invoke(
            &mid(ITEM, "setChecked", ITEM, &["Z"]),
            &[beta, Value::Int(1)],
        );
        let entries = host.menu_entries(menu);
        assert!(!entries[0].checked, "Alpha unchecked by the group");
        assert!(entries[1].checked, "Beta stays checked");
        // Duplicate IDs (Editor's typeface submenu): two items
        // may share an ID and still be checked independently,
        // because handles resolve through the host uid.
        let dup1 = add(&mut host, 0, 555, 30, "Dup A");
        let dup2 = add(&mut host, 0, 555, 40, "Dup B");
        host.try_invoke(
            &mid(ITEM, "setCheckable", ITEM, &["Z"]),
            &[dup1, Value::Int(1)],
        );
        host.try_invoke(
            &mid(ITEM, "setCheckable", ITEM, &["Z"]),
            &[dup2, Value::Int(1)],
        );
        host.try_invoke(
            &mid(ITEM, "setChecked", ITEM, &["Z"]),
            &[dup1, Value::Int(1)],
        );
        let entries = host.menu_entries(menu);
        let dups: Vec<_> = entries.iter().filter(|e| e.id == 555).collect();
        assert_eq!(dups.len(), 2);
        assert!(dups[0].checked && !dups[1].checked);
    }
}
