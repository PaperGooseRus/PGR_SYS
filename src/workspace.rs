use crate::path::{venv_bin, PathEntry, Resolver};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{self, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use sysinfo::{Pid, System};

pub(crate) const SETTINGS_KEY: &str = "projects_v1";
pub(crate) const MIB: f64 = 1_048_576.0;
const LOG_LIMIT: usize = 64 * 1024;
static READ_TIMEOUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(10);
pub(crate) fn set_read_timeout(seconds:u64){READ_TIMEOUT.store(seconds.clamp(2,120),std::sync::atomic::Ordering::Relaxed);}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Project {
    pub id: String,
    pub revision: u64,
    pub name: String,
    pub description: String,
    pub stack: String,
    pub last_profile: String,
    pub directory: String,
    pub profiles: Vec<Profile>,

    // Поля формата 0.1: читаем для миграции, больше не сохраняем.
    #[serde(skip_serializing)]
    path_entries: String,
    #[serde(skip_serializing)]
    venv: String,
    #[serde(skip_serializing)]
    program: String,
    #[serde(skip_serializing)]
    arguments: String,
}

impl Project {
    pub fn new() -> Self {
        Self {
            id: crate::environments::model::unique_id(),
            revision: 1,
            profiles: ["Разработка", "Тесты", "Сборка"]
                .into_iter()
                .map(Profile::named)
                .collect(),
            ..Self::default()
        }
    }

    pub fn migrate(&mut self) {
        if self.profiles.is_empty() {
            let mut profile = Profile::named("Разработка");
            profile.id.clear();
            profile.tasks[0].id.clear();
            profile.paths = self.path_entries.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(PathEntry::new)
                .collect();
            profile.venv = std::mem::take(&mut self.venv);
            profile.tasks[0].program = std::mem::take(&mut self.program);
            profile.tasks[0].args = std::mem::take(&mut self.arguments);
            self.path_entries.clear();
            self.profiles.push(profile);
        }

        for profile in &mut self.profiles {
            if profile.tasks.is_empty() { profile.tasks.push(Task::default()); }
            for task in &mut profile.tasks { if task.name.trim().is_empty(){task.name="Новая задача".into();} }
            if profile.port_expectations.is_empty() && !profile.ports.is_empty() {
                let mut seen = HashSet::new();
                profile.port_expectations = profile.ports.split(|c:char|c==','||c==';'||c.is_whitespace())
                    .filter_map(|s| s.trim().parse::<u16>().ok())
                    .filter(|p| *p != 0 && seen.insert(*p))
                    .map(|port| PortExpectation { port, ..PortExpectation::default() })
                    .collect();
            }
            profile.ports.clear();
        }
    }

    pub fn root(&self) -> Result<PathBuf, String> {
        let root = PathBuf::from(self.directory.trim());
        if root.is_absolute() && root.is_dir() {
            Ok(root)
        } else {
            Err("Укажите абсолютный путь к существующей папке проекта.".into())
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Task {
    pub id: String,
    pub group: String,
    pub workdir: String,
    pub variables: String,
    pub empty_argument: bool,
    pub provenance: String,
    pub name: String,
    pub program: String,
    pub args: String,
}

impl Task {
    pub fn fresh(name: &str) -> Self {
        Self { id: crate::environments::model::unique_id(), name: name.into(),
            group: "Custom".into(), ..Self::default() }
    }

    pub fn argv(&self) -> Vec<String> {
        self.args.lines().filter(|line| !line.is_empty()).map(|line| {
            if self.empty_argument && line == "\"\"" { String::new() } else { line.to_owned() }
        }).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Protocol {
    #[default]
    Tcp,
    Udp,
}
impl Protocol {
    pub fn name(self) -> &'static str { match self { Self::Tcp => "TCP", Self::Udp => "UDP" } }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PortExpectation {
    pub protocol: Protocol,
    pub port: u16,
    /// Пустая строка — любая локальная привязка. Не равнозначно 127.0.0.1.
    pub address: String,
    pub label: String,
    pub task_id: String,
    pub enabled: bool,
}
impl Default for PortExpectation {
    fn default() -> Self {
        Self { protocol: Protocol::Tcp, port: 8080, address: String::new(),
            label: String::new(), task_id: String::new(), enabled: true }
    }
}
impl PortExpectation {
    pub fn matches(&self, row: &PortRow) -> bool {
        self.enabled && self.port == row.address.port() && self.protocol == row.protocol &&
            (self.address.trim().is_empty() || self.address.parse::<std::net::IpAddr>().ok() == Some(row.address.ip()) ||
                row.address.ip().is_unspecified())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.port == 0 { return Err("Порт должен быть в диапазоне 1–65535".into()); }
        if !self.address.trim().is_empty() && self.address.parse::<std::net::IpAddr>().is_err() {
            return Err("Введите IPv4/IPv6 или оставьте адрес пустым (любой)".into());
        }
        Ok(())
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Profile {
    pub id: String,
    pub revision: u64,
    pub name: String,
    pub purpose: String,
    pub variable_names: Vec<String>,
    pub environment: crate::environments::model::Binding,
    pub workdir: String,
    pub paths: Vec<PathEntry>,
    // false сохраняет прежнее поведение и совместимость со старыми профилями.
    pub isolated_path: bool,
    pub venv: String,
    pub variables: String,
    pub tools: String,
    pub pins: BTreeMap<String, PathBuf>,
    pub requirements: BTreeMap<String, String>,
    pub manager_paths: BTreeMap<String, PathBuf>,
    // Дополнительные версии, зарегистрированные вручную для данного профиля.
    pub tool_locations: BTreeMap<String, Vec<PathBuf>>,
    pub tasks: Vec<Task>,
    pub terminal: String,
    pub terminal_args: String,
    #[serde(skip_serializing)]
    pub ports: String,
    pub port_expectations: Vec<PortExpectation>,
}

impl Profile {
    pub fn named(name: &str) -> Self {
        Self {
            id: crate::environments::model::unique_id(),
            revision: 1,
            name: name.into(),
            tools: "git\ncargo\nrustc\nrustup\npython\nnode\nnpm\ndocker\ncmake".into(),
            tasks: vec![Task::fresh("Основная задача")],
            ..Self::default()
        }
    }
}

pub(crate) fn label(text: &str, fallback: &str) -> String {
    if text.trim().is_empty() {
        fallback.into()
    } else {
        text.trim().into()
    }
}

pub(crate) fn profile_command(
    project: &Project,
    profile: &Profile,
    program: &str,
    arguments: &str,
) -> Result<Command, String> {
    let root = project.root()?;
    let workdir = root.join(profile.workdir.trim());
    if !workdir.is_absolute() || !workdir.is_dir() {
        return Err(format!("Рабочая папка не найдена: {}", workdir.display()));
    }

    let resolver = Resolver::new(&root, profile)?;
    let mut command = Command::new(resolver.resolve(program)?);
    command.current_dir(workdir)
        .args(arguments.lines().filter(|line| !line.is_empty()))
        .env("PATH", resolver.effective_path());

    add_variables(&mut command, &profile.variables)?;

    if !profile.venv.trim().is_empty() {
        let venv = root.join(profile.venv.trim());
        if !venv.is_absolute() || !venv.join("pyvenv.cfg").is_file() || !venv_bin(&venv).is_dir() {
            return Err(format!("Не найдено корректное Python venv: {}", venv.display()));
        }
        command.env("VIRTUAL_ENV", venv).env_remove("PYTHONHOME");
    }

    Ok(command)
}

/// Общая проверка переменных. Зарезервированные значения принадлежат Resolver.
pub(crate) fn add_variables(command: &mut Command, variables: &str) -> Result<(), String> {
    for (index, line) in variables.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let bad = || format!("Проверьте строку {} переменных среды.", index + 1);
        let (name, value) = line.split_once('=').ok_or_else(bad)?;
        let name = name.trim();
        let mut chars = name.chars();
        if !matches!(chars.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
            || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            || value.contains('\0')
        {
            return Err(bad());
        }
        if ["PATH", "VIRTUAL_ENV", "PYTHONHOME"].iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
        {
            return Err(format!("{name} задаётся настройками PATH и окружения."));
        }
        command.env(name, value);
    }

    Ok(())
}

pub(crate) fn task_command(project: &Project, profile: &Profile, task: &Task) -> Result<Command, String> {
    let mut command = profile_command(project, profile, &task.program, "")?;
    command.args(task.argv());
    if !task.workdir.trim().is_empty() {
        let cwd = project.root()?.join(task.workdir.trim());
        if !cwd.is_absolute() || !cwd.is_dir() {
            return Err(format!("Рабочий каталог задачи недоступен: {}", cwd.display()));
        }
        command.current_dir(cwd);
    }
    add_variables(&mut command, &task.variables)?;
    Ok(command)
}

pub(crate) fn open_folder(project: &Project) -> Result<(), String> {
    let root = project.root()?;

    #[cfg(windows)]
    let program = windows_root()?.join("explorer.exe");

    #[cfg(target_os = "macos")]
    let program = PathBuf::from("/usr/bin/open");

    #[cfg(not(any(windows, target_os = "macos")))]
    let program = PathBuf::from("/usr/bin/xdg-open");

    let mut command = Command::new(program);
    command.arg(root);
    spawn_detached(command)
}

#[cfg(windows)]
fn windows_root() -> Result<PathBuf, String> {
    let root = std::env::var_os("SystemRoot").ok_or("Не задан SystemRoot.")?;
    let root = PathBuf::from(root);
    if root.is_absolute() {
        Ok(root)
    } else {
        Err("SystemRoot не является абсолютным путём.".into())
    }
}

pub(crate) fn open_terminal(project: &Project, profile: &Profile) -> Result<(), String> {
    let command = if !profile.terminal.trim().is_empty() {
        profile_command(project, profile, &profile.terminal, &profile.terminal_args)?
    } else {
        #[cfg(windows)]
        {
            let file = windows_root()?.join("System32").join("cmd.exe");
            let mut command = profile_command(
                project,
                profile,
                file.to_str().ok_or("Путь к cmd.exe не представим как текст.")?,
                "/D",
            )?;
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
            command.creation_flags(CREATE_NEW_CONSOLE);
            command
        }
        #[cfg(target_os = "linux")]
        {
            let root = project.root()?;
            let resolver = Resolver::new(&root, profile)?;
            let name = ["x-terminal-emulator", "kitty", "alacritty", "xterm"]
                .into_iter()
                .find(|name| resolver.resolve(name).is_ok())
                .ok_or("Укажите программу терминала в профиле.")?;
            profile_command(project, profile, name, "")?
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            return Err("Укажите программу терминала в профиле.".into());
        }
    };

    spawn_detached(command)
}

fn spawn_detached(mut command: Command) -> Result<(), String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

type Log = Arc<Mutex<Vec<u8>>>;

fn capture(mut stream: impl Read + Send + 'static, log: Log, separate: Log, limit: usize) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0_u8; 4096];
        loop {
            let count = match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let Ok(mut output) = log.lock() else {
                break;
            };
            output.extend_from_slice(&buffer[..count]);
            let excess = output.len().saturating_sub(limit);
            output.drain(..excess);
            drop(output);
            if let Ok(mut channel) = separate.lock() {
                channel.extend_from_slice(&buffer[..count]);
                let excess = channel.len().saturating_sub(limit);
                channel.drain(..excess);
            }
        }
    })
}

#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn assign(child: &Child) -> Option<Self> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW,
        };

        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return None;
        }
        let job = Self(handle);
        let assigned = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle()) };
        (assigned != 0).then_some(job)
    }

    fn stop(&self) -> io::Result<()> {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;

        if unsafe { TerminateJobObject(self.0, 1) } != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

pub(crate) struct Running {
    pub owner: String,
    pub child: Child,
    output: Log,
    stdout: Log,
    stderr: Log,
    readers: Vec<thread::JoinHandle<()>>,
    #[cfg(windows)]
    job: Option<Job>,
}

impl Running {
    pub fn spawn(command: Command, owner: String) -> Result<Self, String> {
        Self::spawn_with_limit(command, owner, LOG_LIMIT)
    }

    pub fn spawn_with_limit(mut command: Command, owner: String, limit: usize) -> Result<Self, String> {
        let limit = limit.clamp(4096, 1024 * 1024);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Не удалось запустить команду: {error}"))?;

        #[cfg(windows)]
        let job = Job::assign(&child);
        let output = Arc::new(Mutex::new(Vec::new()));
        let stdout_log = Arc::new(Mutex::new(Vec::new()));
        let stderr_log = Arc::new(Mutex::new(Vec::new()));
        let mut readers = Vec::new();

        if let Some(stdout) = child.stdout.take() {
            readers.push(capture(stdout, Arc::clone(&output), Arc::clone(&stdout_log), limit));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(capture(stderr, Arc::clone(&output), Arc::clone(&stderr_log), limit));
        }

        Ok(Self {
            owner,
            child,
            output,
            stdout: stdout_log,
            stderr: stderr_log,
            readers,
            #[cfg(windows)]
            job,
        })
    }

    pub fn output(&self) -> String {
        self.output.lock()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    pub fn output_channel(&self, channel: &str) -> String {
        let log = match channel { "stdout" => &self.stdout, "stderr" => &self.stderr, _ => &self.output };
        log.lock().map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
    }

    pub fn drained(&self) -> bool { self.readers.iter().all(|r| r.is_finished()) }

    pub fn graceful_stop(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            if self.child.try_wait()?.is_some() { return Ok(()); }
            let pid = i32::try_from(self.child.id()).ok().filter(|p| *p>1)
                .ok_or_else(||io::Error::new(io::ErrorKind::InvalidInput,"Некорректный PID"))?;
            if unsafe { libc::kill(-pid,libc::SIGTERM) }==0 { return Ok(()); }
            return Err(io::Error::last_os_error());
        }
        #[cfg(not(unix))]
        Err(io::Error::new(io::ErrorKind::Unsupported,"Мягкое завершение Windows без поддержки конкретного CLI недоступно."))
    }

    pub fn stop_label(&self) -> &'static str {
        #[cfg(unix)]
        {
            "Прервать группу"
        }
        #[cfg(windows)]
        {
            if self.job.is_some() {
                "Прервать задачу"
            } else {
                "Прервать основной процесс"
            }
        }
        #[cfg(not(any(windows, unix)))]
        {
            "Прервать основной процесс"
        }
    }

    pub fn stop(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_some() {
            return Ok(());
        }

        #[cfg(unix)]
        {
            let pid = i32::try_from(self.child.id()).ok()
                .filter(|pid| *pid > 1)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Некорректный PID"))?;
            // Отрицательный PID обозначает отдельную группу, созданную в spawn.
            if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }

        #[cfg(windows)]
        if let Some(job) = &self.job {
            return job.stop();
        }

        self.child.kill()
    }
}

pub(crate) fn check_version(command: Command) -> Result<String, String> {
    let mut running = Running::spawn(command, "Проверка версии".into())?;
    let deadline = Instant::now() + Duration::from_secs(READ_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed));

    loop {
        match running.child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => {
                let drain_until = Instant::now() + Duration::from_millis(200);
                while Instant::now() < drain_until
                    && !running.readers.iter().all(|reader| reader.is_finished())
                {
                    thread::sleep(Duration::from_millis(10));
                }
                let text: String = running.output().lines()
                    .filter(|line| !line.trim().is_empty())
                    .take(32).collect::<Vec<_>>().join("\n")
                    .chars().take(3000).collect();
                if status.success() {
                    return Ok(if text.is_empty() {
                        "Команда завершилась без вывода.".into()
                    } else { text });
                }
                return Err(format!("Команда версии завершилась: {status}\n{text}"));
            }
            None if Instant::now() >= deadline => {
                running.stop().map_err(|error| {
                    format!("Истёк тайм-аут проверки; остановка не удалась: {error}")
                })?;
                // Не ждём завершения в потоке интерфейса.
                let mut child = running.child;
                thread::spawn(move || {
                    let _ = child.wait();
                });
                return Err("Истёк тайм-аут проверки версии.".into());
            }
            None => thread::sleep(Duration::from_millis(25)),
        }
    }
}

pub(crate) fn process_tree(system: &System, root: Pid) -> Vec<(Pid, usize)> {
    let mut children = HashMap::<Pid, Vec<Pid>>::new();
    for (&pid, process) in system.processes() {
        if let Some(parent) = process.parent() {
            children.entry(parent).or_default().push(pid);
        }
    }

    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut stack = vec![(root, 0)];
    while let Some((pid, depth)) = stack.pop() {
        if !seen.insert(pid) || system.process(pid).is_none() {
            continue;
        }
        result.push((pid, depth));
        if let Some(next) = children.get(&pid) {
            stack.extend(next.iter().map(|&child| (child, depth + 1)));
        }
    }
    result
}

pub(crate) struct PortRow {
    pub address: std::net::SocketAddr,
    pub pids: Vec<u32>,
    pub protocol: Protocol,
}

pub(crate) fn listening_ports() -> Result<Vec<PortRow>, String> { local_sockets(true) }

pub(crate) fn local_sockets(include_udp:bool) -> Result<Vec<PortRow>, String> {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    {
        use netstat2::{
            get_sockets_info, AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, TcpState,
        };
        let sockets = get_sockets_info(
            AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6,
            if include_udp {ProtocolFlags::TCP | ProtocolFlags::UDP} else {ProtocolFlags::TCP},
        )
        .map_err(|error| error.to_string())?;

        let mut rows: Vec<_> = sockets.into_iter().filter_map(|socket| {
            match socket.protocol_socket_info {
                ProtocolSocketInfo::Tcp(tcp) if tcp.state == TcpState::Listen => Some(PortRow {
                    address: std::net::SocketAddr::new(tcp.local_addr, tcp.local_port),
                    pids: socket.associated_pids, protocol: Protocol::Tcp,
                }),
                ProtocolSocketInfo::Udp(udp) => Some(PortRow {
                    address: std::net::SocketAddr::new(udp.local_addr, udp.local_port),
                    pids: socket.associated_pids, protocol: Protocol::Udp,
                }),
                _ => None,
            }
        }).collect();
        rows.sort_by_key(|row| (row.address.port(), row.protocol.name(), row.address));
        Ok(rows)
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        Err("Просмотр TCP-портов на этой платформе недоступен.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MemoryStorage(HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn saves_path_settings_for_each_profile_independently() {
        let mut project = Project::new();
        project.profiles[0].paths = vec![PathEntry::new("tools"), PathEntry {
            directory: "sdk/bin".into(),
            enabled: false,
        }];
        project.profiles[0].isolated_path = true;
        project.profiles[0].tool_locations.insert("compiler".into(), vec![
            PathBuf::from("sdk-v1/bin/compiler.exe"),
            PathBuf::from("sdk-v2/bin/compiler.exe"),
        ]);
        project.profiles[1].paths.push(PathEntry::new("tests/bin"));

        let expected = vec![project, Project::new()];
        let mut storage = MemoryStorage::default();
        eframe::set_value(&mut storage, SETTINGS_KEY, &expected);
        let restored: Vec<Project> = eframe::get_value(&storage, SETTINGS_KEY).unwrap();

        assert!(restored == expected);
        assert!(restored[0].profiles[0].isolated_path);
        assert!(!restored[0].profiles[1].isolated_path);
        assert!(!restored[1].profiles[0].isolated_path);
        assert_eq!(restored[0].profiles[0].tool_locations["compiler"].len(), 2);
        assert!(restored[0].profiles[1].tool_locations.is_empty());
    }

    #[test]
    fn old_profile_without_isolation_inherits_path() {
        let mut storage = MemoryStorage::default();
        eframe::Storage::set_string(
            &mut storage,
            "legacy",
            r#"(name:"Старый",paths:[(directory:"tools",enabled:true)])"#.into(),
        );

        let profile: Profile = eframe::get_value(&storage, "legacy").unwrap();
        assert!(!profile.isolated_path);
        assert!(profile.tool_locations.is_empty());
        assert_eq!(profile.paths[0].directory, "tools");
        assert!(profile.paths[0].enabled);
    }

    #[test]
    fn migrates_old_project_settings() {
        let mut project = Project {
            path_entries: "tools\n\nsdk/bin".into(),
            venv: ".venv".into(),
            program: "cargo".into(),
            arguments: "check".into(),
            ..Project::default()
        };
        project.migrate();

        let profile = &project.profiles[0];
        assert_eq!(profile.paths.len(), 2);
        assert!(!profile.isolated_path);
        assert_eq!(profile.venv, ".venv");
        assert_eq!(profile.tasks[0].program, "cargo");
        assert_eq!(profile.tasks[0].args, "check");
    }
}
