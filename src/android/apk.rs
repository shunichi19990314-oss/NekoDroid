//! APK (ZIP) loader.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::rc::Rc;

use zip::ZipArchive;

use crate::android::axml;
use crate::android::dex::DexFile;
use crate::android::error::{AndroidError, Result};
use crate::android::res::Resources;

#[derive(Debug, Clone)]
pub struct LoadedApk {
    pub package_name: String,
    pub launcher_activity: Option<String>,
    /// The manifest's `<application android:name>` class (fork
    /// milestone 16), when declared.
    pub application_class: Option<String>,
    /// The manifest's `<application android:theme>` style
    /// resource ID (fork milestone 17); 0 when undeclared.
    pub app_theme: u32,
    /// Per-activity `android:theme` style resource IDs (fork
    /// milestone 17), keyed by activity class descriptor.
    pub activity_themes: HashMap<String, u32>,
    /// The manifest's `<uses-sdk android:targetSdkVersion>`
    /// (fork milestone 17); 0 when undeclared.
    pub target_sdk: u32,
    /// The manifest's `<service>` class descriptors (fork
    /// milestone 18), in document order: what the service
    /// registry may instantiate on `startService`/`bindService`.
    pub services: Vec<String>,
    /// `META-INF/services/<interface>` provider lists (fork
    /// milestone 17): the interface's binary name mapped to the
    /// provider class binary names the file declares, in file
    /// order — the discovery data `java.util.ServiceLoader`
    /// reads.
    pub service_providers: HashMap<String, Vec<String>>,
    /// The APK's `assets/` entries (fork milestone 17), keyed by
    /// their path *inside* `assets/` (`help.md`, not
    /// `assets/help.md`) — what `AssetManager.open` reads.
    pub assets: HashMap<String, Vec<u8>>,
    /// Classpath resources (fork milestone 19): every ZIP entry
    /// not claimed by a more specific channel (DEX, manifest,
    /// arsc, `res/*.xml`, `META-INF/services/*`, `assets/*`),
    /// keyed by its full entry path (`migrations/09.sql`) — what
    /// `Class.getResourceAsStream` / `ClassLoader` resource
    /// lookups read. `lib/` entries (native code) and oversized
    /// entries (> 8 MiB) are skipped.
    pub classpath_resources: HashMap<String, Vec<u8>>,
    pub dex: DexFile,
    pub apk_size: usize,
    /// Parsed `resources.arsc` + compiled resource files (fork
    /// milestone 7), shared with the VM's HLE host so
    /// `setContentView(int)` can inflate layouts. `None` for APKs
    /// without a resource table.
    pub resources: Option<Rc<Resources>>,
}

pub fn load_apk_bytes(apk_bytes: &[u8]) -> Result<LoadedApk> {
    if apk_bytes.len() < 4 || &apk_bytes[0..2] != b"PK" {
        return Err(AndroidError::NotZip("missing PK header".into()));
    }
    let cursor = Cursor::new(apk_bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|e| AndroidError::NotZip(e.to_string()))?;

    // Multidex (milestone 8): classes.dex, classes2.dex,
    // classes3.dex, … in numeric order. The first is the base table
    // space; the rest are merged into it (see `DexFile::merge`).
    let mut dex_parts: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut arsc_bytes: Option<Vec<u8>> = None;
    let mut res_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut service_providers: HashMap<String, Vec<String>> = HashMap::new();
    let mut assets: HashMap<String, Vec<u8>> = HashMap::new();
    let mut classpath_resources: HashMap<String, Vec<u8>> = HashMap::new();

    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| AndroidError::NotZip(e.to_string()))?;
        let name = file.name().to_string();
        if let Some(n) = dex_file_number(&name) {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            dex_parts.push((n, buf));
        } else if name == "AndroidManifest.xml" {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            manifest_bytes = Some(buf);
        } else if name == "resources.arsc" {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            arsc_bytes = Some(buf);
        } else if name.starts_with("res/") && name.ends_with(".xml") {
            // Compiled resource files (layouts, XML drawables, …).
            // Layout inflation looks these up by the path the
            // resource table stores for a layout ID.
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            res_files.insert(name, buf);
        } else if let Some(iface) = name.strip_prefix("META-INF/services/") {
            // ServiceLoader provider-configuration files (fork
            // milestone 17): one provider class name per line,
            // `#` comments and blank lines ignored — the
            // `java.util.ServiceLoader` file format.
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            let text = String::from_utf8_lossy(&buf);
            let providers: Vec<String> = text
                .lines()
                .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if !providers.is_empty() {
                service_providers.insert(iface.to_string(), providers);
            }
        } else if let Some(rel) = name.strip_prefix("assets/") {
            if !rel.is_empty() && !name.ends_with('/') {
                let mut buf = Vec::new();
                file.read_to_end(&mut buf)
                    .map_err(|e| AndroidError::NotZip(e.to_string()))?;
                assets.insert(rel.to_string(), buf);
            }
        } else if !name.ends_with('/')
            && !name.starts_with("lib/")
            && !name.starts_with("res/")
            && file.size() <= 8 * 1024 * 1024
        {
            // Classpath resources (fork milestone 19): anything
            // else the app bundled at the archive root or in a
            // plain directory (migration SQL, config files,
            // `META-INF` metadata) stays reachable through
            // `getResourceAsStream`.
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)
                .map_err(|e| AndroidError::NotZip(e.to_string()))?;
            classpath_resources.insert(name, buf);
        }
    }

    if dex_parts.is_empty() {
        return Err(AndroidError::MissingDex);
    }
    dex_parts.sort_by_key(|(n, _)| *n);
    let mut parts = dex_parts.into_iter();
    let (_, first) = parts.next().expect("checked non-empty");
    let mut dex = DexFile::parse(&first)?;
    for (_, bytes) in parts {
        let extra = DexFile::parse(&bytes)?;
        dex.merge(extra);
    }

    let (
        package_name,
        launcher_activity,
        application_class,
        app_theme,
        activity_themes,
        target_sdk,
        services,
    ) =
        if let Some(m) = manifest_bytes.as_deref() {
            match axml::parse_manifest(m) {
                Ok(info) => (
                    info.package,
                    info.launcher_activity,
                    info.application_class,
                    info.app_theme,
                    info.activity_themes.into_iter().collect(),
                    info.target_sdk,
                    info.services,
                ),
                Err(_) => (
                    guess_package_from_dex(&dex),
                    guess_activity_from_dex(&dex),
                    None,
                    0,
                    HashMap::new(),
                    0,
                    Vec::new(),
                ),
            }
        } else {
            (
                guess_package_from_dex(&dex),
                guess_activity_from_dex(&dex),
                None,
                0,
                HashMap::new(),
                0,
                Vec::new(),
            )
        };

    let resources = Resources::new(arsc_bytes.as_deref(), res_files).map(Rc::new);

    Ok(LoadedApk {
        package_name,
        launcher_activity,
        application_class,
        app_theme,
        activity_themes,
        target_sdk,
        services,
        service_providers,
        assets,
        classpath_resources,
        dex,
        apk_size: apk_bytes.len(),
        resources,
    })
}

/// The multidex sequence number of a ZIP entry name: `classes.dex`
/// is 1, `classes2.dex` is 2, and so on. `None` for anything else
/// (including lookalikes such as `classes0.dex` or `classes.dex.bak`).
fn dex_file_number(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".dex")?.strip_prefix("classes")?;
    if stem.is_empty() {
        return Some(1);
    }
    let n: u32 = stem.parse().ok()?;
    if n >= 2 {
        Some(n)
    } else {
        None
    }
}

fn guess_package_from_dex(dex: &DexFile) -> String {
    for c in &dex.classes {
        if let Some(pkg) = descriptor_to_package(&c.descriptor) {
            return pkg;
        }
    }
    "unknown".into()
}

fn guess_activity_from_dex(dex: &DexFile) -> Option<String> {
    for c in &dex.classes {
        if c.descriptor.contains("Hello") || c.descriptor.contains("Main") || c.descriptor.contains("Activity") {
            return Some(c.descriptor.clone());
        }
    }
    dex.classes.first().map(|c| c.descriptor.clone())
}

fn descriptor_to_package(desc: &str) -> Option<String> {
    // Lcom/foo/Bar; -> com.foo
    let s = desc.strip_prefix('L')?.strip_suffix(';')?;
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() < 2 {
        return Some(s.replace('/', "."));
    }
    Some(parts[..parts.len() - 1].join("."))
}

#[cfg(test)]
mod tests {
    use super::{descriptor_to_package, dex_file_number};

    #[test]
    fn dex_file_number_orders_multidex_entries() {
        assert_eq!(dex_file_number("classes.dex"), Some(1));
        assert_eq!(dex_file_number("classes2.dex"), Some(2));
        assert_eq!(dex_file_number("classes10.dex"), Some(10));
        assert_eq!(dex_file_number("classes0.dex"), None);
        assert_eq!(dex_file_number("classes1.dex"), None);
        assert_eq!(dex_file_number("classes.dex.bak"), None);
        assert_eq!(dex_file_number("res/classes2.dex"), None);
        assert_eq!(dex_file_number("classes2.txt"), None);
    }

    #[test]
    fn descriptor_to_package_extracts_package_from_class() {
        assert_eq!(
            descriptor_to_package("Lcom/foo/Bar;"),
            Some("com.foo".to_string())
        );
    }

    #[test]
    fn descriptor_to_package_handles_class_without_package() {
        assert_eq!(descriptor_to_package("LFoo;"), Some("Foo".to_string()));
    }

    #[test]
    fn descriptor_to_package_rejects_missing_delimiters() {
        assert_eq!(descriptor_to_package("com/foo/Bar;"), None);
        assert_eq!(descriptor_to_package("Lcom/foo/Bar"), None);
    }
}
