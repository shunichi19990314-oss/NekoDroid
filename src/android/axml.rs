//! AndroidManifest.xml parsing.
//!
//! Two formats are supported:
//! - The tiny text manifest used by this project's own fixtures
//!   (`package=...` / `activity=...` lines).
//! - Real binary AXML, as produced by aapt2 in every APK built with
//!   the Android SDK (fork milestone 5): a string pool plus a chunk
//!   walk over start/end element events, extracting the package name
//!   and the activity carrying a MAIN + LAUNCHER intent-filter.
//!
//! The binary parser is deliberately read-only and bounds-checked; on
//! any structural surprise it returns an error and the caller falls
//! back to the old ASCII scan / DEX heuristics.

use crate::android::error::{AndroidError, Result};

/// What the launcher logic needs from a manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestInfo {
    pub package: String,
    /// Launcher activity as a DEX type descriptor
    /// (`Lcom/example/MainActivity;`), when one is declared.
    pub launcher_activity: Option<String>,
    /// The `<application android:name>` class as a DEX type
    /// descriptor (fork milestone 16), when one is declared:
    /// apps cast `getApplication()` to it, so the runtime
    /// instantiates the real subclass.
    pub application_class: Option<String>,
    /// The `<application android:theme>` style resource ID (fork
    /// milestone 17): the theme every activity in the app starts
    /// with unless it declares its own. 0 when undeclared.
    pub app_theme: u32,
    /// Per-activity `android:theme` style resource IDs (fork
    /// milestone 17), keyed by activity class descriptor: an
    /// activity's own theme replaces the application theme for
    /// that activity (ART semantics).
    pub activity_themes: Vec<(String, u32)>,
    /// The `<uses-sdk android:targetSdkVersion>` (fork milestone
    /// 17): what `ApplicationInfo.targetSdkVersion` reports and
    /// what version-gated library code reads. 0 when undeclared.
    pub target_sdk: u32,
    /// The `<service android:name>` classes as DEX type
    /// descriptors (fork milestone 18), in document order: the
    /// components `startService` / `bindService` may instantiate.
    /// TileService and other system-bound services are listed too;
    /// the runtime only starts what app code asks it to start.
    pub services: Vec<String>,
}

/// Returns (package_name, launcher activity descriptor).
pub fn parse_package_and_launcher(data: &[u8]) -> Result<(String, Option<String>)> {
    let info = parse_manifest(data)?;
    Ok((info.package, info.launcher_activity))
}

pub fn parse_manifest(data: &[u8]) -> Result<ManifestInfo> {
    if data.is_empty() {
        return Err(AndroidError::Manifest("empty".into()));
    }

    // Text fallback used by our own fixtures: "package=com.foo\nactivity=Lcom/foo/Hello;\n"
    if data.starts_with(b"package=") || data.starts_with(b"#nekodroid-manifest") {
        let (package, launcher_activity, application_class, services) =
            parse_text_manifest(data)?;
        return Ok(ManifestInfo {
            package,
            launcher_activity,
            application_class,
            app_theme: 0,
            activity_themes: Vec::new(),
            target_sdk: 0,
            services,
        });
    }

    // Binary AXML: file chunk type 0x0003 (RES_XML_TYPE).
    if data.len() >= 8 && u16_at(data, 0) == Some(0x0003) {
        match parse_binary_axml(data) {
            Ok(info) => return Ok(info),
            Err(e) => {
                // Keep the old best-effort behaviour for unusual
                // files: an ASCII scan sometimes still finds the
                // package name.
                if let Some(pkg) = scan_package_ascii(data) {
                    return Ok(ManifestInfo {
                        package: pkg,
                        launcher_activity: None,
                        application_class: None,
                        app_theme: 0,
                        activity_themes: Vec::new(),
                        target_sdk: 0,
                        services: Vec::new(),
                    });
                }
                return Err(e);
            }
        }
    }

    Err(AndroidError::Manifest("unrecognized manifest format".into()))
}

// ---------------------------------------------------------------------------
// Binary AXML
// ---------------------------------------------------------------------------

const CHUNK_STRING_POOL: u16 = 0x0001;
const CHUNK_START_ELEMENT: u16 = 0x0102;
const CHUNK_END_ELEMENT: u16 = 0x0103;

const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_BOOLEAN: u8 = 0x12;

const NO_INDEX: u32 = 0xFFFF_FFFF;

fn u16_at(data: &[u8], off: usize) -> Option<u16> {
    data.get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], off: usize) -> Option<u32> {
    data.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn parse_binary_axml(data: &[u8]) -> Result<ManifestInfo> {
    let header_size = u16_at(data, 2).unwrap_or(8) as usize;
    let file_size = u32_at(data, 4).unwrap_or(data.len() as u32) as usize;
    let end = file_size.min(data.len());

    let mut strings: Vec<String> = Vec::new();
    let mut package: Option<String> = None;
    let mut launcher: Option<String> = None;
    let mut application: Option<String> = None;
    let mut app_theme: u32 = 0;
    let mut activity_themes: Vec<(String, u32)> = Vec::new();
    let mut target_sdk: u32 = 0;
    let mut services: Vec<String> = Vec::new();

    // Activity currently being read: (name attr, saw MAIN, saw
    // LAUNCHER, theme style resource ID or 0).
    let mut activity: Option<(Option<String>, bool, bool, u32)> = None;
    let mut in_intent_filter = false;

    let mut off = header_size.max(8);
    while off + 8 <= end {
        let chunk_type = u16_at(data, off).unwrap_or(0);
        let chunk_header = u16_at(data, off + 2).unwrap_or(8) as usize;
        let chunk_size = u32_at(data, off + 4).unwrap_or(0) as usize;
        if chunk_size < 8 || off + chunk_size > end {
            break;
        }
        match chunk_type {
            CHUNK_STRING_POOL => {
                strings = parse_string_pool(&data[off..off + chunk_size])?;
            }
            CHUNK_START_ELEMENT => {
                let el = parse_start_element(&data[off..off + chunk_size], &strings);
                if let Some(el) = el {
                    match el.name.as_str() {
                        "manifest" => {
                            if let Some(pkg) = el.attr("package") {
                                package = Some(pkg);
                            }
                        }
                        "uses-sdk" => {
                            target_sdk = el.attr_int("targetSdkVersion").unwrap_or(0);
                        }
                        "application" => {
                            if application.is_none() {
                                application = el.attr("name");
                                app_theme = el.attr_ref("theme").unwrap_or(0);
                            }
                        }
                        "service" => {
                            // <service android:name> (fork milestone
                            // 18): resolved against the package like
                            // an activity name, once the package is
                            // known (the manifest element precedes
                            // <application>, so it always is).
                            if let (Some(pkg), Some(name)) =
                                (&package, el.attr("name"))
                            {
                                let desc = activity_descriptor(pkg, &name);
                                if !services.contains(&desc) {
                                    services.push(desc);
                                }
                            }
                        }
                        "activity" => {
                            let name = el.attr("name");
                            let theme = el.attr_ref("theme").unwrap_or(0);
                            activity = Some((name, false, false, theme));
                            in_intent_filter = false;
                        }
                        "activity-alias" => {
                            // An alias's `android:name` is the
                            // alias itself; the class that actually
                            // runs is `android:targetActivity`
                            // (fork milestone 19 — uhabits' launcher
                            // is an alias for ListHabitsActivity).
                            let name = el
                                .attr("targetActivity")
                                .or_else(|| el.attr("name"));
                            let theme = el.attr_ref("theme").unwrap_or(0);
                            activity = Some((name, false, false, theme));
                            in_intent_filter = false;
                        }
                        "intent-filter" => {
                            if activity.is_some() {
                                in_intent_filter = true;
                            }
                        }
                        "action" if in_intent_filter => {
                            if el.attr("name").as_deref()
                                == Some("android.intent.action.MAIN")
                            {
                                if let Some(a) = &mut activity {
                                    a.1 = true;
                                }
                            }
                        }
                        "category" if in_intent_filter => {
                            if el.attr("name").as_deref()
                                == Some("android.intent.category.LAUNCHER")
                            {
                                if let Some(a) = &mut activity {
                                    a.2 = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            CHUNK_END_ELEMENT => {
                let name = end_element_name(&data[off..off + chunk_size], &strings);
                match name.as_deref() {
                    Some("intent-filter") => in_intent_filter = false,
                    Some("activity") | Some("activity-alias") => {
                        if let Some((act_name, main, launch, theme)) = activity.take() {
                            if let (Some(pkg), Some(act)) = (&package, &act_name) {
                                let desc = activity_descriptor(pkg, act);
                                if theme != 0 {
                                    activity_themes.push((desc.clone(), theme));
                                }
                                if main && launch && launcher.is_none() {
                                    launcher = Some(desc);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        off += chunk_size.max(chunk_header.max(8));
    }

    let package =
        package.ok_or_else(|| AndroidError::Manifest("AXML: no package attribute".into()))?;
    Ok(ManifestInfo {
        application_class: application
            .map(|name| activity_descriptor(&package, &name)),
        package,
        launcher_activity: launcher,
        app_theme,
        activity_themes,
        target_sdk,
        services,
    })
}

/// Resolve an activity `android:name` against the package: ".Main"
/// and bare "Main" are package-relative, a dotted name is absolute.
fn activity_descriptor(package: &str, name: &str) -> String {
    let dotted = if let Some(rest) = name.strip_prefix('.') {
        format!("{package}.{rest}")
    } else if name.contains('.') {
        name.to_string()
    } else {
        format!("{package}.{name}")
    };
    format!("L{};", dotted.replace('.', "/"))
}

struct Element {
    name: String,
    attrs: Vec<(String, Option<String>)>,
    /// The same attributes with their typed values preserved
    /// (fork milestone 17): `(name, dataType, data)`. String
    /// rendering loses resource references — an `android:theme`
    /// attribute is a `TYPE_REFERENCE` whose data *is* the style
    /// resource ID theme resolution needs.
    typed: Vec<(String, u8, u32)>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<String> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.clone())
    }

    /// The resource ID an attribute references (`@0x7f…`), when
    /// its typed value is a reference.
    fn attr_ref(&self, name: &str) -> Option<u32> {
        self.typed
            .iter()
            .find(|(n, ty, _)| n == name && *ty == TYPE_REFERENCE)
            .map(|(_, _, data)| *data)
    }

    /// The integer an attribute carries (`android:targetSdkVersion`
    /// and friends are plain typed ints in the compiled manifest).
    fn attr_int(&self, name: &str) -> Option<u32> {
        self.typed
            .iter()
            .find(|(n, ty, _)| n == name && (0x10..=0x11).contains(ty))
            .map(|(_, _, data)| *data)
    }
}

/// Parse a RES_XML_START_ELEMENT chunk (0x0102):
/// header(8) + lineNumber(4) + comment(4) + ns(4) + name(4) +
/// attributeStart(2) + attributeSize(2) + attributeCount(2) +
/// idIndex(2) + classIndex(2) + styleIndex(2), then the attributes,
/// each 20 bytes: ns, name, rawValue, typed value
/// (size u16, res0 u8, dataType u8, data u32).
fn parse_start_element(chunk: &[u8], strings: &[String]) -> Option<Element> {
    let name_idx = u32_at(chunk, 20)? as usize;
    let name = strings.get(name_idx)?.clone();
    let attr_start = u16_at(chunk, 24)? as usize;
    let attr_size = u16_at(chunk, 26)? as usize;
    let attr_count = u16_at(chunk, 28)? as usize;
    let mut attrs = Vec::new();
    let mut typed = Vec::new();
    for i in 0..attr_count {
        // Attributes are addressed from the start of the attrExt
        // struct (offset 16 in the chunk).
        let aoff = 16 + attr_start + i * attr_size.max(20);
        let aname_idx = u32_at(chunk, aoff + 4)? as usize;
        let aname = strings.get(aname_idx)?.clone();
        let raw = u32_at(chunk, aoff + 8)?;
        let dtype = chunk.get(aoff + 15).copied()?;
        let avalue = u32_at(chunk, aoff + 16)?;
        let value = attr_value(strings, raw, dtype, avalue);
        typed.push((aname.clone(), dtype, avalue));
        attrs.push((aname, value));
    }
    Some(Element { name, attrs, typed })
}

fn end_element_name(chunk: &[u8], strings: &[String]) -> Option<String> {
    let name_idx = u32_at(chunk, 20)? as usize;
    strings.get(name_idx).cloned()
}

fn attr_value(strings: &[String], raw: u32, dtype: u8, data: u32) -> Option<String> {
    if raw != NO_INDEX {
        return strings.get(raw as usize).cloned();
    }
    match dtype {
        TYPE_STRING => strings.get(data as usize).cloned(),
        TYPE_INT_BOOLEAN => Some(if data != 0 { "true" } else { "false" }.to_string()),
        TYPE_INT_DEC => Some((data as i32).to_string()),
        _ => None,
    }
}

/// Parse a RES_STRING_POOL chunk (0x0001), UTF-16 or UTF-8.
fn parse_string_pool(chunk: &[u8]) -> Result<Vec<String>> {
    let err = || AndroidError::Manifest("AXML: bad string pool".into());
    let string_count = u32_at(chunk, 8).ok_or_else(err)? as usize;
    let flags = u32_at(chunk, 16).ok_or_else(err)?;
    let strings_start = u32_at(chunk, 20).ok_or_else(err)? as usize;
    let header_size = u16_at(chunk, 2).unwrap_or(28) as usize;
    let utf8 = flags & 0x100 != 0;

    let mut out = Vec::with_capacity(string_count);
    for i in 0..string_count {
        let rel = u32_at(chunk, header_size + i * 4).ok_or_else(err)? as usize;
        let off = strings_start + rel;
        let s = if utf8 {
            read_pool_string_utf8(chunk, off).ok_or_else(err)?
        } else {
            read_pool_string_utf16(chunk, off).ok_or_else(err)?
        };
        out.push(s);
    }
    Ok(out)
}

fn read_pool_string_utf16(chunk: &[u8], mut off: usize) -> Option<String> {
    // Length in UTF-16 code units; values >= 0x8000 are split across
    // two u16s (high bit set on the first).
    let mut len = u16_at(chunk, off)? as usize;
    off += 2;
    if len & 0x8000 != 0 {
        let lo = u16_at(chunk, off)? as usize;
        off += 2;
        len = ((len & 0x7fff) << 16) | lo;
    }
    let mut units = Vec::with_capacity(len);
    for i in 0..len {
        units.push(u16_at(chunk, off + i * 2)?);
    }
    Some(String::from_utf16_lossy(&units))
}

fn read_pool_string_utf8(chunk: &[u8], mut off: usize) -> Option<String> {
    // Two length prefixes (UTF-16 length, then UTF-8 byte length),
    // each 1–2 bytes with the high bit as continuation marker.
    let read_len = |chunk: &[u8], off: &mut usize| -> Option<usize> {
        let b0 = *chunk.get(*off)? as usize;
        *off += 1;
        if b0 & 0x80 != 0 {
            let b1 = *chunk.get(*off)? as usize;
            *off += 1;
            Some(((b0 & 0x7f) << 8) | b1)
        } else {
            Some(b0)
        }
    };
    let _utf16_len = read_len(chunk, &mut off)?;
    let byte_len = read_len(chunk, &mut off)?;
    let bytes = chunk.get(off..off + byte_len)?;
    Some(String::from_utf8_lossy(bytes).into_owned())
}

// ---------------------------------------------------------------------------
// Text manifest fallback (project fixtures)
// ---------------------------------------------------------------------------

fn parse_text_manifest(
    data: &[u8],
) -> Result<(String, Option<String>, Option<String>, Vec<String>)> {
    let text = String::from_utf8_lossy(data);
    let mut package = None;
    let mut activity = None;
    let mut application = None;
    let mut services = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("package=") {
            package = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("activity=") {
            activity = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("application=") {
            application = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("service=") {
            // `service=<descriptor>` (fork milestone 18), repeatable.
            services.push(rest.trim().to_string());
        }
    }
    Ok((
        package.ok_or_else(|| AndroidError::Manifest("no package=".into()))?,
        activity,
        application,
        services,
    ))
}

fn scan_package_ascii(data: &[u8]) -> Option<String> {
    // Look for patterns like com.xxx.yyy in ASCII bytes.
    let s = String::from_utf8_lossy(data);
    for token in s.split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_') {
        if token.starts_with("com.") && token.matches('.').count() >= 1 && token.len() > 5 {
            return Some(token.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_text_manifest_with_package_and_activity() {
        let manifest = b"package=com.example.app\nactivity=Lcom/example/MainActivity;\n";
        assert_eq!(
            parse_text_manifest(manifest).unwrap(),
            (
                "com.example.app".to_string(),
                Some("Lcom/example/MainActivity;".to_string()),
                None,
                Vec::new()
            )
        );
    }

    #[test]
    fn parse_text_manifest_with_package_only() {
        let manifest = b"package=com.example.app\n";
        assert_eq!(
            parse_text_manifest(manifest).unwrap(),
            ("com.example.app".to_string(), None, None, Vec::new())
        );
    }

    #[test]
    fn parse_text_manifest_without_package_returns_error() {
        let manifest = b"activity=Lcom/example/MainActivity;\n";
        assert!(parse_text_manifest(manifest).is_err());
    }

    #[test]
    fn activity_descriptor_resolution() {
        assert_eq!(
            activity_descriptor("com.example.app", ".MainActivity"),
            "Lcom/example/app/MainActivity;"
        );
        assert_eq!(
            activity_descriptor("com.example.app", "MainActivity"),
            "Lcom/example/app/MainActivity;"
        );
        assert_eq!(
            activity_descriptor("com.example.app", "com.other.Act"),
            "Lcom/other/Act;"
        );
    }
}
