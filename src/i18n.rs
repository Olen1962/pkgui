use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use gettextrs::{bind_textdomain_codeset, bindtextdomain, setlocale, textdomain, LocaleCategory};

pub const DOMAIN: &str = "pkgui";

include!(concat!(env!("OUT_DIR"), "/generated_po.rs"));

struct RuntimeCatalog {
    code: String,
    gettext_code: String,
    display_name: String,
    entries: HashMap<String, String>,
}

static CATALOGS: OnceLock<RwLock<Vec<RuntimeCatalog>>> = OnceLock::new();
static ORIGINAL_LANGUAGE: OnceLock<Option<OsString>> = OnceLock::new();
static ACTIVE_LOCALE: RwLock<Option<Locale>> = RwLock::new(None);

/// Identificador de idioma descoberto nos catálogos GNU gettext em `po/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locale(usize);

impl Locale {
    pub fn all() -> Vec<Locale> {
        let len = catalogs_lock().read().map(|g| g.len()).unwrap_or(0);
        (0..len).map(Locale).collect()
    }

    pub fn code(self) -> String {
        catalogs_lock()
            .read()
            .ok()
            .and_then(|g| g.get(self.0).map(|c| c.code.clone()))
            .unwrap_or_else(|| "en-US".to_string())
    }

    pub fn gettext_code(self) -> String {
        catalogs_lock()
            .read()
            .ok()
            .and_then(|g| g.get(self.0).map(|c| c.gettext_code.clone()))
            .unwrap_or_else(|| "en_US".to_string())
    }

    pub fn display_name(self) -> String {
        catalogs_lock()
            .read()
            .ok()
            .and_then(|g| g.get(self.0).map(|c| c.display_name.clone()))
            .unwrap_or_else(|| "English (US)".to_string())
    }

    pub fn from_code(value: &str) -> Option<Self> {
        let normalized = value
            .trim()
            .split(['.', '@'])
            .next()
            .unwrap_or_default()
            .replace('-', "_")
            .to_ascii_lowercase();
        if normalized.is_empty() {
            return None;
        }

        let cats = catalogs_lock().read().ok()?;

        // 1. Correspondência exata (ex.: en_us, pt_pt, pt_br, de)
        if let Some((idx, _)) = cats
            .iter()
            .enumerate()
            .find(|(_, c)| c.gettext_code.to_ascii_lowercase() == normalized)
        {
            return Some(Locale(idx));
        }

        // 2. Código só de língua (ex.: "pt" -> "pt_PT", "en" -> "en_US")
        if !normalized.contains('_') {
            if let Some((idx, _)) = cats.iter().enumerate().find(|(_, c)| {
                let g = c.gettext_code.to_ascii_lowercase();
                g.split('_').next() == Some(normalized.as_str())
            }) {
                return Some(Locale(idx));
            }
        } else if let Some(lang_only) = normalized.split('_').next() {
            // 3. Código com região (ex.: "de_DE" -> catálogo genérico "de"), sem confundir pt_BR com pt_PT
            if let Some((idx, _)) = cats
                .iter()
                .enumerate()
                .find(|(_, c)| c.gettext_code.to_ascii_lowercase() == lang_only)
            {
                return Some(Locale(idx));
            }
        }

        None
    }
}

pub fn available_locales() -> Vec<Locale> {
    Locale::all()
}

/// Reanalisa a pasta `po/` em runtime para detetar novos ficheiros `.po` adicionados.
pub fn refresh_po_catalogs() {
    if let Ok(mut guard) = catalogs_lock().write() {
        merge_runtime_po_dirs(&mut guard);
    }
}

fn catalogs_lock() -> &'static RwLock<Vec<RuntimeCatalog>> {
    CATALOGS.get_or_init(|| RwLock::new(build_catalogs()))
}

fn build_catalogs() -> Vec<RuntimeCatalog> {
    let mut list: Vec<RuntimeCatalog> = GENERATED_PO_CATALOGS
        .iter()
        .map(|cat| {
            let mut entries = HashMap::with_capacity(cat.entries.len());
            for &(k, v) in cat.entries {
                entries.insert(k.to_string(), v.to_string());
            }
            RuntimeCatalog {
                code: cat.code.to_string(),
                gettext_code: cat.gettext_code.to_string(),
                display_name: cat.display_name.to_string(),
                entries,
            }
        })
        .collect();

    merge_runtime_po_dirs(&mut list);
    list
}

fn merge_runtime_po_dirs(list: &mut Vec<RuntimeCatalog>) {
    // Suporte adicional em runtime para ficheiros *.po colocados em po/ junto ao binário ou em PKGUI_PODIR
    for dir in runtime_po_dirs() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("po"))
            .collect();
        paths.sort();

        for path in paths {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let parsed = parse_po_runtime(&content);
            let gettext_code = parsed.language.unwrap_or_else(|| stem.to_string());
            let bcp_code = gettext_code.replace('_', "-");
            let display_name = parsed
                .language_name
                .unwrap_or_else(|| fallback_display_name(&gettext_code).to_string());

            if let Some(existing) = list
                .iter_mut()
                .find(|c| c.gettext_code.eq_ignore_ascii_case(&gettext_code))
            {
                if !parsed.entries.is_empty() {
                    for (k, v) in parsed.entries {
                        existing.entries.insert(k, v);
                    }
                }
                if display_name != gettext_code {
                    existing.display_name = display_name;
                }
            } else {
                list.push(RuntimeCatalog {
                    code: bcp_code,
                    gettext_code,
                    display_name,
                    entries: parsed.entries.into_iter().collect(),
                });
            }
        }
    }
}

fn runtime_po_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = env::var_os("PKGUI_PODIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Ok(cwd) = env::current_dir() {
        dirs.push(cwd.join("po"));
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("po"));
            dirs.push(parent.join("../share/pkgui/po"));
        }
    }
    dirs
}

struct ParsedPoRuntime {
    language: Option<String>,
    language_name: Option<String>,
    entries: Vec<(String, String)>,
}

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

fn parse_po_runtime(content: &str) -> ParsedPoRuntime {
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

    ParsedPoRuntime {
        language,
        language_name,
        entries,
    }
}

fn fallback_display_name(code: &str) -> &str {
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

fn detect_system_locale() -> Locale {
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = env::var(var) {
            for part in val.split(':') {
                if let Some(loc) = Locale::from_code(part) {
                    return loc;
                }
            }
        }
    }
    Locale::from_code("en_US").unwrap_or(Locale(0))
}

pub fn effective_locale() -> Locale {
    if let Ok(guard) = ACTIVE_LOCALE.read() {
        if let Some(loc) = *guard {
            return loc;
        }
    }
    detect_system_locale()
}

/// Inicializa o GNU gettext e o estado interno de tradução antes de arrancar threads gráficas.
pub fn init() {
    let _ = catalogs_lock();
    ORIGINAL_LANGUAGE.get_or_init(|| env::var_os("LANGUAGE"));
    if let Ok(mut guard) = ACTIVE_LOCALE.write() {
        *guard = None;
    }

    let _ = setlocale(LocaleCategory::LcAll, "");

    let dir = locale_dir();
    let _ = bindtextdomain(DOMAIN, &dir);
    let _ = bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = textdomain(DOMAIN);
}

pub fn set_locale(locale: Option<Locale>) {
    if let Ok(mut guard) = ACTIVE_LOCALE.write() {
        *guard = locale;
    }
    match locale {
        Some(locale) => env::set_var("LANGUAGE", locale.gettext_code()),
        None => match ORIGINAL_LANGUAGE.get().and_then(|value| value.clone()) {
            Some(value) => env::set_var("LANGUAGE", value),
            None => env::remove_var("LANGUAGE"),
        },
    }

    let dir = locale_dir();
    let _ = bindtextdomain(DOMAIN, "/");
    let _ = bindtextdomain(DOMAIN, &dir);
    let _ = bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = textdomain(DOMAIN);
}

fn lookup_po(locale: Locale, msgid: &str) -> String {
    catalogs_lock()
        .read()
        .ok()
        .and_then(|g| g.get(locale.0).and_then(|c| c.entries.get(msgid).cloned()))
        .unwrap_or_else(|| msgid.to_string())
}

/// Traduz `msgid` a partir dos catálogos `.mo` (gettext) ou diretamente dos ficheiros `po/*.po`.
pub fn tr(msgid: &str) -> String {
    let loc = effective_locale();
    if let Ok(guard) = catalogs_lock().read() {
        if let Some(cat) = guard.get(loc.0) {
            if let Some(translated) = cat.entries.get(msgid) {
                return translated.clone();
            }
        }
    }
    if loc.gettext_code() != "en_US" {
        let mo = gettextrs::gettext(msgid);
        if mo != msgid {
            return mo;
        }
    }
    msgid.to_string()
}

/// Traduz `msgid` e substitui placeholders `{chave}`.
pub fn tr_fmt(msgid: &str, args: &[(&str, &str)]) -> String {
    interpolate(tr(msgid), args)
}

pub fn interpolate(template: String, args: &[(&str, &str)]) -> String {
    args.iter()
        .fold(template, |text, (key, value)| text.replace(key, value))
}

fn locale_dir() -> PathBuf {
    fn try_dir(dir: &Path) -> Option<PathBuf> {
        if dir.is_dir() && has_catalog(dir) {
            return Some(dir.to_path_buf());
        }
        None
    }

    if let Some(dir) = env::var_os("PKGUI_LOCALEDIR") {
        if let Some(path) = try_dir(&PathBuf::from(dir)) {
            return path;
        }
    }

    let installed = option_env!("PKGUI_INSTALL_LOCALEDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/local/share/locale"));

    if let Some(path) = try_dir(&installed) {
        return path;
    }

    if let Some(build_dir) = option_env!("PKGUI_BUILD_LOCALEDIR") {
        if let Some(path) = try_dir(&PathBuf::from(build_dir)) {
            return path;
        }
    }

    installed
}

fn has_catalog(dir: &Path) -> bool {
    Locale::all().iter().any(|locale| {
        dir.join(locale.gettext_code())
            .join("LC_MESSAGES")
            .join(format!("{DOMAIN}.mo"))
            .is_file()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locale_variants() {
        let pt = Locale::from_code("pt_PT").expect("pt_PT");
        let pt_br = Locale::from_code("pt_BR").expect("pt_BR");
        let en = Locale::from_code("en_US").expect("en_US");
        let de = Locale::from_code("de").expect("de");
        let pl = Locale::from_code("pl").expect("pl");
        let ru = Locale::from_code("ru").expect("ru");
        let uk = Locale::from_code("uk").expect("uk");
        let nl = Locale::from_code("nl").expect("nl");
        let cs = Locale::from_code("cs").expect("cs");
        let ja = Locale::from_code("ja").expect("ja");
        let zh_cn = Locale::from_code("zh_CN").expect("zh_CN");
        let zh_tw = Locale::from_code("zh_TW").expect("zh_TW");
        let ko = Locale::from_code("ko").expect("ko");

        assert_eq!(Locale::from_code("pt-PT"), Some(pt));
        assert_eq!(Locale::from_code("pt_PT.UTF-8"), Some(pt));
        assert_eq!(Locale::from_code("pt-BR"), Some(pt_br));
        assert_eq!(Locale::from_code("en_US"), Some(en));
        assert_eq!(Locale::from_code("de_DE@euro"), Some(de));
        assert_eq!(Locale::from_code("pl"), Some(pl));
        assert_eq!(Locale::from_code("ru_RU.UTF-8"), Some(ru));
        assert_eq!(Locale::from_code("uk_UA.UTF-8"), Some(uk));
        assert_eq!(Locale::from_code("nl_NL"), Some(nl));
        assert_eq!(Locale::from_code("cs_CZ"), Some(cs));
        assert_eq!(Locale::from_code("ja_JP.UTF-8"), Some(ja));
        assert_eq!(Locale::from_code("zh-Hans"), None);
        assert_eq!(Locale::from_code("zh-CN"), Some(zh_cn));
        assert_eq!(Locale::from_code("zh-TW"), Some(zh_tw));
        assert_eq!(Locale::from_code("ko_KR.UTF-8"), Some(ko));
        assert_eq!(Locale::from_code("C"), None);
        assert_eq!(Locale::from_code("xx_XX"), None);
    }

    #[test]
    fn locale_codes_round_trip() {
        for locale in Locale::all() {
            assert_eq!(Locale::from_code(&locale.code()), Some(locale));
            assert_eq!(Locale::from_code(&locale.gettext_code()), Some(locale));
        }
    }

    #[test]
    fn interpolates_named_placeholders() {
        let text = interpolate(
            "Package {name} has {count} files".to_string(),
            &[("{name}", "pkg"), ("{count}", "3")],
        );
        assert_eq!(text, "Package pkg has 3 files");
    }

    #[test]
    fn po_catalogs_cover_all_locales() {
        let keys = [
            "Installed",
            "Available",
            "Updates",
            "Orphans",
            "Install",
            "Remove",
            "Mark Manual",
            "Preferences",
            "Quit",
            "Cascade removal warning!",
        ];
        assert!(Locale::all().len() >= 16);
        for locale in Locale::all() {
            for key in keys {
                assert!(
                    !lookup_po(locale, key).trim().is_empty(),
                    "missing translation for {key} in {}",
                    locale.code()
                );
            }
        }
        let pt = Locale::from_code("pt_PT").unwrap();
        let de = Locale::from_code("de").unwrap();
        let pl = Locale::from_code("pl").unwrap();
        let ru = Locale::from_code("ru").unwrap();
        let ja = Locale::from_code("ja").unwrap();
        let ko = Locale::from_code("ko").unwrap();
        assert_eq!(lookup_po(pt, "Mark Manual"), "Retirar Automatização");
        assert_eq!(lookup_po(de, "Install"), "Installieren");
        assert_eq!(lookup_po(pl, "Quit"), "Zakończ");
        assert_eq!(lookup_po(ru, "Quit"), "Выход");
        assert_eq!(lookup_po(ja, "Quit"), "終了");
        assert_eq!(lookup_po(ko, "Quit"), "종료");
    }
}
