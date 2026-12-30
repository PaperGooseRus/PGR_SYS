//! Явная проверка версии выбранного файла. Обёртки не становятся обычными задачами.
use crate::{background::Background, path::scanner::{file_kind, FileKind}, workspace::{check_version, profile_command, Project}};
use eframe::egui;
use std::{collections::BTreeMap, path::{Path, PathBuf}, process::Command};

fn probe_command(file: &Path, arguments: &str, project: Option<(&Project, usize)>) -> Result<Command, String> {
    if !file.is_absolute() {
        return Err("Для проверки нужен абсолютный путь к файлу.".into());
    }
    if let Some((project,_))=project {project.root()?;}
    let args: Vec<_> = arguments.lines().map(str::trim).filter(|arg| !arg.is_empty()).collect();
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("Аргументы содержат нулевой символ.".into());
    }

    let mut command = match file_kind(file) {
        Some(FileKind::Executable) => {
            if let Some((project, index)) = project {
                if project.root().is_ok() {
                    let path = file.to_str().ok_or("Путь файла не представим как текст.")?;
                    profile_command(project, &project.profiles[index], path, arguments)?
                } else {
                    let mut command = Command::new(file);
                    command.args(args.iter().copied());
                    command
                }
            } else {
                let mut command = Command::new(file);
                command.args(args.iter().copied());
                command
            }
        }
        #[cfg(windows)]
        Some(FileKind::Wrapper) => wrapper_command(file, &args, project)?,
        _ => return Err("Файл недоступен или не поддерживается для проверки версии.".into()),
    };
    if !project.is_some_and(|(project, _)| project.root().is_ok()) {
        if let Some(parent) = file.parent() { command.current_dir(parent); }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    Ok(command)
}

#[cfg(windows)]
fn wrapper_command(file: &Path, args: &[&str], project: Option<(&Project, usize)>) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    let path = file.to_str().ok_or("Путь обёртки не представим как текст.")?;
    // CMD расширяет %, ! и специальные символы. Не допускаем произвольную
    // команду; обёртки запускаются только с заранее разрешёнными аргументами.
    if path.chars().any(|ch| ch.is_control() || matches!(ch, '"' | '%' | '!' | '^' | '&' | '|' | '<' | '>')) {
        return Err("Путь содержит специальные символы CMD; проверка обёртки недоступна.".into());
    }
    if args.is_empty() || args.len() > 3 || args.iter().any(|arg| {
        !matches!(*arg, "--version" | "-version" | "-v" | "-V" | "version" | "--client")
    }) {
        return Err("Для CMD/BAT разрешены только известные аргументы проверки версии.".into());
    }
    let root = std::env::var_os("SystemRoot").map(PathBuf::from)
        .filter(|path| path.is_absolute()).ok_or("Не задан SystemRoot.")?;
    let cmd = root.join("System32/cmd.exe");
    let mut command = if let Some((project, index)) = project.filter(|(project, _)| project.root().is_ok()) {
        let cmd = cmd.to_str().ok_or("Путь cmd.exe не представим как текст.")?;
        profile_command(project, &project.profiles[index], cmd, "")?
    } else {
        Command::new(cmd)
    };
    command.args(["/D", "/V:OFF", "/S", "/C"]);
    // Двойное внешнее кавычение требуется для /S /C при пути с пробелами.
    command.raw_arg(format!("\"\"{path}\" {}\"", args.join(" ")));
    Ok(command)
}

#[derive(Clone,PartialEq,Eq)]
struct Stamp { canonical: PathBuf, len:u64, changed:std::time::SystemTime }
impl Stamp {
    fn read(path:&Path)->Option<Self>{let canonical=path.canonicalize().ok()?;let m=std::fs::metadata(&canonical).ok()?;if !m.is_file(){return None;} Some(Self{canonical,len:m.len(),changed:m.modified().ok()?})}
}
pub(crate) struct ProbeResult {
    stamp: Option<Stamp>,
    pub time: u64,
    pub arguments: String,
    pub profile_context: bool,
    pub result: Result<String, String>,
}

#[cfg(test)]
impl ProbeResult {
    pub(crate) fn test_result(text:&str)->Self{Self{stamp:None,time:0,arguments:"--version".into(),profile_context:true,result:Ok(text.into())}}
}
struct Pending {
    stamp: Option<Stamp>,
    file: PathBuf,
    arguments: String,
    profile_context: bool,
    generation: u64,
    worker: Background<String>,
}

#[derive(Default)]
pub(crate) struct Probes {
    results: BTreeMap<PathBuf, ProbeResult>,
    pending: Option<Pending>,
    generation: u64,
    queue: std::collections::VecDeque<(PathBuf, String)>,
    context: Option<(Project, usize)>,
}

impl Probes {
    pub fn get(&self, file:&Path)->Option<&ProbeResult>{
        let r=self.results.get(file)?;
        if r.stamp.is_some() && r.stamp==Stamp::read(file){Some(r)}else{None}
    }
    pub fn busy(&self) -> bool { self.pending.is_some() || !self.queue.is_empty() }

    pub fn pending_file(&self) -> Option<&Path> {
        self.pending.as_ref().map(|pending| pending.file.as_path())
    }

    pub fn start(&mut self, ctx: &egui::Context, file: PathBuf, arguments: String,
        project: Option<(Project, usize)>) {
        if self.busy() { return; }
        self.launch(ctx, file, arguments, project);
    }

    fn launch(&mut self, ctx: &egui::Context, file: PathBuf, arguments: String, project: Option<(Project, usize)>) {
        self.results.remove(&file);
        let path = file.clone();
        let args = arguments.clone();
        self.pending = Some(Pending {
            stamp: Stamp::read(&file),
            file,
            arguments,
            profile_context: project.as_ref().is_some_and(|(p,_)|p.root().is_ok()),
            generation: self.generation,
            worker: Background::start(ctx, move || {
                check_version(probe_command(&path, &args,
                    project.as_ref().map(|(project, index)| (project, *index)))?)
            }),
        });
    }

    pub fn start_many(&mut self, ctx: &egui::Context, jobs: Vec<(PathBuf, String)>, project: Option<(Project, usize)>) {
        if self.busy() { return; }
        self.queue = jobs.into();
        self.context = project;
        if let Some((file, args)) = self.queue.pop_front() { self.launch(ctx, file, args, self.context.clone()); }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(result) = self.pending.as_ref().and_then(|pending| pending.worker.poll())
            else { return; };
        let Some(pending) = self.pending.take() else { return; };
        if self.generation == pending.generation && pending.stamp.is_some() && pending.stamp==Stamp::read(&pending.file) {
            self.results.insert(pending.file, ProbeResult { stamp:pending.stamp,time:crate::environments::model::now(),arguments: pending.arguments, profile_context: pending.profile_context, result });
        }
        if let Some((file, args)) = self.queue.pop_front() { self.launch(ctx, file, args, self.context.clone()); } else { self.context = None; }
    }

    pub fn invalidate(&mut self) {
        self.results.clear();
        self.queue.clear();
        self.context = None;
        // Не используем результат из старого окружения, но оставляем операцию
        // занятою до окончания, чтобы параллельно не запускать установщик.
        self.generation = self.generation.wrapping_add(1);
    }
}
