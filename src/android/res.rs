//! Resource access for the HLE runner (fork milestone 7).
//!
//! Ordinary APKs keep their strings and layouts outside the DEX:
//! `resources.arsc` maps resource IDs (`0x7f…`) to typed values, and
//! compiled layouts live as binary AXML under `res/layout/…`. The
//! crate already has parsers for both — `apkrt::arsc::ResTable` and
//! `apkrt::binxml::parse_axml`, written for the upstream apkrt
//! player — so the HLE runner reuses them instead of growing a
//! second, divergent implementation.
//!
//! Scope, deliberately narrow (what layout inflation needs):
//! - ID → (type name, entry name) and ID → string value, following
//!   reference chains (`@string/…` in a layout resolves to text).
//! - ID → layout file path → compiled layout bytes → element tree.
//! Configuration selection is the apkrt parser's "default phone"
//! scoring (no language / no night mode preferred).

use std::collections::HashMap;

use crate::apkrt::arsc::{EntryValue, ResTable};
use crate::apkrt::binxml::{self, ResValue, XmlElement};

/// A parsed style bag (fork milestone 17): the entries of a
/// `Complex` resource — a style's attribute → value map plus its
/// declared parent style ID (0 when the bag declares none, in
/// which case the dotted-name rule supplies the parent; see
/// [`Resources::style_parent`]).
#[derive(Debug, Clone)]
pub struct StyleBag {
    pub parent: u32,
    pub entries: Vec<(u32, ResValue)>,
}

#[derive(Debug)]
pub struct Resources {
    table: ResTable,
    /// Raw bytes of the APK's `res/**.xml` entries, keyed by zip
    /// entry name (e.g. `res/layout/main.xml`) — the paths the
    /// resource table refers to for file-backed entries.
    files: HashMap<String, Vec<u8>>,
}

impl Resources {
    /// Build from the APK's `resources.arsc` bytes and its compiled
    /// resource files. `None` when the APK has no resource table
    /// (hand-built fixtures, dex-only APKs).
    pub fn new(arsc: Option<&[u8]>, files: HashMap<String, Vec<u8>>) -> Option<Resources> {
        let table = ResTable::parse(arsc?).ok()?;
        Some(Resources { table, files })
    }

    /// String value of a resource ID, following `@string` reference
    /// chains. Non-string values are formatted the way the apkrt
    /// player formats them (booleans, dimensions, colors, …).
    pub fn string(&self, id: u32) -> Option<String> {
        self.table.string(id)
    }

    /// The entries of a `<string-array>` resource (fork milestone
    /// 15): what `Resources.getStringArray(int)` returns. Empty when
    /// the ID is not a string-array entry.
    pub fn string_array(&self, id: u32) -> Vec<String> {
        self.table.string_array(id)
    }

    /// (type name, entry name) of a resource ID, e.g.
    /// `("layout", "main")` — what `R.layout.main` refers to.
    pub fn name_of(&self, id: u32) -> Option<(&str, &str)> {
        self.table.name_of(id)
    }

    /// Resource ID for a (type name, entry name) pair, e.g.
    /// `id_of("id", "title")` — the value `R.id.title` holds.
    pub fn id_of(&self, type_name: &str, key: &str) -> Option<u32> {
        self.table.id_of(type_name, key)
    }

    /// The style bag a style resource ID holds (fork milestone
    /// 17), from the best-matching configuration. `None` when the
    /// ID is not a bag entry (a simple value, or unknown).
    /// The raw table entry for an ID, cloned (fork milestone
    /// 17: `Resources.getValue` needs the uninterpreted value).
    pub fn entry_value(&self, id: u32) -> Option<EntryValue> {
        self.table.entry(id).cloned()
    }

    pub fn style_bag(&self, id: u32) -> Option<StyleBag> {
        match self.table.entry(id)? {
            EntryValue::Complex { parent, map } => Some(StyleBag {
                parent: *parent,
                entries: map.clone(),
            }),
            EntryValue::Simple(_) => None,
        }
    }

    /// A style's parent style ID (fork milestone 17): the bag's
    /// declared parent when it has one; otherwise the implicit
    /// parent the Android build tools imply from the dotted style
    /// name (`Theme.AppCompat.Light` → `Theme.AppCompat`), looked
    /// up in the same table. 0 when there is no parent.
    pub fn style_parent(&self, id: u32) -> u32 {
        if let Some(bag) = self.style_bag(id) {
            if bag.parent != 0 {
                return bag.parent;
            }
        }
        let Some((ty, name)) = self.name_of(id) else {
            return 0;
        };
        if ty != "style" {
            return 0;
        }
        let Some(dot) = name.rfind('.') else {
            return 0;
        };
        self.id_of("style", &name[..dot]).unwrap_or(0)
    }

    /// The style IDs of a style's full ancestry (fork milestone
    /// 17), the style itself first, then its parent, grandparent,
    /// … following declared and implicit parents. Cycle-safe: a
    /// style that (transitively) parents itself stops the walk.
    pub fn style_chain(&self, id: u32) -> Vec<u32> {
        let mut chain = Vec::new();
        let mut cur = id;
        while cur != 0 && !chain.contains(&cur) {
            chain.push(cur);
            cur = self.style_parent(cur);
        }
        chain
    }

    /// Follow a value's reference chain (`@color/…` pointing at
    /// another entry) to the concrete value it names.
    pub fn resolve_value(&self, v: ResValue) -> ResValue {
        self.table.resolve(v)
    }

    /// The string-pool string at `idx` — the payload of a
    /// `TYPE_STRING` value.
    pub fn pool_string(&self, idx: u32) -> Option<String> {
        self.table.values.get(idx as usize).cloned()
    }

    /// Format any resource value the way `Resources.getString`
    /// would surface it (strings from the pool, other types via
    /// the table's formatter).
    pub fn value_string(&self, v: ResValue) -> Option<String> {
        let v = self.resolve_value(v);
        if v.ty == binxml::TYPE_STRING {
            self.pool_string(v.data)
        } else {
            Some(crate::apkrt::arsc::format_value(v))
        }
    }

    /// Parse the compiled layout XML a layout resource ID points to.
    pub fn layout(&self, id: u32) -> Option<XmlElement> {
        self.xml_file(id)
    }

    /// The compiled XML tree any file-backed resource ID points
    /// to (fork milestone 17): layouts for inflation, but also
    /// the documents `Resources.getLayout` / `getXml` hand to an
    /// `XmlResourceParser`.
    pub fn xml(&self, id: u32) -> Option<XmlElement> {
        self.xml_file(id)
    }

    /// The APK-relative file path a file-backed resource ID
    /// points to, if any (fork milestone 17: drawable inflation
    /// decides BitmapDrawable-vs-XML from this).
    pub fn file_path(&self, id: u32) -> Option<String> {
        self.table.file_path(id, false)
    }

    /// Parse the compiled menu XML a menu resource ID points to
    /// (fork milestone 16). Menu resources are file-backed table
    /// entries exactly like layouts, so the same path resolution
    /// serves both; the element tree is then walked by the menu
    /// inflater in the HLE host.
    pub fn menu(&self, id: u32) -> Option<XmlElement> {
        self.xml_file(id)
    }

    /// The compiled XML element tree a file-backed resource ID
    /// (layout, menu, …) points to.
    fn xml_file(&self, id: u32) -> Option<XmlElement> {
        let path = self.table.file_path(id, false)?;
        let bytes = self.files.get(&path)?;
        binxml::parse_axml(bytes).ok()
    }
}
