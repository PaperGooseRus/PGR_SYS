//! Обнаружение инструментов в PATH, известных каталогах и ручных регистрациях.
use crate::{
    path::{directory_candidates, path_key, path_rows, scanner::{file_kind, FileKind},
        tool_key, venv_bin, Resolver},
    tools::catalog,
    workspace::{Profile, Project},
};
use std::{collections::{BTreeMap, HashSet}, env, fs, path::{Path, PathBuf}};

#[derive(Clone, PartialEq)]
pub(crate) struct Input {
    pub project_id: String,
    pub directory: String,
    pub profile: Profile,
}

impl Input {
    pub fn new(project: &Project, index: usize) -> Self {
        Self {
            project_id: project.id.clone(),
            directory: project.directory.clone(),
            profile: project.profiles[index].clone(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Location {
    pub file: PathBuf,
    pub source: &'static str,
    pub kind: Option<FileKind>,
    pub manual: bool,
    pub alias: bool,
}

impl Location {
    pub fn direct(&self) -> bool {
        self.kind == Some(FileKind::Executable) && !self.alias
    }

    pub fn detected(&self) -> bool {
        self.kind.is_some() && !self.alias
    }

    pub fn can_probe(&self) -> bool {
        !self.alias && matches!(self.kind, Some(FileKind::Executable | FileKind::Wrapper))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Tool {
    pub active: Option<PathBuf>,
    pub path_candidate: Option<PathBuf>,
    pub path_candidates: Vec<PathBuf>,
    pub pin_error: Option<String>,
    pub locations: Vec<Location>,
}

impl Tool {
    pub fn found(&self) -> bool {
        self.locations.iter().any(Location::detected)
    }
}

pub(crate) struct Inventory {
    pub tools: BTreeMap<String, Tool>,
    pub profile_error: Option<String>,
    pub issues: Vec<String>,
}

struct Directory {
    dir: PathBuf,
    source: &'static str,
}

fn add_dir(dirs: &mut Vec<Directory>, seen: &mut HashSet<PathBuf>,
    dir: PathBuf, source: &'static str,
) {
    if dir.is_absolute() && seen.insert(path_key(&dir)) {
        dirs.push(Directory { dir, source });
    }
}

fn is_alias(file: &Path) -> bool {
    #[cfg(windows)]
    {
        if let Some(base) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            let alias = base.join("Microsoft").join("WindowsApps");
            if let Some(parent) = file.parent() {
                return same_path(parent, &alias);
            }
        }
    }
    let _ = file;
    false
}

fn add_location(
    tools: &mut Vec<Location>,
    seen: &mut HashSet<PathBuf>,
    file: PathBuf,
    source: &'static str,
    manual: bool,
) {
    if !file.is_absolute() {
        return;
    }
    // Не схлопываем разные команды через symlink/alias: их фактическое
    // поведение может зависеть от имени и каталога запуска.
    let key = if cfg!(windows) {
        PathBuf::from(file.to_string_lossy().replace('/', "\\").to_ascii_lowercase())
    } else {
        file.clone()
    };
    if !seen.insert(key) {
        if manual {
            if let Some(existing) = tools.iter_mut().find(|old| {
                same_path(&old.file, &file)
            }) {
                existing.manual = true;
            }
        }
        return;
    }
    let kind = file_kind(&file);
    tools.push(Location { alias: is_alias(&file), file, source, kind, manual });
}

pub(crate) fn scan(input: &Input) -> Result<Inventory, String> {
    let profile = &input.profile;
    let root = PathBuf::from(input.directory.trim());
    let root_valid = root.is_absolute() && root.is_dir();
    let resolver = if root_valid {
        Resolver::new(&root, profile)
    } else {
        Err("Укажите абсолютную существующую папку проекта для проверки активного PATH.".into())
    };
    let mut dirs = Vec::new();
    let mut seen_dirs = HashSet::new();

    // Сначала каталоги профиля (включая отключённые для просмотра версий).
    if root_valid {
        for row in path_rows(&root, profile) {
            let source = if row.enabled { row.source } else { "Отключённый каталог" };
            add_dir(&mut dirs, &mut seen_dirs, row.dir, source);
        }
    } else {
        if !profile.venv.trim().is_empty() {
            let venv = PathBuf::from(profile.venv.trim());
            if venv.is_absolute() {
                add_dir(&mut dirs, &mut seen_dirs, venv_bin(&venv), "Python venv");
            }
        }
        for entry in &profile.paths {
            let source = if entry.enabled { "Профиль" } else { "Отключённый каталог" };
            add_dir(&mut dirs, &mut seen_dirs, PathBuf::from(entry.directory.trim()), source);
        }
    }

    // Глобальные кандидаты показываются также при отключённом наследовании.
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            add_dir(&mut dirs, &mut seen_dirs, dir, "PATH процесса");
        }
    }
    #[cfg(windows)]
    for dir in crate::path::windows::registered_path_dirs() {
        add_dir(&mut dirs, &mut seen_dirs, dir, "PATH Windows (реестр)");
    }
    for dir in known_dirs() {
        add_dir(&mut dirs, &mut seen_dirs, dir, "Известный каталог установки");
    }

    let mut tools = BTreeMap::new();
    let custom = format!("{}\n{}", profile.tools, profile.requirements.keys().cloned().collect::<Vec<_>>().join("\n"));
    for item in catalog::items(&custom) {
        let key = item.key();
        let mut tool = Tool::default();
        let mut seen = HashSet::new();

        if let Ok(resolver) = &resolver {
            tool.path_candidates = resolver.candidates(&item.command).into_iter()
                .filter(|c| !is_alias(&c.file)).map(|c| c.file).collect();
            tool.path_candidate = tool.path_candidates.first().cloned();
            match resolver.resolve(&item.command) {
                Ok(file) => {
                    tool.active = Some(file.clone());
                    add_location(&mut tool.locations, &mut seen, file,
                        "Активный файл профиля", false);
                }
                Err(error) if profile.pins.contains_key(&key) => tool.pin_error = Some(error),
                Err(_) => {}
            }
        }
        let explicit = PathBuf::from(&item.command);
        if explicit.is_absolute() {
            add_location(&mut tool.locations, &mut seen, explicit, "Абсолютная команда", false);
        }
        if let Some(file) = profile.pins.get(&key) {
            add_location(&mut tool.locations, &mut seen, file.clone(),
                "Закреплённый файл", false);
        }
        if let Some(files) = profile.tool_locations.get(&key) {
            for file in files {
                add_location(&mut tool.locations, &mut seen, file.clone(),
                    "Добавлен вручную", true);
            }
        }
        for dir in &dirs {
            for (file, _) in directory_candidates(&dir.dir, &item.command) {
                add_location(&mut tool.locations, &mut seen, file, dir.source, false);
            }
            #[cfg(windows)]
            if key == "scoop" {
                let script = dir.dir.join("scoop.ps1");
                if script.is_file() { add_location(&mut tool.locations, &mut seen, script, dir.source, false); }
            }
        }
        tools.insert(key, tool);
    }
    let issues = crate::tools::diagnostics::paths(&root, profile, &tools);
    Ok(Inventory { tools, profile_error: resolver.err(), issues })
}

fn children(base: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(base) else { return Vec::new(); };
    entries.filter_map(Result::ok).take(128)
        .map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

#[cfg(windows)]
fn python_registry_dirs() -> Vec<PathBuf> {
    use winreg::{RegKey, enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
        KEY_WOW64_32KEY, KEY_WOW64_64KEY}};
    let mut dirs = Vec::new();
    // PEP 514: Software\Python\<Company>\<Tag>\InstallPath.
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
            let flags = KEY_READ | view;
            let Ok(base) = RegKey::predef(hive).open_subkey_with_flags(r"Software\Python", flags)
                else { continue; };
            for company in base.enum_keys().filter_map(Result::ok).take(64) {
                let Ok(company) = base.open_subkey_with_flags(company, flags) else { continue; };
                for tag in company.enum_keys().filter_map(Result::ok).take(128) {
                    let Ok(install) = company.open_subkey_with_flags(
                        format!(r"{tag}\InstallPath"), flags) else { continue; };
                    if let Ok(directory) = install.get_value::<String, _>("") {
                        let directory = PathBuf::from(directory.trim_matches('"'));
                        dirs.push(directory.join("Scripts"));
                        dirs.push(directory);
                    }
                    if let Ok(executable) = install.get_value::<String, _>("ExecutablePath") {
                        if let Some(parent) = Path::new(executable.trim_matches('"')).parent() {
                            dirs.push(parent.to_owned());
                        }
                    }
                }
            }
        }
    }
    dirs
}

#[cfg(windows)]
fn winget_portable_dirs(base: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for package in children(&base.join("WinGet/Packages")) {
        if package.file_name().is_some_and(|name| name.to_string_lossy().starts_with("BrechtSanders.WinLibs")) {
            dirs.push(package.join("mingw64/bin"));
            dirs.push(package.join("mingw32/bin"));
        }
        dirs.push(package.join("bin"));
        dirs.push(package);
    }
    dirs
}

/// Только известные места размещения SDK; поиск не обходит диск рекурсивно.
fn known_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let rustup = env::var_os("RUSTUP_HOME").map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".rustup")));
    if let Some(root) = rustup {
        dirs.extend(children(&root.join("toolchains")).into_iter().map(|dir| dir.join("bin")));
    }
    if let Some(root) = env::var_os("CARGO_HOME").map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".cargo"))) {
        dirs.push(root.join("bin"));
    }

    if let Some(root) = env::var_os("VCPKG_ROOT") { dirs.push(PathBuf::from(root)); }
    if let Some(root) = env::var_os("UV_TOOL_BIN_DIR") { dirs.push(PathBuf::from(root)); }
    if let Some(root) = env::var_os("JAVA_HOME").map(PathBuf::from) {
        dirs.push(root.join("bin"));
    }
    if let Some(root) = env::var_os("GOPATH").map(PathBuf::from) {
        dirs.push(root.join("bin"));
    }
    if let Some(root) = env::var_os("DOTNET_ROOT").map(PathBuf::from) {
        dirs.push(root);
    }

    #[cfg(windows)]
    {
        dirs.extend(python_registry_dirs());
        if let Some(base) = env::var_os("APPDATA").map(PathBuf::from) {
            dirs.push(base.join("npm"));
            dirs.extend(children(&base.join("uv/python")));
        }
        if let Some(base) = env::var_os("UV_PYTHON_INSTALL_DIR").map(PathBuf::from) {
            dirs.extend(children(&base));
        }
        if let Some(base) = env::var_os("SCOOP").map(PathBuf::from) {
            dirs.push(base.join("shims"));
            dirs.push(base.join("apps/scoop/current/bin"));
        }
        if let Some(base) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(base.join("Microsoft/WinGet/Links"));
            dirs.extend(winget_portable_dirs(&base.join("Microsoft")));
            dirs.push(base.join("Microsoft/WindowsApps"));
            dirs.push(base.join("Programs/Microsoft VS Code/bin"));
            dirs.push(base.join("Programs/Microsoft VS Code Insiders/bin"));
            for python in children(&base.join("Programs/Python")) {
                dirs.push(python.join("Scripts"));
                dirs.push(python);
            }
            // Python/PEP 514, Java, and custom installation targets can also
            // be registered manually without adding them to system PATH.
        }
        for variable in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = env::var_os(variable).map(PathBuf::from) {
                for relative in ["Git/cmd", "Git/bin", "CMake/bin", "LLVM/bin",
                    "nodejs", "dotnet", "Go/bin", "WinGet/Links",
                    "Docker/Docker/resources/bin", "Microsoft VS Code/bin", "Microsoft VS Code Insiders/bin",
                    "doxygen/bin", "Graphviz/bin"] {
                    dirs.push(base.join(relative));
                }
                dirs.extend(winget_portable_dirs(&base));
                for install in children(&base).into_iter().filter(|dir| {
                    dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with("Python"))
                }) {
                    dirs.push(install.join("Scripts"));
                    dirs.push(install);
                }
                // Visual Studio: только точная иерархия каталогов MSVC.
                for year in children(&base.join("Microsoft Visual Studio")) {
                    for edition in children(&year) {
                        for version in children(&edition.join("VC/Tools/MSVC")) {
                            for target in ["Hostx64/x64", "Hostx64/x86", "Hostx64/arm64",
                                "Hostx86/x86"] {
                                dirs.push(version.join("bin").join(target));
                            }
                        }
                    }
                }
                for relative in ["Java", "Microsoft", "Eclipse Adoptium"] {
                    for install in children(&base.join(relative)) {
                        dirs.push(install.join("bin"));
                    }
                }
            }
        }
        if let Some(home) = &home {
            dirs.push(home.join(".bun/bin"));
            dirs.push(home.join(".platformio/penv/Scripts"));
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join("scoop/shims"));
            dirs.push(home.join("scoop/apps/scoop/current/bin"));
        }
        if let Some(root) = env::var_os("SystemDrive") {
            let root = PathBuf::from(format!("{}\\", root.to_string_lossy()));
            for relative in ["msys64", "msys64/ucrt64/bin", "msys64/mingw64/bin",
                "msys64/clang64/bin", "msys64/usr/bin"] {
                dirs.push(root.join(relative));
            }
        }
        if let Some(nvm) = env::var_os("NVM_HOME").map(PathBuf::from) {
            dirs.extend(children(&nvm).into_iter().filter(|dir| {
                dir.file_name().is_some_and(|name| name.to_string_lossy().starts_with('v'))
            }));
        }
    }
    dirs.retain(|dir| dir.is_absolute() && dir.is_dir());
    dirs
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().replace('/', "\\")
            .eq_ignore_ascii_case(&right.to_string_lossy().replace('/', "\\"))
    } else {
        left == right
    }
}

pub(crate) fn register(profile: &mut Profile, name: &str, text: &str) -> Result<(), String> {
    let file = PathBuf::from(text.trim().trim_matches('"'));
    if !file.is_absolute() {
        return Err("Укажите абсолютный путь к исполняемому файлу.".into());
    }
    if !matches!(file_kind(&file), Some(FileKind::Executable | FileKind::Wrapper)) {
        return Err("Файл не найден или его тип не поддерживается.".into());
    }
    let files = profile.tool_locations.entry(tool_key(name)).or_default();
    if files.iter().any(|old| same_path(old, &file)) {
        return Err("Эта версия уже зарегистрирована.".into());
    }
    files.push(file);
    Ok(())
}

pub(crate) fn forget(profile: &mut Profile, name: &str, file: &Path) {
    let key = tool_key(name);
    if let Some(files) = profile.tool_locations.get_mut(&key) {
        files.retain(|old| !same_path(old, file));
        if files.is_empty() {
            profile.tool_locations.remove(&key);
        }
    }
}

pub(crate) fn prioritize_directory(project: &mut Project, index: usize, file: &Path) -> Result<(), String> {
    let dir = file.parent().filter(|dir| dir.is_absolute())
        .ok_or("Не удалось определить каталог инструмента.")?;
    let root = PathBuf::from(project.directory.trim());
    let profile = &mut project.profiles[index];
    let Some(directory) = dir.to_str() else {
        return Err("Каталог не представим как текст.".into());
    };
    use crate::path::PathEntry;
    let existing = profile.paths.iter().position(|entry| {
        let path = PathBuf::from(entry.directory.trim());
        let path = if path.is_absolute() { path } else { root.join(path) };
        same_path(&path, dir)
    });
    let mut entry = existing.map(|pos| profile.paths.remove(pos))
        .unwrap_or_else(|| PathEntry::new(directory));
    entry.enabled = true;
    profile.paths.insert(0, entry);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritizing_existing_profile_directory_does_not_duplicate() {
        let root = env::temp_dir();
        let mut project = Project::new();
        project.directory = root.display().to_string();
        project.profiles[0].paths.push(crate::path::PathEntry::new("sdk/bin"));
        project.profiles[0].paths[0].enabled = false;
        let file = root.join("sdk/bin/compiler");
        prioritize_directory(&mut project, 0, &file).unwrap();
        assert_eq!(project.profiles[0].paths.len(), 1);
        assert!(project.profiles[0].paths[0].enabled);
        assert_eq!(project.profiles[0].paths[0].directory, "sdk/bin");
    }
}

/// Открывает каталог обнаруженного файла без передачи команды оболочке.
pub(crate) fn open_containing_folder(file: &Path) -> Result<(), String> {
    let dir = file.parent().filter(|p|p.is_absolute()&&p.is_dir()).ok_or("Каталог не найден.")?;
    #[cfg(windows)]
    let mut cmd = {
        let root=env::var_os("SystemRoot").map(PathBuf::from).filter(|p|p.is_absolute()).ok_or("Не задан SystemRoot.")?;
        std::process::Command::new(root.join("explorer.exe"))
    };
    #[cfg(target_os="macos")]
    let mut cmd=std::process::Command::new("/usr/bin/open");
    #[cfg(all(not(windows),not(target_os="macos")))]
    let mut cmd=std::process::Command::new("/usr/bin/xdg-open");
    cmd.arg(dir).spawn().map(|_|()).map_err(|e|e.to_string())
}
