use rust_embed::RustEmbed;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

#[derive(RustEmbed)]
#[folder = "assets/"]
pub struct EmbeddedAssets;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    #[serde(default)]
    icon_definitions: HashMap<String, IconDef>,
    #[serde(default)]
    file_extensions: HashMap<String, String>,
    #[serde(default)]
    file_names: HashMap<String, String>,
    #[serde(default)]
    folder_names: HashMap<String, String>,
    #[serde(default)]
    folder_names_expanded: HashMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IconDef {
    icon_path: String,
}

struct IconIndex {
    definitions: HashMap<String, String>,
    file_extensions: HashMap<String, String>,
    file_names: HashMap<String, String>,
    folder_names: HashMap<String, String>,
    folder_names_expanded: HashMap<String, String>,
}

static ICON_INDEX: OnceLock<IconIndex> = OnceLock::new();

fn icon_index() -> &'static IconIndex {
    ICON_INDEX.get_or_init(|| {
        let bytes = EmbeddedAssets::get("material-icons.json")
            .map(|f| f.data.into_owned())
            .unwrap_or_default();
        let raw: RawManifest = serde_json::from_slice(&bytes).unwrap_or(RawManifest {
            icon_definitions: HashMap::new(),
            file_extensions: HashMap::new(),
            file_names: HashMap::new(),
            folder_names: HashMap::new(),
            folder_names_expanded: HashMap::new(),
        });
        let definitions = raw
            .icon_definitions
            .into_iter()
            .map(|(k, v)| {
                let cleaned = v
                    .icon_path
                    .trim_start_matches("./../icons/")
                    .trim_start_matches("../icons/");
                (k, format!("material_icons/{cleaned}"))
            })
            .collect();
        IconIndex {
            definitions,
            file_extensions: raw.file_extensions,
            file_names: raw.file_names,
            folder_names: raw.folder_names,
            folder_names_expanded: raw.folder_names_expanded,
        }
    })
}

fn lookup_definition(id: &str) -> Option<&'static str> {
    icon_index().definitions.get(id).map(String::as_str)
}

pub fn resolve_file_icon(path: &Path) -> &'static str {
    let idx = icon_index();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let lower_name = file_name.to_lowercase();

    if let Some(id) = idx.file_names.get(&lower_name).or_else(|| idx.file_names.get(file_name))
        && let Some(asset) = lookup_definition(id)
    {
        return asset;
    }

    // Check multi-dot extensions like `.test.ts` or `.d.ts` before single extension.
    let mut search = lower_name.as_str();
    while let Some(dot) = search.find('.') {
        let ext = &search[dot + 1..];
        if let Some(id) = idx.file_extensions.get(ext)
            && let Some(asset) = lookup_definition(id)
        {
            return asset;
        }
        search = ext;
    }

    lookup_definition("file").unwrap_or("material_icons/file.svg")
}

pub fn resolve_folder_icon(name: &str, expanded: bool) -> &'static str {
    let idx = icon_index();
    let lower = name.to_lowercase();
    let map = if expanded {
        &idx.folder_names_expanded
    } else {
        &idx.folder_names
    };
    if let Some(id) = map.get(&lower).or_else(|| map.get(name))
        && let Some(asset) = lookup_definition(id)
    {
        return asset;
    }
    if expanded {
        lookup_definition("folderExpanded").unwrap_or("material_icons/folder-open.svg")
    } else {
        lookup_definition("folder").unwrap_or("material_icons/folder.svg")
    }
}

pub fn ui_icon_path(name: &str) -> String {
    format!("ui_icons/{name}.svg")
}
