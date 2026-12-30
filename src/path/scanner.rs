//! Просмотр файлов, доступных непосредственно из каталога PATH.
use crate::background::Background;
use eframe::egui;
use std::{fs, path::{Path, PathBuf}};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Executable,
    Wrapper,
    Script,
    Console,
}

impl FileKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Executable => "Программа",
            Self::Wrapper => "CMD/BAT",
            Self::Script => "PowerShell",
            Self::Console => "COM",
        }
    }
}

pub(crate) fn file_kind(file: &Path) -> Option<FileKind> {
    if !file.is_file() {
        return None;
    }
    #[cfg(windows)]
    {
        match file.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "exe" => Some(FileKind::Executable),
            "cmd" | "bat" => Some(FileKind::Wrapper),
            "ps1" => Some(FileKind::Script),
            "com" => Some(FileKind::Console),
            _ => None,
        }
    }
    #[cfg(not(windows))]
    {
        super::executable(file).then_some(FileKind::Executable)
    }
}

struct Entry {
    file: PathBuf,
    kind: FileKind,
}

struct Scan {
    entries: Vec<Entry>,
    skipped: usize,
    truncated: bool,
}

/// Сканируем только сам каталог, а не его потомков; файлы не запускаются.
fn scan(dir: &Path) -> Result<Scan, String> {
    if !dir.is_absolute() {
        return Err("Для просмотра нужен абсолютный путь к каталогу.".into());
    }
    let mut entries = Vec::new();
    let mut skipped = 0;
    let mut truncated = false;
    let items = fs::read_dir(dir)
        .map_err(|error| format!("Не удалось прочитать каталог: {error}"))?;
    for item in items {
        match item {
            Ok(item) => {
                let file = item.path();
                if let Some(kind) = file_kind(&file) {
                    if entries.len() >= 20_000 {
                        truncated = true;
                        break;
                    }
                    entries.push(Entry { file, kind });
                }
            }
            Err(_) => skipped += 1,
        }
    }
    entries.sort_by(|left, right| {
        left.file.file_name().map(|name| name.to_string_lossy().to_lowercase())
            .cmp(&right.file.file_name().map(|name| name.to_string_lossy().to_lowercase()))
            .then_with(|| left.file.cmp(&right.file))
    });
    Ok(Scan { entries, skipped, truncated })
}

#[derive(Default)]
pub(crate) struct Preview {
    target: Option<Result<PathBuf, String>>,
    result: Option<Result<Scan, String>>,
    job: Option<(PathBuf, Background<Scan>)>,
    filter: String,
}

impl Preview {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn poll(&mut self) {
        if let Some((dir, result)) = self.job.as_ref().and_then(|(dir, job)| {
            job.poll().map(|result| (dir.clone(), result))
        }) {
            self.job = None;
            if self.target.as_ref().and_then(|value| value.as_ref().ok()) == Some(&dir) {
                self.result = Some(result);
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, target: Option<Result<PathBuf, String>>) {
        if self.target != target {
            self.target = target;
            self.result = None;
            self.filter.clear();
        }
        self.poll();

        ui.horizontal_wrapped(|ui| {
            ui.strong("Инструменты выбранного каталога");
            if ui.add_enabled(
                self.target.as_ref().is_some_and(Result::is_ok) && !self.busy(),
                egui::Button::new("Обновить"),
            ).clicked() {
                self.result = None;
            }
        });

        let Some(target) = self.target.as_ref() else {
            ui.label("Выберите запись PATH, чтобы увидеть доступные файлы.");
            return;
        };
        let dir = match target {
            Ok(dir) => dir,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        ui.label(dir.display().to_string()).on_hover_text(dir.display().to_string());

        if self.result.is_none() && self.job.is_none() {
            let path = dir.clone();
            let job = Background::start(ui.ctx(), move || scan(&path));
            self.job = Some((dir.clone(), job));
        }
        let Some(result) = &self.result else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Чтение каталога…");
            });
            return;
        };
        let scan = match result {
            Ok(scan) => scan,
            Err(error) => {
                ui.label(error);
                return;
            }
        };
        ui.horizontal_wrapped(|ui| {
            ui.small(format!("Файлов: {}", scan.entries.len()));
            ui.add(egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Поиск файла")
                .desired_width(160.0));
            if scan.skipped != 0 {
                ui.small(format!("Не прочитано записей: {}", scan.skipped));
            }
            if scan.truncated {
                ui.small("Показано не более 20 000 файлов.");
            }
        });
        let filter = self.filter.trim().to_lowercase();
        let visible: Vec<_> = scan.entries.iter().filter(|entry| {
            filter.is_empty() || entry.file.file_name().unwrap_or_default()
                .to_string_lossy().to_lowercase().contains(&filter)
        }).collect();
        if visible.is_empty() {
            ui.small(if scan.entries.is_empty() {
                "Исполняемых файлов и обёрток в каталоге не найдено."
            } else {
                "Нет файлов, соответствующих поиску."
            });
        }
        let row_height = ui.text_style_height(&egui::TextStyle::Body);
        egui::ScrollArea::both()
            .id_salt("directory_tools")
            .auto_shrink([false, false])
            .show_rows(ui, row_height, visible.len(), |ui, range| {
                for row in range {
                    let entry = visible[row];
                    let name = entry.file.file_name().unwrap_or_default().to_string_lossy();
                    ui.horizontal(|ui| {
                        ui.monospace(name.as_ref()).on_hover_text(entry.file.display().to_string());
                        ui.small(format!("· {}", entry.kind.title()));
                        if let Some(description) = crate::tools::catalog::description_for_filename(&name) {
                            ui.small(description);
                        }
                    });
                }
            });

    }
}

/// Путь профиля разрешается относительно корня, как и при запуске команд.
pub(crate) fn profile_directory(root: Option<&Path>, value: &str) -> Result<PathBuf, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Введите каталог.".into());
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Ok(path)
    } else {
        let root = root.ok_or("Укажите абсолютный путь к папке проекта.")?;
        Ok(root.join(path))
    }
}

#[cfg(windows)]
pub(crate) fn windows_directory(value: &str, expandable: bool) -> Result<PathBuf, String> {
    let value = value.trim();
    let value = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(value);
    let expanded = if expandable {
        let mut result = String::new();
        let mut rest = value;
        while let Some((before, after)) = rest.split_once('%') {
            result.push_str(before);
            let Some((name, tail)) = after.split_once('%') else {
                return Err("Незакрытая переменная среды в каталоге PATH.".into());
            };
            if name.is_empty() {
                return Err("Пустое имя переменной среды.".into());
            }
            let replacement = std::env::var(name)
                .map_err(|_| format!("Переменная %{name}% недоступна в текущем процессе."))?;
            result.push_str(&replacement);
            rest = tail;
        }
        result.push_str(rest);
        result
    } else {
        value.to_owned()
    };
    let path = PathBuf::from(expanded);
    if !path.is_absolute() {
        return Err("Запись PATH не является абсолютным каталогом.".into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_relative_path_uses_root() {
        let root = std::env::temp_dir();
        assert_eq!(profile_directory(Some(&root), "sdk/bin").unwrap(), root.join("sdk/bin"));
        assert!(profile_directory(None, "sdk/bin").is_err());
        assert!(profile_directory(Some(&root), " ").is_err());
    }

    #[test]
    fn scan_does_not_descend_into_subdirectories() {
        let dir = std::env::temp_dir().join(format!("dev-workspace-scan-{}", std::process::id()));
        fs::create_dir_all(dir.join("nested")).unwrap();
        let file = dir.join(if cfg!(windows) { "compiler.exe" } else { "compiler" });
        fs::write(&file, b"not executed").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(dir.join("readme.txt"), b"document").unwrap();
        fs::write(dir.join("nested/tool.exe"), b"nested").unwrap();
        let result = scan(&dir).unwrap();
        #[cfg(any(windows, unix))]
        assert_eq!(result.entries.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
