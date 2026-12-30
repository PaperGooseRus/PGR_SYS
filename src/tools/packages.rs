//! Адаптер WinGet. Запускает только известный системный псевдоним и точные ID каталога.
use crate::{background::Background, tools::catalog::{Package, CATALOG}};
use eframe::egui;
use std::{collections::{BTreeMap, BTreeSet}, process::{Command, Output, Stdio}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installed {
    pub version: Option<String>,
    pub available: Option<String>,
}

pub(crate) type Inventory = BTreeMap<String, Vec<Installed>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Install,
    Upgrade,
    Uninstall,
}

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Self::Install => "Установка",
            Self::Upgrade => "Обновление",
            Self::Uninstall => "Удаление",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Upgrade => "upgrade",
            Self::Uninstall => "uninstall",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Request {
    pub package: Package,
    pub action: Action,
    pub version: Option<String>,
}

impl Request {
    pub fn label(&self) -> String {
        format!("{}: {}{}", self.action.title(), self.package.title,
            self.version.as_ref().map(|version| format!(" · {version}")).unwrap_or_default())
    }
}

fn package_ids() -> BTreeSet<&'static str> {
    CATALOG.iter().flat_map(|tool| tool.packages.iter().map(|package| package.id)).collect()
}

fn valid_version(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value.len() <= 128 && !value.starts_with('-')
        && value.chars().any(|ch| ch.is_ascii_digit())
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+' | ' ' | '~' | '(' | ')')
        })
}

fn exact_args(command: &str, id: &str) -> Result<Vec<String>, String> {
    if !package_ids().contains(id) {
        return Err("Неизвестный идентификатор пакета WinGet.".into());
    }
    Ok([command, "--id", id, "--exact", "--source", "winget",
        "--disable-interactivity", "--accept-source-agreements"]
        .into_iter().map(str::to_owned).collect())
}

fn action_args(request: &Request) -> Result<Vec<String>, String> {
    let mut args = exact_args(request.action.command(), request.package.id)?;
    if let Some(version) = &request.version {
        if !valid_version(version) {
            return Err("Некорректный номер версии пакета.".into());
        }
        args.extend(["--version".into(), version.clone()]);
    }
    if request.action != Action::Uninstall {
        args.push("--accept-package-agreements".into());
    }
    // Никаких --force, --allow-reboot, --ignore-security-hash, --all-versions.
    Ok(args)
}

#[cfg(windows)]
fn command() -> Result<Command, String> {
    use std::{path::PathBuf, os::windows::process::CommandExt};
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from).filter(|path| path.is_absolute())
        .ok_or("Не задан LOCALAPPDATA.")?;
    let file = base.join("Microsoft/WindowsApps/winget.exe");
    // Не ищем winget в PATH проекта: там может быть одноимённый чужой файл.
    // Псевдоним приложения может быть reparse point; его успешный запуск,
    // а не чтение метаданных, является проверкой доступности.
    let mut command = Command::new(file);
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
    // Не наследуем рабочий каталог проекта.
    command.current_dir(base);
    Ok(command)
}

#[cfg(not(windows))]
fn command() -> Result<Command, String> {
    Err("Управление пакетами через WinGet доступно только в Windows.".into())
}

fn run(args: &[String]) -> Result<Output, String> {
    let mut command = command()?;
    command.args(args).stdin(Stdio::null());
    let launch_error = |error: std::io::Error| {
        format!("Не удалось запустить WinGet: {error}. Проверьте App Installer и псевдоним winget.exe.")
    };
    // Установщик нельзя прерывать по короткому тайм-ауту: он может уже
    // вносить изменения в систему. Ограничиваем только запросы list/show.
    if !matches!(args.first().map(String::as_str), Some("list" | "show")) {
        return command.output().map_err(launch_error);
    }
    query(command)
}

/// Запросы менеджеров пакетов ограничиваются тайм-аутом; установщики не прерываются.
pub(crate) fn query(mut command: Command) -> Result<Output, String> {
    use std::{io::Read, thread, time::{Duration, Instant}};
    let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|error| format!("Не удалось запустить менеджер пакетов: {error}"))?;
    fn read_pipe(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<std::io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut buffer = Vec::new();
            // Drain the pipe to avoid deadlock, retain at most 2 MiB.
            let mut chunk=[0_u8;8192];
            loop {
                let read=pipe.read(&mut chunk)?;
                if read==0{break;}
                let keep=read.min((2_usize*1024*1024).saturating_sub(buffer.len()));
                buffer.extend_from_slice(&chunk[..keep]);
            }
            if buffer.len()>=2*1024*1024{return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,"Вывод менеджера превышает лимит 2 MiB."));}
            Ok(buffer)
        })
    }
    let stdout = read_pipe(child.stdout.take().ok_or("Не удалось получить stdout менеджера пакетов.")?);
    let stderr = read_pipe(child.stderr.take().ok_or("Не удалось получить stderr менеджера пакетов.")?);
    let deadline = Instant::now() + Duration::from_secs(90);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                let _ = child.kill();
                // Не блокируем обработчик завершения запроса.
                thread::spawn(move || { let _ = child.wait(); });
                return Err("Истёк тайм-аут запроса менеджера пакетов (90 секунд).".into());
            }
            Err(error) => {
                let _ = child.kill();
                thread::spawn(move || { let _ = child.wait(); });
                return Err(format!("Ошибка ожидания менеджера пакетов: {error}"));
            }
        }
    };
    let drain_until = Instant::now() + Duration::from_secs(2);
    while (!stdout.is_finished() || !stderr.is_finished()) && Instant::now() < drain_until {
        thread::sleep(Duration::from_millis(20));
    }
    if !stdout.is_finished() || !stderr.is_finished() {
        return Err("Не удалось завершить чтение вывода менеджера пакетов.".into());
    }
    let stdout = stdout.join().map_err(|_| "Ошибка потока stdout менеджера пакетов.")?
        .map_err(|error| error.to_string())?;
    let stderr = stderr.join().map_err(|_| "Ошибка потока stderr менеджера пакетов.")?
        .map_err(|error| error.to_string())?;
    Ok(Output { status, stdout, stderr })
}

/// Убираем управляющие последовательности прогресса из вывода WinGet.
fn cleaned(bytes: &[u8]) -> String {
    let value = String::from_utf8_lossy(bytes);
    let mut result = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) { break; }
                }
            }
        } else if ch == '\r' || ch == '\n' {
            result.push('\n');
        } else if ch == '\t' {
            result.push_str("    ");
        } else if !ch.is_control() {
            result.push(ch);
        }
    }
    result
}

fn output_log(output: &Output) -> String {
    let stdout = cleaned(&output.stdout);
    let stderr = cleaned(&output.stderr);
    let text = format!("{}\n{}", stdout.trim(), stderr.trim());
    // Сохраняем хвост, где обычно находятся результат или сообщение об ошибке.
    let chars: Vec<_> = text.trim().chars().collect();
    chars[chars.len().saturating_sub(12_000)..].iter().copied().collect()
}

fn failure(output: &Output) -> String {
    let code = output.status.code().map(|code| format!("0x{:08X}", code as u32))
        .unwrap_or_else(|| output.status.to_string());
    format!("WinGet завершился с кодом {code}.\n{}", output_log(output))
}

/// WinGet list - табличный вывод, заголовки которого локализованы.
/// Опираемся на точные ID, а не на английские или русские заголовки.
fn split_columns(line: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut space = None;
    for (index, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if space.is_none() { space = Some(index); }
        } else if let Some(pos) = space.take() {
            if index - pos >= 2 {
                let field = line[start..pos].trim();
                if !field.is_empty() { result.push(field); }
                start = index;
            }
        }
    }
    let field = line[start..].trim();
    if !field.is_empty() { result.push(field); }
    result
}

fn parse_installed(text: &str) -> Inventory {
    let ids = package_ids();
    let mut result = Inventory::new();
    for line in text.lines() {
        // Находим ID как отдельное слово; версия следует за ним.
        let fields = split_columns(line);
        for (index, field) in fields.iter().enumerate() {
            // При широком имени/ID WinGet иногда разделяет столбцы одним пробелом.
            let mut package = None;
            let mut tail = None;
            for token in field.split_whitespace() {
                if let Some(id) = ids.iter().copied().find(|id| token.eq_ignore_ascii_case(id)) {
                    package = Some(id);
                    if let Some((_, after)) = field.split_once(token) {
                        let after = after.trim();
                        if !after.is_empty() { tail = Some(after); }
                    }
                    break;
                }
            }
            let Some(id) = package else { continue; };
            let mut remaining = Vec::new();
            if let Some(tail) = tail { remaining.push(tail); }
            remaining.extend(fields.iter().skip(index + 1).copied());
            // Источник может отсутствовать или быть объединён с последним столбцом.
            if let Some(last) = remaining.pop() {
                if !last.eq_ignore_ascii_case("winget") {
                    if let Some((value, source)) = last.rsplit_once(' ') {
                        if source.eq_ignore_ascii_case("winget") {
                            if !value.trim().is_empty() { remaining.push(value.trim()); }
                        } else {
                            remaining.push(last);
                        }
                    } else {
                        remaining.push(last);
                    }
                }
            }
            // Не угадываем точный номер при неоднозначном разделении столбцов.
            let unambiguous = |value: &str| valid_version(value)
                && (value.split_whitespace().count() == 1
                    || (id == "Arm.GnuArmEmbeddedToolchain" && value.split_whitespace().count() == 2))
                && !value.to_ascii_lowercase().contains("winget");
            let version = remaining.first().filter(|value| unambiguous(value))
                .map(|value| value.to_string());
            let available = remaining.get(1).filter(|value| unambiguous(value))
                .map(|value| value.to_string());
            let entries = result.entry(id.to_owned()).or_default();
            let row = Installed { version, available };
            if !entries.contains(&row) { entries.push(row); }
            break;
        }
    }
    result
}

fn parse_versions(text: &str) -> Vec<String> {
    let mut divider = false;
    let mut result = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.len() >= 3 && line.chars().all(|ch| ch == '-') {
            divider = true;
            continue;
        }
        if divider && valid_version(line) && !result.iter().any(|old| old == line) {
            result.push(line.to_owned());
        }
    }
    result
}

fn list(accept_source: bool) -> Result<Inventory, String> {
    let mut args: Vec<String> = ["list", "--source", "winget", "--disable-interactivity"]
        .into_iter().map(str::to_owned).collect();
    if accept_source { args.push("--accept-source-agreements".into()); }
    let output = run(&args)?;
    // APPINSTALLER_CLI_ERROR_NO_APPLICATIONS_FOUND.
    if output.status.code().is_some_and(|code| code as u32 == 0x8A150014) {
        return Ok(Inventory::new());
    }
    if !output.status.success() { return Err(failure(&output)); }
    Ok(parse_installed(&cleaned(&output.stdout)))
}

fn list_exact(id: &'static str) -> Result<Vec<Installed>, String> {
    let output = run(&exact_args("list", id)?)?;
    if output.status.code().is_some_and(|code| code as u32 == 0x8A150014) {
        return Ok(Vec::new());
    }
    if !output.status.success() { return Err(failure(&output)); }
    let mut installed = parse_installed(&cleaned(&output.stdout));
    installed.remove(id).ok_or_else(|| {
        format!("WinGet не вернул читаемую строку для {id}.\n{}", output_log(&output))
    })
}

fn versions(id: &'static str) -> Result<Vec<String>, String> {
    let mut args = exact_args("show", id)?;
    args.push("--versions".into());
    let output = run(&args)?;
    if !output.status.success() { return Err(failure(&output)); }
    let versions = parse_versions(&cleaned(&output.stdout));
    if versions.is_empty() {
        return Err(format!("Не удалось прочитать список версий.\n{}", output_log(&output)));
    }
    Ok(versions)
}

pub(crate) fn execute(request: &Request) -> Result<String, String> {
    let output = run(&action_args(request)?)?;
    if output.status.success() {
        Ok(format!("{} завершена (код 0).\n{}", request.label(), output_log(&output)))
    } else {
        Err(failure(&output))
    }
}

enum Reply {
    Packages(Inventory),
    Exact(Vec<Installed>),
    Versions(Vec<String>),
    Action(String),
}

#[derive(Clone)]
enum JobKind {
    List,
    Exact(&'static str),
    Versions(&'static str),
    Action,
}

struct Job {
    kind: JobKind,
    label: String,
    worker: Background<Reply>,
}

#[derive(Default)]
pub(crate) struct Manager {
    pub installed: Option<Result<Inventory, String>>,
    pub versions: BTreeMap<String, Result<Vec<String>, String>>,
    pub exact: BTreeMap<String, Result<Vec<Installed>, String>>,
    pub last_action: Option<Result<String, String>>,
    job: Option<Job>,
}

impl Manager {
    pub fn busy(&self) -> bool { self.job.is_some() }

    pub fn job_label(&self) -> Option<&str> {
        self.job.as_ref().map(|job| job.label.as_str())
    }

    pub fn list(&mut self, ctx: &egui::Context, accept_source: bool) {
        if self.busy() { return; }
        self.installed = None;
        self.exact.clear();
        self.job = Some(Job {
            kind: JobKind::List,
            label: "Чтение установленных пакетов".into(),
            worker: Background::start(ctx, move || list(accept_source).map(Reply::Packages)),
        });
    }


    pub fn check(&mut self, ctx: &egui::Context, package: Package) {
        if self.busy() { return; }
        self.exact.remove(package.id);
        self.job = Some(Job {
            kind: JobKind::Exact(package.id),
            label: format!("Проверка пакета {}", package.title),
            worker: Background::start(ctx, move || list_exact(package.id).map(Reply::Exact)),
        });
    }

    pub fn registered(&self, id: &str) -> Option<&[Installed]> {
        if let Some(Ok(rows)) = self.exact.get(id) {
            return Some(rows.as_slice());
        }
        self.installed.as_ref()?.as_ref().ok()
            .map(|inventory| inventory.get(id).map(Vec::as_slice).unwrap_or(&[]))
    }
    pub fn versions(&mut self, ctx: &egui::Context, package: Package) {
        if self.busy() { return; }
        self.versions.remove(package.id);
        self.job = Some(Job {
            kind: JobKind::Versions(package.id),
            label: format!("Версии {}", package.title),
            worker: Background::start(ctx, move || versions(package.id).map(Reply::Versions)),
        });
    }

    pub fn execute(&mut self, ctx: &egui::Context, request: Request) {
        if self.busy() { return; }
        self.last_action = None;
        self.job = Some(Job {
            kind: JobKind::Action,
            label: request.label(),
            worker: Background::start(ctx, move || execute(&request).map(Reply::Action)),
        });
    }

    /// true означает, что состояние пакетов и найденных файлов нужно обновить.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let Some((kind, reply)) = self.job.as_ref().and_then(|job| {
            job.worker.poll().map(|reply| (job.kind.clone(), reply))
        }) else { return false; };
        self.job = None;
        match kind {
            JobKind::List => {
                self.installed = Some(reply.and_then(|value| match value {
                    Reply::Packages(value) => Ok(value),
                    _ => Err("Неверный ответ чтения пакетов.".into()),
                }));
            }
            JobKind::Exact(id) => {
                self.exact.insert(id.into(), reply.and_then(|value| match value {
                    Reply::Exact(value) => Ok(value),
                    _ => Err("Неверный ответ проверки пакета.".into()),
                }));
            }
            JobKind::Versions(id) => {
                self.versions.insert(id.into(), reply.and_then(|value| match value {
                    Reply::Versions(value) => Ok(value),
                    _ => Err("Неверный ответ списка версий.".into()),
                }));
            }
            JobKind::Action => {
                self.last_action = Some(reply.and_then(|value| match value {
                    Reply::Action(value) => Ok(value),
                    _ => Err("Неверный ответ операции с пакетом.".into()),
                }));
                self.versions.clear();
                // Даже при ошибке установщик мог частично изменить систему.
                self.list(ctx, true);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_exact_package_ids_in_localized_table() {
        let text = "Имя       Идентификатор       Версия    Доступно    Источник\n-----------------------\nGit       Git.Git             2.49.0    2.50.0      winget\nOther     Git.GitFork         1.0                   winget\nPython    Python.Python.3.12  3.12.1               winget";
        let installed = parse_installed(text);
        let git = installed.get("Git.Git").unwrap();
        assert_eq!(git[0].version.as_deref(), Some("2.49.0"));
        assert_eq!(git[0].available.as_deref(), Some("2.50.0"));
        assert!(installed.contains_key("Python.Python.3.12"));
        assert!(!installed.contains_key("Git.GitFork"));
    }

    #[test]
    fn parses_versions_including_spaces() {
        let versions = parse_versions("Версия\n---------\n12.3 2023.07\n11.2\n11.2\n");
        assert_eq!(versions, vec!["12.3 2023.07", "11.2"]);
    }

    #[test]
    fn uses_exact_package_id_and_version_as_separate_argument() {
        let request = Request {
            package: Package { title: "Python", id: "Python.Python.3.12" },
            action: Action::Install,
            version: Some("3.12.8".into()),
        };
        let args = action_args(&request).unwrap();
        assert!(args.windows(2).any(|args| args[0] == "--id" && args[1] == "Python.Python.3.12"));
        assert!(args.windows(2).any(|args| args[0] == "--version" && args[1] == "3.12.8"));
        let mut invalid = request.clone();
        invalid.version = Some("--force".into());
        assert!(action_args(&invalid).is_err());
        invalid = request;
        invalid.package = Package { title: "Unknown", id: "Unknown.Package" };
        assert!(action_args(&invalid).is_err());
    }
}
