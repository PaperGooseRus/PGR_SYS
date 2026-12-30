use crate::workspace::Profile;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

pub(crate) mod layout;
pub(crate) mod scanner;

#[cfg(windows)]
pub(crate) mod windows;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PathEntry {
    pub directory: String,
    pub enabled: bool,
}

impl PathEntry {
    pub fn new(directory: &str) -> Self {
        Self {
            directory: directory.into(),
            enabled: true,
        }
    }
}

impl Default for PathEntry {
    fn default() -> Self {
        Self::new("")
    }
}

pub(crate) struct PathRow {
    pub dir: PathBuf,
    pub source: &'static str,
    pub enabled: bool,
}

pub(crate) struct Candidate {
    pub file: PathBuf,
    pub source: &'static str,
    pub wrapper: bool,
}

pub(crate) fn venv_bin(venv: &Path) -> PathBuf {
    venv.join(if cfg!(windows) { "Scripts" } else { "bin" })
}

pub(crate) fn path_rows(root: &Path, profile: &Profile) -> Vec<PathRow> {
    let mut rows = Vec::new();

    if !profile.venv.trim().is_empty() {
        rows.push(PathRow {
            dir: venv_bin(&root.join(profile.venv.trim())),
            source: "Python venv",
            enabled: true,
        });
    }

    rows.extend(profile.paths.iter().filter_map(|entry| {
        let value = entry.directory.trim();
        if value.is_empty() {
            return None;
        }
        Some(PathRow {
            dir: root.join(value),
            source: "Профиль",
            enabled: entry.enabled,
        })
    }));

    if !profile.isolated_path {
        if let Some(inherited) = env::var_os("PATH") {
            rows.extend(env::split_paths(&inherited).map(|dir| PathRow {
                enabled: dir.is_absolute(),
                dir,
                source: "Унаследован от Dev Workspace",
            }));
        }
    }

    rows
}

pub(crate) fn path_key(path: &Path) -> PathBuf {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_ascii_lowercase())
    } else {
        path
    }
}

pub(crate) fn tool_key(name: &str) -> String {
    let name = name.trim();
    if cfg!(windows) {
        let lower = name.to_ascii_lowercase();
        lower.strip_suffix(".exe").unwrap_or(&lower).to_owned()
    } else {
        name.to_owned()
    }
}

pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.chars().any(|ch| {
            matches!(ch, '/' | '\\' | ':' | '"') || ch.is_control()
        })
}

pub(crate) fn executable(file: &Path) -> bool {
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }

    #[cfg(windows)]
    {
        file.extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }

    #[cfg(not(any(unix, windows)))]
    {
        true
    }
}

/// Кандидаты одного имени непосредственно в одном каталоге, без запуска.
pub(crate) fn directory_candidates(dir: &Path, name: &str) -> Vec<(PathBuf, bool)> {
    if !plain_name(name) {
        return Vec::new();
    }
    let filenames = if cfg!(windows) {
        match Path::new(name).extension().and_then(OsStr::to_str) {
            None => vec![
                (format!("{name}.exe"), false),
                (format!("{name}.cmd"), true),
                (format!("{name}.bat"), true),
            ],
            Some(ext) if ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat") => {
                vec![(name.to_owned(), true)]
            }
            _ => vec![(name.to_owned(), false)],
        }
    } else {
        vec![(name.to_owned(), false)]
    };
    filenames.into_iter().filter_map(|(filename, wrapper)| {
        let file = dir.join(filename);
        let available = if wrapper { file.is_file() } else { executable(&file) };
        available.then_some((file, wrapper))
    }).collect()
}

pub(crate) struct Resolver {
    rows: Vec<PathRow>,
    path: OsString,
    pins: BTreeMap<String, PathBuf>,
}

impl Resolver {
    pub fn new(root: &Path, profile: &Profile) -> Result<Self, String> {
        let rows = path_rows(root, profile);
        if !rows.iter().any(|row| row.enabled) {
            return Err("PATH профиля пуст.".into());
        }

        for row in rows.iter().filter(|row| row.enabled) {
            if !row.dir.is_absolute() {
                return Err(format!("Каталог PATH не абсолютный: {}", row.dir.display()));
            }
            if row.dir.to_string_lossy().contains('\0') {
                return Err("В каталоге PATH есть нулевой символ.".into());
            }
        }

        let path = env::join_paths(rows.iter().filter(|row| row.enabled).map(|row| &row.dir))
            .map_err(|error| format!("Не удалось собрать PATH: {error}"))?;

        Ok(Self {
            rows,
            path,
            pins: profile.pins.clone(),
        })
    }

    pub fn effective_path(&self) -> &OsStr {
        &self.path
    }

    pub fn candidates(&self, name: &str) -> Vec<Candidate> {
        let name = name.trim();
        if !plain_name(name) {
            return Vec::new();
        }

        let mut found = Vec::new();
        for row in self.rows.iter().filter(|row| row.enabled) {
            for (file, wrapper) in directory_candidates(&row.dir, name) {
                found.push(Candidate { file, source: row.source, wrapper });
            }
        }
        found
    }

    pub fn resolve(&self, input: &str) -> Result<PathBuf, String> {
        let name = input.trim();
        let requested = Path::new(name);
        if requested.is_absolute() {
            return executable(requested)
                .then(|| requested.to_owned())
                .ok_or_else(|| format!("Файл не найден или не поддерживается: {name}"));
        }
        if !plain_name(name) {
            return Err("Укажите имя программы или абсолютный путь.".into());
        }
        if let Some(file) = self.pins.get(&tool_key(name)) {
            return (file.is_absolute() && executable(file))
                .then(|| file.clone())
                .ok_or_else(|| format!("Закреплённый файл недоступен: {}", file.display()));
        }
        self.candidates(name)
            .into_iter()
            .find(|candidate| !candidate.wrapper)
            .map(|candidate| candidate.file)
            .ok_or_else(|| format!("«{name}» не найден среди поддерживаемых файлов PATH."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_path_preserves_profile_order_and_disabled_entries() {
        let root = env::temp_dir();
        let mut profile = Profile::named("Тест");
        profile.isolated_path = true;
        profile.venv = ".venv".into();
        profile.paths = vec![
            PathEntry::new("tools"),
            PathEntry {
                directory: "disabled".into(),
                enabled: false,
            },
            PathEntry::new("bin"),
        ];

        let rows = path_rows(&root, &profile);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].dir, venv_bin(&root.join(".venv")));
        assert_eq!(rows[1].dir, root.join("tools"));
        assert!(!rows[2].enabled);
        assert_eq!(rows[3].dir, root.join("bin"));

        let resolver = Resolver::new(&root, &profile).unwrap();
        let effective: Vec<_> = env::split_paths(resolver.effective_path()).collect();
        assert_eq!(effective, vec![
            venv_bin(&root.join(".venv")),
            root.join("tools"),
            root.join("bin"),
        ]);
    }

    #[test]
    fn isolated_empty_path_is_rejected() {
        let mut profile = Profile::named("Тест");
        profile.isolated_path = true;
        assert!(Resolver::new(&env::temp_dir(), &profile).is_err());
    }

    #[test]
    fn new_profile_inherits_path_by_default() {
        assert!(!Profile::named("Тест").isolated_path);
    }

    #[test]
    fn missing_pin_does_not_fall_back() {
        let root = env::temp_dir();
        let mut profile = Profile::named("Тест");
        profile.paths.push(PathEntry::new("."));
        profile
            .pins
            .insert(tool_key("cargo"), PathBuf::from("relative/cargo.exe"));
        let result = Resolver::new(&root, &profile).unwrap().resolve("cargo");
        assert!(result.unwrap_err().contains("Закреплённый файл недоступен"));
    }
}
