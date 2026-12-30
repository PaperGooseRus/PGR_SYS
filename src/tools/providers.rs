//! Адаптеры установленных менеджеров. Команды сформированы из фиксированных рецептов.
use crate::{background::Background, tools::packages, workspace::{Profile, Project}};
use eframe::egui;
use std::{path::{Path, PathBuf}, process::{Command, Stdio}, collections::BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Provider { Pacman, Rustup, Component, UvPython, Uv, Npm, Scoop, Vcpkg, Conan }

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pacman => "MSYS2 / Pacman (UCRT64)", Self::Rustup => "Rustup / toolchain",
            Self::Component => "Rustup / component", Self::UvPython => "uv / Python",
            Self::Uv => "uv / tool", Self::Npm => "npm", Self::Scoop => "Scoop",
            Self::Vcpkg => "vcpkg / manifest", Self::Conan => "Conan 2 / manifest",
        }
    }
    pub fn executable(self) -> &'static str {
        match self {
            Self::Pacman => "pacman", Self::Rustup | Self::Component => "rustup",
            Self::UvPython | Self::Uv => "uv", Self::Npm => "npm", Self::Scoop => "scoop",
            Self::Vcpkg => "vcpkg", Self::Conan => "conan",
        }
    }
    pub fn project_only(self) -> bool { matches!(self, Self::Vcpkg | Self::Conan) }
    pub fn exact(self) -> bool { matches!(self, Self::Rustup | Self::UvPython | Self::Uv | Self::Npm | Self::Scoop) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Recipe { pub provider: Provider, pub target: &'static str }
use Provider::*;

pub(crate) fn recipes(command: &str) -> Vec<Recipe> {
    let mut rows = Vec::new();
    let mut add = |provider, target| rows.push(Recipe { provider, target });
    match command {
        "gcc" | "g++" => add(Pacman, "mingw-w64-ucrt-x86_64-gcc"),
        "gdb" => add(Pacman, "mingw-w64-ucrt-x86_64-gdb"),
        "clang" | "clang++" => add(Pacman, "mingw-w64-ucrt-x86_64-clang"),
        "cmake" => add(Pacman, "mingw-w64-ucrt-x86_64-cmake"),
        "ninja" => add(Pacman, "mingw-w64-ucrt-x86_64-ninja"),
        "make" => add(Pacman, "make"),
        "rustc" | "cargo" => add(Rustup, "stable"),
        "cargo-clippy" => add(Component, "clippy"),
        "rustfmt" => add(Component, "rustfmt"),
        "python" => add(UvPython, "python"),
        "pio" => add(Uv, "platformio"),
        "ruff" => add(Uv, "ruff"),
        "pytest" => add(Uv, "pytest"),
        "tsc" => add(Npm, "typescript"),
        "eslint" => add(Npm, "eslint"),
        "vcpkg" => add(Vcpkg, "manifest"),
        "conan" => { add(Uv, "conan"); add(Conan, "manifest"); }
        _ => {}
    }
    match command {
        "git" => add(Scoop, "git"), "cmake" => add(Scoop, "cmake"),
        "ninja" => add(Scoop, "ninja"), "node" | "npm" => add(Scoop, "nodejs-lts"),
        "python" => add(Scoop, "python"), "mvn" => add(Scoop, "maven"),
        "gradle" => add(Scoop, "gradle"), "go" => add(Scoop, "go"),
        "uv" => add(Scoop, "uv"), "llvm" | "clang" | "clang++" => add(Scoop, "llvm"),
        "terraform" => add(Scoop, "terraform"), "kubectl" => add(Scoop, "kubectl"),
        "bun" => add(Scoop, "bun"), "gh" => add(Scoop, "gh"),
        _ => {}
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action { Inspect, Available, Install, Upgrade, Remove }
impl Action {
    pub fn title(self) -> &'static str {
        match self { Self::Inspect=>"Установленные", Self::Available=>"Доступные / информация",
            Self::Install=>"Установить", Self::Upgrade=>"Обновить", Self::Remove=>"Удалить" }
    }
    fn changes(self) -> bool { !matches!(self, Self::Inspect | Self::Available) }
}

pub(crate) fn valid_version(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && !s.starts_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-_+".contains(c))
}

pub(crate) fn manager_valid(provider: Provider, path: &Path) -> bool {
    if !path.is_absolute() || !path.is_file() { return false; }
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let base = provider.executable();
    if cfg!(windows) {
        name == format!("{base}.exe") || (provider == Npm && name == "npm.cmd")
            || (provider == Scoop && matches!(name.as_str(), "scoop.ps1" | "scoop.cmd"))
    } else { name == base }
}

#[derive(Clone)]
pub(crate) struct Request {
    pub recipe: Recipe,
    pub action: Action,
    pub manager: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}
impl Request {
    pub fn new(recipe: Recipe, action: Action, version: &str, project: &Project, profile: &Profile) -> Result<Self, String> {
        let p = recipe.provider;
        let manager = profile.manager_paths.get(p.executable()).cloned()
            .filter(|path| manager_valid(p, path)).ok_or("Укажите доверенный абсолютный путь к менеджеру.")?;
        let version = version.trim();
        if !version.is_empty() && (!p.exact() || !valid_version(version)) {
            return Err("Для этого действия номер версии недопустим или имеет неверный формат.".into());
        }
        let t = recipe.target;
        let v = if version.is_empty() { t } else { version };
        let mut args: Vec<String> = match (p, action) {
            (Pacman, Action::Inspect) => vec!["-Q", t],
            (Pacman, Action::Available) => vec!["-Si", t],
            (Pacman, Action::Install) => vec!["-S", "--needed", "--noconfirm", t],
            (Pacman, Action::Upgrade) => vec!["-Syu", "--noconfirm"],
            (Pacman, Action::Remove) => vec!["-R", "--noconfirm", t],
            (Rustup, Action::Inspect) => vec!["toolchain", "list"],
            (Rustup, Action::Available) => vec!["show"],
            (Rustup, Action::Install) => vec!["toolchain", "install", v],
            (Rustup, Action::Upgrade) => vec!["update", v],
            (Rustup, Action::Remove) if !version.is_empty() => vec!["toolchain", "uninstall", v],
            (Component, Action::Inspect) => vec!["component", "list", "--installed", "--toolchain", "stable"],
            (Component, Action::Available) => vec!["component", "list", "--toolchain", "stable"],
            (Component, Action::Install) => vec!["component", "add", t, "--toolchain", "stable"],
            (Component, Action::Remove) => vec!["component", "remove", t, "--toolchain", "stable"],
            (UvPython, Action::Inspect) => vec!["python", "list", "--only-installed"],
            (UvPython, Action::Available) => vec!["python", "list"],
            (UvPython, Action::Install) if version.is_empty() => vec!["python", "install"],
            (UvPython, Action::Install) => vec!["python", "install", v],
            (UvPython, Action::Remove) if !version.is_empty() => vec!["python", "uninstall", v],
            (Uv, Action::Inspect) => vec!["tool", "list"],
            (Uv, Action::Install) => vec!["tool", "install", t],
            (Uv, Action::Upgrade) if version.is_empty() => vec!["tool", "upgrade", t],
            (Uv, Action::Remove) => vec!["tool", "uninstall", t],
            (Npm, Action::Inspect) => vec!["list", "-g", "--depth=0"],
            (Npm, Action::Available) => vec!["view", t, "versions", "--json"],
            (Npm, Action::Install) => vec!["install", "--global", t],
            (Npm, Action::Upgrade) if version.is_empty() => vec!["update", "--global", t],
            (Npm, Action::Remove) => vec!["uninstall", "--global", t],
            (Scoop, Action::Inspect) => vec!["list"],
            (Scoop, Action::Available) => vec!["info", t],
            (Scoop, Action::Install) => vec!["install", t],
            (Scoop, Action::Upgrade) if version.is_empty() => vec!["update", t],
            (Scoop, Action::Remove) => vec!["uninstall", t],
            (Vcpkg, Action::Inspect | Action::Available) => vec!["list"],
            (Vcpkg, Action::Install) => vec!["install"],
            (Conan, Action::Inspect | Action::Available) => vec!["list", "*"],
            (Conan, Action::Install) => vec!["install", ".", "--output-folder=build/conan", "--build=missing"],
            _ => return Err("Действие не поддерживается. Для удаления Python/Rust укажите точную версию или канал; для обновления uv Python установите новую версию.".into()),
        }.into_iter().map(str::to_owned).collect();
        if action == Action::Install && !version.is_empty() {
            if matches!(p, Npm | Scoop | Uv) {
                let delimiter = if p == Uv { "==" } else { "@" };
                *args.last_mut().unwrap() = format!("{t}{delimiter}{version}");
            }
        }
        if action == Action::Remove && !version.is_empty() && !matches!(p,Rustup|UvPython) {
            return Err("Удаление выбранной версии этим адаптером не поддерживается; очистите поле версии для удаления пакета целиком.".into());
        }
        let cwd = if p.project_only() {
            let root = project.root()?;
            if p == Vcpkg && !root.join("vcpkg.json").is_file() {
                return Err("В корне проекта нет vcpkg.json.".into());
            }
            if p == Conan && !root.join("conanfile.py").is_file() && !root.join("conanfile.txt").is_file() {
                return Err("В корне проекта нет conanfile.py/txt.".into());
            }
            root
        } else { manager.parent().ok_or("Нет каталога менеджера.")?.to_owned() };
        Ok(Self { recipe, action, manager, args, cwd })
    }

    pub fn label(&self) -> String {
        format!("{}: {} {}\nПапка: {}", self.recipe.provider.name(), self.manager.display(), self.args.join(" "), self.cwd.display())
    }

    fn execute(&self) -> Result<String, String> {
        if !manager_valid(self.recipe.provider, &self.manager) { return Err("Менеджер недоступен.".into()); }
        let mut command = manager_command(&self.manager, &self.args)?;
        command.current_dir(&self.cwd).stdin(Stdio::null());
        let output = if self.action.changes() { command.output().map_err(|e| e.to_string())? }
            else { packages::query(command)? };
        let log = format!("{}\n{}\n{}", output.status,
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let log: String = log.chars().take(64_000).collect();
        if output.status.success() { Ok(log) } else { Err(log) }
    }
}

#[cfg(windows)]
fn manager_command(file: &Path, args: &[String]) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    let extension = file.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|p| p.is_absolute())
        .ok_or("Не задан SystemRoot.")?.join("System32");
    let mut cmd = if extension == "cmd" || extension == "bat" {
        let path = file.to_str().ok_or("Некорректный путь.")?;
        if path.chars().any(|c| "%!^&|<>\r\n\"".contains(c))
            || args.iter().any(|a| !a.chars().all(|c| c.is_ascii_alphanumeric() || "-_.@=+/*".contains(c))) {
            return Err("Небезопасные символы в команде CMD.".into());
        }
        let mut c = Command::new(system.join("cmd.exe"));
        c.args(["/D", "/V:OFF", "/S", "/C"]);
        c.raw_arg(format!("\"\"{path}\" {}\"", args.join(" ")));
        c
    } else if extension == "ps1" {
        let mut c = Command::new(system.join("WindowsPowerShell/v1.0/powershell.exe"));
        c.args(["-NoProfile", "-NonInteractive", "-File"]).arg(file).args(args);
        c
    } else {
        let mut c = Command::new(file);
        c.args(args);
        c
    };
    cmd.creation_flags(0x08000000);
    Ok(cmd)
}
#[cfg(not(windows))]
fn manager_command(file: &Path, args: &[String]) -> Result<Command, String> {
    let mut cmd = Command::new(file); cmd.args(args); Ok(cmd)
}

#[derive(Clone)]
pub(crate) enum Operation { Winget(packages::Request), Other(Request) }
impl Operation {
    pub fn label(&self) -> String {
        match self { Self::Winget(r) => format!("WinGet: {} ({})", r.label(), r.package.id), Self::Other(r) => r.label() }
    }
    pub fn key(&self) -> String {
        match self { Self::Winget(r) => format!("winget:{}",r.package.id), Self::Other(r) => format!("{:?}:{}:{:?}", r.recipe.provider, r.recipe.target, r.args) }
    }
    fn changes(&self) -> bool { match self { Self::Winget(_) => true, Self::Other(r) => r.action.changes() } }
}

/// Состояние одной операции; завершение отражает реальный ответ процесса.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OperationState { Waiting, Running, Done, Failed, Skipped }

pub(crate) struct QueueRow {
    pub label: String,
    pub state: OperationState,
}

#[derive(Default)]
pub(crate) struct Queue {
    job: Option<Background<String>>,
    pending: std::collections::VecDeque<(usize, Operation)>,
    current: Option<usize>,
    changed: bool,
    pub rows: Vec<QueueRow>,
    pub log: Option<Result<String,String>>,
    transcript: String,
}
impl Queue {
    pub fn busy(&self) -> bool { self.job.is_some() || !self.pending.is_empty() }
    pub fn start(&mut self, ctx: &egui::Context, operations: Vec<Operation>) {
        if self.busy() || operations.is_empty() { return; }
        self.changed = false;
        self.log = None;
        self.transcript.clear();
        self.rows.clear();
        let mut seen = BTreeSet::new();
        for operation in operations {
            if !seen.insert(operation.key()) { continue; }
            let idx = self.rows.len();
            self.rows.push(QueueRow { label: operation.label(), state: OperationState::Waiting });
            self.pending.push_back((idx, operation));
        }
        self.launch_next(ctx);
    }

    fn launch_next(&mut self, ctx: &egui::Context) {
        if let Some((idx, operation)) = self.pending.pop_front() {
            self.rows[idx].state = OperationState::Running;
            self.current = Some(idx);
            self.changed |= operation.changes();
            self.job = Some(Background::start(ctx, move || match &operation {
                Operation::Winget(r) => packages::execute(r),
                Operation::Other(r) => r.execute(),
            }));
        }
    }

    /// Возвращает true только после завершения изменявшей систему очереди.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some(result) = self.job.as_ref().and_then(|job|job.poll()) else { return false; };
        self.job = None;
        let Some(idx) = self.current.take() else { return false; };
        self.transcript.push_str(&self.rows[idx].label);
        self.transcript.push('\n');
        match result {
            Ok(text) => {
                self.rows[idx].state = OperationState::Done;
                self.transcript.push_str(&text);
                self.transcript.push('\n');
                if !self.pending.is_empty() { self.launch_next(ctx); return false; }
                self.log = Some(Ok(std::mem::take(&mut self.transcript)));
            }
            Err(error) => {
                self.rows[idx].state = OperationState::Failed;
                for (waiting, _) in self.pending.drain(..) { self.rows[waiting].state = OperationState::Skipped; }
                self.transcript.push_str(&error);
                self.transcript.push_str("\nОперации остановлены; уже выполненные изменения сохранены.");
                self.log = Some(Err(std::mem::take(&mut self.transcript)));
            }
        }
        std::mem::take(&mut self.changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipes_are_fixed() {
        assert!(recipes("gcc").iter().any(|r|r.target=="mingw-w64-ucrt-x86_64-gcc"));
        assert!(recipes("conan").iter().any(|r|r.provider==Conan));
        assert!(recipes("unknown").is_empty());
    }
    #[test]
    fn queue_stops_on_error_and_deduplicates() {
        // Относительный путь гарантированно отвергается до запуска процесса.
        // Тест не устанавливает и не удаляет программы.
        let request = |target: &'static str| Operation::Other(Request {
            recipe: Recipe { provider: Uv, target },
            action: Action::Install,
            manager: PathBuf::from("relative-manager"),
            args: vec!["tool".into(), "install".into(), target.into()],
            cwd: PathBuf::from("."),
        });
        let ctx = egui::Context::default();
        let mut queue = Queue::default();
        queue.start(&ctx, vec![request("first"), request("first"), request("second")]);
        assert_eq!(queue.rows.len(), 2);
        assert_eq!(queue.rows[0].state, OperationState::Running);
        assert_eq!(queue.rows[1].state, OperationState::Waiting);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while queue.busy() && std::time::Instant::now() < deadline {
            queue.poll(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!queue.busy());
        assert_eq!(queue.rows[0].state, OperationState::Failed);
        assert_eq!(queue.rows[1].state, OperationState::Skipped);
        assert!(queue.log.as_ref().is_some_and(Result::is_err));
    }
    #[test]
    fn validates_versions() {
        assert!(valid_version("1.85.0"));
        assert!(valid_version("nightly-2025-01-01"));
        assert!(!valid_version("--force"));
        assert!(!valid_version("1.0 & calc"));
    }
}
