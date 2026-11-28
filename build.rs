use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn unescape_po(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn extract_quoted(s: &str) -> Option<&str> {
    let trimmed = s.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        Some(&trimmed[1..trimmed.len() - 1])
    } else {
        None
    }
}

struct ParsedPo {
    language: Option<String>,
    language_name: Option<String>,
    entries: Vec<(String, String)>,
}

fn parse_po_file(content: &str) -> ParsedPo {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Field {
        None,
        MsgId,
        MsgStr,
    }

    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut field = Field::None;
    let mut cur_id = String::new();
    let mut cur_str = String::new();
    let mut has_entry = false;

    let flush = |pairs: &mut Vec<(String, String)>,
                 has_entry: &mut bool,
                 cur_id: &mut String,
                 cur_str: &mut String| {
        if *has_entry {
            pairs.push((std::mem::take(cur_id), std::mem::take(cur_str)));
            *has_entry = false;
        } else {
            cur_id.clear();
            cur_str.clear();
        }
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            if line.is_empty() {
                flush(&mut pairs, &mut has_entry, &mut cur_id, &mut cur_str);
                field = Field::None;
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("msgid ") {
            flush(&mut pairs, &mut has_entry, &mut cur_id, &mut cur_str);
            has_entry = true;
            field = Field::MsgId;
            if let Some(q) = extract_quoted(rest) {
                cur_id.push_str(&unescape_po(q));
            }
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            field = Field::MsgStr;
            if let Some(q) = extract_quoted(rest) {
                cur_str.push_str(&unescape_po(q));
            }
        } else if let Some(q) = extract_quoted(line) {
            let decoded = unescape_po(q);
            match field {
                Field::MsgId => cur_id.push_str(&decoded),
                Field::MsgStr => cur_str.push_str(&decoded),
                Field::None => {}
            }
        }
    }
    flush(&mut pairs, &mut has_entry, &mut cur_id, &mut cur_str);

    let mut language = None;
    let mut language_name = None;
    let mut entries = Vec::new();

    for (id, val) in pairs {
        if id.is_empty() {
            for hline in val.lines() {
                if let Some(v) = hline.strip_prefix("Language:") {
                    let clean = v.trim();
                    if !clean.is_empty() {
                        language = Some(clean.to_string());
                    }
                } else if let Some(v) = hline.strip_prefix("X-Language-Name:") {
                    let clean = v.trim();
                    if !clean.is_empty() {
                        language_name = Some(clean.to_string());
                    }
                }
            }
        } else if !val.is_empty() {
            entries.push((id, val));
        }
    }

    ParsedPo {
        language,
        language_name,
        entries,
    }
}

fn default_display_name(code: &str) -> &str {
    match code {
        "en_US" | "en" => "English (US)",
        "en_GB" => "English (UK)",
        "pt_PT" | "pt" => "Português (Portugal)",
        "pt_BR" => "Português (Brasil)",
        "de" | "de_DE" => "Deutsch",
        "es" | "es_ES" => "Español",
        "fr" | "fr_FR" => "Français",
        "it" | "it_IT" => "Italiano",
        "pl" | "pl_PL" => "Polski",
        "nl" | "nl_NL" => "Nederlands",
        "ru" | "ru_RU" => "Русский",
        "uk" | "uk_UA" => "Українська",
        "ja" | "ja_JP" => "日本語",
        "zh_CN" => "简体中文",
        "zh_TW" => "繁體中文",
        "ko" | "ko_KR" => "한국어",
        "sv" | "sv_SE" => "Svenska",
        "cs" | "cs_CZ" => "Čeština",
        "tr" | "tr_TR" => "Türkçe",
        _ => code,
    }
}

fn bcp47_code(gettext_code: &str) -> String {
    gettext_code.replace('_', "-")
}

fn discover_po_files(po_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    if let Ok(read) = fs::read_dir(po_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("po") {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    found.insert(stem.to_string(), path);
                }
            }
        }
    }

    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    let linguas_path = po_dir.join("LINGUAS");
    if let Ok(linguas) = fs::read_to_string(&linguas_path) {
        println!("cargo:rerun-if-changed={}", linguas_path.display());
        for line in linguas.lines() {
            let trimmed = line.split('#').next().unwrap_or("").trim();
            for token in trimmed.split_whitespace() {
                if let Some(path) = found.get(token) {
                    if seen.insert(token.to_string()) {
                        ordered.push((token.to_string(), path.clone()));
                    }
                }
            }
        }
    }

    for (code, path) in found {
        if seen.insert(code.clone()) {
            ordered.push((code, path));
        }
    }
    ordered
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let po_dir = manifest_dir.join("po");
    println!("cargo:rerun-if-changed={}", po_dir.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let generated_path = out_dir.join("generated_po.rs");

    let po_files = discover_po_files(&po_dir);
    let msgfmt_available = Command::new("msgfmt")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let locale_out_root = out_dir.join("locale");

    let mut codegen = String::from(
        "pub struct PoCatalogEntry {\n\
         \x20   pub code: &'static str,\n\
         \x20   pub gettext_code: &'static str,\n\
         \x20   pub display_name: &'static str,\n\
         \x20   pub entries: &'static [(&'static str, &'static str)],\n\
         }\n\n\
         pub static GENERATED_PO_CATALOGS: &[PoCatalogEntry] = &[\n",
    );

    let mut compiled_any_mo = false;
    for (stem, po_path) in po_files {
        println!("cargo:rerun-if-changed={}", po_path.display());
        let content = fs::read_to_string(&po_path).unwrap_or_default();
        let parsed = parse_po_file(&content);
        let gettext_code = parsed.language.unwrap_or_else(|| stem.clone());
        let bcp = bcp47_code(&gettext_code);
        let display = parsed
            .language_name
            .unwrap_or_else(|| default_display_name(&gettext_code).to_string());

        codegen.push_str("    PoCatalogEntry {\n");
        codegen.push_str(&format!("        code: {bcp:?},\n"));
        codegen.push_str(&format!("        gettext_code: {gettext_code:?},\n"));
        codegen.push_str(&format!("        display_name: {display:?},\n"));
        codegen.push_str("        entries: &[\n");
        for (k, v) in &parsed.entries {
            codegen.push_str(&format!("            ({k:?}, {v:?}),\n"));
        }
        codegen.push_str("        ],\n");
        codegen.push_str("    },\n");

        if msgfmt_available {
            let mo_dir = locale_out_root.join(&gettext_code).join("LC_MESSAGES");
            if fs::create_dir_all(&mo_dir).is_ok() {
                let mo_path = mo_dir.join("pkgui.mo");
                if let Ok(status) = Command::new("msgfmt")
                    .arg("-o")
                    .arg(&mo_path)
                    .arg(&po_path)
                    .status()
                {
                    if status.success() {
                        compiled_any_mo = true;
                    }
                }
            }
        }
    }

    codegen.push_str("];\n");
    fs::write(&generated_path, codegen).expect("failed to write generated_po.rs");

    if compiled_any_mo {
        println!(
            "cargo:rustc-env=PKGUI_BUILD_LOCALEDIR={}",
            locale_out_root.display()
        );
    }
}
