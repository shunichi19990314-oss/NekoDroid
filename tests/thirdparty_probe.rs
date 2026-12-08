// Milestone 15 probe: load a third-party APK, launch it, and PRINT
// how far it gets (never panics on app-level failure — diagnostics
// only). Run with:
//   cargo test --test thirdparty_probe -- --nocapture
// APK path from env THIRDPARTY_APK, default testdata/editor.apk.
use nekodroid::android::AppRuntime;

#[test]
fn probe_thirdparty() {
    let path = std::env::var("THIRDPARTY_APK")
        .unwrap_or_else(|_| "testdata/editor.apk".to_string());
    let bytes = std::fs::read(&path).expect("read apk");
    println!("== apk: {path} ({} bytes)", bytes.len());
    let mut rt = match AppRuntime::load(&bytes) {
        Ok(rt) => rt,
        Err(e) => {
            println!("== LOAD FAILED: {e:?}");
            return;
        }
    };
    println!("== package: {}", rt.apk.package_name);
    println!("== launcher: {:?}", rt.apk.launcher_activity);
    match rt.launch() {
        Ok(()) => println!("== launch() ok"),
        Err(e) => println!("== launch() err: {e:?}"),
    }
    for i in 0..50 {
        match rt.run_batch(20_000) {
            Ok(_) => {}
            Err(e) => {
                println!("== run_batch err at iter {i}: {e:?}");
                break;
            }
        }
        if rt.vm.halted {
            break;
        }
    }
    println!("== halted: {} reason: {:?}", rt.vm.halted, rt.vm.halt_reason);
    println!("== content text: {:?}", rt.vm.host.content_view_text());
    println!("== canvas text: {:?}", rt.canvas_text());
    println!("== last toast: {:?}", rt.last_toast());
    println!("== logs:\n{}", rt.logs_text());

    // Interaction: find the EditText by scanning resource ids, type
    // into it, drain, and report the ActionBar custom view's text
    // (Editor's word counter writes there).
    if let Some(res) = rt.apk.resources.as_ref() {
        for name in ["text", "edit_text", "editText", "editor"] {
            println!("== id {name}: {:?}", res.id_of("id", name));
        }
    }
    let root = rt.vm.host.content_view.expect("content view");
    fn dump_tree(
        host: &nekodroid::android::hle::HleHost,
        v: nekodroid::android::hle::Value,
        depth: usize,
    ) {
        let slot = match v {
            nekodroid::android::hle::Value::Obj(i) if i > 0 => (i - 1) as usize,
            _ => return,
        };
        if let Some(obj) = host.objects.get(slot) {
            println!("== {}view: {:?}", "  ".repeat(depth), obj);
            if let nekodroid::android::hle::HleObject::View { children, .. } = obj {
                let children = children.clone();
                for c in children {
                    dump_tree(host, c, depth + 1);
                }
            }
        }
    }
    dump_tree(&rt.vm.host, root, 0);
    // Type into the first EditText found in the tree by id scan.
    let mut edit_id = None;
    if let Some(res) = rt.apk.resources.as_ref() {
        for name in ["text", "edit_text", "editText", "editor"] {
            if let Some(id) = res.id_of("id", name) {
                edit_id = Some((name, id as i32));
                break;
            }
        }
    }
    if let Some((name, id)) = edit_id {
        if rt.set_view_text(id, "hello world from nekodroid") {
            println!("== typed into id {name} ({id:#x})");
        } else {
            println!("== set_view_text failed for id {name}");
        }
    }
    for _ in 0..10 {
        let _ = rt.run_batch(20_000);
        if rt.vm.halt_reason.is_some() {
            break;
        }
    }
    println!("== after typing: halt reason: {:?}", rt.vm.halt_reason);
    println!("== content text: {:?}", rt.vm.host.content_view_text());
    for (act, bar) in rt.vm.host.action_bars.clone() {
        let _ = act;
        if let nekodroid::android::hle::HleObject::ActionBar {
            custom_view,
            subtitle,
            title,
        } = &rt.vm.host.objects[(match bar {
            nekodroid::android::hle::Value::Obj(i) => i - 1,
            _ => 0,
        }) as usize]
        {
            println!(
                "== actionbar title={title:?} subtitle={subtitle:?} custom_text={:?}",
                custom_view.and_then(|cv| rt.vm.host.view_text(cv))
            );
        }
    }
    println!("== logs after:\n{}", rt.logs_text());
}
