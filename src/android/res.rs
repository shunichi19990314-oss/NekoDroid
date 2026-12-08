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

use crate::apkrt::arsc::ResTable;
use crate::apkrt::binxml::{self, XmlElement};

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

    /// Parse the compiled layout XML a layout resource ID points to.
    pub fn layout(&self, id: u32) -> Option<XmlElement> {
        self.xml_file(id)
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
