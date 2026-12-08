//! Loaded APK + VM session.

use crate::android::apk::{self, LoadedApk};
use crate::android::error::{AndroidError, Result};
use crate::android::fixture;
use crate::android::hle::Value;
use crate::android::interp::Vm;

#[derive(Debug)]
pub struct AppRuntime {
    pub apk: LoadedApk,
    pub vm: Vm,
}

impl AppRuntime {
    pub fn load(apk_bytes: &[u8]) -> Result<Self> {
        let apk = apk::load_apk_bytes(apk_bytes)?;
        let mut vm = Vm::new(apk.dex.clone());
        // Share the resource table with the HLE host so
        // setContentView(int) can inflate layouts (milestone 7).
        vm.host.resources = apk.resources.clone();
        // The package name backs Context.getPackageName() and
        // ComponentName construction (milestone 9).
        vm.host.package_name = apk.package_name.clone();
        // Manifest themes (milestone 17): the application theme
        // and per-activity overrides theme resolution starts from.
        vm.host.app_theme = apk.app_theme;
        vm.host.manifest_activity_themes = apk.activity_themes.clone();
        vm.host.target_sdk = apk.target_sdk;
        // ServiceLoader discovery data and bundled assets
        // (milestone 17).
        vm.host.service_providers = apk.service_providers.clone();
        vm.host.assets = apk.assets.clone();
        vm.host.classpath_resources = apk.classpath_resources.clone();
        // Manifest <service> declarations (fork milestone 18):
        // the components the service registry may instantiate.
        vm.host.manifest_services = apk.services.clone();
        Ok(Self { apk, vm })
    }

    pub fn load_hello_fixture() -> Result<Self> {
        let bytes = fixture::build_hello_apk()?;
        Self::load(&bytes)
    }

    pub fn info_json(&self) -> String {
        let act = self
            .apk
            .launcher_activity
            .clone()
            .unwrap_or_else(|| "".into());
        format!(
            r#"{{"package":"{}","activity":"{}","apk_size":{},"classes":{},"halted":{},"steps":{},"logs":{}}}"#,
            escape(&self.apk.package_name),
            escape(&act),
            self.apk.apk_size,
            self.apk.dex.classes.len(),
            self.vm.halted,
            self.vm.steps,
            self.vm.host.logs.len()
        )
    }

    pub fn launch(&mut self) -> Result<()> {
        let class = self
            .apk
            .launcher_activity
            .clone()
            .or_else(|| {
                self.apk
                    .dex
                    .classes
                    .first()
                    .map(|c| c.descriptor.clone())
            })
            .ok_or_else(|| AndroidError::Runtime("no activity/class".into()))?;

        // Milestone 5: the Activity launch path. When the manifest's
        // launcher activity is an `android.app.Activity` subclass
        // defined in the DEX, instantiate it and call
        // `onCreate(android.os.Bundle)` resolved through the class
        // hierarchy, so the subclass override runs — exactly what the
        // "Run APK (HLE)" flow should do for an ordinary APK.
        if self.apk.launcher_activity.is_some()
            && self.apk.dex.class_def(&class).is_some()
            && self.vm.class_is_a(&class, "Landroid/app/Activity;")
        {
            self.ensure_application();
            return self.launch_activity(&class);
        }

        // Prefer main(String[]), then onCreate.
        if self.apk.dex.find_method(&class, "main").is_some() {
            let args = [Value::Obj(0)]; // null String[] is fine for our fixture
            self.vm.call_method(&class, "main", &args)?;
        } else if self.apk.dex.find_method(&class, "onCreate").is_some() {
            let this = self.vm.host.alloc_instance(class.clone());
            self.vm.call_method(&class, "onCreate", &[this])?;
        } else {
            return Err(AndroidError::Runtime(format!(
                "no main/onCreate on {class}"
            )));
        }
        // The entry method may have called startActivity (a splash
        // screen pattern); honour it once its batch has run. For the
        // frame-pushing paths above the batch runs in the caller's
        // run_batch, which drains again — this call covers the
        // launch_activity path, whose onCreate already ran.
        self.drain_navigation();
        self.drain_deferred();
        self.drain_services();
        self.refresh();
        Ok(())
    }

    /// Instantiate the manifest's `<application android:name>`
    /// class (fork milestone 16), as ART does before any activity:
    /// run its constructor, register it as the host's Application
    /// (so `getApplication()` returns the real subclass — apps
    /// cast it to their own type), and dispatch its `onCreate`.
    /// A fault anywhere leaves the plain-`Application` fallback
    /// in place and is only logged: the activity launch proceeds
    /// either way, and an app that never touches its Application
    /// subclass is unaffected.
    fn ensure_application(&mut self) {
        use crate::android::interp::CallbackOutcome;
        if self.vm.host.application.is_some() {
            return;
        }
        let Some(class) = self.apk.application_class.clone() else {
            return;
        };
        if self.apk.dex.class_def(&class).is_none()
            || !self.vm.class_is_a(&class, "Landroid/app/Application;")
        {
            return;
        }
        let dotted = crate::android::hle::dotted_name(&class);
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
        if self.vm.ensure_initialized(&class).is_err() || self.vm.halted {
            return;
        }
        let obj = self.vm.host.alloc_instance(class.clone());
        let has_init = self.apk.dex.class_def(&class).is_some_and(|cd| {
            cd.direct_methods.iter().any(|m| {
                let mid = &self.apk.dex.methods[m.method_idx as usize];
                mid.name == "<init>" && mid.proto.parameters.is_empty()
            })
        });
        if has_init {
            if self
                .vm
                .call_resolved(&class, "<init>", &[], "V", &[obj])
                .is_ok()
            {
                let _ = self.vm.run_batch(100_000);
            }
            if let Some(reason) = self.vm.halt_reason.clone() {
                self.vm.host.log_line(format!(
                    "launch: application {dotted} constructor faulted: {reason}"
                ));
                return;
            }
        }
        self.vm.host.application = Some(obj);
        self.vm.host.log_line(format!(
            "launch: application {dotted} created"
        ));
        self.vm.halted = false;
        match self.vm.call_callback(obj, "onCreate", &[], "V", &[obj]) {
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "launch: application onCreate faulted: {reason}"
                ));
            }
            CallbackOutcome::Returned(_) => {
                self.vm.host.log_line(format!(
                    "launch: application {dotted}.onCreate() completed"
                ));
            }
            CallbackOutcome::NotOverridden => {}
        }
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
    }

    /// Instantiate the launcher Activity and dispatch `onCreate`.
    /// Logs logcat-style lines so the web UI shows what happened.
    fn launch_activity(&mut self, class: &str) -> Result<()> {
        let dotted = crate::android::hle::dotted_name(class);
        self.vm.host.log_line(format!(
            "launch: package={} activity={}",
            self.apk.package_name, dotted
        ));
        let r = self.enter_activity(class, None, None, None);
        // The launcher's onCreate/onResume may itself have navigated
        // (the splash-screen pattern) or started a service.
        self.drain_navigation();
        self.drain_services();
        r
    }

    /// Instantiate an Activity class and dispatch its `onCreate` —
    /// the shared body of the launcher path and `startActivity`
    /// navigation (fork milestone 9). The instance is pushed onto
    /// the activity stack first (parking the covered activity's
    /// content view), its starting intent is registered for
    /// `getIntent()`, its DEX constructor runs to completion, and
    /// `onCreate` receives a null saved-state Bundle (fresh
    /// launch semantics, fork milestone 16).
    fn enter_activity(
        &mut self,
        class: &str,
        intent: Option<Value>,
        request_code: Option<i32>,
        caller: Option<Value>,
    ) -> Result<()> {
        let dotted = crate::android::hle::dotted_name(class);
        // Navigation drains run after a completed batch, when the VM
        // sits stopped (halted, no halt reason). Clear that benign
        // stopped state so <clinit>'s internal step loop can run;
        // an error halt (halt_reason set) never reaches here —
        // drain_navigation refuses to resurrect it.
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
        // Instantiating a class is an active use: run its <clinit>
        // (and its superclasses') before the constructor (milestone 8).
        self.vm.ensure_initialized(class)?;
        if self.vm.halted {
            return Ok(());
        }
        // The launcher activity is started by the system with a
        // real (MAIN) intent, never a null one — apps call
        // `getIntent().getData()` unguarded in onCreate (milestone
        // 15, found with a third-party APK).
        let intent = match intent {
            Some(i) => Some(i),
            None => Some(self.vm.host.alloc_intent(
                Some(class.to_string()),
                Some("android.intent.action.MAIN".to_string()),
            )),
        };
        let this = self.vm.host.alloc_instance(class.to_string());
        self.vm.host.push_activity(this, intent, request_code, caller);
        // Real Android instantiates an Activity by running its
        // constructor (milestone 6): when the DEX defines a no-arg
        // `<init>` on the activity class itself, execute it to
        // completion before onCreate so field initializers run. (The
        // constructor's own invoke-direct chain reaches framework
        // `<init>`s, which stay HLE stubs.)
        let has_init = self.apk.dex.class_def(class).is_some_and(|cd| {
            cd.direct_methods.iter().any(|m| {
                let mid = &self.apk.dex.methods[m.method_idx as usize];
                mid.name == "<init>" && mid.proto.parameters.is_empty()
            })
        });
        if has_init {
            self.vm.call_resolved(class, "<init>", &[], "V", &[this])?;
            let _ = self.vm.run_batch(100_000)?;
            if self.vm.halt_reason.is_some() {
                // The constructor itself faulted; do not paper over
                // it by pushing onCreate on top.
                return Ok(());
            }
        }
        // The saved-state Bundle is null on a fresh launch —
        // that is ART's contract, and apps branch on it
        // (`savedInstanceState == null` means first creation;
        // Diary 1.105 skips its whole date initialisation when
        // the bundle is non-null, fork milestone 16). State
        // restoration (onSaveInstanceState round-trips) is not
        // modelled, so null is also the honest value here.
        let bundle = Value::Obj(0);
        self.vm.host.log_line(format!(
            "launch: calling {dotted}.onCreate(Bundle)"
        ));
        let created = match self.vm.call_resolved(
            class,
            "onCreate",
            &["Landroid/os/Bundle;"],
            "V",
            &[this, bundle],
        ) {
            Ok(()) => {
                let _ = self.vm.run_batch(100_000)?;
                Ok(())
            }
            Err(_) => {
                // Tolerate a no-arg onCreate (some hand-written code).
                self.vm.call_resolved(class, "onCreate", &[], "V", &[this])?;
                let _ = self.vm.run_batch(100_000)?;
                Ok(())
            }
        };
        // Android continues onCreate with onStart, then onResume
        // (fork milestone 18 — onStart was not modelled before;
        // AndroidX's FragmentActivity advances its fragment
        // manager there, so fragment views never got created
        // without it). Dispatched only when the class overrides
        // it.
        if self.vm.halt_reason.is_none() {
            self.dispatch_lifecycle(this, "onStart", &[], &[]);
        }
        if self.vm.halt_reason.is_none() {
            self.dispatch_lifecycle(this, "onResume", &[], &[]);
        }
        // The options menu is created after onCreate (fork
        // milestone 16): onCreateOptionsMenu fills a fresh Menu,
        // onPrepareOptionsMenu then adjusts it to current state.
        if self.vm.halt_reason.is_none() {
            self.drive_options_menu(this);
        }
        created
    }

    /// Build (or rebuild, after `invalidateOptionsMenu`) an
    /// activity's options menu (fork milestone 16): allocate a
    /// fresh `Menu`, dispatch `onCreateOptionsMenu(Menu)` when the
    /// activity's class overrides it in the DEX, and — when it
    /// returns true — dispatch `onPrepareOptionsMenu(Menu)` the
    /// same way. The menu is recorded on the host keyed by the
    /// activity, so `menu_items` / `select_menu_item` (and the
    /// demo's menu panel) act on exactly the state the app's own
    /// callbacks produced. A callback that faults is contained
    /// (`Vm::call_callback` clears the halt) and logged — the app
    /// keeps running with whatever menu state existed.
    fn drive_options_menu(&mut self, activity: Value) {
        use crate::android::interp::CallbackOutcome;
        if self.vm.halt_reason.is_some() {
            return;
        }
        let Value::Obj(key) = activity else { return };
        let menu = self.vm.host.alloc_menu();
        self.vm.host.activity_menus.insert(key, menu);
        self.vm.halted = false;
        match self.vm.call_callback(
            activity,
            "onCreateOptionsMenu",
            &["Landroid/view/Menu;"],
            "Z",
            &[activity, menu],
        ) {
            CallbackOutcome::NotOverridden => {
                self.vm.host.activity_menus.remove(&key);
            }
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "menu: onCreateOptionsMenu faulted: {reason}"
                ));
            }
            CallbackOutcome::Returned(v) => {
                if v.as_int() == 0 {
                    self.vm.host.log_line(
                        "menu: onCreateOptionsMenu returned false — no menu shown"
                            .to_string(),
                    );
                    self.vm.host.activity_menus.remove(&key);
                    return;
                }
                match self.vm.call_callback(
                    activity,
                    "onPrepareOptionsMenu",
                    &["Landroid/view/Menu;"],
                    "Z",
                    &[activity, menu],
                ) {
                    CallbackOutcome::Faulted(reason) => {
                        self.vm.host.log_line(format!(
                            "menu: onPrepareOptionsMenu faulted: {reason}"
                        ));
                    }
                    _ => {}
                }
                let name = self
                    .vm
                    .host
                    .class_of(activity)
                    .map(|c| crate::android::hle::dotted_name(&c))
                    .unwrap_or_else(|| "?".to_string());
                let n = self.vm.host.menu_top_count(menu);
                self.vm.host.log_line(format!(
                    "menu: created options menu for {name} ({n} top-level item(s))"
                ));
            }
        }
    }

    /// The current (top) activity's options menu as a flattened
    /// listing (fork milestone 16): `(id, title)` pairs in display
    /// order with submenu children following their parent — what
    /// a user opening the menu would see, and what
    /// `select_menu_item` accepts IDs from. Empty when the top
    /// activity has no menu.
    pub fn menu_items(&self) -> Vec<crate::android::hle::MenuEntry> {
        let Some(top) = self.vm.host.activity_stack.last() else {
            return Vec::new();
        };
        let Some(menu) = self.vm.host.menu_for_activity(top.activity) else {
            return Vec::new();
        };
        self.vm.host.menu_entries(menu)
    }

    /// Deliver a selection of options-menu item `item_id` in the
    /// current activity's menu (fork milestone 16), following
    /// Android's delivery order: an item's own
    /// `OnMenuItemClickListener` runs first; when it declines (or
    /// there is none), the activity's
    /// `onOptionsItemSelected(MenuItem)` runs through virtual
    /// dispatch. The item argument is a live `MenuItem` handle, so
    /// the handler's `getItemId` / `setChecked` act on the real
    /// menu state. Selecting a submenu parent opens the submenu
    /// in Android and dispatches nothing — it returns false here
    /// too, with a log line. After the handler, navigation /
    /// deferred work drains and the content re-renders, exactly
    /// like a view click. Returns whether a handler was invoked.
    pub fn select_menu_item(&mut self, item_id: i32) -> bool {
        use crate::android::interp::CallbackOutcome;
        let Some(top) = self.vm.host.activity_stack.last().map(|s| s.activity) else {
            self.vm
                .host
                .log_line("select_menu_item: no activity".to_string());
            return false;
        };
        let Some(menu) = self.vm.host.menu_for_activity(top) else {
            self.vm
                .host
                .log_line("select_menu_item: the activity has no options menu".to_string());
            return false;
        };
        let Some(data) = self.vm.host.menu_item_data(menu, item_id) else {
            self.vm.host.log_line(format!(
                "select_menu_item: no menu item with id {item_id}"
            ));
            return false;
        };
        if data.submenu.is_some() {
            self.vm.host.log_line(format!(
                "select_menu_item: item {item_id} ('{}') opens a submenu — nothing dispatched",
                data.title
            ));
            return false;
        }
        let item = self.vm.host.alloc_menu_item(menu, item_id, data.uid);
        if let Some(listener) = data.click_listener {
            let lclass = self
                .vm
                .host
                .class_of(listener)
                .unwrap_or_else(|| "?".to_string());
            self.vm.host.log_line(format!(
                "select_menu_item: dispatching onMenuItemClick to {} (item {item_id})",
                crate::android::hle::dotted_name(&lclass)
            ));
            self.vm.halted = false;
            match self.vm.call_object_method(
                listener,
                "onMenuItemClick",
                &["Landroid/view/MenuItem;"],
                "Z",
                &[listener, item],
            ) {
                Ok(()) => {
                    let _ = self.vm.run_batch(100_000);
                }
                Err(e) => {
                    self.vm.host.log_line(format!(
                        "select_menu_item: onMenuItemClick dispatch failed: {e}"
                    ));
                    return false;
                }
            }
            if let Some(reason) = self.vm.halt_reason.clone() {
                self.vm.host.log_line(format!(
                    "select_menu_item: onMenuItemClick halted: {reason}"
                ));
            }
            self.drain_navigation();
            self.drain_deferred();
            self.drain_services();
            self.refresh();
            return true;
        }
        self.vm.halted = false;
        let outcome = self.vm.call_callback(
            top,
            "onOptionsItemSelected",
            &["Landroid/view/MenuItem;"],
            "Z",
            &[top, item],
        );
        let dispatched = match outcome {
            CallbackOutcome::Returned(v) => {
                let handled = v.as_int() != 0;
                self.vm.host.log_line(format!(
                    "menu: onOptionsItemSelected(item={item_id}) -> {handled}"
                ));
                true
            }
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "menu: onOptionsItemSelected faulted: {reason}"
                ));
                true
            }
            CallbackOutcome::NotOverridden => {
                self.vm.host.log_line(
                    "menu: onOptionsItemSelected is not overridden".to_string(),
                );
                false
            }
        };
        if dispatched {
            self.drain_navigation();
            self.drain_deferred();
            self.drain_services();
            self.refresh();
        }
        dispatched
    }

    /// Dispatch an activity lifecycle callback (fork milestone 10)
    /// when — and only when — the activity's class overrides it in
    /// the DEX (`Vm::call_if_overridden`); an un-overridden callback
    /// is the framework's no-op and is skipped without touching the
    /// VM. A dispatched callback runs to completion before this
    /// returns, so navigation ordering stays deterministic.
    fn dispatch_lifecycle(
        &mut self,
        activity: Value,
        name: &str,
        params: &[&str],
        extra_args: &[Value],
    ) {
        if self.vm.halt_reason.is_some() {
            return; // an error halt ends the story, as in drain_navigation
        }
        self.vm.halted = false;
        let mut args = vec![activity];
        args.extend_from_slice(extra_args);
        if self.vm.call_if_overridden(activity, name, params, "V", &args) {
            let dotted = self
                .vm
                .host
                .class_of(activity)
                .map(|c| crate::android::hle::dotted_name(&c))
                .unwrap_or_else(|| "?".to_string());
            self.vm.host.log_line(format!("lifecycle: {dotted}.{name}"));
            let _ = self.vm.run_batch(100_000);
        }
    }

    /// Deliver a finished activity's result to the caller that
    /// started it for a result (fork milestone 10): the caller's
    /// `onActivityResult(requestCode, resultCode, data)` runs through
    /// virtual dispatch when overridden. The result is what
    /// `setResult` recorded, or Android's default
    /// (`RESULT_CANCELED`, no data) when it never did. A caller that
    /// has itself left the stack drops the result, as Android does.
    fn deliver_result(&mut self, finished: &crate::android::hle::ActivityState) {
        let (Some(request_code), Some(caller)) = (finished.request_code, finished.caller)
        else {
            return;
        };
        if !self
            .vm
            .host
            .activity_stack
            .iter()
            .any(|s| s.activity == caller)
        {
            return;
        }
        let (result_code, data) = self.vm.host.take_activity_result(finished.activity);
        let caller_name = self
            .vm
            .host
            .class_of(caller)
            .map(|c| crate::android::hle::dotted_name(&c))
            .unwrap_or_else(|| "?".to_string());
        self.vm.host.log_line(format!(
            "onActivityResult: -> {caller_name} (requestCode={request_code}, resultCode={result_code})"
        ));
        self.dispatch_lifecycle(
            caller,
            "onActivityResult",
            &["I", "I", "Landroid/content/Intent;"],
            &[
                Value::Int(request_code),
                Value::Int(result_code),
                data.unwrap_or(Value::Obj(0)),
            ],
        );
    }

    /// Process navigation requests the HLE recorded while DEX code
    /// ran (fork milestone 9). `startActivity` cannot be honoured
    /// inside `try_invoke` — HLE methods cannot run DEX code — so it
    /// is drained here, after the caller's batch completes; that
    /// also matches Android, where the target activity is created
    /// after the caller's current callback returns. Each started
    /// activity may itself navigate, so this loops until no request
    /// is left (or the VM halts).
    ///
    /// Semantics, deliberately minimal and stated honestly:
    /// - Explicit intents only. An implicit (action-only) intent
    ///   halts the VM with an `unsupported: implicit intent` report —
    ///   there is no package manager to resolve it against.
    /// - `startActivity` always creates a *new* instance of the
    ///   target (Android's standard launch mode); launch modes and
    ///   flags (`singleTop`, `CLEAR_TOP`, …) are not modelled.
    /// - `finish()` on the top activity pops it and restores the
    ///   covered activity's parked content view; `finish()` on a
    ///   covered activity just removes its record.
    /// - Lifecycle (fork milestones 10 + 18): the covered
    ///   activity's `onPause` runs before the new activity's
    ///   `onCreate`; the new top then runs `onStart` and
    ///   `onResume`, and the covered activity `onStop`. On
    ///   return, the finishing activity's `onPause` runs first,
    ///   then the restored caller's `onRestart`/`onStart`, its
    ///   `onActivityResult` (when the finished activity was
    ///   started for a result), and its `onResume`; the finished
    ///   activity ends with `onStop`/`onDestroy` — Android's
    ///   order. Callbacks dispatch only when the app class
    ///   overrides them.
    fn drain_navigation(&mut self) {
        // An error halt ends the story: do not resurrect the VM to
        // honour a navigation request recorded before the fault.
        if self.vm.halt_reason.is_some() {
            self.vm.host.pending_start = None;
            self.vm.host.pending_finish = None;
            return;
        }
        loop {
            if let Some(start) = self.vm.host.pending_start.take() {
                match self.vm.host.intent_target(start.intent) {
                    Some(target) => {
                        if self.apk.dex.class_def(&target).is_none()
                            || !self.vm.class_is_a(&target, "Landroid/app/Activity;")
                        {
                            self.vm.host.log_line(format!(
                                "startActivity: {} is not an Activity in this APK",
                                crate::android::hle::dotted_name(&target)
                            ));
                            continue;
                        }
                        // The covered activity pauses before the
                        // new one is created (Android's order).
                        let covered =
                            self.vm.host.activity_stack.last().map(|s| s.activity);
                        if let Some(top) = covered {
                            self.dispatch_lifecycle(top, "onPause", &[], &[]);
                        }
                        self.vm.host.log_line(format!(
                            "startActivity: entering {}",
                            crate::android::hle::dotted_name(&target)
                        ));
                        let _ = self.enter_activity(
                            &target,
                            Some(start.intent),
                            start.request_code,
                            Some(start.caller),
                        );
                        // Once the new activity is resumed, the
                        // covered one stops (fork milestone 18,
                        // Android's order).
                        if let Some(top) = covered {
                            if self.vm.halt_reason.is_none() {
                                self.dispatch_lifecycle(top, "onStop", &[], &[]);
                            }
                        }
                    }
                    None => {
                        let action = self
                            .vm
                            .host
                            .intent_action(start.intent)
                            .unwrap_or_else(|| "(no action)".to_string());
                        self.vm.host.log_line(format!(
                            "startActivity: implicit intent (action={action}) is not supported"
                        ));
                        self.vm.halted = true;
                        self.vm.halt_reason = Some(format!(
                            "unsupported: implicit intent (action={action})"
                        ));
                    }
                }
            } else if let Some(activity) = self.vm.host.pending_finish.take() {
                self.finish_activity(activity);
            } else {
                break;
            }
            if self.vm.halt_reason.is_some() {
                break;
            }
        }
    }

    /// Process the service operations and broadcasts the HLE
    /// recorded while DEX code ran (fork milestone 18). Like
    /// navigation, a service start cannot be honoured inside
    /// `try_invoke` — HLE methods cannot run DEX code — so it is
    /// drained here, after the caller's batch completes; that is
    /// also Android's shape, where a started service's `onCreate`
    /// runs after the caller's current callback returns. The loop
    /// alternates service ops and broadcast delivery because each
    /// can produce the other (a service registers receivers; a
    /// receiver starts services), bounded like the other drains.
    ///
    /// Semantics, deliberately minimal and stated honestly:
    /// - Explicit-component intents only (implicit service intents
    ///   are illegal on modern Android anyway); the component must
    ///   be a DEX class in this APK whose hierarchy reaches
    ///   `android.app.Service`.
    /// - `onCreate` runs once per instance, `onStartCommand` per
    ///   start (with an increasing startId), `onDestroy` when the
    ///   service is stopped and unbound. Lifecycle faults are
    ///   contained and logged (`Vm::call_callback`), like the
    ///   Application's `onCreate`.
    /// - `bindService` delivers `onBind` and the connection's
    ///   `onServiceConnected`; there is no binder IPC beyond the
    ///   returned object itself, no process separation, and no
    ///   restart of sticky services.
    /// - Broadcast delivery matches on the intent's action
    ///   against each registered receiver's filter actions;
    ///   ordered-broadcast priorities and results are not
    ///   modelled.
    fn drain_services(&mut self) {
        use crate::android::hle::ServiceOp;
        for _ in 0..64 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            if let Some(op) = self.vm.host.pending_service_ops.pop_front() {
                match op {
                    ServiceOp::Start { intent, foreground } => {
                        self.start_service(intent, foreground)
                    }
                    ServiceOp::Stop { intent } => {
                        if let Some(target) = self.vm.host.intent_target(intent) {
                            self.stop_service(&target);
                        }
                    }
                    ServiceOp::Bind { intent, conn, .. } => {
                        self.bind_service(intent, conn)
                    }
                    ServiceOp::Unbind { conn } => self.unbind_service(conn),
                    ServiceOp::StopSelf { service, start_id } => {
                        self.stop_self(service, start_id)
                    }
                }
                self.drain_navigation();
                continue;
            }
            if !self.vm.host.pending_broadcasts.is_empty() {
                self.deliver_one_broadcast();
                self.drain_navigation();
                continue;
            }
            return;
        }
    }

    /// Whether `class` may be instantiated as a service: a DEX
    /// class of this APK whose hierarchy reaches
    /// `android.app.Service` (fork milestone 18).
    fn is_service_class(&self, class: &str) -> bool {
        self.apk.dex.class_def(class).is_some()
            && self.vm.class_is_a(class, "Landroid/app/Service;")
    }

    /// Instantiate a service class (fork milestone 18): `<clinit>`,
    /// the DEX no-arg constructor, registration in
    /// `running_services` (before the constructor and `onCreate`
    /// run, so context calls on `this` resolve as a service), then
    /// `onCreate` when the class overrides it. Returns the
    /// instance, or `None` when creation faulted (the fault is
    /// logged; the half-created record is dropped).
    fn create_service(&mut self, class: &str) -> Option<Value> {
        use crate::android::interp::CallbackOutcome;
        let dotted = crate::android::hle::dotted_name(class);
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
        if self.vm.ensure_initialized(class).is_err() || self.vm.halted {
            self.vm.host.log_line(format!(
                "service: {dotted} class initialisation failed"
            ));
            return None;
        }
        let inst = self.vm.host.alloc_instance(class.to_string());
        self.vm.host.running_services.insert(
            class.to_string(),
            crate::android::hle::ServiceRecord {
                instance: inst,
                last_start_id: 0,
                started: false,
                foreground: false,
                bindings: Vec::new(),
            },
        );
        let has_init = self.apk.dex.class_def(class).is_some_and(|cd| {
            cd.direct_methods.iter().any(|m| {
                let mid = &self.apk.dex.methods[m.method_idx as usize];
                mid.name == "<init>" && mid.proto.parameters.is_empty()
            })
        });
        if has_init {
            let ok = self
                .vm
                .call_resolved(class, "<init>", &[], "V", &[inst])
                .is_ok();
            if ok {
                let _ = self.vm.run_batch(100_000);
            }
            if self.vm.halt_reason.is_some() {
                self.vm.host.log_line(format!(
                    "service: {dotted} constructor faulted: {}",
                    self.vm.halt_reason.clone().unwrap_or_default()
                ));
                self.vm.host.running_services.remove(class);
                return None;
            }
        }
        self.vm.host.log_line(format!("service: created {dotted}"));
        match self.vm.call_callback(inst, "onCreate", &[], "V", &[inst]) {
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "service: {dotted}.onCreate faulted: {reason}"
                ));
            }
            CallbackOutcome::Returned(_) => {
                self.vm.host.log_line(format!("service: {dotted}.onCreate()"));
            }
            CallbackOutcome::NotOverridden => {}
        }
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
        Some(inst)
    }

    /// Honour one `startService` / `startForegroundService`
    /// (fork milestone 18): create the service on first start,
    /// then deliver `onStartCommand` with the next startId.
    fn start_service(&mut self, intent: Value, foreground: bool) {
        use crate::android::interp::CallbackOutcome;
        let Some(target) = self.vm.host.intent_target(intent) else {
            self.vm
                .host
                .log_line("startService: intent has no component".to_string());
            return;
        };
        if !self.is_service_class(&target) {
            self.vm.host.log_line(format!(
                "startService: {} is not a Service in this APK",
                crate::android::hle::dotted_name(&target)
            ));
            return;
        }
        if !self.vm.host.running_services.contains_key(&target) {
            if self.create_service(&target).is_none() {
                return;
            }
        }
        let (instance, start_id) = {
            let rec = self
                .vm
                .host
                .running_services
                .get_mut(&target)
                .expect("service record exists");
            rec.last_start_id += 1;
            rec.started = true;
            (rec.instance, rec.last_start_id)
        };
        let dotted = crate::android::hle::dotted_name(&target);
        let outcome = self.vm.call_callback(
            instance,
            "onStartCommand",
            &["Landroid/content/Intent;", "I", "I"],
            "I",
            &[
                instance,
                intent,
                Value::Int(0),
                Value::Int(start_id),
            ],
        );
        match outcome {
            CallbackOutcome::Returned(v) => {
                let mode = match v.as_int() {
                    0 => "START_STICKY_COMPATIBILITY",
                    1 => "START_STICKY",
                    2 => "START_NOT_STICKY",
                    3 => "START_REDELIVER_INTENT",
                    _ => "START_?",
                };
                self.vm.host.log_line(format!(
                    "service: {dotted}.onStartCommand(startId={start_id}, foreground={foreground}) -> {mode}"
                ));
            }
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "service: {dotted}.onStartCommand faulted: {reason}"
                ));
            }
            CallbackOutcome::NotOverridden => {
                self.vm.host.log_line(format!(
                    "service: {dotted}.onStartCommand not overridden (startId={start_id})"
                ));
            }
        }
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
    }

    /// Honour one `stopService` (fork milestone 18): a service
    /// with live bindings is only un-started — Android destroys
    /// it when the last binding goes away — otherwise it is
    /// destroyed now.
    fn stop_service(&mut self, target: &str) {
        let has_bindings = self
            .vm
            .host
            .running_services
            .get(target)
            .is_some_and(|r| !r.bindings.is_empty());
        if has_bindings {
            if let Some(rec) = self.vm.host.running_services.get_mut(target) {
                rec.started = false;
            }
            self.vm.host.log_line(format!(
                "service: {} stop deferred (still bound)",
                crate::android::hle::dotted_name(target)
            ));
            return;
        }
        self.destroy_service(target);
    }

    /// Destroy a running service (fork milestone 18): dispatch
    /// `onDestroy` when overridden, then drop the record and its
    /// bindings. The record is removed *after* `onDestroy` runs —
    /// the service is still a live context while it tears down
    /// (Coffee's `onDestroy` calls `getApplicationContext()` and
    /// `unregisterReceiver` on itself), exactly as in
    /// `create_service`, which registers before `<init>`.
    fn destroy_service(&mut self, target: &str) {
        use crate::android::interp::CallbackOutcome;
        let Some(rec) = self.vm.host.running_services.get(target).cloned() else {
            self.vm.host.log_line(format!(
                "service: {} is not running",
                crate::android::hle::dotted_name(target)
            ));
            return;
        };
        let dotted = crate::android::hle::dotted_name(target);
        match self.vm.call_callback(rec.instance, "onDestroy", &[], "V", &[rec.instance]) {
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "service: {dotted}.onDestroy faulted: {reason}"
                ));
            }
            CallbackOutcome::Returned(_) => {
                self.vm.host.log_line(format!("service: {dotted}.onDestroy()"));
            }
            CallbackOutcome::NotOverridden => {}
        }
        if let Some(rec) = self.vm.host.running_services.remove(target) {
            for conn in &rec.bindings {
                if let Value::Obj(k) = conn {
                    self.vm.host.service_bindings.remove(k);
                }
            }
        }
        self.vm.host.log_line(format!("service: destroyed {dotted}"));
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
    }

    /// Honour one `bindService` (fork milestone 18): create the
    /// service if needed (no `onStartCommand` — binding is not
    /// starting), deliver `onBind`, record the binding, and
    /// deliver the connection's `onServiceConnected` with the
    /// binder `onBind` returned.
    fn bind_service(&mut self, intent: Value, conn: Value) {
        use crate::android::interp::CallbackOutcome;
        let Some(target) = self.vm.host.intent_target(intent) else {
            return;
        };
        if !self.is_service_class(&target) {
            self.vm.host.log_line(format!(
                "bindService: {} is not a Service in this APK",
                crate::android::hle::dotted_name(&target)
            ));
            return;
        }
        let conn_key = match conn {
            Value::Obj(k) => k,
            _ => return,
        };
        if self.vm.host.service_bindings.contains_key(&conn_key) {
            return; // already bound; Android does not redeliver
        }
        if !self.vm.host.running_services.contains_key(&target)
            && self.create_service(&target).is_none()
        {
            return;
        }
        let instance = self
            .vm
            .host
            .running_services
            .get(&target)
            .map(|r| r.instance)
            .expect("service record exists");
        let binder = match self.vm.call_callback(
            instance,
            "onBind",
            &["Landroid/content/Intent;"],
            "Landroid/os/IBinder;",
            &[instance, intent],
        ) {
            CallbackOutcome::Returned(v) => v,
            _ => Value::Obj(0),
        };
        if let Some(rec) = self.vm.host.running_services.get_mut(&target) {
            rec.bindings.push(conn);
        }
        self.vm
            .host
            .service_bindings
            .insert(conn_key, target.clone());
        let dotted = crate::android::hle::dotted_name(&target);
        let cn = {
            let pkg = self.vm.host.package_name.clone();
            self.vm.host.alloc_component_name(pkg, dotted.clone())
        };
        self.vm.host.log_line(format!(
            "service: bound {dotted}; delivering onServiceConnected"
        ));
        self.vm.halted = false;
        match self.vm.call_object_method(
            conn,
            "onServiceConnected",
            &["Landroid/content/ComponentName;", "Landroid/os/IBinder;"],
            "V",
            &[conn, cn, binder],
        ) {
            Ok(()) => {
                let _ = self.vm.run_batch(100_000);
            }
            Err(e) => {
                self.vm.host.log_line(format!(
                    "service: onServiceConnected dispatch failed: {e}"
                ));
            }
        }
        if let Some(reason) = self.vm.halt_reason.clone() {
            self.vm.host.log_line(format!(
                "service: onServiceConnected halted: {reason}"
            ));
        }
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
    }

    /// Honour one `unbindService` (fork milestone 18): drop the
    /// binding; a service that is neither started nor bound is
    /// destroyed. (`onServiceDisconnected` is *not* delivered —
    /// Android reserves it for unexpected connection loss.)
    fn unbind_service(&mut self, conn: Value) {
        let conn_key = match conn {
            Value::Obj(k) => k,
            _ => return,
        };
        let Some(target) = self.vm.host.service_bindings.remove(&conn_key) else {
            return;
        };
        let destroy = match self.vm.host.running_services.get_mut(&target) {
            Some(rec) => {
                rec.bindings.retain(|c| *c != conn);
                !rec.started && rec.bindings.is_empty()
            }
            None => false,
        };
        self.vm.host.log_line(format!(
            "service: unbound {}",
            crate::android::hle::dotted_name(&target)
        ));
        if destroy {
            self.destroy_service(&target);
        }
    }

    /// Honour one `stopSelf` (fork milestone 18): a startId that
    /// is not the latest is ignored, as Android ignores it;
    /// otherwise the service stops like `stopService`.
    fn stop_self(&mut self, service: Value, start_id: Option<i32>) {
        let target = self
            .vm
            .host
            .running_services
            .iter()
            .find(|(_, r)| r.instance == service)
            .map(|(k, r)| (k.clone(), r.last_start_id));
        let Some((target, last_start_id)) = target else {
            return;
        };
        if let Some(id) = start_id {
            if id != last_start_id {
                self.vm.host.log_line(format!(
                    "service: stopSelf({id}) ignored (latest startId is {last_start_id})"
                ));
                return;
            }
        }
        self.vm.host.log_line(format!(
            "service: {} stopSelf",
            crate::android::hle::dotted_name(&target)
        ));
        self.stop_service(&target);
    }

    /// Deliver the oldest queued broadcast (fork milestone 18):
    /// every registered receiver whose filter names the intent's
    /// action gets `onReceive(context, intent)` through virtual
    /// dispatch — lambdas included — with the application as the
    /// context argument. A receiver that faults stops delivery
    /// of this broadcast (and is logged), as an uncaught
    /// exception in a receiver would on a real device.
    fn deliver_one_broadcast(&mut self) {
        let Some(intent) = self.vm.host.pending_broadcasts.pop_front() else {
            return;
        };
        let action = self.vm.host.intent_action(intent);
        let targets: Vec<Value> = self
            .vm
            .host
            .broadcast_receivers
            .iter()
            .filter(|(_, actions, _)| {
                action
                    .as_ref()
                    .is_some_and(|a| actions.iter().any(|x| x == a))
            })
            .map(|(r, _, _)| *r)
            .collect();
        let label = action.clone().unwrap_or_else(|| "(no action)".to_string());
        if targets.is_empty() {
            self.vm.host.log_line(format!(
                "broadcast: {label} — no registered receivers"
            ));
            return;
        }
        let ctx = self.vm.host.application.unwrap_or(Value::Obj(0));
        for receiver in targets {
            let rclass = self
                .vm
                .host
                .class_of(receiver)
                .map(|c| crate::android::hle::dotted_name(&c))
                .unwrap_or_else(|| "?".to_string());
            self.vm.host.log_line(format!(
                "broadcast: {label} -> {rclass}.onReceive"
            ));
            self.vm.halted = false;
            match self.vm.call_object_method(
                receiver,
                "onReceive",
                &["Landroid/content/Context;", "Landroid/content/Intent;"],
                "V",
                &[receiver, ctx, intent],
            ) {
                Ok(()) => {
                    let _ = self.vm.run_batch(100_000);
                }
                Err(e) => {
                    self.vm.host.log_line(format!(
                        "broadcast: onReceive dispatch failed: {e}"
                    ));
                    return;
                }
            }
            if let Some(reason) = self.vm.halt_reason.clone() {
                self.vm.host.log_line(format!(
                    "broadcast: onReceive halted: {reason}"
                ));
                return;
            }
        }
        if self.vm.halt_reason.is_none() {
            self.vm.halted = false;
        }
    }

    /// Remove an activity from the stack after its `finish()` call
    /// (fork milestone 9). When it was the top activity, the covered
    /// activity's parked content view becomes visible again; since
    /// milestone 10 the top activity is paused first, its recorded
    /// result is delivered to its caller, and the restored activity
    /// is resumed — Android's order. Finishing a *covered* activity
    /// just removes its record (no callbacks, no result delivery).
    fn finish_activity(&mut self, activity: Value) {
        let Some(pos) = self
            .vm
            .host
            .activity_stack
            .iter()
            .position(|s| s.activity == activity)
        else {
            self.vm
                .host
                .log_line("finish: activity is not on the stack".to_string());
            return;
        };
        let was_top = pos + 1 == self.vm.host.activity_stack.len();
        if was_top {
            self.dispatch_lifecycle(activity, "onPause", &[], &[]);
        }
        let state = self.vm.host.activity_stack.remove(pos);
        let dotted = self
            .vm
            .host
            .class_of(state.activity)
            .map(|c| crate::android::hle::dotted_name(&c))
            .unwrap_or_else(|| "?".to_string());
        self.vm
            .host
            .log_line(format!("finish: {dotted} finished"));
        if was_top {
            let restored = self
                .vm
                .host
                .activity_stack
                .last()
                .and_then(|s| s.content_view);
            self.vm.host.content_view = restored;
            self.sync_canvas_to_content();
            // The restored activity restarts before its result
            // and resume (fork milestone 18, Android's order:
            // onRestart → onStart → onActivityResult → onResume),
            // then the finished one stops and is destroyed.
            if let Some(top) = self.vm.host.activity_stack.last().map(|s| s.activity) {
                self.dispatch_lifecycle(top, "onRestart", &[], &[]);
                self.dispatch_lifecycle(top, "onStart", &[], &[]);
            }
            self.deliver_result(&state);
            if let Some(top) = self.vm.host.activity_stack.last().map(|s| s.activity) {
                self.dispatch_lifecycle(top, "onResume", &[], &[]);
            }
            self.dispatch_lifecycle(activity, "onStop", &[], &[]);
            self.dispatch_lifecycle(activity, "onDestroy", &[], &[]);
            self.refresh();
        }
    }

    /// The Back button (fork milestone 9): finish the top activity
    /// and restore the covered activity's parked content view.
    /// Returns false at the root activity (Android would leave the
    /// app; the runtime keeps the root on screen). The restored
    /// activity is *not* re-created — its view tree is exactly the
    /// one it had when it was covered — but since milestone 10 it
    /// goes through the same pause / result-delivery / resume
    /// sequence as a `finish()` (a Back press delivers
    /// `RESULT_CANCELED` unless the activity called `setResult`).
    pub fn back(&mut self) -> bool {
        // A showing dialog takes the Back press first (fork
        // milestone 20): a cancelable dialog is cancelled (its
        // OnCancel/OnDismiss listeners are delivered at the
        // drain), a non-cancelable one swallows the press — the
        // activity underneath is untouched either way.
        if let Some(dialog) = self.vm.host.current_dialog {
            if self.vm.host.dialog_cancelable(dialog) {
                self.vm.host.log_line(
                    "back: cancelling the shown dialog".to_string(),
                );
                self.vm.host.cancel_dialog(dialog);
            } else {
                self.vm.host.log_line(
                    "back: the shown dialog is not cancelable".to_string(),
                );
            }
            self.drain_deferred();
            self.refresh();
            return true;
        }
        // Fragment back stacks pop before the activity finishes
        // (fork milestone 20). AndroidX first: when the top
        // activity's support FragmentManager reports entries,
        // the press belongs to the app's own `onBackPressed`
        // chain (ComponentActivity's dispatcher → the fragment
        // manager's callback → a synchronous pop in DEX code).
        if let Some(top) = self
            .vm
            .host
            .activity_stack
            .last()
            .map(|s| s.activity)
        {
            if self.support_fragment_back_stack_count(top) > 0 {
                use crate::android::interp::CallbackOutcome;
                self.vm.halted = false;
                match self.vm.call_callback(top, "onBackPressed", &[], "V", &[top]) {
                    CallbackOutcome::NotOverridden => {}
                    CallbackOutcome::Returned(_) | CallbackOutcome::Faulted(_) => {
                        self.drain_navigation();
                        self.drain_deferred();
                        self.drain_services();
                        self.refresh();
                        return true;
                    }
                }
            }
            // The framework manager's back stack is host state:
            // pop it directly.
            if self.pop_framework_back_stack(top) {
                self.drain_deferred();
                self.refresh();
                return true;
            }
        }
        if self.vm.host.activity_stack.len() <= 1 {
            self.vm
                .host
                .log_line("back: already at the root activity".to_string());
            return false;
        }
        let top = self
            .vm
            .host
            .activity_stack
            .last()
            .map(|s| s.activity)
            .expect("stack len > 1");
        self.dispatch_lifecycle(top, "onPause", &[], &[]);
        let finished = self.vm.host.activity_stack.pop().expect("stack len > 1");
        let finished_name = self
            .vm
            .host
            .class_of(finished.activity)
            .map(|c| crate::android::hle::dotted_name(&c))
            .unwrap_or_else(|| "?".to_string());
        let restored = self
            .vm
            .host
            .activity_stack
            .last()
            .and_then(|s| s.content_view);
        self.vm.host.content_view = restored;
        let top_name = self
            .vm
            .host
            .activity_stack
            .last()
            .and_then(|s| self.vm.host.class_of(s.activity))
            .map(|c| crate::android::hle::dotted_name(&c))
            .unwrap_or_else(|| "?".to_string());
        self.vm.host.log_line(format!(
            "back: {finished_name} finished, returning to {top_name}"
        ));
        self.sync_canvas_to_content();
        // Return sequence (fork milestone 18, Android's order):
        // the restored activity restarts and starts, receives
        // its result, resumes; the finished one stops/destroys.
        if let Some(new_top) = self.vm.host.activity_stack.last().map(|s| s.activity) {
            self.dispatch_lifecycle(new_top, "onRestart", &[], &[]);
            self.dispatch_lifecycle(new_top, "onStart", &[], &[]);
        }
        self.deliver_result(&finished);
        if let Some(new_top) = self.vm.host.activity_stack.last().map(|s| s.activity) {
            self.dispatch_lifecycle(new_top, "onResume", &[], &[]);
        }
        self.dispatch_lifecycle(finished.activity, "onStop", &[], &[]);
        self.dispatch_lifecycle(finished.activity, "onDestroy", &[], &[]);
        self.drain_services();
        self.refresh();
        true
    }

    /// Repaint the canvas from the current content view (or clear it
    /// when the visible activity has none). `refresh_content_text`
    /// alone cannot express the "no view" case — it keeps the old
    /// text — so navigation uses this.
    fn sync_canvas_to_content(&mut self) {
        match self.vm.host.content_view_text() {
            Some(text) => self.vm.host.canvas_text = text,
            None => self.vm.host.canvas_text.clear(),
        }
    }

    /// Deliver a click to a view in the current content tree
    /// (fork milestone 7). The view is located by resource ID; the
    /// special ID -1 (`View.NO_ID`) targets the first view in
    /// depth-first order that has a click listener, which is what
    /// makes programmatic UIs (views built in code, never given IDs)
    /// clickable at all. When the view has an `OnClickListener`, its
    /// `onClick(View)` is dispatched through the VM's virtual
    /// dispatch into DEX code and the VM runs to completion; the
    /// rendered content text is refreshed afterwards. Returns true
    /// when a listener was actually invoked.
    pub fn click(&mut self, view_id: i32) -> bool {
        // A showing plain dialog is modal (fork milestone 20):
        // its content tree takes clicks before the activity's —
        // a `DialogFragment`'s rows live there, not in the
        // activity's content view.
        if let Some(dialog) = self.vm.host.current_dialog {
            if self.vm.host.is_plain_dialog(dialog) {
                if let Some(root) = self.vm.host.dialog_search_root(dialog) {
                    let target = if view_id == -1 {
                        self.vm.host.find_first_clickable(root)
                    } else {
                        self.vm.host.find_view_by_id(root, view_id)
                    };
                    if let Some(view) = target {
                        return self.click_view(view);
                    }
                }
            }
        }
        let Some(root) = self.vm.host.content_view else {
            self.vm
                .host
                .log_line("click: no content view".to_string());
            return false;
        };
        // NO_ID (-1) is not a real search key — every programmatic
        // view carries it — so it goes straight to the clickable
        // fallback instead of matching the first id-less view.
        let target = if view_id == -1 {
            self.vm.host.find_first_clickable(root)
        } else {
            self.vm.host.find_view_by_id(root, view_id)
        };
        let Some(view) = target else {
            self.vm
                .host
                .log_line(format!("click: no view with id {view_id}"));
            return false;
        };
        self.click_view(view)
    }

    /// The clickable rows of the currently shown plain dialog
    /// (fork milestone 20): the first rendered line of every
    /// click-listening view in the dialog's tree, depth-first —
    /// what a user sees as the dialog's tappable options (a
    /// `DialogFragment` chooser's rows). Empty when no plain
    /// dialog is shown.
    pub fn dialog_rows(&self) -> Vec<String> {
        let Some(dialog) = self.vm.host.current_dialog else {
            return Vec::new();
        };
        if !self.vm.host.is_plain_dialog(dialog) {
            return Vec::new();
        }
        let Some(root) = self.vm.host.dialog_search_root(dialog) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        self.vm.host.collect_clickable_rows(root, &mut rows);
        rows.iter()
            .map(|v| {
                self.vm
                    .host
                    .render_view_lines(*v)
                    .into_iter()
                    .next()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Click a row of the currently shown plain dialog by its
    /// label (fork milestone 20): the first click-listening view
    /// whose rendered first line equals `label` — the host-side
    /// counterpart of tapping a `DialogFragment` chooser row.
    /// False when no such row exists.
    pub fn click_dialog_row(&mut self, label: &str) -> bool {
        let Some(dialog) = self.vm.host.current_dialog else {
            return false;
        };
        if !self.vm.host.is_plain_dialog(dialog) {
            return false;
        }
        let Some(root) = self.vm.host.dialog_search_root(dialog) else {
            return false;
        };
        let mut rows = Vec::new();
        self.vm.host.collect_clickable_rows(root, &mut rows);
        for view in rows {
            let first = self
                .vm
                .host
                .render_view_lines(view)
                .into_iter()
                .next()
                .unwrap_or_default();
            if first == label {
                return self.click_view(view);
            }
        }
        self.vm.host.log_line(format!(
            "click_dialog_row: no row labelled {label:?}"
        ));
        false
    }

    /// Dispatch a click to a specific view (fork milestone 20,
    /// factored out of `click`): the view's `OnClickListener`
    /// runs through the VM, then navigation / services /
    /// deferred work drain and the content re-renders, exactly
    /// as after an activity-view click.
    fn click_view(&mut self, view: Value) -> bool {
        let view_id = self.vm.host.view_id(view).unwrap_or(-1);
        let Some(listener) = self.vm.host.view_on_click(view) else {
            self.vm
                .host
                .log_line(format!("click: view id {view_id} has no OnClickListener"));
            return false;
        };
        let Some(lclass) = self.vm.host.class_of(listener) else {
            self.vm
                .host
                .log_line("click: listener has no runtime class".to_string());
            return false;
        };
        self.vm.host.log_line(format!(
            "click: dispatching onClick to {}",
            crate::android::hle::dotted_name(&lclass)
        ));
        // call_object_method (not call_resolved): the listener may
        // be a lambda object, whose onClick lives in the lambda's
        // implementation method, not in any DEX class (milestone 8).
        match self.vm.call_object_method(
            listener,
            "onClick",
            &["Landroid/view/View;"],
            "V",
            &[listener, view],
        ) {
            Ok(()) => {
                let _ = self.vm.run_batch(100_000);
            }
            Err(e) => {
                self.vm
                    .host
                    .log_line(format!("click: onClick dispatch failed: {e}"));
                return false;
            }
        }
        if let Some(reason) = self.vm.halt_reason.clone() {
            self.vm
                .host
                .log_line(format!("click: onClick halted: {reason}"));
        }
        // The handler may have navigated (startActivity/finish):
        // honour it now that the handler's batch has completed, then
        // repaint from whichever activity ended up on top. It may
        // also have started or stopped a service (fork milestone
        // 18) — Coffee's toggle is exactly that — whose lifecycle
        // can in turn post runnables and change the UI.
        self.drain_navigation();
        self.drain_services();
        self.drain_deferred();
        self.refresh();
        true
    }

    /// Re-render the content text, first resolving any `ListView`
    /// row texts that need DEX `toString()` calls (fork milestone
    /// 12). Every host entry point that runs app code ends with
    /// this, so what `content_view_text` / the canvas show always
    /// reflects the latest adapter state.
    fn refresh(&mut self) {
        // An invalidateOptionsMenu() recorded during the last
        // batch rebuilds the top activity's menu here (fork
        // milestone 16) — between batches, like every other
        // host-driven callback.
        if self.vm.halt_reason.is_none() {
            if let Some(activity) = self.vm.host.pending_menu_refresh.take() {
                let is_top = self
                    .vm
                    .host
                    .activity_stack
                    .last()
                    .map(|s| s.activity)
                    == Some(activity);
                if is_top {
                    self.drive_options_menu(activity);
                }
            }
        }
        self.resolve_adapter_rows();
        self.resolve_recycler_rows();
        self.resolve_row_texts();
        self.vm.host.refresh_content_text();
    }

    /// Fill the row caches for every `RecyclerView` in the
    /// current content tree (fork milestone 18): preference
    /// screens (AndroidX `PreferenceFragmentCompat`) render
    /// through one. The view's adapter is read back through its
    /// own DEX `getAdapter()` when the host has not recorded
    /// one, then the adapter is snapshotted through the VM
    /// (`Vm::call_preference_snapshot`) and the rows land in the
    /// same caches the `ListView` path uses, so the text
    /// renderer shows them unchanged. Skipped while halted.
    fn resolve_recycler_rows(&mut self) {
        if self.vm.halt_reason.is_some() {
            return;
        }
        let Some(root) = self.vm.host.content_view else {
            return;
        };
        let mut recyclers = Vec::new();
        self.vm.host.collect_recycler_views(root, &mut recyclers);
        for rv in recyclers {
            let adapter = match self.vm.host.view_adapter(rv) {
                Some(a) => Some(a),
                None => {
                    let a = self.vm.call_dex_method_result(
                        rv,
                        "getAdapter",
                        &[],
                        "Landroidx/recyclerview/widget/RecyclerView$Adapter;",
                        &[rv],
                    );
                    match a {
                        Some(a) if a != Value::Obj(0) => {
                            self.vm.host.set_view_adapter(rv, a);
                            Some(a)
                        }
                        _ => None,
                    }
                }
            };
            let Some(adapter) = adapter else { continue };
            let Value::Obj(aidx) = adapter else { continue };
            if let Some(rows) = self.vm.call_preference_snapshot(adapter) {
                let mut items = Vec::with_capacity(rows.len());
                for (item, text) in &rows {
                    if let Value::Obj(iidx) = item {
                        self.vm.host.row_texts.insert(*iidx, text.clone());
                    }
                    items.push(*item);
                }
                self.vm.host.dex_adapter_items.insert(aidx, items);
            }
            if self.vm.halt_reason.is_some() {
                return;
            }
        }
    }

    /// Click a preference row by key (fork milestone 18): the
    /// host-side counterpart of tapping a row on the preference
    /// screen. Finds the snapshotted `Preference` with the
    /// given key and runs its real `performClick()` through
    /// the VM — a `SwitchPreferenceCompat` flips and persists
    /// to the default SharedPreferences store through the
    /// app's own code — then refreshes so the rendered rows
    /// and the prefs reflect the change. Returns false when no
    /// snapshotted preference carries the key.
    pub fn click_preference(&mut self, key: &str) -> bool {
        if self.vm.halt_reason.is_some() {
            return false;
        }
        self.resolve_recycler_rows();
        let all_items: Vec<Value> = self
            .vm
            .host
            .dex_adapter_items
            .values()
            .flat_map(|items| items.iter().copied())
            .collect();
        let mut target = None;
        for item in &all_items {
            let k = self.vm.call_dex_method_result(
                *item,
                "getKey",
                &[],
                "Ljava/lang/String;",
                &[*item],
            );
            if let Some(k) = k {
                if self.vm.host.string_content(k).as_deref() == Some(key) {
                    target = Some(*item);
                    break;
                }
            }
        }
        let Some(item) = target else { return false };
        let clicked = self
            .vm
            .call_dex_method_result(item, "performClick", &[], "V", &[item])
            .is_some();
        if clicked {
            self.refresh();
        }
        clicked
    }

    /// Fill the host's DEX-adapter row caches for every `ListView`
    /// in the current content tree whose adapter is implemented in
    /// DEX code (fork milestone 13): an app-defined `BaseAdapter`
    /// subclass is a plain DEX object, so its `getCount()` /
    /// `getItem(int)` / `getItemId(int)` are invoked through the VM
    /// here, between batches (`Vm::call_adapter_snapshot`), and the
    /// renderer then reads the cached rows exactly like an
    /// `ArrayAdapter`'s. The snapshot is rebuilt on every refresh,
    /// so data changes — with or without a
    /// `notifyDataSetChanged()` call — show on the next render.
    /// Skipped while the VM sits in an error halt.
    fn resolve_adapter_rows(&mut self) {
        if self.vm.halt_reason.is_some() {
            return;
        }
        let Some(root) = self.vm.host.content_view else {
            return;
        };
        let mut lists = Vec::new();
        self.vm.host.collect_list_views(root, &mut lists);
        for list_view in lists {
            let Some(adapter) = self.vm.host.view_adapter(list_view) else {
                continue;
            };
            if self.vm.host.is_hle_adapter(adapter) {
                continue;
            }
            let Value::Obj(idx) = adapter else { continue };
            let first_time = !self.vm.host.dex_adapter_items.contains_key(&idx);
            match self.vm.call_adapter_snapshot(adapter) {
                Some((items, ids)) => {
                    if first_time {
                        let class = self
                            .vm
                            .host
                            .class_of(adapter)
                            .unwrap_or_default();
                        self.vm.host.log_line(format!(
                            "adapter: resolved {} row(s) from DEX adapter {}",
                            items.len(),
                            crate::android::hle::dotted_name(&class)
                        ));
                    }
                    self.vm.host.dex_adapter_items.insert(idx, items);
                    self.vm.host.dex_adapter_ids.insert(idx, ids);
                }
                None => {
                    self.vm.host.dex_adapter_items.remove(&idx);
                    self.vm.host.dex_adapter_ids.remove(&idx);
                }
            }
            if self.vm.halt_reason.is_some() {
                return;
            }
        }
    }

    /// Fill `HleHost::row_texts` for the items of every `ListView`
    /// in the current content tree whose class overrides `toString`
    /// in the DEX. HLE rendering cannot run DEX code, so the calls
    /// happen here, between batches, through `Vm::call_to_string`;
    /// items without an override keep the host's default rendering.
    /// Skipped entirely while the VM sits in an error halt.
    fn resolve_row_texts(&mut self) {
        if self.vm.halt_reason.is_some() {
            return;
        }
        let Some(root) = self.vm.host.content_view else {
            return;
        };
        let mut lists = Vec::new();
        self.vm.host.collect_list_views(root, &mut lists);
        for list_view in lists {
            let Some(adapter) = self.vm.host.view_adapter(list_view) else {
                continue;
            };
            let Some(items) = self.vm.host.adapter_items(adapter) else {
                continue;
            };
            for item in items {
                let Value::Obj(idx) = item else { continue };
                if idx == 0 || self.vm.host.row_texts.contains_key(&idx) {
                    continue;
                }
                if let Some(text) = self.vm.call_to_string(item) {
                    self.vm.host.row_texts.insert(idx, text);
                }
                if self.vm.halt_reason.is_some() {
                    return;
                }
            }
        }
    }

    /// Deliver a row tap to a `ListView` in the current content
    /// tree (fork milestone 12). The list is located by resource
    /// ID, or — for -1 (`View.NO_ID`) — is the first list with an
    /// adapter in depth-first order. The row's
    /// `OnItemClickListener.onItemClick(parent, view, position, id)`
    /// is dispatched through the VM's virtual dispatch into DEX
    /// code (the `view` argument is a lightweight `TextView`
    /// carrying the row's rendered text; `id` is the adapter's
    /// `getItemId`, which for `ArrayAdapter` is the position). The
    /// VM runs to completion and navigation/dialog requests the
    /// handler made are honoured before the content re-renders.
    /// Returns true when a listener was actually invoked.
    pub fn click_item(&mut self, view_id: i32, position: i32) -> bool {
        let Some(root) = self.vm.host.content_view else {
            self.vm
                .host
                .log_line("click_item: no content view".to_string());
            return false;
        };
        let target = if view_id == -1 {
            let mut lists = Vec::new();
            self.vm.host.collect_list_views(root, &mut lists);
            lists.first().copied()
        } else {
            self.vm
                .host
                .find_view_by_id(root, view_id)
                .filter(|v| self.vm.host.view_adapter(*v).is_some())
        };
        let Some(list_view) = target else {
            self.vm.host.log_line(format!(
                "click_item: no ListView with an adapter for id {view_id}"
            ));
            return false;
        };
        let adapter = self.vm.host.view_adapter(list_view).expect("checked");
        let Some(item) = self.vm.host.adapter_item(adapter, position) else {
            self.vm.host.log_line(format!(
                "click_item: position {position} out of range"
            ));
            return false;
        };
        let Some(listener) = self.vm.host.view_on_item_click(list_view) else {
            self.vm.host.log_line(
                "click_item: ListView has no OnItemClickListener".to_string(),
            );
            return false;
        };
        let Some(lclass) = self.vm.host.class_of(listener) else {
            self.vm
                .host
                .log_line("click_item: listener has no runtime class".to_string());
            return false;
        };
        // The row view Android would hand the listener is the
        // inflated row layout; here it is a TextView carrying the
        // row's rendered text.
        let row_text = self.vm.host.adapter_row_text(item);
        let row = self.vm.host.alloc_view("Landroid/widget/TextView;");
        self.vm.host.set_view_text_value(row, &row_text);
        // The id argument is the adapter's `getItemId(position)`
        // (milestone 13): the position itself for `ArrayAdapter`,
        // the app's real id for a DEX-implemented adapter.
        let item_id = self.vm.host.adapter_item_id(adapter, position);
        self.vm.host.log_line(format!(
            "click_item: dispatching onItemClick(position={position}, id={item_id}) to {}",
            crate::android::hle::dotted_name(&lclass)
        ));
        match self.vm.call_object_method(
            listener,
            "onItemClick",
            &[
                "Landroid/widget/AdapterView;",
                "Landroid/view/View;",
                "I",
                "J",
            ],
            "V",
            &[
                listener,
                list_view,
                row,
                Value::Int(position),
                Value::Wide(item_id),
            ],
        ) {
            Ok(()) => {
                let _ = self.vm.run_batch(100_000);
            }
            Err(e) => {
                self.vm
                    .host
                    .log_line(format!("click_item: onItemClick dispatch failed: {e}"));
                return false;
            }
        }
        if let Some(reason) = self.vm.halt_reason.clone() {
            self.vm
                .host
                .log_line(format!("click_item: onItemClick halted: {reason}"));
        }
        self.drain_navigation();
        self.drain_services();
        self.drain_deferred();
        self.refresh();
        true
    }

    /// The dialog currently shown, if any (fork milestone 12).
    pub fn current_dialog(&self) -> Option<Value> {
        self.vm.host.current_dialog
    }

    /// The shown dialog's rendered lines, joined (fork milestone
    /// 12) — the same text `content_view_text` appends.
    pub fn dialog_text(&self) -> Option<String> {
        let dialog = self.vm.host.current_dialog?;
        let lines = self.vm.host.dialog_lines(dialog);
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// Deliver a click to the shown dialog (fork milestone 12):
    /// `which` is a `DialogInterface.BUTTON_*` code (-1/-2/-3) for
    /// a button, or an item index for a `setItems` dialog. The
    /// target's `DialogInterface.OnClickListener.onClick(dialog,
    /// which)` is dispatched into DEX code through virtual
    /// dispatch, the VM runs to completion, and the dialog is then
    /// dismissed — Android's order (a listener-less button just
    /// dismisses). Returns false when no dialog is shown or the
    /// dialog has no button/item for `which`.
    pub fn click_dialog(&mut self, which: i32) -> bool {
        let Some(dialog) = self.vm.host.current_dialog else {
            self.vm
                .host
                .log_line("click_dialog: no dialog is shown".to_string());
            return false;
        };
        let Some(listener) = self.vm.host.dialog_click_target(dialog, which) else {
            self.vm.host.log_line(format!(
                "click_dialog: dialog has no button/item for which={which}"
            ));
            return false;
        };
        if let Some(listener) = listener {
            let Some(lclass) = self.vm.host.class_of(listener) else {
                self.vm.host.log_line(
                    "click_dialog: listener has no runtime class".to_string(),
                );
                return false;
            };
            self.vm.host.log_line(format!(
                "click_dialog: dispatching onClick(which={which}) to {}",
                crate::android::hle::dotted_name(&lclass)
            ));
            match self.vm.call_object_method(
                listener,
                "onClick",
                &["Landroid/content/DialogInterface;", "I"],
                "V",
                &[listener, dialog, Value::Int(which)],
            ) {
                Ok(()) => {
                    let _ = self.vm.run_batch(100_000);
                }
                Err(e) => {
                    self.vm
                        .host
                        .log_line(format!("click_dialog: onClick dispatch failed: {e}"));
                    return false;
                }
            }
            if let Some(reason) = self.vm.halt_reason.clone() {
                self.vm
                    .host
                    .log_line(format!("click_dialog: onClick halted: {reason}"));
            }
        } else {
            self.vm.host.log_line(format!(
                "click_dialog: which={which} has no listener; dismissing only"
            ));
        }
        // Android dismisses the dialog after a button/item click,
        // whatever the listener did (unless it already dismissed —
        // or replaced — the dialog itself).
        self.vm.host.dismiss_dialog(dialog);
        self.drain_navigation();
        self.drain_services();
        self.drain_deferred();
        self.refresh();
        true
    }

    /// Simulate the user typing into a view (an `EditText`): set the
    /// text of the view with the given resource ID and refresh the
    /// rendered content text. False when no such view exists.
    pub fn set_view_text(&mut self, view_id: i32, text: &str) -> bool {
        let Some(view) = self.find_host_view(view_id) else {
            return false;
        };
        let ok = self.vm.host.set_view_text_value(view, text);
        if ok {
            self.refresh();
        }
        ok
    }

    /// The back-stack entry count of `activity`'s AndroidX
    /// support FragmentManager (fork milestone 20), read through
    /// the manager's own DEX methods; 0 when the activity has no
    /// support manager (plain framework activities) or the query
    /// faults. Used by `back()` to decide whether the press
    /// belongs to the fragment back stack.
    fn support_fragment_back_stack_count(&mut self, activity: Value) -> i32 {
        if self.vm.halt_reason.is_some() {
            return 0;
        }
        self.vm.halted = false;
        let Some(fm) = self.vm.call_dex_method_result(
            activity,
            "getSupportFragmentManager",
            &[],
            "Landroidx/fragment/app/FragmentManager;",
            &[activity],
        ) else {
            return 0;
        };
        if fm == Value::Obj(0) {
            return 0;
        }
        self.vm.halted = false;
        self.vm
            .call_dex_method_result(fm, "getBackStackEntryCount", &[], "I", &[fm])
            .map(|v| v.as_int())
            .unwrap_or(0)
    }

    /// The current text of the view with the given resource ID.
    pub fn view_text(&self, view_id: i32) -> Option<String> {
        let view = self.find_host_view(view_id)?;
        self.vm.host.view_text(view)
    }

    /// Find a view by resource ID across the trees the user can
    /// currently see (fork milestone 20): a showing plain
    /// dialog's tree first (it is modal), then the top activity's
    /// content view.
    fn find_host_view(&self, view_id: i32) -> Option<Value> {
        if let Some(dialog) = self.vm.host.current_dialog {
            if self.vm.host.is_plain_dialog(dialog) {
                if let Some(root) = self.vm.host.dialog_search_root(dialog) {
                    if let Some(view) = self.vm.host.find_view_by_id(root, view_id) {
                        return Some(view);
                    }
                }
            }
        }
        let root = self.vm.host.content_view?;
        self.vm.host.find_view_by_id(root, view_id)
    }

    pub fn step(&mut self) -> Result<bool> {
        self.vm.step()
    }

    pub fn run_batch(&mut self, n: u32) -> Result<u32> {
        let ran = self.vm.run_batch(n)?;
        // Code that ran in this batch may have navigated; the new
        // activity's onCreate runs as part of the drain, not counted
        // in `ran`.
        self.drain_navigation();
        self.drain_deferred();
        self.drain_services();
        self.refresh();
        Ok(ran)
    }

    /// Drain the deferred-work queues until all are empty (fork
    /// milestone 15): executor/posted runnables and TextWatcher
    /// notifications feed each other (a watcher posts a runnable;
    /// a runnable sets text), so they drain in alternation, bounded
    /// like the individual drains. Milestone 20 added the rest of
    /// the main looper's work to the same loop — Handler messages,
    /// dialog listener deliveries, and framework fragment
    /// transactions — because they feed each other the same way
    /// (a fragment transaction shows a dialog; its dismiss
    /// listener posts a runnable; …).
    fn drain_deferred(&mut self) {
        for _ in 0..32 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            if self.vm.host.pending_runnables.is_empty()
                && self.vm.host.pending_text_changes.is_empty()
                && self.vm.host.pending_messages.is_empty()
                && self.vm.host.pending_empty_messages.is_empty()
                && self.vm.host.pending_dialog_events.is_empty()
                && self.vm.host.pending_fragment_transactions.is_empty()
                && self.vm.host.pending_fragment_pops.is_empty()
                && self.vm.host.pending_async_tasks.is_empty()
            {
                return;
            }
            self.drain_runnables();
            self.drain_messages();
            self.drain_dialog_events();
            self.drain_fragment_transactions();
            self.drain_async_tasks();
            self.drain_text_changes();
            self.drain_navigation();
        }
    }

    /// Run queued `AsyncTask`s (fork milestone 20): each task's
    /// lifecycle runs in submission order — `onPreExecute`,
    /// then `doInBackground(params)`, then `onPostExecute` with
    /// the result (or `onCancelled` when the task was cancelled
    /// first). Faults in any phase are contained and logged: on
    /// a real device an exception in `doInBackground` is
    /// captured by the task's future and surfaces only through
    /// `get()`, so it must not halt the UI-side runtime here.
    fn drain_async_tasks(&mut self) {
        for _ in 0..32 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            let Some((task, params)) =
                self.vm.host.pending_async_tasks.first().copied()
            else {
                return;
            };
            self.vm.host.pending_async_tasks.remove(0);
            self.run_async_phase(task, "onPreExecute", &[], "V", &[task]);
            self.vm.halted = false;
            let result = self.vm.call_dex_method_result(
                task,
                "doInBackground",
                &["[Ljava/lang/Object;"],
                "Ljava/lang/Object;",
                &[task, params],
            );
            let faulted = self.contain_callback_fault("AsyncTask.doInBackground");
            let slot = self.vm.host.obj_slot(task);
            let cancelled = slot
                .and_then(|s| self.vm.host.async_task_records.get(&s))
                .map(|r| r.cancelled)
                .unwrap_or(false);
            if let Some(s) = slot {
                self.vm
                    .host
                    .async_task_records
                    .entry(s)
                    .or_default()
                    .finished = true;
            }
            if faulted {
                continue;
            }
            if cancelled {
                let result = result.unwrap_or(Value::Obj(0));
                self.vm.halted = false;
                if self
                    .vm
                    .call_dex_method_result(
                        task,
                        "onCancelled",
                        &["Ljava/lang/Object;"],
                        "V",
                        &[task, result],
                    )
                    .is_none()
                {
                    self.vm.halted = false;
                    let _ = self.vm.call_dex_method_result(
                        task,
                        "onCancelled",
                        &[],
                        "V",
                        &[task],
                    );
                }
                self.contain_callback_fault("AsyncTask.onCancelled");
            } else if let Some(result) = result {
                self.run_async_phase(
                    task,
                    "onPostExecute",
                    &["Ljava/lang/Object;"],
                    "V",
                    &[task, result],
                );
            }
            self.drain_navigation();
        }
    }

    /// One fault-contained `AsyncTask` lifecycle phase (fork
    /// milestone 20).
    fn run_async_phase(
        &mut self,
        task: Value,
        name: &str,
        params: &[&str],
        ret: &str,
        args: &[Value],
    ) {
        self.vm.halted = false;
        let _ = self
            .vm
            .call_dex_method_result(task, name, params, ret, args);
        self.contain_callback_fault("AsyncTask lifecycle");
    }

    /// Clear a halt raised inside a callback the runtime
    /// dispatched, logging it as contained (fork milestone 20,
    /// factored out of the fragment dispatcher): background and
    /// framework callbacks must not take the whole runtime down
    /// with them. Returns whether a halt was contained.
    fn contain_callback_fault(&mut self, what: &str) -> bool {
        if let Some(reason) = self.vm.halt_reason.take() {
            self.vm.halted = false;
            self.vm.host.log_line(format!(
                "{what}: callback fault (contained): {reason}"
            ));
            true
        } else {
            self.vm.halted = false;
            false
        }
    }

    /// Deliver queued Handler messages (fork milestone 20): a
    /// message carrying a `Runnable` callback runs it (that is
    /// what `post` compiles to inside Android); otherwise the
    /// handler's own `handleMessage` runs when its class
    /// overrides it in the DEX (a `Handler` subclass — e.g.
    /// `FragmentActivity$1`). A handler with neither is a plain
    /// `Handler` whose messages nobody consumes: dropped, as a
    /// real looper would deliver them to the base no-op.
    /// `sendEmptyMessage` deliveries materialise their `Message`
    /// here (see `Vm::new_empty_message`).
    fn drain_messages(&mut self) {
        for _ in 0..64 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            if let Some((handler, msg)) = self.vm.host.pending_messages.first().copied() {
                self.vm.host.pending_messages.remove(0);
                self.deliver_message(handler, msg);
                continue;
            }
            if let Some((handler, what)) =
                self.vm.host.pending_empty_messages.first().copied()
            {
                self.vm.host.pending_empty_messages.remove(0);
                let msg = self.vm.new_empty_message(what);
                self.deliver_message(handler, msg);
                continue;
            }
            return;
        }
    }

    fn deliver_message(&mut self, handler: Value, msg: Value) {
        self.vm.halted = false;
        if let Some(callback) = self.vm.message_callback(msg) {
            let dispatched = self
                .vm
                .call_object_method(callback, "run", &[], "V", &[callback]);
            if dispatched.is_ok() {
                let _ = self.vm.run_batch(100_000);
            }
            self.drain_navigation();
            return;
        }
        if self.vm.call_if_overridden(
            handler,
            "handleMessage",
            &["Landroid/os/Message;"],
            "V",
            &[handler, msg],
        ) {
            let _ = self.vm.run_batch(100_000);
        }
        self.drain_navigation();
    }

    /// Deliver queued dialog listener callbacks (fork milestone
    /// 20): `Dialog.dismiss()` / `cancel()` / `show()` record the
    /// delivery on the host (HLE methods cannot run DEX code),
    /// and it is dispatched here — `onDismiss(dialog)`,
    /// `onCancel(dialog)` or `onShow(dialog)` through virtual
    /// dispatch, so a `DialogFragment`'s internal listener (and
    /// any app override behind it) runs exactly as on Android.
    fn drain_dialog_events(&mut self) {
        for _ in 0..32 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            let Some((dialog, listener, kind)) =
                self.vm.host.pending_dialog_events.first().copied()
            else {
                return;
            };
            self.vm.host.pending_dialog_events.remove(0);
            let name = match kind {
                crate::android::hle::DialogEventKind::Show => "onShow",
                crate::android::hle::DialogEventKind::Cancel => "onCancel",
                crate::android::hle::DialogEventKind::Dismiss => "onDismiss",
            };
            self.vm.halted = false;
            let dispatched = self.vm.call_object_method(
                listener,
                name,
                &["Landroid/content/DialogInterface;"],
                "V",
                &[listener, dialog],
            );
            if dispatched.is_ok() {
                let _ = self.vm.run_batch(100_000);
            }
            self.drain_navigation();
        }
    }

    /// Execute queued framework fragment transactions (fork
    /// milestone 20). Filled in with the framework fragment model
    /// below (see `execute_fragment_transaction`).
    fn drain_fragment_transactions(&mut self) {
        for _ in 0..32 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            if let Some(tx) =
                self.vm.host.pending_fragment_transactions.first().cloned()
            {
                self.vm.host.pending_fragment_transactions.remove(0);
                self.execute_fragment_transaction(&tx);
                self.drain_navigation();
                continue;
            }
            if let Some(activity) =
                self.vm.host.pending_fragment_pops.first().copied()
            {
                self.vm.host.pending_fragment_pops.remove(0);
                self.pop_framework_back_stack(activity);
                self.drain_navigation();
                continue;
            }
            return;
        }
    }

    /// Execute one framework fragment transaction (fork milestone
    /// 20): apply its ops in order, dispatching the fragment
    /// lifecycle in Android's order for each, and — when the
    /// transaction was added to the back stack — record the
    /// inverse ops so the host Back path can pop it. This is the
    /// framework (`android.app`) manager's executor; AndroidX
    /// transactions are real DEX code and execute themselves
    /// through the (now-delivered) Handler post in
    /// `FragmentManager.scheduleCommit`.
    fn execute_fragment_transaction(
        &mut self,
        tx: &crate::android::hle::PendingFragmentTransaction,
    ) {
        use crate::android::hle::FragmentOp;
        let activity = tx.activity;
        let mut inverse: Vec<FragmentOp> = Vec::new();
        for op in &tx.ops {
            match op {
                FragmentOp::Add {
                    container_id,
                    fragment,
                    tag,
                } => {
                    self.fragment_add(activity, *container_id, *fragment, tag.clone());
                    inverse.push(FragmentOp::Remove { fragment: *fragment });
                }
                FragmentOp::Remove { fragment } => {
                    if let Some(inv) = self.fragment_remove(activity, *fragment) {
                        inverse.push(inv);
                    }
                }
                FragmentOp::Show { fragment } => {
                    self.fragment_set_hidden(activity, *fragment, false);
                    inverse.push(FragmentOp::Hide { fragment: *fragment });
                }
                FragmentOp::Hide { fragment } => {
                    self.fragment_set_hidden(activity, *fragment, true);
                    inverse.push(FragmentOp::Show { fragment: *fragment });
                }
                FragmentOp::Detach { fragment } => {
                    self.fragment_detach(activity, *fragment, true);
                    inverse.push(FragmentOp::Attach { fragment: *fragment });
                }
                FragmentOp::Attach { fragment } => {
                    self.fragment_detach(activity, *fragment, false);
                    inverse.push(FragmentOp::Detach { fragment: *fragment });
                }
                FragmentOp::Replace {
                    container_id,
                    fragment,
                    tag,
                } => {
                    // Remove everything currently in the
                    // container, then add — expanded now, at
                    // execution time, against the live registry.
                    let Value::Obj(key) = activity else { continue };
                    let evicted: Vec<Value> = self
                        .vm
                        .host
                        .framework_fragments
                        .get(&key)
                        .map(|list| {
                            list.iter()
                                .filter(|l| l.container_id == *container_id)
                                .map(|l| l.fragment)
                                .collect()
                        })
                        .unwrap_or_default();
                    for old in evicted {
                        if let Some(inv) = self.fragment_remove(activity, old) {
                            inverse.push(inv);
                        }
                    }
                    self.fragment_add(activity, *container_id, *fragment, tag.clone());
                    inverse.push(FragmentOp::Remove { fragment: *fragment });
                }
                FragmentOp::RunOnCommit(runnable) => {
                    let r = *runnable;
                    self.vm.halted = false;
                    if self
                        .vm
                        .call_object_method(r, "run", &[], "V", &[r])
                        .is_ok()
                    {
                        let _ = self.vm.run_batch(100_000);
                    }
                }
            }
            if self.vm.halt_reason.is_some() {
                break;
            }
        }
        if tx.back_stack_name.is_some() {
            inverse.reverse();
            if let Value::Obj(key) = activity {
                self.vm
                    .host
                    .framework_back_stack
                    .entry(key)
                    .or_default()
                    .push(inverse);
            }
        }
        self.refresh();
    }

    /// The content root of `activity` — the live content view when
    /// it is on top, its parked tree when covered (fork milestone
    /// 20, for fragment container lookups).
    fn fragment_content_root(&self, activity: Value) -> Option<Value> {
        if self
            .vm
            .host
            .activity_stack
            .last()
            .map(|s| s.activity)
            == Some(activity)
        {
            return self.vm.host.content_view;
        }
        self.vm
            .host
            .activity_stack
            .iter()
            .find(|s| s.activity == activity)
            .and_then(|s| s.content_view)
    }

    /// Dispatch one void fragment lifecycle callback when the
    /// fragment's class overrides it in the DEX (fork milestone
    /// 20), containing faults the way menu callbacks are
    /// contained: a throwing fragment callback is logged, and the
    /// halt is cleared so the transaction can continue.
    fn dispatch_fragment_callback(
        &mut self,
        fragment: Value,
        name: &str,
        params: &[&str],
        extra_args: &[Value],
    ) {
        use crate::android::interp::CallbackOutcome;
        if self.vm.halt_reason.is_some() {
            return;
        }
        let mut args = vec![fragment];
        args.extend_from_slice(extra_args);
        self.vm.halted = false;
        match self.vm.call_callback(fragment, name, params, "V", &args) {
            CallbackOutcome::Faulted(reason) => {
                self.vm.host.log_line(format!(
                    "fragment: {name} faulted: {reason}"
                ));
                self.vm.halt_reason = None;
                self.vm.halted = true;
            }
            CallbackOutcome::Returned(_) | CallbackOutcome::NotOverridden => {}
        }
    }

    /// Add a framework fragment (fork milestone 20): register it,
    /// then run the add lifecycle in Android's order —
    /// onAttach → onCreate → onCreateView (the returned view is
    /// attached into the container in the activity's tree) →
    /// onViewCreated → onActivityCreated → onStart → onResume.
    /// A fragment that is a framework `DialogFragment` gets its
    /// dialog materialised between onActivityCreated and onStart
    /// (see `fragment_dialog_setup`).
    fn fragment_add(
        &mut self,
        activity: Value,
        container_id: i32,
        fragment: Value,
        tag: Option<String>,
    ) {
        let Value::Obj(key) = activity else { return };
        let fname = self
            .vm
            .host
            .class_of(fragment)
            .map(|c| crate::android::hle::dotted_name(&c))
            .unwrap_or_else(|| "?".to_string());
        self.vm.host.log_line(format!(
            "fragment: add {fname} (container={container_id:#x}, tag={tag:?})"
        ));
        self.vm
            .host
            .framework_fragments
            .entry(key)
            .or_default()
            .push(crate::android::hle::LiveFragment {
                fragment,
                container_id,
                tag: tag.clone(),
                view: None,
                hidden: false,
                detached: false,
            });
        let null = Value::Obj(0);
        self.dispatch_fragment_callback(
            fragment,
            "onAttach",
            &["Landroid/app/Activity;"],
            &[activity],
        );
        self.dispatch_fragment_callback(fragment, "onCreate", &["Landroid/os/Bundle;"], &[null]);
        // onCreateView needs its result: call it through the
        // result-returning path. The inflater is the activity's
        // layout inflater service; the container is the view the
        // fragment's view will be attached into (null when the
        // add named no container, e.g. a DialogFragment).
        let inflater = self.vm.host.system_service("layout_inflater");
        let container = if container_id != 0 {
            self.fragment_content_root(activity)
                .and_then(|root| self.vm.host.find_view_by_id(root, container_id))
                .unwrap_or(null)
        } else {
            null
        };
        let view = if self.vm.halt_reason.is_some() {
            None
        } else {
            self.vm.halted = false;
            self.vm.call_dex_method_result(
                fragment,
                "onCreateView",
                &[
                    "Landroid/view/LayoutInflater;",
                    "Landroid/view/ViewGroup;",
                    "Landroid/os/Bundle;",
                ],
                "Landroid/view/View;",
                &[fragment, inflater, container, null],
            )
        };
        if let Some(view) = view {
            if view != null {
                if container != null {
                    self.vm.host.attach_view(container, view);
                }
                if let Some(list) = self.vm.host.framework_fragments.get_mut(&key) {
                    if let Some(live) = list.iter_mut().find(|l| l.fragment == fragment) {
                        live.view = Some(view);
                    }
                }
                self.dispatch_fragment_callback(
                    fragment,
                    "onViewCreated",
                    &["Landroid/view/View;", "Landroid/os/Bundle;"],
                    &[view, null],
                );
            }
        }
        self.dispatch_fragment_callback(
            fragment,
            "onActivityCreated",
            &["Landroid/os/Bundle;"],
            &[null],
        );
        self.fragment_dialog_setup(activity, fragment);
        self.dispatch_fragment_callback(fragment, "onStart", &[], &[]);
        self.fragment_dialog_show(activity, fragment);
        self.dispatch_fragment_callback(fragment, "onResume", &[], &[]);
    }

    /// Whether `fragment`'s class is a framework
    /// `android.app.DialogFragment` (fork milestone 20).
    fn is_framework_dialog_fragment(&self, fragment: Value) -> bool {
        let Some(class) = self.vm.host.class_of(fragment) else {
            return false;
        };
        class == "Landroid/app/DialogFragment;"
            || self
                .vm
                .class_is_a(&class, "Landroid/app/DialogFragment;")
    }

    /// The dialog a framework DialogFragment owns, if the host
    /// has materialised one for it (fork milestone 20): dialogs
    /// are recorded in the fragment's host-side association.
    fn fragment_dialog(&self, fragment: Value) -> Option<Value> {
        let Value::Obj(key) = fragment else {
            return None;
        };
        self.vm.host.fragment_dialogs.get(&key).copied()
    }

    /// Materialise a framework DialogFragment's dialog (fork
    /// milestone 20), mirroring AOSP `DialogFragment`: the dialog
    /// comes from the fragment's `onCreateDialog(Bundle)` when it
    /// overrides it in the DEX, else a plain `Dialog` is created;
    /// the fragment's view (if any) becomes the dialog's content,
    /// and the dialog takes the activity as owner. The dialog is
    /// only *shown* at `fragment_dialog_show` (onStart), as in
    /// AOSP.
    fn fragment_dialog_setup(&mut self, activity: Value, fragment: Value) {
        if !self.is_framework_dialog_fragment(fragment) {
            return;
        }
        if self.fragment_dialog(fragment).is_some() {
            return;
        }
        let null = Value::Obj(0);
        self.vm.halted = false;
        let dialog = self
            .vm
            .call_dex_method_result(
                fragment,
                "onCreateDialog",
                &["Landroid/os/Bundle;"],
                "Landroid/app/Dialog;",
                &[fragment, null],
            )
            .filter(|d| *d != null)
            .unwrap_or_else(|| self.vm.host.new_plain_dialog(activity));
        // The fragment's view becomes the dialog's content.
        let view = self
            .vm
            .host
            .framework_fragments
            .get(&match activity {
                Value::Obj(k) => k,
                _ => 0,
            })
            .and_then(|list| list.iter().find(|l| l.fragment == fragment))
            .and_then(|l| l.view);
        if let Some(view) = view {
            self.vm.host.dialog_set_content(dialog, view);
        }
        self.vm.host.dialog_set_owner(dialog, activity);
        if let Value::Obj(key) = fragment {
            self.vm.host.fragment_dialogs.insert(key, dialog);
        }
        self.vm.host.log_line(format!(
            "fragment: DialogFragment {} dialog created",
            self.vm
                .host
                .class_of(fragment)
                .map(|c| crate::android::hle::dotted_name(&c))
                .unwrap_or_default()
        ));
    }

    /// Show a framework DialogFragment's dialog at onStart (fork
    /// milestone 20).
    fn fragment_dialog_show(&mut self, _activity: Value, fragment: Value) {
        if let Some(dialog) = self.fragment_dialog(fragment) {
            self.vm.host.show_dialog(dialog);
        }
    }

    /// Remove a framework fragment (fork milestone 20): run the
    /// removal lifecycle in Android's order (onPause → onStop →
    /// onDestroyView → onDestroy → onDetach), detach its view,
    /// dismiss its dialog if it is a DialogFragment, and drop the
    /// registry entry. Returns the inverse `Add` op for the back
    /// stack when the fragment was live.
    fn fragment_remove(
        &mut self,
        activity: Value,
        fragment: Value,
    ) -> Option<crate::android::hle::FragmentOp> {
        let Value::Obj(key) = activity else {
            return None;
        };
        let live = self
            .vm
            .host
            .framework_fragments
            .get_mut(&key)
            .and_then(|list| {
                list.iter()
                    .position(|l| l.fragment == fragment)
                    .map(|pos| list.remove(pos))
            })?;
        self.dispatch_fragment_callback(fragment, "onPause", &[], &[]);
        self.dispatch_fragment_callback(fragment, "onStop", &[], &[]);
        if let Some(dialog) = self.fragment_dialog(fragment) {
            self.vm.host.dismiss_dialog(dialog);
            if let Value::Obj(fkey) = fragment {
                self.vm.host.fragment_dialogs.remove(&fkey);
            }
        }
        self.dispatch_fragment_callback(fragment, "onDestroyView", &[], &[]);
        if let Some(view) = live.view {
            if let Some(root) = self.fragment_content_root(activity) {
                self.vm.host.detach_view(root, view);
            }
        }
        self.dispatch_fragment_callback(fragment, "onDestroy", &[], &[]);
        self.dispatch_fragment_callback(fragment, "onDetach", &[], &[]);
        Some(crate::android::hle::FragmentOp::Add {
            container_id: live.container_id,
            fragment,
            tag: live.tag,
        })
    }

    /// Show/hide a framework fragment (fork milestone 20): the
    /// fragment's view leaves / re-enters its container, which is
    /// what hidden means for the text renderer.
    fn fragment_set_hidden(&mut self, activity: Value, fragment: Value, hidden: bool) {
        let Value::Obj(key) = activity else { return };
        let view = {
            let Some(list) = self.vm.host.framework_fragments.get_mut(&key) else {
                return;
            };
            let Some(live) = list.iter_mut().find(|l| l.fragment == fragment) else {
                return;
            };
            live.hidden = hidden;
            live.view
        };
        if let Some(view) = view {
            if hidden {
                if let Some(root) = self.fragment_content_root(activity) {
                    self.vm.host.detach_view(root, view);
                }
            } else if let Some(root) = self.fragment_content_root(activity) {
                let container_id = self
                    .vm
                    .host
                    .framework_fragments
                    .get(&key)
                    .and_then(|list| list.iter().find(|l| l.fragment == fragment))
                    .map(|l| l.container_id)
                    .unwrap_or(0);
                if container_id != 0 {
                    if let Some(container) =
                        self.vm.host.find_view_by_id(root, container_id)
                    {
                        self.vm.host.attach_view(container, view);
                    }
                }
            }
        }
        self.dispatch_fragment_callback(
            fragment,
            "onHiddenChanged",
            &["Z"],
            &[Value::Int(if hidden { 1 } else { 0 })],
        );
    }

    /// Detach/attach a framework fragment (fork milestone 20):
    /// detach runs onDestroyView and removes the view but keeps
    /// the fragment registered; attach re-creates the view
    /// through onCreateView and resumes the fragment.
    fn fragment_detach(&mut self, activity: Value, fragment: Value, detach: bool) {
        let Value::Obj(key) = activity else { return };
        if detach {
            self.dispatch_fragment_callback(fragment, "onPause", &[], &[]);
            self.dispatch_fragment_callback(fragment, "onStop", &[], &[]);
            self.dispatch_fragment_callback(fragment, "onDestroyView", &[], &[]);
            let view = {
                let Some(list) = self.vm.host.framework_fragments.get_mut(&key) else {
                    return;
                };
                let Some(live) = list.iter_mut().find(|l| l.fragment == fragment)
                else {
                    return;
                };
                live.detached = true;
                live.view.take()
            };
            if let Some(view) = view {
                if let Some(root) = self.fragment_content_root(activity) {
                    self.vm.host.detach_view(root, view);
                }
            }
        } else {
            let null = Value::Obj(0);
            let inflater = self.vm.host.system_service("layout_inflater");
            let container_id = {
                let Some(list) = self.vm.host.framework_fragments.get_mut(&key)
                else {
                    return;
                };
                let Some(live) = list.iter_mut().find(|l| l.fragment == fragment)
                else {
                    return;
                };
                live.detached = false;
                live.container_id
            };
            let container = if container_id != 0 {
                self.fragment_content_root(activity)
                    .and_then(|root| self.vm.host.find_view_by_id(root, container_id))
                    .unwrap_or(null)
            } else {
                null
            };
            self.vm.halted = false;
            let view = self.vm.call_dex_method_result(
                fragment,
                "onCreateView",
                &[
                    "Landroid/view/LayoutInflater;",
                    "Landroid/view/ViewGroup;",
                    "Landroid/os/Bundle;",
                ],
                "Landroid/view/View;",
                &[fragment, inflater, container, null],
            );
            if let Some(view) = view {
                if view != null && container != null {
                    self.vm.host.attach_view(container, view);
                }
                if view != null {
                    if let Some(list) = self.vm.host.framework_fragments.get_mut(&key) {
                        if let Some(live) =
                            list.iter_mut().find(|l| l.fragment == fragment)
                        {
                            live.view = Some(view);
                        }
                    }
                }
            }
            self.dispatch_fragment_callback(fragment, "onStart", &[], &[]);
            self.dispatch_fragment_callback(fragment, "onResume", &[], &[]);
        }
    }

    /// Pop one framework fragment back-stack entry for
    /// `activity` (fork milestone 20): replay its inverse ops.
    /// True when an entry was popped.
    fn pop_framework_back_stack(&mut self, activity: Value) -> bool {
        let Value::Obj(key) = activity else {
            return false;
        };
        let Some(inverse) = self
            .vm
            .host
            .framework_back_stack
            .get_mut(&key)
            .and_then(|stack| stack.pop())
        else {
            return false;
        };
        self.vm.host.log_line(format!(
            "fragment: popping back-stack entry ({} op(s))",
            inverse.len()
        ));
        let tx = crate::android::hle::PendingFragmentTransaction {
            activity,
            ops: inverse,
            back_stack_name: None,
        };
        self.execute_fragment_transaction(&tx);
        true
    }

    /// Deliver queued `TextWatcher` callbacks (fork milestone 15):
    /// for each change, every registered watcher gets
    /// `beforeTextChanged(old, 0, oldLen, newLen)`,
    /// `onTextChanged(new, 0, oldLen, newLen)` and
    /// `afterTextChanged(editable)` — the Android order and
    /// arguments for a whole-text replacement (what `setText` is).
    /// A callback the watcher's class does not override is skipped
    /// (`call_if_overridden`): the `TextWatcher` defaults are
    /// no-ops. A faulting callback stops the drain.
    fn drain_text_changes(&mut self) {
        for _ in 0..64 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            let Some(change) = self.vm.host.pending_text_changes.first().cloned()
            else {
                return;
            };
            self.vm.host.pending_text_changes.remove(0);
            let old_len = change.old_text.encode_utf16().count() as i32;
            let new_len = change.new_text.encode_utf16().count() as i32;
            let old_seq = self.vm.host.alloc_string(change.old_text.clone());
            let new_seq = self.vm.host.alloc_string(change.new_text.clone());
            let editable = self.vm.host.editable_for(change.view);
            for watcher in &change.watchers {
                let w = *watcher;
                self.vm.halted = false;
                if self.vm.call_if_overridden(
                    w,
                    "beforeTextChanged",
                    &["Ljava/lang/CharSequence;", "I", "I", "I"],
                    "V",
                    &[w, old_seq, Value::Int(0), Value::Int(old_len), Value::Int(new_len)],
                ) {
                    let _ = self.vm.run_batch(100_000);
                }
                if self.vm.halt_reason.is_some() {
                    return;
                }
                self.vm.halted = false;
                if self.vm.call_if_overridden(
                    w,
                    "onTextChanged",
                    &["Ljava/lang/CharSequence;", "I", "I", "I"],
                    "V",
                    &[w, new_seq, Value::Int(0), Value::Int(old_len), Value::Int(new_len)],
                ) {
                    let _ = self.vm.run_batch(100_000);
                }
                if self.vm.halt_reason.is_some() {
                    return;
                }
                self.vm.halted = false;
                if self.vm.call_if_overridden(
                    w,
                    "afterTextChanged",
                    &["Landroid/text/Editable;"],
                    "V",
                    &[w, editable],
                ) {
                    let _ = self.vm.run_batch(100_000);
                }
                if self.vm.halt_reason.is_some() {
                    return;
                }
            }
        }
    }

    /// Run the runnables HLE executors queued during the last batch
    /// (fork milestone 15). There is no worker thread in the HLE, so
    /// queued work runs here, between host entry points — the same
    /// drain pattern as navigation. Each task's `run()` (or a
    /// Callable's `call()`) is dispatched on its own object; a task
    /// that faults stops the drain, like an uncaught exception on a
    /// real worker thread stops that task. The loop is bounded so a
    /// self-requeuing task cannot hang the host.
    fn drain_runnables(&mut self) {
        for _ in 0..64 {
            if self.vm.halt_reason.is_some() {
                return;
            }
            let Some(task) = self.vm.host.pending_runnables.first().copied() else {
                return;
            };
            self.vm.host.pending_runnables.remove(0);
            self.vm.halted = false;
            let dispatched = self
                .vm
                .call_object_method(task, "run", &[], "V", &[task])
                .or_else(|_| {
                    self.vm
                        .call_object_method(task, "call", &[], "Ljava/lang/Object;", &[task])
                });
            if dispatched.is_ok() {
                let _ = self.vm.run_batch(100_000);
            }
            self.drain_navigation();
        }
    }

    pub fn logs_text(&self) -> String {
        self.vm.host.logs.join("\n")
    }

    /// The most recent toast text shown (fork milestone 10).
    pub fn last_toast(&self) -> Option<&str> {
        self.vm.host.last_toast.as_deref()
    }

    pub fn canvas_text(&self) -> String {
        self.vm.host.canvas_text.clone()
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_apk_runs_and_logs() {
        let mut rt = AppRuntime::load_hello_fixture().expect("load");
        assert!(rt.apk.package_name.contains("nekodroid") || rt.apk.package_name == "com.nekodroid");
        rt.launch().expect("launch");
        let n = rt.run_batch(10_000).expect("run");
        assert!(n > 0);
        assert!(rt.vm.halted);
        let logs = rt.logs_text();
        assert!(
            logs.contains("Hello from NekoDroid"),
            "logs were: {logs}"
        );
    }

    #[test]
    fn write_fixtures_to_testdata() {
        use crate::android::fixture;
        let dex = fixture::build_hello_dex().expect("dex");
        let apk = fixture::build_hello_apk().expect("apk");
        let _ = std::fs::create_dir_all("testdata");
        std::fs::write("testdata/hello_println.dex", &dex).expect("write dex");
        std::fs::write("testdata/hello.apk", &apk).expect("write apk");
        std::fs::write("testdata/bad.apk", b"not-an-apk").expect("write bad");
        assert!(apk.len() > 64);
        assert_eq!(&dex[0..4], b"dex\n");
    }

    #[test]
    fn bad_apk_errors() {
        let err = AppRuntime::load(b"not an apk");
        assert!(err.is_err());
    }

    #[test]
    fn dalvik_array_and_binop_helpers() {
        use crate::android::decode;
        use crate::android::hle::Value;
        use crate::android::opcodes;

        let insns = [
            0x0312u16, // const/4 v0, #3
            0x0412,    // const/4 v1, #4
            0x10b0,    // add-int/2addr v0, v1
            0x000f,    // return v0
        ];
        assert_eq!(decode::decode(&insns, 0).unwrap().op, opcodes::CONST_4);
        assert_eq!(decode::decode(&insns, 2).unwrap().op, opcodes::ADD_INT_2ADDR);
        assert_eq!(decode::decode(&insns, 2).unwrap().size, 1);

        let mut host = crate::android::hle::HleHost::default();
        let arr = host.alloc_array(2);
        assert_eq!(host.array_len(arr), Some(2));
        assert!(host.array_set(arr, 1, Value::Int(9)));
        assert_eq!(host.array_get(arr, 1), Some(Value::Int(9)));
    }

    #[test]
    fn ops_dex_exercises_arith_and_fields() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_ops_dex().expect("ops dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        assert_eq!(dex.fields.len(), 2, "counter + value field ids");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Ops;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "164".to_string(),
                "78".to_string(),
                "15".to_string(),
                "10".to_string()
            ],
            "lit-arith chain, field round-trips, and loop sum"
        );
    }

    #[test]
    fn strings_dex_exercises_string_hle() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_strings_dex().expect("strings dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Strings;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "Hello, count=42".to_string(),
                "1".to_string(),
                "15".to_string(),
                "Hello".to_string(),
                "7".to_string()
            ],
            "StringBuilder append chain, equals, length, substring, valueOf"
        );
    }

    #[test]
    fn wide_dex_exercises_longs_and_arrays() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_wide_dex().expect("wide dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Wide;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "14999999921".to_string(),
                "150".to_string(),
                "7".to_string(),
                "5000000007".to_string(),
                "beta".to_string(),
                "2".to_string()
            ],
            "long round-trip, fill-array-data sums, object array readback"
        );
    }

    #[test]
    fn exceptions_dex_exercises_catch_switches_and_doubles() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_exceptions_dex().expect("exceptions dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        // The try tables survived the round trip: main has two try
        // items, each with one typed ArithmeticException handler.
        let main_code = dex
            .classes
            .iter()
            .flat_map(|c| c.direct_methods.iter().chain(c.virtual_methods.iter()))
            .find(|m| dex.methods[m.method_idx as usize].name == "main")
            .and_then(|m| m.code.as_ref())
            .expect("main code");
        assert_eq!(main_code.tries.len(), 2);
        assert_eq!(main_code.handlers.len(), 2);
        for t in &main_code.tries {
            let h = &main_code.handlers[t.handler];
            assert_eq!(h.typed.len(), 1);
            assert_eq!(
                dex.types[h.typed[0].0 as usize],
                "Ljava/lang/ArithmeticException;"
            );
            assert_eq!(h.catch_all, None);
        }

        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Exc;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(vm.halt_reason, None, "main returns normally");
        assert_eq!(
            vm.host.logs,
            vec![
                "/ by zero".to_string(),
                "200".to_string(),
                "700".to_string(),
                "3.75".to_string(),
                "21".to_string(),
                "55".to_string()
            ],
            "caught getMessage, packed/sparse switch, double add, invoke-range sum, propagated catch"
        );
    }

    #[test]
    fn uncaught_exception_halts_with_report() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_exceptions_dex().expect("exceptions dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Exc;", "boom", &[] as &[Value])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted);
        assert_eq!(
            vm.halt_reason.as_deref(),
            Some("Uncaught exception: java.lang.ArithmeticException: / by zero")
        );
        assert!(vm.host.logs.is_empty());
    }

    #[test]
    fn wide_decode_formats() {
        use crate::android::decode;
        use crate::android::opcodes;

        // const-wide v0, #5000000000 (51l)
        let insn = decode::decode(&[0x0018, 0xf200, 0x2a05, 0x0001, 0x0000], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE);
        assert_eq!((insn.a, insn.wide), (0, 5_000_000_000));
        assert_eq!(insn.size, 5);

        // const-wide/16 v3, #-2 (21s sign-extends)
        let insn = decode::decode(&[0x0316, 0xfffe], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE_16);
        assert_eq!((insn.a, insn.wide), (3, -2));

        // const-wide/32 v1, #-70000 (31i sign-extends)
        let insn = decode::decode(&[0x0117, 0xee90, 0xfffe], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE_32);
        assert_eq!((insn.a, insn.wide), (1, -70_000));

        // move-wide v1, v2 (12x) / move-result-wide v4 / return-wide v5
        let insn = decode::decode(&[0x2104], 0).unwrap();
        assert_eq!(insn.op, opcodes::MOVE_WIDE);
        assert_eq!((insn.a, insn.b), (1, 2));
        let insn = decode::decode(&[0x040b], 0).unwrap();
        assert_eq!(insn.op, opcodes::MOVE_RESULT_WIDE);
        assert_eq!(insn.a, 4);
        let insn = decode::decode(&[0x0510], 0).unwrap();
        assert_eq!(insn.op, opcodes::RETURN_WIDE);
        assert_eq!(insn.a, 5);

        // filled-new-array {v11, v12}, type@9 (35c)
        let insn = decode::decode(&[0x2024, 9, 0x00cb], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILLED_NEW_ARRAY);
        assert_eq!((insn.a, insn.b, insn.c, insn.d), (2, 9, 11, 12));
        assert_eq!(insn.size, 3);

        // filled-new-array/range {v5..v6}, type@9 (3rc)
        let insn = decode::decode(&[0x0225, 9, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILLED_NEW_ARRAY_RANGE);
        assert_eq!((insn.a, insn.b, insn.c), (2, 9, 5));

        // fill-array-data v4, +86 (31t)
        let insn = decode::decode(&[0x0426, 86, 0], 0).unwrap();
        assert_eq!(insn.op, opcodes::FILL_ARRAY_DATA);
        assert_eq!((insn.a, insn.b as i32), (4, 86));
        assert_eq!(insn.size, 3);

        // aget-wide / aput-object (23x): two code units, the
        // second packing array (low byte) and index (high byte) —
        // the form real d8 emits (milestone 11 corrected this test;
        // it previously asserted a three-unit layout no real DEX
        // uses, which the hand-built fixtures also matched).
        let insn = decode::decode(&[0x0845, 0x050a], 0).unwrap();
        assert_eq!(insn.op, opcodes::AGET_WIDE);
        assert_eq!((insn.a, insn.b, insn.c), (8, 10, 5));
        assert_eq!(insn.size, 2);
        let insn = decode::decode(&[0x0c4d, 0x050b], 0).unwrap();
        assert_eq!(insn.op, opcodes::APUT_OBJECT);
        assert_eq!((insn.a, insn.b, insn.c), (12, 11, 5));
        assert_eq!(insn.size, 2);
    }

    #[test]
    fn dalvik_lit_and_field_decode() {
        use crate::android::decode;
        use crate::android::opcodes;

        // add-int/lit8 v3, v3, #1
        let insn = decode::decode(&[0x03d8, 0x0103], 0).unwrap();
        assert_eq!(insn.op, opcodes::ADD_INT_LIT8);
        assert_eq!((insn.a, insn.b, insn.c as i32), (3, 3, 1));
        assert_eq!(insn.size, 2);

        // mul-int/lit16 v6, v6, #-3 (22s): two code units — the
        // first packs dest (low nibble) and source (high nibble),
        // the second is the signed literal. (Milestone 14 corrected
        // this test; it previously asserted a three-unit layout with
        // an 8-bit dest that no real DEX uses, which the one
        // hand-built lit16 fixture also matched.)
        let insn = decode::decode(&[0x66d2, 0xfffd], 0).unwrap();
        assert_eq!(insn.op, opcodes::MUL_INT_LIT16);
        assert_eq!((insn.a, insn.b, insn.c as i32), (6, 6, -3));
        assert_eq!(insn.size, 2);

        // add-int v0, v2, v3 (23x): two code units, the second
        // packing the two source registers (low/high byte) — the
        // form real d8 emits (milestone 14; previously decoded as
        // three units, matching the hand-built fixtures).
        let insn = decode::decode(&[0x0090, 0x0302], 0).unwrap();
        assert_eq!(insn.op, opcodes::ADD_INT);
        assert_eq!((insn.a, insn.b, insn.c), (0, 2, 3));
        assert_eq!(insn.size, 2);

        // cmp-long v6, v8, v10 (23x, the 0x2d–0x31 compare family
        // shares the packed layout)
        let insn = decode::decode(&[0x0631, 0x0a08], 0).unwrap();
        assert_eq!(insn.op, opcodes::CMP_LONG);
        assert_eq!((insn.a, insn.b, insn.c), (6, 8, 10));
        assert_eq!(insn.size, 2);

        // const-wide/high16 v1, #0x3ff0... (21h): the literal forms
        // the top 16 bits — here the bit pattern of the double 1.0.
        let insn = decode::decode(&[0x0119, 0x3ff0], 0).unwrap();
        assert_eq!(insn.op, opcodes::CONST_WIDE_HIGH16);
        assert_eq!(insn.a, 1);
        assert_eq!(insn.wide, 0x3ff0_0000_0000_0000u64 as i64);
        assert_eq!(insn.size, 2);

        // iget v3, v1, field@9
        let insn = decode::decode(&[0x1352, 9], 0).unwrap();
        assert_eq!(insn.op, opcodes::IGET);
        assert_eq!((insn.a, insn.b, insn.c), (3, 1, 9));

        // sput-boolean v5, field@7 — 0x6a per the Dalvik opcode table
        // (milestone 3 renumbered the field family; 0x68 is sput-wide).
        let insn = decode::decode(&[0x056a, 7], 0).unwrap();
        assert_eq!(insn.op, opcodes::SPUT_BOOLEAN);
        assert_eq!((insn.a, insn.b), (5, 7));

        // sput-wide v5, field@7
        let insn = decode::decode(&[0x0568, 7], 0).unwrap();
        assert_eq!(insn.op, opcodes::SPUT_WIDE);
        assert_eq!((insn.a, insn.b), (5, 7));

        // iget-wide v3, v1, field@9
        let insn = decode::decode(&[0x1353, 9], 0).unwrap();
        assert_eq!(insn.op, opcodes::IGET_WIDE);
        assert_eq!((insn.a, insn.b, insn.c), (3, 1, 9));

        // goto/32 +0x20000
        let insn = decode::decode(&[0x002a, 0x0000, 0x0002], 0).unwrap();
        assert_eq!(insn.op, opcodes::GOTO_32);
        assert_eq!(insn.b as i32, 0x20000);
        assert_eq!(insn.size, 3);

        // if-lez v2, +5
        let insn = decode::decode(&[0x023d, 5], 0).unwrap();
        assert_eq!(insn.op, opcodes::IF_LEZ);
        assert_eq!((insn.a, insn.b as i32), (2, 5));
    }

    #[test]
    fn activity_apk_launches_oncreate_and_renders_text() {
        use crate::android::fixture;

        let bytes = fixture::build_activity_apk().expect("activity apk");
        let mut rt = AppRuntime::load(&bytes).expect("load");
        // The binary AXML manifest was parsed for real.
        assert_eq!(rt.apk.package_name, "com.nekodroid.app");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/app/MainActivity;")
        );
        rt.launch().expect("launch");
        let _ = rt.run_batch(10_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");

        // Logcat-style launch lines.
        let logs = rt.logs_text();
        assert!(
            logs.contains(
                "launch: package=com.nekodroid.app activity=com.nekodroid.app.MainActivity"
            ),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("onCreate(Bundle)"),
            "logs were: {logs}"
        );
        // "main-title" comes from the subclass override of title();
        // "from-base" from BaseActivity.label(), defined only on the
        // base class. Both prove hierarchy dispatch worked.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Activity: main-title / from-base")
        );
        assert_eq!(rt.canvas_text(), "Activity: main-title / from-base");
    }

    #[test]
    fn cast_checks_dex_exercises_instanceof_and_checkcast() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_activity_dex().expect("activity dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        // The interface list survived the DEX round trip.
        let dog = dex
            .class_def("Lcom/nekodroid/app/Dog;")
            .expect("Dog class def");
        assert_eq!(dog.interfaces, vec!["Lcom/nekodroid/app/Greeter;".to_string()]);
        let greeter = dex
            .class_def("Lcom/nekodroid/app/Greeter;")
            .expect("Greeter class def");
        assert!(greeter.access_flags & 0x0200 != 0, "ACC_INTERFACE set");
        // onCreate / label / title are true virtual methods.
        let main_act = dex
            .class_def("Lcom/nekodroid/app/MainActivity;")
            .expect("MainActivity class def");
        assert_eq!(main_act.virtual_methods.len(), 2);
        assert_eq!(
            main_act.superclass.as_deref(),
            Some("Lcom/nekodroid/app/BaseActivity;")
        );

        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/app/CastChecks;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(vm.halt_reason, None);
        assert_eq!(
            vm.host.logs,
            vec![
                "1".to_string(), // MainActivity instanceof Activity
                "1".to_string(), // MainActivity instanceof BaseActivity
                "0".to_string(), // MainActivity instanceof TextView
                "1".to_string(), // String instanceof CharSequence (interface)
                "1".to_string(), // Dog instanceof Greeter (DEX interface)
                "0".to_string(), // null instanceof Activity
                "cast-caught".to_string(), // check-cast to TextView caught
                "done".to_string(),
            ],
            "instance-of positive/negative, interface matches, caught ClassCastException"
        );
    }

    #[test]
    fn real_sdk_apk_launches_and_renders() {
        // Milestone 6: an APK produced by the REAL Android toolchain
        // (javac -> d8 -> aapt2 -> zipalign -> apksigner; sources and
        // build script in examples/real-hello/). This is the first
        // fixture the DexBuilder did not hand-craft.
        let bytes = std::fs::read("testdata/real-hello.apk")
            .expect("testdata/real-hello.apk (rebuild: examples/real-hello/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realhello");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realhello/MainActivity;")
        );
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.realhello"),
            "logs were: {logs}"
        );
        // The TextView text is composed by the app's own StringBuilder
        // chain: a long accumulator (5000000007*3-100) and the message
        // of an ArithmeticException the app caught itself. The Button
        // label follows as the second view-tree line.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Real APK: sum=14999999921 caught=/ by zero\nTap me"),
            "logs were: {logs}"
        );
        assert_eq!(
            rt.canvas_text(),
            "Real APK: sum=14999999921 caught=/ by zero\nTap me"
        );

        // Milestone 7: click delivery. The Button was built in code
        // and never given an ID (View.NO_ID = -1), so click(-1) falls
        // back to the first view with a listener — the Button. Its
        // anonymous OnClickListener (MainActivity$1) runs in the VM
        // and swaps the TextView text to "Tapped!".
        assert!(rt.click(-1), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Tapped!\nTap me"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.canvas_text(), "Tapped!\nTap me");
    }

    #[test]
    fn real_layout_apk_inflates_and_greets() {
        // Milestone 7: a second real-toolchain APK whose UI comes
        // from an XML layout (examples/real-layout/). Launching it
        // requires the resources.arsc reader, binary layout
        // inflation, @string resolution and findViewById; the
        // greeting requires click delivery into DEX code.
        let bytes = std::fs::read("testdata/real-layout.apk")
            .expect("testdata/real-layout.apk (rebuild: examples/real-layout/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real layout apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.reallayout");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/reallayout/MainActivity;")
        );

        // The resource table resolves the same IDs the DEX code
        // passes (both sides come from one aapt2 link).
        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let title_id = res.id_of("id", "title").expect("R.id.title") as i32;
        let input_id = res.id_of("id", "name_input").expect("R.id.name_input") as i32;
        let greet_id = res
            .id_of("id", "greet_button")
            .expect("R.id.greet_button") as i32;
        let hello_id = res.id_of("string", "hello_title").expect("R.string.hello_title");
        assert_eq!(res.name_of(hello_id), Some(("string", "hello_title")));
        assert_eq!(res.string(hello_id).as_deref(), Some("Enter your name"));
        let layout_id = res.id_of("layout", "main").expect("R.layout.main");
        assert_eq!(res.name_of(layout_id), Some(("layout", "main")));

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.reallayout"),
            "logs were: {logs}"
        );
        // The inflated tree: title text came from @string/hello_title,
        // the button label from @string/greet_label. The EditText
        // contributes no line — its text is empty and its hint is not
        // modelled as text.
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Enter your name\nGreet"),
            "logs were: {logs}"
        );
        assert_eq!(rt.view_text(title_id).as_deref(), Some("Enter your name"));
        assert_eq!(rt.view_text(input_id).as_deref(), Some(""));

        // Simulate typing into the EditText, then click Greet: the
        // DEX listener reads getText().toString() and rewrites the
        // title through the inflated view objects.
        assert!(rt.set_view_text(input_id, "Neko"));
        assert!(rt.click(greet_id), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(rt.view_text(title_id).as_deref(), Some("Hello, Neko!"));
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello, Neko!\nNeko\nGreet"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.canvas_text(), "Hello, Neko!\nNeko\nGreet");
    }

    #[test]
    fn real_modern_apk_runs_lambda_concat_clinit_and_multidex() {
        // Milestone 8: a real-toolchain APK compiled with DEFAULT
        // javac settings and d8 --no-desugaring (sources in
        // examples/real-modern/), so its DEX carries the constructs
        // the earlier real APKs avoided:
        //   * invoke-custom / LambdaMetafactory for the click lambda
        //   * invoke-custom / StringConcatFactory for `+` concat
        //   * a <clinit>-initialized static field, read via sget
        //   * multidex: the helper class lives in classes2.dex
        let bytes = std::fs::read("testdata/real-modern.apk")
            .expect("testdata/real-modern.apk (rebuild: examples/real-modern/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real modern apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realmodern");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realmodern/MainActivity;")
        );

        // Multidex: the helper class was merged in from classes2.dex,
        // and the invoke-custom tables were parsed.
        assert!(
            rt.apk
                .dex
                .class_def("Lcom/nekodroid/realmodern/lib/GreetingHelper;")
                .is_some(),
            "GreetingHelper merged from classes2.dex"
        );
        assert_eq!(rt.apk.dex.method_handles.len(), 3);
        assert_eq!(rt.apk.dex.call_sites.len(), 2);
        // Site 0 is the string concat: recipe with one \u{1} slot.
        let concat = rt
            .apk
            .dex
            .call_sites
            .iter()
            .find(|s| s.name == "makeConcatWithConstants")
            .expect("concat call site");
        assert_eq!(
            concat.args.first(),
            Some(&crate::android::dex::CallSiteArg::Str(
                "Tapped: \u{1}!".to_string()
            ))
        );
        // Site 1 is the lambda: its impl handle names the synthetic
        // lambda method in MainActivity.
        let lambda_site = rt
            .apk
            .dex
            .call_sites
            .iter()
            .find(|s| s.name == "onClick")
            .expect("lambda call site");
        let impl_idx = lambda_site
            .args
            .iter()
            .find_map(|a| match a {
                crate::android::dex::CallSiteArg::MethodHandle(h) => Some(*h),
                _ => None,
            })
            .expect("impl handle arg");
        let handle = &rt.apk.dex.method_handles[impl_idx as usize];
        assert_eq!(handle.kind, crate::android::dex::HandleKind::InvokeStatic);
        let impl_id = &rt.apk.dex.methods[handle.field_or_method_idx as usize];
        assert_eq!(impl_id.name, "lambda$onCreate$0");
        assert_eq!(impl_id.class, "Lcom/nekodroid/realmodern/MainActivity;");

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let title_id = res.id_of("id", "title").expect("R.id.title") as i32;
        let tap_id = res
            .id_of("id", "tap_button")
            .expect("R.id.tap_button") as i32;

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        let logs = rt.logs_text();
        assert!(
            logs.contains("launch: package=com.nekodroid.realmodern"),
            "logs were: {logs}"
        );
        // The title text is GreetingHelper.PREFIX — a value that only
        // exists because <clinit> ran (StringBuilder-built in a
        // static block, in a class from classes2.dex) when onCreate's
        // sget-object first touched the class.
        assert_eq!(
            rt.view_text(title_id).as_deref(),
            Some("Greeting from clinit #42"),
            "logs were: {logs}"
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Greeting from clinit #42\nTap")
        );

        // Click the button: the listener is the lambda object. Its
        // implementation re-reads PREFIX and builds the new title
        // with StringConcatFactory invokedynamic.
        assert!(rt.click(tap_id), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "onClick returns normally");
        assert_eq!(
            rt.view_text(title_id).as_deref(),
            Some("Tapped: Greeting from clinit #42!"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Tapped: Greeting from clinit #42!\nTap")
        );
        assert_eq!(rt.canvas_text(), "Tapped: Greeting from clinit #42!\nTap");
    }

    #[test]
    fn real_nav_apk_navigates_with_extras_and_prefs() {
        // Milestone 9: a fourth real-toolchain APK with two
        // activities (examples/real-nav/). MainActivity's button
        // builds an explicit Intent (const-class -> Intent.<init>)
        // carrying a String extra composed via
        // Context.getString(int); DetailActivity reads the extra via
        // getIntent().getStringExtra and bumps a SharedPreferences
        // visit counter. The arc under test: navigation, extras,
        // back-stack restore, and a prefs store shared across
        // activity instances.
        let bytes = std::fs::read("testdata/real-nav.apk")
            .expect("testdata/real-nav.apk (rebuild: examples/real-nav/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real nav apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realnav");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realnav/MainActivity;")
        );

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let go_id = res.id_of("id", "go_button").expect("R.id.go_button") as i32;
        let message_id = res.id_of("id", "message").expect("R.id.message") as i32;
        let visits_id = res.id_of("id", "visits").expect("R.id.visits") as i32;
        // Context.getString's backing store resolves the same table.
        let sender_id = res
            .id_of("string", "sender_name")
            .expect("R.string.sender_name");
        assert_eq!(res.string(sender_id).as_deref(), Some("MainActivity"));

        // 1. Launch: the main screen renders from its XML layout.
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(rt.vm.halt_reason, None, "onCreate returns normally");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Pick a greeting\nGo"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.vm.host.activity_stack.len(), 1);

        // 2. Tap Go: the click handler composes the extra and calls
        // startActivity; the drain enters DetailActivity, whose
        // onCreate shows the extra and the first visit count.
        assert!(rt.click(go_id), "click dispatched; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "navigation returns normally");
        assert_eq!(
            rt.view_text(message_id).as_deref(),
            Some("Hello from MainActivity"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.view_text(visits_id).as_deref(), Some("visits=1"));
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello from MainActivity\nvisits=1")
        );
        assert_eq!(rt.vm.host.activity_stack.len(), 2);

        // 3. Back: MainActivity's parked view tree is restored
        // exactly (the button still has its listener, as step 4
        // proves); a second Back at the root is refused.
        assert!(rt.back(), "back from detail");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Pick a greeting\nGo")
        );
        assert_eq!(rt.canvas_text(), "Pick a greeting\nGo");
        assert_eq!(rt.vm.host.activity_stack.len(), 1);

        // 4. Tap Go again: a NEW DetailActivity instance is created
        // (standard launch mode), but the SharedPreferences store is
        // shared, so the counter reaches 2.
        assert!(rt.click(go_id), "second click; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None);
        assert_eq!(
            rt.view_text(message_id).as_deref(),
            Some("Hello from MainActivity")
        );
        assert_eq!(rt.view_text(visits_id).as_deref(), Some("visits=2"));
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello from MainActivity\nvisits=2")
        );

        // 5. Back to the root; one more Back is refused and the main
        // screen stays up.
        assert!(rt.back(), "back from detail again");
        assert!(!rt.back(), "back at the root is refused");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Pick a greeting\nGo")
        );

        let logs = rt.logs_text();
        assert!(
            logs.contains("startActivity: -> com.nekodroid.realnav.DetailActivity"),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("back: com.nekodroid.realnav.DetailActivity finished, returning to com.nekodroid.realnav.MainActivity"),
            "logs were: {logs}"
        );
    }

    #[test]
    fn real_flow_apk_runs_default_method_result_and_lifecycle() {
        // Milestone 10: a fifth real-toolchain APK
        // (examples/real-flow/, default javac + d8 --no-desugaring).
        // MainActivity implements the app-defined Greeter interface
        // without overriding its default method; the Edit button
        // startActivityForResult's EditorActivity, whose lambda Done
        // button setResult(RESULT_OK, data)s and finish()es. The arc
        // under test: interface default-method dispatch (both the
        // invoke-interface and invoke-virtual shapes), a synchronized
        // block, activity-result delivery, onPause/onResume ordering
        // (observed through a SharedPreferences "life" log the app
        // itself maintains), and a Toast.
        let bytes = std::fs::read("testdata/real-flow.apk")
            .expect("testdata/real-flow.apk (rebuild: examples/real-flow/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real flow apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realflow");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realflow/MainActivity;")
        );

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let title_id = res.id_of("id", "title").expect("R.id.title") as i32;
        let edit_id = res.id_of("id", "edit_button").expect("R.id.edit_button") as i32;
        let input_id = res.id_of("id", "input").expect("R.id.input") as i32;
        let done_id = res.id_of("id", "done_button").expect("R.id.done_button") as i32;

        // The lifecycle log the app appends to SharedPreferences.
        let life = |rt: &AppRuntime| -> String {
            match rt.vm.host.prefs.get("flow").and_then(|m| m.get("life")) {
                Some(crate::android::hle::StoredValue::Str(s)) => s.clone(),
                other => panic!("life pref missing: {other:?}"),
            }
        };

        // 1. Launch: the title is the Greeter *default method's*
        // output (MainActivity never overrides greeting), the
        // synchronized counter ran, and onCreate was followed by
        // onResume.
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(
            rt.vm.halt_reason,
            None,
            "onCreate returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello, World\nopens=1\nEdit"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(life(&rt), "create;resume;");
        assert_eq!(rt.vm.host.activity_stack.len(), 1);

        // 2. Tap Edit: MainActivity pauses, EditorActivity opens.
        assert!(rt.click(edit_id), "edit click; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(rt.vm.host.activity_stack.len(), 2);
        assert_eq!(life(&rt), "create;resume;pause;");
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Done"),
            "editor screen; logs: {}",
            rt.logs_text()
        );

        // 3. Type a name and tap Done: the lambda packages the
        // result, setResult + finish deliver it, and MainActivity's
        // onActivityResult (before its onResume) rewrites the title
        // through the default method and shows the toast.
        assert!(rt.set_view_text(input_id, "Neko"), "type into EditText");
        assert!(rt.click(done_id), "done click; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(rt.vm.host.activity_stack.len(), 1);
        assert_eq!(rt.view_text(title_id).as_deref(), Some("Hello, Neko"));
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Hello, Neko\nopens=1\nEdit")
        );
        assert_eq!(rt.last_toast(), Some("Saved: Neko"));
        assert_eq!(life(&rt), "create;resume;pause;result;resume;");

        let logs = rt.logs_text();
        assert!(
            logs.contains("onActivityResult: -> com.nekodroid.realflow.MainActivity (requestCode=7, resultCode=-1)"),
            "logs were: {logs}"
        );
        assert!(logs.contains("toast: Saved: Neko"), "logs were: {logs}");
        assert!(
            logs.contains("lifecycle: com.nekodroid.realflow.MainActivity.onPause"),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("lifecycle: com.nekodroid.realflow.MainActivity.onActivityResult"),
            "logs were: {logs}"
        );
    }

    #[test]
    fn real_data_apk_counts_words_and_doubles_numbers() {
        // Milestone 11: a sixth real-toolchain APK
        // (examples/real-data/) whose single screen is built
        // entirely from core-library calls — ArrayList seeding,
        // HashMap counting with autoboxed Integers, an ArrayList
        // copy-constructed from keySet, Collections.sort,
        // String.format — and whose button runs Integer.parseInt
        // under a real try/catch (NumberFormatException) that ends
        // in a Toast.
        let bytes = std::fs::read("testdata/real-data.apk")
            .expect("testdata/real-data.apk (rebuild: examples/real-data/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real data apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realdata");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realdata/MainActivity;")
        );

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let summary_id = res.id_of("id", "summary").expect("R.id.summary") as i32;
        let input_id = res.id_of("id", "number_input").expect("R.id.number_input") as i32;
        let button_id = res
            .id_of("id", "double_button")
            .expect("R.id.double_button") as i32;

        // 1. Launch: the summary is the sorted word-count table —
        //    ant appears 3 times, bee 2, cat 1.
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(
            rt.vm.halt_reason,
            None,
            "onCreate returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.view_text(summary_id).as_deref(),
            Some("ant:3 bee:2 cat:1"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("ant:3 bee:2 cat:1\nDouble it")
        );
        assert_eq!(rt.last_toast(), None);

        // 2. Type a number and tap: parseInt succeeds, the summary
        //    is replaced by the formatted doubling result.
        assert!(rt.set_view_text(input_id, "21"), "type into EditText");
        assert!(rt.click(button_id), "button click; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(
            rt.view_text(summary_id).as_deref(),
            Some("21 x2 = 42"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.last_toast(), None);

        // 3. Type a non-number and tap: parseInt throws, the app's
        //    own catch shows the Toast, and the summary is left
        //    untouched (the VM did not halt).
        assert!(rt.set_view_text(input_id, "abc"), "type letters");
        assert!(rt.click(button_id), "button click; logs: {}", rt.logs_text());
        assert_eq!(
            rt.vm.halt_reason, None,
            "the NumberFormatException must be caught by the app; logs: {}",
            rt.logs_text()
        );
        assert_eq!(rt.last_toast(), Some("Not a number: abc"));
        assert_eq!(
            rt.view_text(summary_id).as_deref(),
            Some("21 x2 = 42"),
            "summary survives the failed parse"
        );
        let logs = rt.logs_text();
        assert!(logs.contains("toast: Not a number: abc"), "logs were: {logs}");
    }

    #[test]
    fn real_list_apk_lists_notes_and_deletes_via_dialog() {
        // Milestone 12: a seventh real-toolchain APK
        // (examples/real-list/) — a notes list. A ListView in the
        // XML layout is bound to an ArrayAdapter constructed over
        // the activity's own ArrayList; tapping a row opens an
        // AlertDialog (fluent Builder) whose positive button
        // removes the note from that same list (the adapter reads
        // through to it), bumps a deletion counter, and the list
        // re-renders. The negative button has a null listener and
        // only dismisses.
        let bytes = std::fs::read("testdata/real-list.apk")
            .expect("testdata/real-list.apk (rebuild: examples/real-list/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real list apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.reallist");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/reallist/MainActivity;")
        );

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let list_id = res.id_of("id", "notes_list").expect("R.id.notes_list") as i32;
        let count_id = res.id_of("id", "count").expect("R.id.count") as i32;

        // 1. Launch: header, counter, and one rendered line per
        //    adapter item, in list order.
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(
            rt.vm.halt_reason,
            None,
            "onCreate returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.current_dialog(), None);

        // 2. Tap row 1 ("Call mom"): the item-click listener runs
        //    and the confirmation dialog is shown — its lines are
        //    appended to the rendered content.
        assert!(
            rt.click_item(list_id, 1),
            "row click; logs: {}",
            rt.logs_text()
        );
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert!(rt.current_dialog().is_some(), "dialog recorded as shown");
        assert_eq!(
            rt.dialog_text().as_deref(),
            Some("[dialog] Delete note\nDelete this note?\n[Delete] [Cancel]"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some(
                "Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book\n\
                 [dialog] Delete note\nDelete this note?\n[Delete] [Cancel]"
            ),
            "logs were: {}",
            rt.logs_text()
        );

        // 3. Cancel (BUTTON_NEGATIVE = -2, listener-less): the
        //    dialog dismisses and nothing changes.
        assert!(rt.click_dialog(-2), "cancel; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(rt.current_dialog(), None);
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Notes\nDeleted: 0\nBuy milk\nCall mom\nRead book")
        );
        assert_eq!(rt.view_text(count_id).as_deref(), Some("Deleted: 0"));

        // 4. Tap row 1 again and confirm (BUTTON_POSITIVE = -1):
        //    the listener removes "Call mom" from the backing list,
        //    the adapter's rows shrink, the counter moves, and the
        //    dialog is gone.
        assert!(
            rt.click_item(list_id, 1),
            "row click again; logs: {}",
            rt.logs_text()
        );
        assert!(rt.current_dialog().is_some());
        assert!(rt.click_dialog(-1), "delete; logs: {}", rt.logs_text());
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(rt.current_dialog(), None);
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("Notes\nDeleted: 1\nBuy milk\nRead book"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(rt.view_text(count_id).as_deref(), Some("Deleted: 1"));

        // 5. Out-of-range rows and dialog clicks with no dialog are
        //    refused, not crashes.
        assert!(!rt.click_item(list_id, 5), "position past the end");
        assert!(!rt.click_dialog(-1), "no dialog to click");

        let logs = rt.logs_text();
        assert!(
            logs.contains("click_item: dispatching onItemClick(position=1, id=1)"),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("dialog: show [dialog] Delete note | Delete this note? | [Delete] [Cancel]"),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("click_dialog: dispatching onClick(which=-1)"),
            "logs were: {logs}"
        );
        assert!(logs.contains("dialog: dismiss"), "logs were: {logs}");
    }

    #[test]
    fn real_custom_apk_uses_dex_adapter_and_array_types() {
        // Milestone 13: an eighth real-toolchain APK
        // (examples/real-custom/) — a task list whose adapter is
        // the app's own BaseAdapter subclass over a Task[] (not the
        // framework ArrayAdapter), plus array instanceof /
        // check-cast checks in onCreate. Rows are resolved by
        // invoking the adapter's real getCount/getItem/getItemId
        // through the VM between batches; row text comes from
        // Task.toString(), composed in DEX.
        let bytes = std::fs::read("testdata/real-custom.apk")
            .expect("testdata/real-custom.apk (rebuild: examples/real-custom/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real custom apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realcustom");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realcustom/MainActivity;")
        );

        let res = rt.apk.resources.as_ref().expect("resources.arsc parsed");
        let list_id = res.id_of("id", "task_list").expect("R.id.task_list") as i32;
        let status_id = res.id_of("id", "status").expect("R.id.status") as i32;

        // 1. Launch: the status line shows the array-check results
        //    (covariant instanceof answers + the caught bad cast),
        //    and the rows render from the DEX adapter in order.
        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(
            rt.vm.halt_reason,
            None,
            "onCreate returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.view_text(status_id).as_deref(),
            Some("checks: true,true,false,true,cast-caught"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some(
                "checks: true,true,false,true,cast-caught\n\
                 [x] Buy milk\n[ ] Call mom\n[ ] Read book"
            ),
            "logs were: {}",
            rt.logs_text()
        );

        // 2. Tap row 1 ("Call mom"): the listener receives the
        //    adapter's real getItemId — the task's own id (102),
        //    not the position (1) — and shows it in the status line.
        assert!(
            rt.click_item(list_id, 1),
            "row click; logs: {}",
            rt.logs_text()
        );
        assert_eq!(rt.vm.halt_reason, None, "logs: {}", rt.logs_text());
        assert_eq!(
            rt.view_text(status_id).as_deref(),
            Some("tapped id=102"),
            "logs were: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("tapped id=102\n[x] Buy milk\n[ ] Call mom\n[ ] Read book"),
            "logs were: {}",
            rt.logs_text()
        );

        // 3. Out-of-range rows are refused, not crashes.
        assert!(!rt.click_item(list_id, 3), "position past the end");

        let logs = rt.logs_text();
        assert!(
            logs.contains("adapter: resolved 3 row(s) from DEX adapter"),
            "logs were: {logs}"
        );
        assert!(
            logs.contains("click_item: dispatching onItemClick(position=1, id=102)"),
            "logs were: {logs}"
        );
    }

    #[test]
    fn list_row_text_uses_dex_to_string_override() {
        // Milestone 12: a ListView item whose class overrides
        // toString() in the DEX renders with that override, not the
        // default Class@hash shape. HLE rendering cannot run DEX,
        // so the runtime resolves the override between batches via
        // Vm::call_to_string and caches it in HleHost::row_texts,
        // which adapter_row_text prefers.
        use crate::android::dex::DexFile;
        use crate::android::interp::Vm;

        let bytes = fixture::build_note_dex().expect("note dex");
        let dex = DexFile::parse(&bytes).expect("parse note dex");
        let mut vm = Vm::new(dex);

        let note = vm.host.alloc_instance("Lcom/nekodroid/Note;".to_string());
        // The override really runs: its StringBuilder chain composes
        // the text in DEX code.
        assert_eq!(vm.call_to_string(note).as_deref(), Some("Note: milk"));
        assert_eq!(vm.halt_reason, None);

        // A class without an override resolves to None, and a
        // String item needs no resolution at all.
        let plain = vm.host.alloc_instance("Ljava/lang/Object;".to_string());
        assert_eq!(vm.call_to_string(plain), None);
        let s = vm.host.alloc_string("plain".to_string());
        assert_eq!(vm.call_to_string(s), None);

        // Uncached, the note renders in the default shape; once the
        // runtime's resolution is cached, the renderer prefers it.
        assert!(
            vm.host.adapter_row_text(note).starts_with("com.nekodroid.Note@"),
            "default shape was: {}",
            vm.host.adapter_row_text(note)
        );
        let Value::Obj(idx) = note else { unreachable!() };
        vm.host.row_texts.insert(idx, "Note: milk".to_string());
        assert_eq!(vm.host.adapter_row_text(note), "Note: milk");
        assert_eq!(vm.host.adapter_row_text(s), "plain");
    }

    #[test]
    fn multidex_merge_keeps_both_dexes_runnable() {
        // Milestone 8: merging two independently-built DEXes (each
        // with its own string/type/method tables) must remap the
        // second one's code operands so both classes still run.
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let ops = DexFile::parse(&fixture::build_ops_dex().expect("ops dex")).expect("parse ops");
        let strings =
            DexFile::parse(&fixture::build_strings_dex().expect("strings dex")).expect("parse strings");
        let mut merged = ops;
        merged.merge(strings);
        assert!(merged.class_def("Lcom/nekodroid/Ops;").is_some());
        assert!(merged.class_def("Lcom/nekodroid/Strings;").is_some());

        // The base DEX still runs.
        let mut vm = Vm::new(merged.clone());
        vm.call_method("Lcom/nekodroid/Ops;", "main", &[Value::Obj(0)])
            .expect("call ops main");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "164".to_string(),
                "78".to_string(),
                "15".to_string(),
                "10".to_string()
            ]
        );

        // And so does the merged-in DEX, whose const-string and
        // method operands were rewritten to the unified tables.
        let mut vm = Vm::new(merged);
        vm.call_method("Lcom/nekodroid/Strings;", "main", &[Value::Obj(0)])
            .expect("call strings main");
        let _ = vm.run_batch(10_000).expect("run");
        assert!(vm.halted, "halt reason: {:?}", vm.halt_reason);
        assert_eq!(
            vm.host.logs,
            vec![
                "Hello, count=42".to_string(),
                "1".to_string(),
                "15".to_string(),
                "Hello".to_string(),
                "7".to_string()
            ]
        );
    }

    #[test]
    fn arith_dex_prints_five() {
        use crate::android::dex::DexFile;
        use crate::android::fixture;
        use crate::android::hle::Value;
        use crate::android::interp::Vm;

        let bytes = fixture::build_arith_dex().expect("arith dex");
        let dex = DexFile::parse(&bytes).expect("parse");
        let mut vm = Vm::new(dex);
        vm.call_method("Lcom/nekodroid/Arith;", "main", &[Value::Obj(0)])
            .expect("call");
        let _ = vm.run_batch(1_000).expect("run");
        assert!(vm.halted);
        let logs = vm.host.logs.join("\n");
        assert!(logs.contains('5'), "logs were: {logs}");
    }

    #[test]
    fn real_binop_apk_runs_true_23x_binops() {
        // Milestone 14: a ninth real-toolchain APK
        // (examples/real-binop/) whose DEX verifiably contains
        // genuine three-register (format 23x) binops — the decoder
        // form this milestone fixed. dexdump of the shipped APK's
        // MainActivity.compute shows (addresses advance 2 units per
        // binop; the second unit packs both source registers):
        //   9000 1314  add-int v0, v19, v20
        //   9d07 1517  mul-long v7, v21, v23
        //   a60b 191a  add-float v11, v25, v26
        //   ab0d 1b1d  add-double v13, v27, v29
        //   310f 1517  cmp-long v15, v21, v23
        //   1911 f03f  const-wide/high16 v17, #3ff0 (the double 1.0)
        // Under the pre-fix decoder each of these read a bogus
        // register out of the packed unit and a third unit as the
        // second operand, so the computed string could not match.
        // Expected values, computed independently of the VM:
        //   ints   37,5 -> total 42+32+185+7+2 = 268
        //   longs  5000000007 + 123456789 = 5123456796,
        //          5000000007 * 123456789 = 617283945864197523,
        //          5000000007 - 123456789 = 4876543218
        //   floats 1.5f,2.25f -> 3.75 / 3.375
        //   doubles 1.5,2.25 -> 3.75, and 3.375 * 1.0 = 3.375
        //   cmp-long: 5000000007 > 123456789 -> 1
        let bytes = std::fs::read("testdata/real-binop.apk")
            .expect("testdata/real-binop.apk (rebuild: examples/real-binop/build.sh)");
        let mut rt = AppRuntime::load(&bytes).expect("load real binop apk");
        assert_eq!(rt.apk.package_name, "com.nekodroid.realbinop");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/nekodroid/realbinop/MainActivity;")
        );

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert_eq!(
            rt.vm.halt_reason,
            None,
            "onCreate returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some(
                "i=268 l=5123456796/617283945864197523/4876543218 \
                 f=3.75/3.375 d=3.75/3.375 cmp=1"
            ),
            "logs were: {}",
            rt.logs_text()
        );
    }

    #[test]
    fn thirdparty_editor_apk_launches_and_counts_words() {
        // Milestone 15: the first THIRD-PARTY real-world APK —
        // Editor 1.98 by Bill Farmer (org.billthefarmer.editor,
        // GPL-3.0, 269,122 bytes, single classes.dex, no native
        // libraries, no Kotlin, no Play Services), downloaded from
        // F-Droid (https://f-droid.org/repo/org.billthefarmer.editor_198.apk)
        // and committed to testdata under its GPL redistribution
        // terms (see testdata/README.md). It is not a fixture built
        // for this runtime: its onCreate walks SharedPreferences,
        // the default SharedPreferences store, the Configuration,
        // a real ActionBar with an inflated custom view, an
        // executor, a ViewTreeObserver and the launch Intent before
        // it ever sets a content view — each of those was a halt
        // the milestone fixed generically (see MILESTONE.md).
        let bytes = std::fs::read("testdata/editor.apk")
            .expect("testdata/editor.apk (Editor 1.98 from F-Droid, GPL-3.0)");
        let mut rt = AppRuntime::load(&bytes).expect("load editor apk");
        assert_eq!(rt.apk.package_name, "org.billthefarmer.editor");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lorg/billthefarmer/editor/Editor;")
        );

        rt.launch().expect("launch");
        let _ = rt.run_batch(100_000).expect("run");
        assert!(rt.vm.halted, "halt reason: {:?}", rt.vm.halt_reason);
        assert_eq!(
            rt.vm.halt_reason, None,
            "Editor.onCreate returns normally; logs: {}",
            rt.logs_text()
        );

        // Milestone 16: with Build.VERSION.SDK_INT now honestly
        // reporting 35, Editor's first run shows its "Access all
        // files" permission-rationale dialog (it branches on
        // SDK >= 30 for the all-files-access flow; at the
        // milestone-15 SDK_INT of 0 this never appeared). A user
        // dismisses it with Cancel; the editor then works with
        // limited file access.
        let dialog = rt.dialog_text().expect("first-run dialog is shown");
        assert!(
            dialog.contains("Access all files"),
            "unexpected first-run dialog: {dialog}"
        );
        assert!(rt.click_dialog(-2), "Cancel dismisses the dialog");
        assert_eq!(rt.vm.halt_reason, None);
        assert_eq!(rt.dialog_text(), None);

        // The first screen is a genuinely blank editor: a
        // ScrollView wrapping an empty EditText (resource name
        // "text"). There is no text to render until the user types
        // — content_view_text is None because every line is empty.
        let edit_id = rt
            .apk
            .resources
            .as_ref()
            .and_then(|res| res.id_of("id", "text"))
            .map(|id| id as i32)
            .expect("the editor EditText id resolves from resources");
        assert_eq!(rt.vm.host.content_view_text(), None);

        // Interaction: typing into the EditText fires the app's
        // TextWatcher chain, whose afterTextChanged counts words
        // with the static java.util.regex.Pattern the class
        // initializer compiled ("\w+") and formats
        // "%d\n%d" (word count, EditText.length()) with
        // String.format(Locale, …) into the ActionBar's custom
        // view. 4 words, 26 characters.
        assert!(rt.set_view_text(edit_id, "hello world from nekodroid"));
        let _ = rt.run_batch(100_000).expect("run after typing");
        assert_eq!(
            rt.vm.halt_reason, None,
            "text watcher chain returns normally; logs: {}",
            rt.logs_text()
        );
        assert_eq!(
            rt.vm.host.content_view_text().as_deref(),
            Some("hello world from nekodroid")
        );
        use crate::android::hle::HleObject;
        let custom_text = rt.vm.host.action_bars.values().find_map(|bar| {
            let slot = match bar {
                Value::Obj(i) => (*i - 1) as usize,
                _ => return None,
            };
            match &rt.vm.host.objects[slot] {
                HleObject::ActionBar { custom_view, .. } => {
                    custom_view.and_then(|cv| rt.vm.host.view_text(cv))
                }
                _ => None,
            }
        });
        assert_eq!(
            custom_text.as_deref(),
            Some("4\n26"),
            "ActionBar word-count view; logs: {}",
            rt.logs_text()
        );

        // Milestone 16: the options menu. Editor's
        // onCreateOptionsMenu inflates its menu XML (37 top-level
        // entries incl. submenus) and onPrepareOptionsMenu then
        // populates the charset/typeface submenus from live data
        // and checks the current settings. Neither callback may
        // fault.
        assert!(
            !rt.logs_text().contains("faulted"),
            "menu callbacks must not fault; logs: {}",
            rt.logs_text()
        );
        let items = rt.menu_items();
        assert!(
            items.len() > 37,
            "prepare populates submenus beyond the inflated 37; got {}",
            items.len()
        );
        let by_id = |id: i32| items.iter().find(|e| e.id == id);
        // "Find all" and "Highlight" are plain XML items.
        assert!(by_id(0x7f05000c).is_some(), "findAll item present");
        let highlight = by_id(0x7f05000e).expect("highlight item present");
        assert!(!highlight.checked, "highlight starts unchecked");
        // Selecting Highlight toggles the app's own checked
        // state through onOptionsItemSelected (the app calls
        // setChecked itself) and returns handled both times.
        assert!(rt.select_menu_item(0x7f05000e));
        assert_eq!(rt.vm.halt_reason, None);
        let items = rt.menu_items();
        assert!(
            items
                .iter()
                .find(|e| e.id == 0x7f05000e)
                .is_some_and(|e| e.checked),
            "highlight checked after first select"
        );
        assert!(rt.select_menu_item(0x7f05000e));
        let items = rt.menu_items();
        assert!(
            items
                .iter()
                .find(|e| e.id == 0x7f05000e)
                .is_some_and(|e| !e.checked),
            "highlight unchecked after second select"
        );
        // "About" opens Editor's about dialog.
        assert!(rt.select_menu_item(0x7f050000));
        assert_eq!(rt.vm.halt_reason, None);
        let about = rt.dialog_text().expect("About opens a dialog");
        assert!(
            about.contains("Editor"),
            "about dialog names the app: {about}"
        );
        assert!(rt.click_dialog(-1), "OK dismisses About");
        assert_eq!(rt.vm.halt_reason, None);
    }

    #[test]
    fn thirdparty_coffee_kotlin_apk_renders_first_screen() {
        // Milestone 17: the first THIRD-PARTY KOTLIN app —
        // Coffee 2.27 (com.github.muellerma.coffee, GPL-3.0,
        // 2,798,019 bytes, single classes.dex, no native
        // libraries, no Play Services), from F-Droid (see
        // testdata/README.md). Milestone 16 stopped at
        // AppCompatDelegateImpl.createSubDecor's theme check;
        // milestone 17 models theme resolution for real (arsc
        // style bags, parent chains, `?attr` resolution,
        // TypedArray backed by resolved values), so the whole
        // launch now completes: Kotlin stdlib initialisation,
        // CoffeeApplication, MainActivity.onCreate through the
        // AppCompat delegate (sub-decor with its Toolbar),
        // ViewBinding inflation of activity_main (MaterialButton
        // constructors included), dynamic-shortcut publishing,
        // onResume through FragmentManager — and the first
        // screen renders with the app's real strings. The run
        // ends with no uncaught exception. Milestone 18 (below)
        // takes it further: services execute, so the toggle
        // button's state flip runs through the real
        // ForegroundService, and the Settings screen renders its
        // preference rows with a working switch toggle.
        let bytes = std::fs::read("testdata/coffee.apk")
            .expect("testdata/coffee.apk (Coffee 2.27 from F-Droid, GPL-3.0)");
        let mut rt = AppRuntime::load(&bytes).expect("load coffee apk");
        assert_eq!(rt.apk.package_name, "com.github.muellerma.coffee");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lcom/github/muellerma/coffee/activities/MainActivity;")
        );
        assert_eq!(
            rt.apk.application_class.as_deref(),
            Some("Lcom/github/muellerma/coffee/CoffeeApplication;")
        );
        rt.launch().expect("launch");
        for _ in 0..50 {
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            rt.logs_text().contains(
                "application com.github.muellerma.coffee.CoffeeApplication created"
            ),
            "the manifest Application subclass is created; logs: {}",
            rt.logs_text()
        );
        assert!(
            rt.vm.halt_reason.is_none(),
            "the launch completes without an uncaught exception, got: {:?}",
            rt.vm.halt_reason
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the first screen renders text");
        for needle in [
            "Turned off",
            "Toggle Coffee",
            "Add toggle to home screen",
            "Add tile",
            "Settings",
        ] {
            assert!(
                text.contains(needle),
                "first screen contains {needle:?}; text: {text}"
            );
        }
        // Milestone 18: CoffeeApplication.onCreate now completes
        // — PreferenceManager.setDefaultValues inflates the
        // preference XML for real (the milestone-17 run contained
        // an InflateException from PreferenceInflater.createItem:
        // Class.getConstructor had no Constructor model, so
        // AndroidX NPE'd on setAccessible; five stacked gaps were
        // fixed — see MILESTONE.md). The defaults land in the
        // app's preference store.
        assert!(
            rt.logs_text().contains(
                "application com.github.muellerma.coffee.CoffeeApplication.onCreate() completed"
            ),
            "CoffeeApplication.onCreate completes; logs: {}",
            rt.logs_text()
        );
        let store = rt
            .vm
            .host
            .prefs
            .get("com.github.muellerma.coffee_preferences")
            .expect("the app's preference store exists");
        assert_eq!(
            store.get("timeout"),
            Some(&crate::android::hle::StoredValue::Str("0".to_string())),
            "the ListPreference default persists; store: {store:?}"
        );
        assert_eq!(
            store.get("allow_dimming"),
            Some(&crate::android::hle::StoredValue::Bool(false))
        );
        assert_eq!(
            store.get("alternate_mode"),
            Some(&crate::android::hle::StoredValue::Bool(false))
        );

        // Milestone 18: the toggle drives the real service. The
        // click runs ForegroundService.Companion.changeState,
        // which startForegroundService()s the manifest-declared
        // ForegroundService; the runtime instantiates it, runs
        // onCreate + onStartCommand, and the service's status
        // notification flips the activity's status text through
        // CoffeeApplication's observer list.
        assert!(rt.click(0x7f09_0215), "toggle_coffee is clickable");
        let _ = rt.run_batch(100_000).expect("run after click");
        assert!(
            rt.vm.halt_reason.is_none(),
            "clicking toggle_coffee does not fault, got: {:?}",
            rt.vm.halt_reason
        );
        assert!(
            rt.vm
                .host
                .running_services
                .contains_key("Lcom/github/muellerma/coffee/ForegroundService;"),
            "the ForegroundService is running; services: {:?}",
            rt.vm.host.running_services.keys().collect::<Vec<_>>()
        );
        assert!(
            rt.logs_text().contains("onStartCommand(startId=1"),
            "onStartCommand was dispatched; logs: {}",
            rt.logs_text()
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the main screen still renders");
        assert!(
            text.contains("Turned on"),
            "the status flips to Turned on; text: {text}"
        );
        // Toggling again stops the service (onDestroy runs) and
        // the status returns.
        assert!(rt.click(0x7f09_0215), "toggle_coffee is clickable again");
        let _ = rt.run_batch(100_000).expect("run after second click");
        assert!(
            rt.vm.halt_reason.is_none(),
            "the second toggle does not fault, got: {:?}",
            rt.vm.halt_reason
        );
        assert!(
            rt.vm.host.running_services.is_empty(),
            "the service is destroyed after the second toggle"
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the main screen still renders");
        assert!(
            text.contains("Turned off"),
            "the status returns to Turned off; text: {text}"
        );

        // Milestone 18: Settings opens PreferenceActivity, the
        // fragment's RecyclerView binds the PreferenceGroupAdapter
        // over the inflated pref_main screen, and the rows render.
        assert!(rt.click(0x7f09_01c3), "the Settings button is clickable");
        let _ = rt.run_batch(100_000).expect("run after settings click");
        assert!(
            rt.vm.halt_reason.is_none(),
            "opening Settings does not fault, got: {:?}",
            rt.vm.halt_reason
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the settings screen renders");
        for needle in [
            "Stop Coffee automatically: Not set",
            "[ ] Allow screen dimming: Screen will be dimmed based on the system screen timeout",
            "[ ] Alternate mode: Turn on alternate mode only if Coffee doesn't keep the screen on",
            "About Coffee",
        ] {
            assert!(
                text.contains(needle),
                "settings contains {needle:?}; text: {text}"
            );
        }
        // Stretch goal: clicking the switch preference runs its
        // real performClick — the value persists to the store and
        // the row re-renders checked.
        assert!(
            rt.click_preference("allow_dimming"),
            "the allow_dimming preference is clickable"
        );
        assert!(
            rt.vm.halt_reason.is_none(),
            "toggling the preference does not fault, got: {:?}",
            rt.vm.halt_reason
        );
        let store = rt
            .vm
            .host
            .prefs
            .get("com.github.muellerma.coffee_preferences")
            .expect("the app's preference store exists");
        assert_eq!(
            store.get("allow_dimming"),
            Some(&crate::android::hle::StoredValue::Bool(true)),
            "the toggled value persists; store: {store:?}"
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the settings screen still renders");
        assert!(
            text.contains("[x] Allow screen dimming"),
            "the row re-renders checked; text: {text}"
        );
    }

    #[test]
    fn thirdparty_diary_apk_launches_and_renders_help() {
        // Milestone 17: Diary 1.105 (org.billthefarmer.diary,
        // GPL-3.0, 238,619 bytes, single classes.dex, no native
        // libraries), from F-Droid (see testdata/README.md).
        // Milestone 16 stopped inside the bundled markdown
        // stack with `linkTypes must not be null` — diagnosed
        // then as flexmark/ServiceLoader, in fact (milestone 17
        // correction) the engine is commonmark-java + autolink
        // and the null was `java.util.EnumSet`, then unmodelled.
        // With EnumSet, LinkedHashSet, the Collections
        // factories, ServiceLoader, the in-memory java.io layer
        // and AssetManager in place, the launch now completes:
        // onCreate and onResume run, the options menu is created
        // (18 items), today's (missing) entry file raises a
        // FileNotFoundException that Diary's own catch handles,
        // and the first screen renders the app's bundled help
        // (assets/help.md) parsed by the real commonmark engine.
        // The run ends with no uncaught exception.
        let bytes = std::fs::read("testdata/diary.apk")
            .expect("testdata/diary.apk (Diary 1.105 from F-Droid, GPL-3.0)");
        let mut rt = AppRuntime::load(&bytes).expect("load diary apk");
        assert_eq!(rt.apk.package_name, "org.billthefarmer.diary");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lorg/billthefarmer/diary/Diary;")
        );
        rt.launch().expect("launch");
        for _ in 0..50 {
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            rt.vm.host.content_view.is_some(),
            "Diary's first screen inflated; logs: {}",
            rt.logs_text()
        );
        assert!(
            rt.vm.halt_reason.is_none(),
            "the launch completes without an uncaught exception, got: {:?}",
            rt.vm.halt_reason
        );
        let text = rt
            .vm
            .host
            .content_view_text()
            .expect("the first screen renders text");
        for needle in ["# Diary", "Android personal diary", "## Toolbar"] {
            assert!(
                text.contains(needle),
                "rendered help contains {needle:?}; text starts: {}",
                &text[..text.len().min(200)]
            );
        }
    }

    #[test]
    fn thirdparty_uhabits_apk_runs_on_sqlite() {
        // Milestone 19: uhabits (Loop Habit Tracker) 2.3.2
        // (versionCode 20302, org.isoron.uhabits, Apache-2.0,
        // 10,757,869 bytes, single classes.dex, no native
        // libraries, no Play Services), from F-Droid (see
        // testdata/README.md). The milestone's target app: it
        // uses SQLiteOpenHelper directly (HabitsDatabaseOpener,
        // database version 25), so the launch exercises the
        // whole new stack — the SQL engine replays the app's
        // bundled migration chain (migrations/09.sql … 25.sql,
        // loaded as classpath resources), the helper lifecycle
        // runs through DEX dispatch, and the app's Repository
        // reads the habit list reflectively (field/annotation
        // reflection over its model classes) before the first
        // screen renders. Kotlin + Dagger + AppCompat +
        // kotlinx-coroutines throughout.
        let bytes = std::fs::read("testdata/uhabits.apk")
            .expect("testdata/uhabits.apk (uhabits 2.3.2 from F-Droid, Apache-2.0)");
        let mut rt = AppRuntime::load(&bytes).expect("load uhabits apk");
        assert_eq!(rt.apk.package_name, "org.isoron.uhabits");
        assert_eq!(
            rt.apk.launcher_activity.as_deref(),
            Some("Lorg/isoron/uhabits/activities/habits/list/ListHabitsActivity;")
        );
        rt.launch().expect("launch");
        for _ in 0..80 {
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            rt.vm.halt_reason.is_none(),
            "the launch completes without an uncaught exception, got: {:?}; logs: {}",
            rt.vm.halt_reason,
            rt.logs_text()
        );
        // The database was opened by the app's own
        // SQLiteOpenHelper and migrated to the final schema:
        // the migration chain's surviving tables.
        let db = rt
            .vm
            .host
            .databases
            .get("uhabits.db")
            .expect("uhabits.db opened by HabitsDatabaseOpener");
        let mut tables: Vec<&str> =
            db.tables.iter().map(|t| t.name.as_str()).collect();
        tables.sort();
        assert_eq!(tables, ["Events", "Habits", "Repetitions"]);
        assert_eq!(db.version, 25, "helper version after migrations");
        // The first screen is the habit list over a fresh
        // (empty) database, behind the first-run intro: skip
        // the intro and the list renders its DB-driven empty
        // state with the app's real options menu.
        assert!(rt.click(0x7f09_020e), "intro skip button (R.id.skip)");
        for _ in 0..80 {
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(rt.vm.halt_reason.is_none());
        let canvas = rt.canvas_text();
        assert!(
            canvas.contains("You have no active habits"),
            "the habit list renders its empty state from the query; canvas: {canvas}"
        );
        let items = rt.menu_items();
        let titles: Vec<&str> =
            items.iter().map(|m| m.title.as_str()).collect();
        assert!(
            titles.contains(&"Add habit") && titles.contains(&"Settings"),
            "the list's options menu is built: {titles:?}"
        );
        // And the store answers the app's own count query.
        let db = rt.vm.host.databases.get_mut("uhabits.db").unwrap();
        let out = crate::android::sqlite::execute(
            db,
            "SELECT count(*) FROM Habits",
            &[],
        )
        .expect("count query");
        assert_eq!(
            format!("{out:?}"),
            "Query { columns: [\"count(*)\"], rows: [[Int(0)]] }"
        );

        // Milestone 20: the full add-habit flow. The habit-type
        // chooser is an AndroidX DialogFragment whose transaction
        // now executes (its `Handler.post` is queued, the
        // fragment's dialog materialises through the plain-dialog
        // model), the measurable editor opens, and Save runs the
        // app's command on an AsyncTask (milestone 20's task
        // lifecycle) into the same SQLite store. The habit must
        // land in the database — the row is the assertion the
        // list re-render cannot fake.
        let add = items
            .iter()
            .find(|m| m.title == "Add habit")
            .expect("Add habit item")
            .id;
        assert!(rt.select_menu_item(add), "select Add habit");
        let mut shown = false;
        for _ in 0..80 {
            if rt.current_dialog().is_some() {
                shown = true;
                break;
            }
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            shown,
            "the habit-type chooser dialog appears; logs: {}",
            rt.logs_text()
        );
        let rows = rt.dialog_rows();
        assert!(
            rows.contains(&"Yes or No".to_string())
                && rows.contains(&"Measurable".to_string()),
            "the chooser offers both habit types; rows: {rows:?}"
        );
        assert!(rt.click_dialog_row("Measurable"), "choose Measurable");
        let mut editor = false;
        for _ in 0..80 {
            if rt.vm.host.activity_stack.len() == 2 {
                editor = true;
                break;
            }
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            editor,
            "choosing a type opens the editor activity; logs: {}",
            rt.logs_text()
        );
        let top = rt.vm.host.activity_stack.last().unwrap().activity;
        assert_eq!(
            rt.vm.host.class_of(top).as_deref(),
            Some("Lorg/isoron/uhabits/activities/habits/edit/EditHabitActivity;")
        );
        // The name field (R.id.nameInput, 0x7f09018f) and the
        // target field (0x7f090249): a measurable habit's
        // validate() rejects an empty target, so both are set.
        assert!(
            rt.set_view_text(0x7f09_018f, "Morning run"),
            "type the habit name"
        );
        assert!(
            rt.set_view_text(0x7f09_0249, "10"),
            "type the target value"
        );
        assert_eq!(rt.view_text(0x7f09_018f).as_deref(), Some("Morning run"));
        assert!(rt.click(0x7f09_0086), "Save button in the toolbar");
        let mut saved = false;
        for _ in 0..120 {
            if rt.vm.host.activity_stack.len() == 1 {
                let db = rt.vm.host.databases.get_mut("uhabits.db").unwrap();
                if let Ok(out) = crate::android::sqlite::execute(
                    db,
                    "SELECT name FROM Habits",
                    &[],
                ) {
                    if format!("{out:?}").contains("Morning run") {
                        saved = true;
                        break;
                    }
                }
            }
            let _ = rt.run_batch(20_000).expect("run");
            if rt.vm.halted {
                break;
            }
        }
        assert!(
            rt.vm.halt_reason.is_none(),
            "the save completes without an uncaught exception, got: {:?}; logs: {}",
            rt.vm.halt_reason,
            rt.logs_text()
        );
        assert!(
            saved,
            "the new habit is in the database after Save; logs: {}",
            rt.logs_text()
        );
        // The editor finished and the list is on top again.
        assert_eq!(rt.vm.host.activity_stack.len(), 1);
    }
}
