use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub origin: String,
    pub comment: String,
    pub installed_at: Option<u64>,
    pub automatic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevacaoPrivilegios {
    Automatica,
    RootDireto,
    Pkexec,
    Doas,
    Sudo,
}

/// Pacotes críticos do sistema que nunca podem ser removidos diretamente.
const CRITICAL_PACKAGES: &[&str] = &["pkg", "AppStream", "xorg", "xfce4"];

pub fn is_critical_package(name: &str) -> bool {
    CRITICAL_PACKAGES
        .iter()
        .any(|&p| p.eq_ignore_ascii_case(name))
}

/// Pacotes ou famílias cuja remoção em cascata merece alerta crítico explícito.
pub fn is_cascade_sensitive_package(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    is_critical_package(name)
        || low.starts_with("nvidia")
        || low.starts_with("xfce")
        || low.starts_with("xorg")
        || low.starts_with("drm-")
        || low.starts_with("mesa-")
        || low == "wayland"
}

#[derive(Clone, Debug, Default)]
pub struct PackageDetails {
    pub name: String,
    pub version: String,
    pub origin: String,
    pub comment: String,
    pub www: String,
    pub maintainer: String,
    pub arch: String,
    pub size: String,
    pub description: String,
    pub categories: Vec<String>,
    pub licenses: Vec<String>,
    /// `(nome, versão)`
    pub depends: Vec<(String, String)>,
    pub required_by: Vec<(String, String)>,
    pub files: Vec<PathBuf>,
    pub lib_share_paths: Vec<String>,
    pub installed: bool,
    pub automatic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManPageRef {
    pub title: String,
    pub section: String,
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct PackageSearchIndex {
    /// `pacote -> dependências diretas (%dn)`
    pub deps: HashMap<String, Vec<String>>,
    /// `pacote -> ficheiros/executáveis instalados (%Fp)`
    pub files: HashMap<String, Vec<String>>,
    /// `pacote -> bibliotecas partilhadas fornecidas (%b)`
    pub provides_libs: HashMap<String, Vec<String>>,
}

impl PackageSearchIndex {
    pub fn match_hint(&self, pkg_name: &str, query_lower: &str) -> Option<String> {
        if query_lower.len() < 2 {
            return None;
        }

        if let Some(paths) = self.files.get(pkg_name) {
            // 1. Prioridade máxima: executáveis em /bin/, /sbin/ ou /libexec/ cujo nome corresponde
            if let Some(p) = paths.iter().find(|p| {
                let low = p.to_ascii_lowercase();
                let is_exec_dir =
                    low.contains("/bin/") || low.contains("/sbin/") || low.contains("/libexec/");
                let basename = Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.to_ascii_lowercase())
                    .unwrap_or_default();
                is_exec_dir && basename.contains(query_lower)
            }) {
                return Some(format!("[bin: {p}]"));
            }

            // 2. Qualquer ficheiro cujo nome base ou caminho completo corresponda
            if let Some(p) = paths.iter().find(|p| {
                Path::new(p)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().contains(query_lower))
            }) {
                return Some(format!("[ficheiro: {p}]"));
            }

            if let Some(p) = paths
                .iter()
                .find(|p| p.to_ascii_lowercase().contains(query_lower))
            {
                return Some(format!("[ficheiro: {p}]"));
            }
        }

        if let Some(deps) = self.deps.get(pkg_name) {
            if let Some(dep) = deps
                .iter()
                .find(|d| d.to_ascii_lowercase().contains(query_lower))
            {
                return Some(format!("[dep: {dep}]"));
            }
        }

        if let Some(libs) = self.provides_libs.get(pkg_name) {
            if let Some(lib) = libs
                .iter()
                .find(|l| l.to_ascii_lowercase().contains(query_lower))
            {
                return Some(format!("[lib: {lib}]"));
            }
        }

        None
    }
}

#[derive(Debug)]
pub enum PkgError {
    Io {
        program: String,
        source: std::io::Error,
    },
    Failed {
        program: String,
        args: Vec<String>,
        status: Option<i32>,
        stderr: String,
    },
    AuthCancelled,
    NotAuthorized,
    Refused,
    InvalidName(String),
}

impl fmt::Display for PkgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PkgError::Io { program, source } => write!(f, "{program}: {source}"),
            PkgError::Failed {
                program,
                args,
                status,
                stderr,
            } => {
                let code = status
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".to_string());
                let stderr = stderr.trim();
                if stderr.is_empty() {
                    write!(f, "{program} {} (exit {code})", args.join(" "))
                } else {
                    write!(f, "{program} {} (exit {code}): {stderr}", args.join(" "))
                }
            }
            PkgError::AuthCancelled => write!(f, "authentication was cancelled"),
            PkgError::NotAuthorized => write!(f, "not authorized to run pkg as root"),
            PkgError::Refused => write!(f, "operation refused: protected package"),
            PkgError::InvalidName(name) => write!(f, "invalid package name: {name}"),
        }
    }
}

impl std::error::Error for PkgError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PkgError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

pub type PkgResult<T> = Result<T, PkgError>;

const FMT: &str = "%n\t%v\t%o\t%c";
const FMT_INSTALLED: &str = "%n\t%v\t%o\t%c\t%t\t%a";

pub fn validate_package_name(name: &str) -> PkgResult<()> {
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '@'));
    if !valid {
        return Err(PkgError::InvalidName(name.to_string()));
    }
    Ok(())
}

fn strip_pkg_version_suffix(raw_name_ver: &str) -> String {
    let trimmed = raw_name_ver.trim();
    if let Some((base, ver)) = trimmed.rsplit_once('-') {
        if ver.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return base.to_string();
        }
    }
    trimmed.to_string()
}

pub(crate) fn parse_pkg_lines(stdout: &str) -> Vec<Package> {
    let mut packages = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 3 {
            packages.push(Package {
                name: parts[0].to_string(),
                version: parts[1].to_string(),
                origin: parts[2].to_string(),
                comment: parts.get(3).map(|s| s.to_string()).unwrap_or_default(),
                installed_at: parts.get(4).and_then(|s| s.trim().parse::<u64>().ok()),
                automatic: parts.get(5).is_some_and(|s| s.trim() == "1"),
            });
        }
    }
    packages
}

pub(crate) fn parse_upgrades(stdout: &str, installed: &HashMap<String, Package>) -> Vec<Package> {
    let mut in_section = false;
    let mut result = Vec::new();

    for line in stdout.lines() {
        if line.contains("to be UPGRADED") {
            in_section = true;
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            in_section = false;
            continue;
        }
        if !in_section || line.trim().is_empty() {
            continue;
        }
        if let Some((name, rest)) = line.trim().split_once(": ") {
            let version_part = rest.split(" [").next().unwrap_or(rest).trim();
            let version = if let Some(idx) = version_part.find(" -> ") {
                &version_part[idx + 4..]
            } else {
                version_part
            }
            .trim()
            .to_string();
            let (origin, comment, automatic) = installed
                .get(name)
                .map(|p| (p.origin.clone(), p.comment.clone(), p.automatic))
                .unwrap_or_default();
            result.push(Package {
                name: name.to_string(),
                version,
                origin,
                comment,
                installed_at: None,
                automatic,
            });
        }
    }
    result
}

pub fn list_installed_packages() -> PkgResult<Vec<Package>> {
    let mut pkgs = parse_pkg_lines(&run_query_lenient(&["query", FMT_INSTALLED], &[])?);
    pkgs.sort_by(|a, b| {
        b.installed_at
            .cmp(&a.installed_at)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(pkgs)
}

pub fn list_installed_names() -> PkgResult<HashSet<String>> {
    let stdout = run_query_lenient(&["query", "%n"], &[])?;
    Ok(stdout
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect())
}

pub fn list_available_packages() -> PkgResult<Vec<Package>> {
    Ok(parse_pkg_lines(&run_query_lenient(
        &["rquery", "-U", FMT],
        &[],
    )?))
}

pub fn list_upgrades() -> PkgResult<Vec<Package>> {
    let stdout = run_query_lenient(&["upgrade", "-n", "-U"], &[("LC_ALL", "C")])?;
    let installed: HashMap<String, Package> = list_installed_packages()?
        .into_iter()
        .map(|p| (p.name.clone(), p))
        .collect();
    Ok(parse_upgrades(&stdout, &installed))
}

pub fn list_orphan_packages() -> PkgResult<Vec<Package>> {
    let stdout = run_query_lenient(&["query", "-e", "%a == 1 && %#r == 0", FMT_INSTALLED], &[])?;
    Ok(parse_pkg_lines(&stdout)
        .into_iter()
        .filter(|p| !is_critical_package(&p.name))
        .collect())
}

pub fn list_package_files(name: &str) -> PkgResult<Vec<PathBuf>> {
    validate_package_name(name)?;
    let stdout = run_query_lenient(&["info", "-l", name], &[])?;
    Ok(stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.starts_with('/'))
        .map(PathBuf::from)
        .collect())
}

pub(crate) fn parse_pkg_pair_lines(stdout: &str) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for line in stdout.lines() {
        let Some((pkg, val)) = line.split_once('\t') else {
            continue;
        };
        let pkg = pkg.trim();
        let val = val.trim();
        if pkg.is_empty() || val.is_empty() || val == "(null)" {
            continue;
        }
        let lista = map.entry(pkg.to_string()).or_default();
        if !lista.iter().any(|x| x == val) {
            lista.push(val.to_string());
        }
    }
    map
}

pub(crate) fn parse_pkg_info_la(stdout: &str) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let mut current_pkg: Option<String> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) && trimmed.ends_with(':') {
            let raw = trimmed.trim_end_matches(':');
            current_pkg = Some(strip_pkg_version_suffix(raw));
        } else if trimmed.starts_with('/') {
            if let Some(pkg) = &current_pkg {
                let lista = map.entry(pkg.clone()).or_default();
                if !lista.iter().any(|x| x == trimmed) {
                    lista.push(trimmed.to_string());
                }
            }
        }
    }
    map
}

fn is_exec_path(path: &str) -> bool {
    path.contains("/bin/") || path.contains("/sbin/") || path.contains("/libexec/")
}

pub fn build_installed_search_index() -> PackageSearchIndex {
    let deps = run_query_lenient(&["query", "-a", "%n\t%dn"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();
    let provides_libs = run_query_lenient(&["query", "-a", "%n\t%b"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();

    let mut files = run_query_lenient(&["query", "-a", "%n\t%Fp"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();

    if files.is_empty() {
        files = run_query_lenient(&["query", "-a", "%n\t%Fn"], &[])
            .map(|s| parse_pkg_pair_lines(&s))
            .unwrap_or_default();
    }
    if files.is_empty() {
        files = run_query_lenient(&["info", "-la"], &[])
            .map(|s| parse_pkg_info_la(&s))
            .unwrap_or_default();
    }

    for paths in files.values_mut() {
        paths.sort_by_key(|p| !is_exec_path(p));
    }

    PackageSearchIndex {
        deps,
        files,
        provides_libs,
    }
}

/// Obtém o mapa completo `<pacote> -> <caminhos instalados>` diretamente do estado real do `pkg`.
pub fn list_all_installed_files() -> PkgResult<HashMap<String, Vec<PathBuf>>> {
    let mut files = run_query_lenient(&["query", "-a", "%n\t%Fp"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();

    if files.is_empty() {
        files = run_query_lenient(&["query", "-a", "%n\t%Fn"], &[])
            .map(|s| parse_pkg_pair_lines(&s))
            .unwrap_or_default();
    }
    if files.is_empty() {
        files = parse_pkg_info_la(&run_query_lenient(&["info", "-la"], &[])?);
    }

    Ok(files
        .into_iter()
        .map(|(pkg, paths)| (pkg, paths.into_iter().map(PathBuf::from).collect()))
        .collect())
}

pub fn build_available_search_index() -> PackageSearchIndex {
    let deps = run_query_lenient(&["rquery", "-U", "%n\t%dn"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();
    let provides_libs = run_query_lenient(&["rquery", "-U", "%n\t%b"], &[])
        .map(|s| parse_pkg_pair_lines(&s))
        .unwrap_or_default();

    PackageSearchIndex {
        deps,
        files: HashMap::new(),
        provides_libs,
    }
}

fn insert_preferred_provide(hits: &mut HashMap<String, String>, pkg: &str, raw_path: &str) {
    let path = raw_path.trim();
    if path.is_empty() {
        return;
    }
    let formatted = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    match hits.get_mut(pkg) {
        Some(existing) => {
            if is_exec_path(&formatted) && !is_exec_path(existing) {
                *existing = formatted;
            }
        }
        None => {
            hits.insert(pkg.to_string(), formatted);
        }
    }
}

pub(crate) fn parse_provides_output(stdout: &str) -> HashMap<String, String> {
    let mut hits = HashMap::new();
    let mut current_pkg: Option<String> = None;
    let mut in_filename = false;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            current_pkg = None;
            in_filename = false;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Name") {
            in_filename = false;
            if let Some((_, val)) = rest.split_once(':') {
                current_pkg = Some(strip_pkg_version_suffix(val));
            }
        } else if let Some(rest) = trimmed.strip_prefix("Filename") {
            if let (Some(pkg), Some((_, file))) = (&current_pkg, rest.split_once(':')) {
                in_filename = true;
                insert_preferred_provide(&mut hits, pkg, file);
            }
        } else if in_filename
            && line.starts_with(char::is_whitespace)
            && !trimmed.contains(':')
        {
            if let Some(pkg) = &current_pkg {
                insert_preferred_provide(&mut hits, pkg, trimmed);
            }
        } else {
            in_filename = false;
        }
    }
    hits
}

/// Consulta opcional ao plugin `pkg-provides` (se instalado) para pacotes remotos ainda não instalados.
pub fn search_provides_packages(pattern: &str) -> HashMap<String, String> {
    let clean = pattern.trim();
    if clean.len() < 2
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '/'))
    {
        return HashMap::new();
    }
    let program = pkg_bin();
    let Ok(output) = run_output(&program, &["provides", clean], &[("LC_ALL", "C")]) else {
        return HashMap::new();
    };
    if !output.status.success() {
        return HashMap::new();
    }
    parse_provides_output(&String::from_utf8_lossy(&output.stdout))
}

/// Pesquisa direta nos diretórios de executáveis do sistema e resolve o pacote dono via `pkg which -q`.
pub fn search_installed_binaries(pattern: &str) -> HashMap<String, String> {
    let clean = pattern.trim().to_ascii_lowercase();
    if clean.len() < 2
        || !clean
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
    {
        return HashMap::new();
    }

    let mut dirs: Vec<PathBuf> = vec![
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
        PathBuf::from("/usr/local/libexec"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/usr/sbin"),
    ];
    if let Some(path_env) = env::var_os("PATH") {
        for p in env::split_paths(&path_env) {
            if !dirs.iter().any(|d| d == &p) {
                dirs.push(p);
            }
        }
    }

    let mut matched_paths: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.contains(&clean) {
                let p = entry.path();
                if p.is_file() {
                    matched_paths.push(p);
                    if matched_paths.len() >= 20 {
                        break;
                    }
                }
            }
        }
        if matched_paths.len() >= 20 {
            break;
        }
    }

    let mut hits = HashMap::new();
    let program = pkg_bin();
    for path in matched_paths {
        let path_str = path.to_string_lossy().into_owned();
        let Ok(output) = run_output(&program, &["which", "-q", &path_str], &[("LC_ALL", "C")]) else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let owner = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if owner.is_empty() || owner.contains("not found") {
            continue;
        }
        let pkg = strip_pkg_version_suffix(&owner);
        hits.entry(pkg).or_insert(path_str);
    }

    hits
}

/// Constrói o fecho transitivo (BFS) de todos os dependentes reversos a partir do mapa `pacote -> dependentes`.
pub(crate) fn compute_transitive_reverse_deps(
    root: &str,
    rev_graph: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut result: Vec<String> = Vec::new();
    visited.insert(root.to_string());
    queue.push_back(root.to_string());

    while let Some(curr) = queue.pop_front() {
        if let Some(dependents) = rev_graph.get(&curr) {
            for dep in dependents {
                if visited.insert(dep.clone()) {
                    result.push(dep.clone());
                    queue.push_back(dep.clone());
                }
            }
        }
    }
    result.sort();
    result
}

/// Calcula todos os pacotes que `pkg delete` removerá em cascata ao desinstalar `name` (sem precisar de root).
pub fn collect_cascade_removal_impact(name: &str) -> PkgResult<Vec<(String, bool)>> {
    validate_package_name(name)?;
    let stdout = run_query_lenient(&["query", "-a", "%n\t%rn"], &[])?;
    let rev_graph = parse_pkg_pair_lines(&stdout);
    let affected = compute_transitive_reverse_deps(name, &rev_graph);
    Ok(affected
        .into_iter()
        .map(|pkg| {
            let sens = is_cascade_sensitive_package(&pkg);
            (pkg, sens)
        })
        .collect())
}

fn pkg_bin() -> PathBuf {
    if let Some(value) = env::var_os("PKGUI_PKG_BIN") {
        return PathBuf::from(value);
    }
    for candidate in ["/usr/sbin/pkg", "/usr/local/sbin/pkg", "/usr/bin/pkg"] {
        let path = Path::new(candidate);
        if path.is_file() {
            return path.to_path_buf();
        }
    }
    PathBuf::from("pkg")
}

fn pkexec_bin() -> PathBuf {
    if let Some(value) = env::var_os("PKGUI_PKEXEC_BIN") {
        return PathBuf::from(value);
    }
    for candidate in ["/usr/local/bin/pkexec", "/usr/bin/pkexec"] {
        let path = Path::new(candidate);
        if path.is_file() {
            return path.to_path_buf();
        }
    }
    PathBuf::from("pkexec")
}

fn exists_in_path(bin: &str) -> bool {
    env::var_os("PATH")
        .map(|paths| env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
        .unwrap_or(false)
}

pub fn resolve_elevation_program(elevacao: ElevacaoPrivilegios) -> Option<PathBuf> {
    if unsafe { libc::geteuid() } == 0 {
        return None;
    }
    match elevacao {
        ElevacaoPrivilegios::RootDireto => None,
        ElevacaoPrivilegios::Pkexec => Some(pkexec_bin()),
        ElevacaoPrivilegios::Doas => Some(PathBuf::from("doas")),
        ElevacaoPrivilegios::Sudo => Some(PathBuf::from("sudo")),
        ElevacaoPrivilegios::Automatica => {
            if env::var_os("PKGUI_PKEXEC_BIN").is_some() || exists_in_path("pkexec") {
                Some(pkexec_bin())
            } else if exists_in_path("doas") {
                Some(PathBuf::from("doas"))
            } else if exists_in_path("sudo") {
                Some(PathBuf::from("sudo"))
            } else {
                Some(pkexec_bin())
            }
        }
    }
}

fn run_output(program: &Path, args: &[&str], envs: &[(&str, &str)]) -> PkgResult<Output> {
    let mut command = Command::new(program);
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().map_err(|source| PkgError::Io {
        program: program.display().to_string(),
        source,
    })
}

fn run_query(args: &[&str], envs: &[(&str, &str)]) -> PkgResult<String> {
    let program = pkg_bin();
    let output = run_output(&program, args, envs)?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if output.status.success() {
        return Ok(stdout);
    }

    if stdout.is_empty() && stderr.is_empty() {
        return Ok(String::new());
    }

    Err(PkgError::Failed {
        program: program.display().to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        status: output.status.code(),
        stderr,
    })
}

fn run_query_lenient(args: &[&str], envs: &[(&str, &str)]) -> PkgResult<String> {
    let program = pkg_bin();
    let output = run_output(&program, args, envs)?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() || !stdout.is_empty() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        return Ok(String::new());
    }
    Err(PkgError::Failed {
        program: program.display().to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        status: output.status.code(),
        stderr,
    })
}

fn run_privileged_with(args: &[&str], elevacao: ElevacaoPrivilegios) -> PkgResult<String> {
    let pkg = pkg_bin();
    let output = match resolve_elevation_program(elevacao) {
        Some(elev) => {
            let mut command = Command::new(&elev);
            command.arg(&pkg).args(args);
            let out = command.output().map_err(|source| PkgError::Io {
                program: elev.display().to_string(),
                source,
            })?;
            if !out.status.success() {
                return match out.status.code() {
                    Some(126) => Err(PkgError::AuthCancelled),
                    Some(127) => Err(PkgError::NotAuthorized),
                    status => Err(PkgError::Failed {
                        program: format!("{} {}", elev.display(), pkg.display()),
                        args: args.iter().map(|a| a.to_string()).collect(),
                        status,
                        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
                    }),
                };
            }
            out
        }
        None => {
            let out = run_output(&pkg, args, &[])?;
            if !out.status.success() {
                return Err(PkgError::Failed {
                    program: pkg.display().to_string(),
                    args: args.iter().map(|a| a.to_string()).collect(),
                    status: out.status.code(),
                    stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
                });
            }
            out
        }
    };

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn refresh_repositories_with(elevacao: ElevacaoPrivilegios) -> PkgResult<()> {
    run_privileged_with(&["update"], elevacao).map(|_| ())
}

pub fn refresh_repositories() -> PkgResult<()> {
    refresh_repositories_with(ElevacaoPrivilegios::Automatica)
}

pub fn upgrade_all_packages_with(
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    if dry_run {
        run_privileged_with(&["upgrade", "-n"], elevacao)
    } else {
        run_privileged_with(&["upgrade", "-y"], elevacao)
    }
}

pub fn upgrade_all_packages() -> PkgResult<()> {
    upgrade_all_packages_with(false, ElevacaoPrivilegios::Automatica).map(|_| ())
}

pub fn upgrade_package_with(
    name: &str,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    validate_package_name(name)?;
    if dry_run {
        run_privileged_with(&["upgrade", "-n", name], elevacao)
    } else {
        run_privileged_with(&["upgrade", "-y", name], elevacao)
    }
}

pub fn install_package_with(
    name: &str,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    validate_package_name(name)?;
    if dry_run {
        run_privileged_with(&["install", "-n", name], elevacao)
    } else {
        run_privileged_with(&["install", "-y", name], elevacao)
    }
}

pub fn install_package(name: &str) -> PkgResult<()> {
    install_package_with(name, false, ElevacaoPrivilegios::Automatica).map(|_| ())
}

pub fn remove_package_with(
    name: &str,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    validate_package_name(name)?;
    if is_critical_package(name) {
        return Err(PkgError::Refused);
    }
    if dry_run {
        run_privileged_with(&["delete", "-n", name], elevacao)
    } else {
        run_privileged_with(&["delete", "-y", name], elevacao)
    }
}

pub fn remove_package(name: &str) -> PkgResult<()> {
    remove_package_with(name, false, ElevacaoPrivilegios::Automatica).map(|_| ())
}

pub fn remove_packages_with(
    names: &[String],
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    let safe: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !is_critical_package(name))
        .collect();
    if safe.is_empty() {
        return Err(PkgError::Refused);
    }
    let mut args = vec!["delete", if dry_run { "-n" } else { "-y" }];
    args.extend(safe);
    run_privileged_with(&args, elevacao)
}

pub fn remove_packages(names: &[String]) -> PkgResult<()> {
    remove_packages_with(names, false, ElevacaoPrivilegios::Automatica).map(|_| ())
}

pub fn reinstall_package_with(
    name: &str,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    validate_package_name(name)?;
    if dry_run {
        run_privileged_with(&["install", "-f", "-n", name], elevacao)
    } else {
        run_privileged_with(&["install", "-f", "-y", name], elevacao)
    }
}

pub fn reinstall_package(name: &str) -> PkgResult<()> {
    reinstall_package_with(name, false, ElevacaoPrivilegios::Automatica).map(|_| ())
}

/// Altera a flag `automatic` de um pacote instalado (`pkg set -y -A 0` para Manual, `1` para Auto).
pub fn set_package_automatic_with(
    name: &str,
    automatic: bool,
    dry_run: bool,
    elevacao: ElevacaoPrivilegios,
) -> PkgResult<String> {
    validate_package_name(name)?;
    let flag = if automatic { "1" } else { "0" };
    if dry_run {
        Ok(format!("pkg set -y -A {flag} {name}"))
    } else {
        run_privileged_with(&["set", "-y", "-A", flag, name], elevacao)
    }
}

fn query_lines(local: bool, fmt: &str, name: &str) -> PkgResult<Vec<String>> {
    let args: Vec<&str> = if local {
        vec!["query", fmt, name]
    } else {
        vec!["rquery", "-U", fmt, name]
    };
    let stdout = run_query_lenient(&args, &[])?;
    Ok(stdout.lines().map(|line| line.to_string()).collect())
}

fn pairs(lines: Vec<String>) -> Vec<(String, String)> {
    lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut it = line.splitn(2, '\t');
            let name = it.next().unwrap_or("").trim().to_string();
            let version = it.next().unwrap_or("").trim().to_string();
            (name, version)
        })
        .collect()
}

fn non_empty(lines: Vec<String>) -> Vec<String> {
    lines
        .into_iter()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect()
}

pub fn package_details(name: &str, installed: bool) -> PkgResult<PackageDetails> {
    validate_package_name(name)?;
    const SCALAR_LOCAL: &str = "%n\t%v\t%o\t%c\t%w\t%m\t%q\t%sh\t%a";
    const SCALAR_REMOTE: &str = "%n\t%v\t%o\t%c\t%w\t%m\t%q\t%sh";

    let mut local = installed;
    let mut scalar = query_lines(
        local,
        if local { SCALAR_LOCAL } else { SCALAR_REMOTE },
        name,
    )?;
    if scalar.is_empty() && local {
        local = false;
        scalar = query_lines(false, SCALAR_REMOTE, name)?;
    }

    let mut details = PackageDetails {
        name: name.to_string(),
        installed: local,
        ..Default::default()
    };

    if let Some(line) = scalar.first() {
        let parts: Vec<&str> = line.split('\t').collect();
        let value = |index: usize| {
            parts
                .get(index)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        if !value(0).is_empty() {
            details.name = value(0);
        }
        details.version = value(1);
        details.origin = value(2);
        details.comment = value(3);
        details.www = value(4);
        details.maintainer = value(5);
        details.arch = value(6);
        details.size = value(7);
        details.automatic = local && value(8) == "1";
    }

    details.description = query_lines(local, "%e", name)
        .unwrap_or_default()
        .join("\n")
        .trim()
        .to_string();
    details.categories = non_empty(query_lines(local, "%C", name).unwrap_or_default());
    details.licenses = non_empty(query_lines(local, "%L", name).unwrap_or_default());
    details.depends = pairs(query_lines(local, "%dn\t%dv", name).unwrap_or_default());
    details.required_by = pairs(query_lines(local, "%rn\t%rv", name).unwrap_or_default());

    if local {
        details.files = list_package_files(name).unwrap_or_default();
        details.lib_share_paths = details
            .files
            .iter()
            .filter(|p| {
                let s = p.to_string_lossy();
                s.starts_with("/usr/local/lib") || s.starts_with("/usr/local/share")
            })
            .map(|p| p.display().to_string())
            .collect();
    }

    Ok(details)
}

fn strip_man_compression(file_name: &str) -> &str {
    for ext in [".gz", ".bz2", ".xz", ".zst", ".lzma"] {
        if let Some(stripped) = file_name.strip_suffix(ext) {
            return stripped;
        }
    }
    file_name
}

fn man_section_priority(section: &str) -> u8 {
    match section {
        "1" => 0,
        "8" => 1,
        "5" => 2,
        "7" => 3,
        "6" => 4,
        "4" => 5,
        "2" => 6,
        "3" => 7,
        "9" => 8,
        _ => 9,
    }
}

/// Extrai as páginas de manual (`man`) pertencentes aos ficheiros de um pacote instalado.
pub fn extract_package_man_pages(files: &[PathBuf]) -> Vec<ManPageRef> {
    let mut pages: Vec<ManPageRef> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    // Dá prioridade aos caminhos padrão (/man/man<sec>/...) antes de subpastas localizadas (/man/de/man<sec>/...)
    let mut sorted_files: Vec<&PathBuf> = files.iter().collect();
    sorted_files.sort_by_key(|p| {
        let s = p.to_string_lossy();
        let is_standard = s.contains("/share/man/man") || s.contains("/man/man");
        (!is_standard, s.len())
    });

    for path in sorted_files {
        let Some(parent_name) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        else {
            continue;
        };
        let Some(dir_sec) = parent_name.strip_prefix("man") else {
            continue;
        };
        if dir_sec.is_empty() || !dir_sec.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let Some(raw_file) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let uncompressed = strip_man_compression(raw_file);
        let suffix = format!(".{dir_sec}");
        let (name, section) = if let Some(base) = uncompressed.strip_suffix(&suffix) {
            (base.to_string(), dir_sec.to_string())
        } else if let Some((base, sec)) = uncompressed.rsplit_once('.') {
            (base.to_string(), sec.to_string())
        } else {
            (uncompressed.to_string(), dir_sec.to_string())
        };
        if name.is_empty() {
            continue;
        }
        let key = (name.clone(), section.clone());
        if seen.insert(key) {
            pages.push(ManPageRef {
                title: format!("{name}({section})"),
                section,
                name,
                path: path.clone(),
            });
        }
    }

    pages.sort_by(|a, b| {
        man_section_priority(&a.section)
            .cmp(&man_section_priority(&b.section))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.section.cmp(&b.section))
    });
    pages
}

/// Remove sequências ANSI e sobreposições `\x08` (negrito/sublinhado do `nroff`/`mandoc`).
pub fn clean_man_output(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut empty_run = 0usize;

    for raw_line in raw.lines() {
        let mut line_chars: Vec<char> = Vec::with_capacity(raw_line.len());
        let mut chars = raw_line.chars().peekable();

        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    while let Some(seq) = chars.next() {
                        if ('@'..='~').contains(&seq) {
                            break;
                        }
                    }
                }
                continue;
            }
            if c == '\x08' {
                line_chars.pop();
                continue;
            }
            if c == '\r' {
                continue;
            }
            line_chars.push(c);
        }

        let cleaned: String = line_chars.into_iter().collect();
        let trimmed_end = cleaned.trim_end();
        if trimmed_end.is_empty() {
            empty_run += 1;
            if empty_run <= 2 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            empty_run = 0;
            out.push_str(trimmed_end);
            out.push('\n');
        }
    }

    out.trim_end().to_string()
}

fn run_man_env(program: &str, args: &[&str]) -> PkgResult<Output> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("PAGER", "cat")
        .env("MANPAGER", "cat")
        .env("MANWIDTH", "84")
        .env("GROFF_NO_SGR", "1")
        .env("LC_ALL", "C.UTF-8");
    cmd.output().map_err(|source| PkgError::Io {
        program: program.to_string(),
        source,
    })
}

/// Lê e formata uma página `man` instalada a partir do caminho do ficheiro no disco.
pub fn read_man_page_by_path(path: &Path) -> PkgResult<String> {
    let path_str = path.to_string_lossy();
    if let Ok(out) = run_man_env("man", &["-P", "cat", path_str.as_ref()]) {
        if out.status.success() {
            let text = clean_man_output(&String::from_utf8_lossy(&out.stdout));
            if !text.is_empty() {
                return Ok(text);
            }
        }
    }

    let out = run_man_env("mandoc", &["-T", "utf8", "-O", "width=84", path_str.as_ref()])?;
    if out.status.success() {
        let text = clean_man_output(&String::from_utf8_lossy(&out.stdout));
        if !text.is_empty() {
            return Ok(text);
        }
    }

    Err(PkgError::Failed {
        program: "man".to_string(),
        args: vec![path_str.into_owned()],
        status: out.status.code(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

fn parse_man_query(raw: &str) -> Option<(Option<String>, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Aceita "uname(1)" ou "1 uname" ou "uname"
    let (section, name) = if let Some(inner) = trimmed.strip_suffix(')') {
        if let Some((n, s)) = inner.rsplit_once('(') {
            (Some(s.trim().to_string()), n.trim().to_string())
        } else {
            (None, trimmed.to_string())
        }
    } else if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let sec = first.trim();
        let cmd = rest.trim();
        if !sec.is_empty()
            && !cmd.is_empty()
            && sec.len() <= 4
            && sec.chars().all(|c| c.is_ascii_alphanumeric())
        {
            (Some(sec.to_string()), cmd.to_string())
        } else {
            (None, trimmed.to_string())
        }
    } else {
        (None, trimmed.to_string())
    };

    let valid_token = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | ':'))
    };
    if !valid_token(&name) {
        return None;
    }
    if let Some(sec) = &section {
        if !valid_token(sec) {
            return None;
        }
    }
    Some((section, name))
}

/// Consulta exclusivamente manuais já instalados no sistema local (`man -P cat`).
pub fn read_local_man_command(query: &str) -> Result<(String, String), String> {
    let Some((section, name)) = parse_man_query(query) else {
        return Err(crate::i18n::tr_fmt(
            "Invalid manual query: '{query}'",
            &[("{query}", query.trim())],
        ));
    };

    let title = match &section {
        Some(sec) => format!("{name}({sec})"),
        None => name.clone(),
    };

    let mut args = vec!["-P", "cat"];
    if let Some(sec) = &section {
        args.push(sec.as_str());
    }
    args.push(name.as_str());

    match run_man_env("man", &args) {
        Ok(out) if out.status.success() => {
            let text = clean_man_output(&String::from_utf8_lossy(&out.stdout));
            if !text.is_empty() {
                return Ok((title, text));
            }
        }
        Ok(_) => {}
        Err(e) => return Err(e.to_string()),
    }

    let mut hint = crate::i18n::tr_fmt(
        "No local manual page installed for '{title}'.",
        &[("{title}", &title)],
    );
    if let Ok(apropos) = run_man_env("apropos", &["-s", "1,8,5", name.as_str()]) {
        if apropos.status.success() {
            let matches: Vec<&str> = std::str::from_utf8(&apropos.stdout)
                .unwrap_or_default()
                .lines()
                .take(8)
                .collect();
            if !matches.is_empty() {
                hint.push_str("\n\n");
                hint.push_str(&crate::i18n::tr("Related local manual entries:"));
                hint.push('\n');
                for line in matches {
                    hint.push_str("  ");
                    hint.push_str(line);
                    hint.push('\n');
                }
            }
        }
    }

    Err(hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_query_output_and_automatic_flag() {
        let packages = parse_pkg_lines(
            "pkg\t1.21.3\tports-mgmt/pkg\tPackage manager\t1730000000\t0\n\
             mpc\t1.3.1\tmath/mpc\tLibrary of complex numbers\t1730000100\t1\n",
        );
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "pkg");
        assert!(!packages[0].automatic);
        assert_eq!(packages[1].name, "mpc");
        assert!(packages[1].automatic);
    }

    #[test]
    fn critical_packages_are_case_insensitive() {
        assert!(is_critical_package("pkg"));
        assert!(is_critical_package("XFCE4"));
        assert!(!is_critical_package("nano"));
        assert!(is_cascade_sensitive_package("nvidia-driver"));
        assert!(is_cascade_sensitive_package("xfce4-mpc-plugin"));
    }

    #[test]
    fn search_index_finds_binary_and_dependency() {
        let files = parse_pkg_pair_lines(
            "wireplumber\t/usr/local/share/doc/wireplumber/README\n\
             wireplumber\t/usr/local/bin/wpctl\n",
        );
        let deps = parse_pkg_pair_lines("wireplumber\tpipewire\nwireplumber\tglib\n");
        let idx = PackageSearchIndex {
            deps,
            files,
            provides_libs: HashMap::new(),
        };
        assert_eq!(
            idx.match_hint("wireplumber", "wpctl").as_deref(),
            Some("[bin: /usr/local/bin/wpctl]")
        );
        assert_eq!(
            idx.match_hint("wireplumber", "pipewire").as_deref(),
            Some("[dep: pipewire]")
        );
    }

    #[test]
    fn parses_pkg_provides_with_continuation_lines_and_prefers_bin() {
        let out = "\
Name    : wireplumber-0.5.6
Desc    : Session manager
Repo    : FreeBSD
Filename: usr/local/share/bash-completion/completions/wpctl
          usr/local/bin/wpctl
          usr/local/share/man/man1/wpctl.1.gz
";
        let hits = parse_provides_output(out);
        assert_eq!(
            hits.get("wireplumber").map(String::as_str),
            Some("/usr/local/bin/wpctl")
        );
    }

    #[test]
    fn parses_pkg_info_la_fallback() {
        let out = "\
wireplumber-0.5.6:
\t/usr/local/bin/wpctl
\t/usr/local/bin/wireplumber
xfce4-mpc-plugin-0.5.3_1:
\t/usr/local/lib/xfce4/panel/plugins/libmpc.so
";
        let map = parse_pkg_info_la(out);
        assert_eq!(
            map.get("wireplumber").map(Vec::as_slice),
            Some(&[
                "/usr/local/bin/wpctl".to_string(),
                "/usr/local/bin/wireplumber".to_string()
            ][..])
        );
        assert!(map.contains_key("xfce4-mpc-plugin"));
    }

    #[test]
    fn computes_transitive_cascade_reverse_deps() {
        let rev = parse_pkg_pair_lines(
            "mpc\tgcc14\n\
             mpc\txfce4-mpc-plugin\n\
             gcc14\tnvidia-driver\n",
        );
        let impact = compute_transitive_reverse_deps("mpc", &rev);
        assert_eq!(
            impact,
            vec![
                "gcc14".to_string(),
                "nvidia-driver".to_string(),
                "xfce4-mpc-plugin".to_string()
            ]
        );
    }

    #[test]
    fn remote_query_format_excludes_local_only_keys() {
        assert!(!FMT.contains("%a"));
        assert!(!FMT.contains("%t"));
        let remote_scalar = "%n\t%v\t%o\t%c\t%w\t%m\t%q\t%sh";
        assert!(!remote_scalar.contains("%a"));
        assert!(!remote_scalar.contains("%t"));
    }

    #[test]
    fn extracts_and_sorts_package_man_pages() {
        let files = vec![
            PathBuf::from("/usr/local/bin/wpctl"),
            PathBuf::from("/usr/local/share/man/man5/wireplumber.conf.5.gz"),
            PathBuf::from("/usr/local/share/man/man1/wpctl.1.gz"),
            PathBuf::from("/usr/local/share/man/man1/wireplumber.1.gz"),
        ];
        let pages = extract_package_man_pages(&files);
        let titles: Vec<&str> = pages.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["wireplumber(1)", "wpctl(1)", "wireplumber.conf(5)"]
        );
    }

    #[test]
    fn cleans_nroff_overstrikes_and_ansi_sequences() {
        let raw = "\x1b[1mN\x08NA\x08AM\x08ME\x08E\x1b[0m\n     _\x08u_\x08n_\x08a_\x08m_\x08e — print system name\n\n\n\n";
        assert_eq!(clean_man_output(raw), "NAME\n     uname — print system name");
    }

    #[test]
    fn parses_man_query_formats() {
        assert_eq!(parse_man_query("uname"), Some((None, "uname".to_string())));
        assert_eq!(
            parse_man_query("uname(1)"),
            Some((Some("1".to_string()), "uname".to_string()))
        );
        assert_eq!(
            parse_man_query("8 pkg"),
            Some((Some("8".to_string()), "pkg".to_string()))
        );
        assert_eq!(parse_man_query("bad;cmd"), None);
    }
}
