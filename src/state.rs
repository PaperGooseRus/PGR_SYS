//! Общая модель локального состояния. Не запускает программы и не изменяет project files.
use crate::{
    environments::{model::{self, Template}, store::{self, Library}},
    tools::passport::{self, Bundle},
    workspace::{Project, Profile, Task, SETTINGS_KEY},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(crate) const APP_KEY: &str = "app_settings_v1";
pub(crate) const JOURNAL_KEY: &str = "operation_journal_v1";
pub(crate) const RUNS_KEY: &str = "run_history_v1";
pub(crate) const BUNDLES_KEY: &str = "tool_bundles_v1";
const MAX_MANIFEST: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Theme { #[default] Dark, Light, System }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    pub theme: Theme,
    pub scale: f32,
    pub compact: bool,
    pub metric_seconds: u64,
    pub read_timeout_seconds:u64,
    pub port_seconds: u64,
    pub log_kib: usize,
    pub journal_entries: usize,
    pub history_entries: usize,
    pub last_project: String,
    pub last_profiles:BTreeMap<String,String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self { theme: Theme::Dark, scale: 1.0, compact: false, metric_seconds: 1, read_timeout_seconds: 10,
            port_seconds: 2, log_kib: 64, journal_entries: 300, history_entries: 100,
            last_project: String::new(),last_profiles:BTreeMap::new() }
    }
}
impl Settings {
    pub fn normalize(&mut self) {
        self.scale = if self.scale.is_finite() { self.scale.clamp(0.9, 1.5) } else { 1.0 };
        self.metric_seconds = self.metric_seconds.clamp(1, 60);
        self.read_timeout_seconds=self.read_timeout_seconds.clamp(2,120);
        self.port_seconds = self.port_seconds.clamp(2, 300);
        self.log_kib = self.log_kib.clamp(16, 1024);
        self.journal_entries = self.journal_entries.clamp(20, 2000);
        self.history_entries = self.history_entries.clamp(10, 500);
    }
}

/// Сохранить только успешно закодированное значение. Eframe 0.31 не возвращает
/// Result из flush; readback удостоверяет принятие значений хранилищем,
/// но не обещает подтверждения записи на физическом носителе.
pub(crate) fn save<T: Serialize>(frame: &mut eframe::Frame, key: &str, data: &T) -> Result<(), String> {
    let encoded = store::encode(data)?;
    let storage = frame.storage_mut().ok_or("Хранилище eframe недоступно; изменение не сохранено.")?;
    storage.set_string(key, encoded.clone());
    storage.flush();
    if storage.get_string(key).as_deref() != Some(encoded.as_str()) {
        return Err(format!("Хранилище не подтвердило значение {key}."));
    }
    Ok(())
}

pub(crate) fn load<T: DeserializeOwned + Default>(storage: Option<&dyn eframe::Storage>, key: &str) -> Result<T, String> {
    match storage.and_then(|s| s.get_string(key)) {
        Some(raw) => store::decode(&raw).map_err(|e| format!("{key}: {e}. Исходное значение оставлено без изменения.")),
        None => Ok(T::default()),
    }
}

fn assign_id(id: &mut String, fallback: String, seen: &mut HashSet<String>) {
    if id.trim().is_empty() || seen.contains(id) { *id = fallback; }
    while !seen.insert(id.clone()) { *id = model::unique_id(); }
}

/// Идемпотентная миграция. Для отсутствующих legacy ID применяем устойчивый
/// индекс в исходной коллекции; после первой записи ID больше не зависит от порядка.
pub(crate) fn migrate(projects: &mut [Project]) {
    let mut ids = HashSet::new();
    for (pi, p) in projects.iter_mut().enumerate() {
        p.migrate();
        assign_id(&mut p.id, format!("legacy-project-{pi}"), &mut ids);
        p.revision = p.revision.max(1);
        let mut profile_ids = HashSet::new();
        for (i, profile) in p.profiles.iter_mut().enumerate() {
            assign_id(&mut profile.id, format!("{}-profile-{i}", p.id), &mut profile_ids);
            profile.revision = profile.revision.max(1);
            let mut task_ids = HashSet::new();
            for (ti, task) in profile.tasks.iter_mut().enumerate() {
                assign_id(&mut task.id, format!("{}-task-{ti}", profile.id), &mut task_ids);
                if task.group.is_empty() { task.group = "Custom".into(); }
            }
        }
        if !p.profiles.iter().any(|x| x.id == p.last_profile) {
            p.last_profile = p.profiles.first().map(|x| x.id.clone()).unwrap_or_default();
        }
    }
}
pub(crate) fn validate_project(p: &Project) -> Result<(), String> {
    if p.name.trim().is_empty() || p.name.len() > 200 { return Err("Укажите название проекта (до 200 байт).".into()); }
    if !p.directory.trim().is_empty() && !Path::new(p.directory.trim()).is_absolute() {
        return Err("Корень проекта должен быть абсолютным. Пустой путь допустим для незавершённой записи.".into());
    }
    if p.profiles.is_empty() || p.profiles.len() > 100 { return Err("Требуется от 1 до 100 профилей.".into()); }
    let mut names = HashSet::new();
    for profile in &p.profiles {
        if profile.name.trim().is_empty() || !names.insert(profile.name.trim().to_lowercase()) {
            return Err("Имена профилей внутри проекта должны быть непустыми и различаться.".into());
        }
        if profile.paths.len() > 1000 || profile.tasks.len() > 500 || profile.port_expectations.len() > 500 {
            return Err("Превышен лимит записей профиля.".into());
        }
        for expectation in &profile.port_expectations {
            expectation.validate()?;
            if !expectation.task_id.is_empty() && !profile.tasks.iter().any(|t| t.id == expectation.task_id) {
                return Err("Ожидаемый порт ссылается на удалённую задачу.".into());
            }
        }
        let mut duplicates = HashSet::new();
        for e in profile.port_expectations.iter().filter(|e| e.enabled) {
            let key = (e.protocol.name(), e.port, e.address.trim().to_ascii_lowercase());
            if !duplicates.insert(key) { return Err("Есть повторяющиеся активные ожидания порта.".into()); }
        }
        let mut task_names = HashSet::new();
        for t in &profile.tasks {
            if t.name.trim().is_empty() || !task_names.insert(t.name.trim().to_lowercase()) {
                return Err("Укажите разные непустые имена задач в профиле.".into());
            }
            if t.args.len() > 65536 || t.args.contains('\0') || t.program.contains('\0') {
                return Err("Некорректная команда или список аргументов задачи.".into());
            }
            // Пустая команда допустима как незавершённая задача.
            if !t.program.trim().is_empty() && !crate::path::plain_name(t.program.trim()) && !Path::new(t.program.trim()).is_absolute() {
                return Err(format!("Задача {}: требуются имя команды или абсолютный файл.", t.name));
            }
        }
        let mut validator = std::process::Command::new("unused");
        crate::workspace::add_variables(&mut validator, &profile.variables)?;
        for task in &profile.tasks { crate::workspace::add_variables(&mut validator, &task.variables)?; }
    }
    Ok(())
}

pub(crate) fn revision(old: &Project, candidate: &mut Project) {
    candidate.revision = old.revision.saturating_add(1).max(1);
    for p in &mut candidate.profiles {
        p.revision = old.profiles.iter().find(|x| x.id == p.id).map(|previous| {
            if previous == &*p { previous.revision } else { previous.revision.saturating_add(1) }
        }).unwrap_or(1);
    }
}
pub(crate) fn changed_areas(old: &Project, draft: &Project) -> Vec<&'static str> {
    let mut out = Vec::new();
    if old.name != draft.name || old.directory != draft.directory || old.description != draft.description || old.stack != draft.stack {
        out.push("Паспорт проекта");
    }
    if old.profiles.len() != draft.profiles.len() || old.profiles.iter().map(|p| (&p.id,&p.name)).ne(draft.profiles.iter().map(|p| (&p.id,&p.name))) {
        out.push("Профили / порядок");
    }
    for p in &draft.profiles {
        let Some(o) = old.profiles.iter().find(|o| o.id == p.id) else { continue; };
        for (changed, title) in [
            (o.paths != p.paths || o.isolated_path != p.isolated_path, "PATH"),
            (o.requirements != p.requirements || o.pins != p.pins || o.tools != p.tools || o.tool_locations != p.tool_locations || o.manager_paths != p.manager_paths, "Инструменты"),
            (o.environment != p.environment || o.venv != p.venv || o.variables != p.variables || o.workdir != p.workdir || o.terminal != p.terminal || o.terminal_args != p.terminal_args || o.purpose != p.purpose, "Окружение"),
            (o.tasks != p.tasks, "Задачи"),
            (o.port_expectations != p.port_expectations, "Порты"),
        ] { if changed && !out.contains(&title) { out.push(title); } }
    }
    out
}

fn variable_names(text: &str) -> Vec<String> {
    text.lines().filter_map(|s| s.split_once('=')).map(|(k,_)| k.trim())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(str::to_owned).collect()
}
fn relative(s: &str) -> bool {
    model::relative(&model::portable_path(s)).is_ok()
}
fn portable_task(t: &Task) -> Option<Task> {
    if !crate::path::plain_name(&t.program) || t.args.contains('\0') ||
        t.args.lines().any(|a| a.contains('\\') || a.contains(":/") || a.contains("://") ||
            a.starts_with('/') || ["password", "token", "secret", "api_key"].iter().any(|n| a.to_ascii_lowercase().contains(n))) {
        return None;
    }
    let mut t = t.clone();
    if !relative(&t.workdir) { t.workdir.clear(); }
    t.variables.clear();
    Some(t)
}
fn portable_template(t: &Template) -> Template {
    let mut copy = t.clone();
    copy.variables.clear();
    copy.tasks = t.tasks.iter().filter_map(portable_task).collect();
    copy.vscode.profile_source.clear();
    // Непроверенные raw ресурсы могут содержать локальные значения или секреты.
    copy.files.clear();
    copy.python.requirements_text.clear();
    copy
}
pub(crate) fn portable_profile(p: &Profile, local_paths: bool) -> Profile {
    let mut copy = p.clone();
    copy.variable_names.extend(variable_names(&copy.variables));
    copy.variable_names.sort();
    copy.variable_names.dedup();
    copy.variables.clear();
    copy.pins.clear();
    copy.manager_paths.clear();
    copy.tool_locations.clear();
    copy.environment.python_exe.clear();
    copy.environment.uv_exe.clear();
    copy.environment.vscode_cli.clear();
    copy.environment.vscode_confirmed = false;
    copy.environment.snapshot = copy.environment.snapshot.as_ref().map(portable_template);
    copy.tasks = copy.tasks.iter().filter_map(portable_task).collect();
    if !local_paths {
        copy.paths.retain(|p| relative(&p.directory));
        copy.venv.clear();
        copy.terminal.clear();
        copy.terminal_args.clear();
        copy.port_expectations.clear();
        for value in [&mut copy.workdir, &mut copy.environment.venv_target,
            &mut copy.environment.requirements_path, &mut copy.environment.build_dir,
            &mut copy.environment.toolchain_file] {
            if !relative(value) { value.clear(); }
        }
    } else {
        for e in &mut copy.port_expectations {
            if !copy.tasks.iter().any(|t| t.id == e.task_id) { e.task_id.clear(); }
        }
    }
    copy
}
pub(crate) fn duplicate_profile(p: &Profile, local: bool) -> Profile {
    let mut copy = if local { p.clone() } else { portable_profile(p, false) };
    copy.id = model::unique_id();
    copy.revision = 1;
    let mut ids = BTreeMap::new();
    for t in &mut copy.tasks {
        let old = t.id.clone();
        t.id = model::unique_id();
        ids.insert(old, t.id.clone());
    }
    for e in &mut copy.port_expectations {
        e.task_id = ids.get(&e.task_id).cloned().unwrap_or_default();
    }
    copy
}
pub(crate) fn duplicate_project(p: &Project) -> Project {
    let mut copy = Project::new();
    copy.name = format!("{} — копия", p.name);
    copy.description = p.description.clone();
    copy.stack = p.stack.clone();
    copy.profiles = p.profiles.iter().map(|x| duplicate_profile(x,false)).collect();
    copy
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Passport { pub schema: u32, pub project: Project }
pub(crate) fn project_passport(p: &Project) -> Passport {
    let mut copy = p.clone();
    copy.directory.clear();
    copy.profiles = p.profiles.iter().map(|x| portable_profile(x,false)).collect();
    Passport { schema: 1, project: copy }
}
pub(crate) fn import_project(passport: Passport) -> Result<Project,String> {
    if passport.schema != 1 { return Err("Неизвестная версия паспорта проекта.".into()); }
    let mut p = duplicate_project(&passport.project);
    p.name = passport.project.name;
    p.directory.clear();
    p.migrate();
    validate_project(&p)?;
    Ok(p)
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct JournalEntry {
    pub id: String,
    pub time: u64,
    pub project: String,
    pub profile: String,
    pub kind: String,
    pub result: String,
    pub detail: String,
}
pub(crate) fn redact(value: &str, projects: &[Project]) -> String {
    let mut text = value.to_owned();
    for p in projects {
        for profile in &p.profiles {
            for vars in std::iter::once(&profile.variables).chain(profile.tasks.iter().map(|t| &t.variables)) {
                for line in vars.lines() {
                    if let Some((_,secret)) = line.split_once('=') {
                        if !secret.is_empty() { text = text.replace(secret, "[скрыто]"); }
                    }
                }
            }
        }
    }
    text.chars().take(4000).collect()
}
pub(crate) fn record(j: &mut Vec<JournalEntry>, settings: &Settings, projects: &[Project], p: &Project, profile: usize,
    kind: &str, result: &str, detail: &str) {
    j.insert(0, JournalEntry {
        id: model::unique_id(), time: model::now(), project: p.id.clone(),
        profile: p.profiles.get(profile).map(|x| x.id.clone()).unwrap_or_default(),
        kind: kind.into(), result: result.into(), detail: redact(detail,projects),
    });
    j.truncate(settings.journal_entries);
}

/// Новый файл только по явно указанному абсолютному адресу. Не заменяем чужие файлы.
pub(crate) fn write_manifest<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if !path.is_absolute() { return Err("Укажите абсолютный путь к новому файлу.".into()); }
    let encoded = store::encode(value)?;
    if encoded.len() > MAX_MANIFEST { return Err("Манифест превышает лимит 32 MiB.".into()); }
    let mut f = OpenOptions::new().create_new(true).write(true).open(path).map_err(|e| e.to_string())?;
    if let Err(e) = f.write_all(encoded.as_bytes()).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(format!("Запись манифеста не завершилась: {e}"));
    }
    Ok(())
}
pub(crate) fn read_manifest<T: DeserializeOwned>(path: &Path) -> Result<T,String> {
    if !path.is_absolute() { return Err("Укажите абсолютный путь к манифесту.".into()); }
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() { return Err("Требуется обычный файл.".into()); }
    let mut text = String::new();
    f.take((MAX_MANIFEST+1) as u64).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() > MAX_MANIFEST { return Err("Манифест превышает лимит 32 MiB.".into()); }
    store::decode(&text)
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Backup {
    pub schema: u32,
    pub created: u64,
    pub local_paths: bool,
    pub projects: Vec<Project>,
    pub templates: Vec<Template>,
    pub bundles: Vec<Bundle>,
    pub settings: Settings,
    pub journal: Vec<JournalEntry>,
}
pub(crate) fn backup(storage: Option<&dyn eframe::Storage>, projects: &[Project], settings: &Settings,
    journal: &[JournalEntry], include_journal: bool, local_paths: bool) -> Result<Backup,String> {
    let library: Library = load(storage,store::KEY)?;
    let bundles: Vec<Bundle> = load(storage,BUNDLES_KEY)?;
    Ok(Backup {
        schema: 1, created: model::now(), local_paths,
        projects: projects.iter().cloned().map(|mut p| {
            if !local_paths { p.directory.clear(); }
            p.profiles = p.profiles.iter().map(|x|portable_profile(x,local_paths)).collect(); p
        }).collect(),
        templates: library.templates.iter().map(portable_template).collect(),
        bundles, settings: settings.clone(),
        journal: if include_journal { journal.iter().cloned().map(|mut j| {
            j.detail = redact(&j.detail,projects); j
        }).collect() } else { Vec::new() },
    })
}
pub(crate) fn check_backup(b: &mut Backup) -> Result<(), String> {
    if b.schema != 1 { return Err("Неизвестная версия резервной копии.".into()); }
    if b.projects.len() > 500 || b.templates.len() > 500 || b.bundles.len() > 500 {
        return Err("Слишком много объектов в резервной копии.".into());
    }
    migrate(&mut b.projects);
    for p in &mut b.projects {
        if !b.local_paths { p.directory.clear(); }
        p.profiles = p.profiles.iter().map(|x| portable_profile(x,b.local_paths)).collect();
        p.migrate();
        validate_project(p)?;
    }
    for t in &mut b.templates {
        *t = portable_template(t);
        t.validate()?;
    }
    for b in &b.bundles {
        if b.name.trim().is_empty() { return Err("Пустое название комплекта.".into()); }
        for (k,v) in &b.requirements { passport::requirement(k,v)?; }
    }
    b.settings.normalize();
    b.journal.truncate(b.settings.journal_entries);
    Ok(())
}

/// Перед принятием restore кодирует все ключи. Прежние значения сохраняются
/// до изменения в отдельном recovery-файле; при отказе readback — откат в памяти.
pub(crate) fn prepare_restore(b: &Backup, history: Vec<crate::environments::apply::History>) -> Result<Vec<(&'static str,String)>,String> {
    Ok(vec![
        (SETTINGS_KEY,store::encode(&b.projects)?),
        (store::KEY,store::encode(&Library{templates:b.templates.clone(),history})?),
        (BUNDLES_KEY,store::encode(&b.bundles)?),
        (APP_KEY,store::encode(&b.settings)?),
        (JOURNAL_KEY,store::encode(&b.journal)?),
    ])
}
pub(crate) fn raw_recovery(storage: &dyn eframe::Storage) -> BTreeMap<String,String> {
    [SETTINGS_KEY,store::KEY,BUNDLES_KEY,APP_KEY,JOURNAL_KEY,RUNS_KEY].into_iter()
        .filter_map(|k| storage.get_string(k).map(|v| (k.into(),v))).collect()
}
pub(crate) fn restore_keys(frame: &mut eframe::Frame, values: &[(&str,String)]) -> Result<(),String> {
    let storage=frame.storage_mut().ok_or("Хранилище недоступно.")?;
    let before = raw_recovery(storage);
    for (key,value) in values { storage.set_string(key,value.clone()); }
    storage.flush();
    if values.iter().any(|(key,value)| storage.get_string(key).as_deref() != Some(value.as_str())) {
        for (key, value) in before { storage.set_string(&key,value); }
        storage.flush();
        return Err("Хранилище не подтвердило восстановление. Выполнена попытка возврата прежних значений; используйте recovery-файл.".into());
    }
    Ok(())
}
pub(crate) fn recovery_path(path: &Path) -> Result<PathBuf,String> {
    let parent = path.parent().ok_or("Укажите каталог файла.")?;
    Ok(parent.join(format!("dev-workspace-before-{}.ron",model::unique_id())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn migrate_is_idempotent() {
        let mut projects = vec![Project::default(),Project::default()];
        migrate(&mut projects);
        let first = store::encode(&projects).unwrap();
        migrate(&mut projects);
        assert_eq!(first,store::encode(&projects).unwrap());
    }
    #[test] fn portable_profile_excludes_machine_data() {
        let mut p = Profile::named("Dev");
        p.venv = "C:/local/venv".into();
        p.variables = "TOKEN=do-not-export".into();
        p.pins.insert("gcc".into(),PathBuf::from("C:/SDK/gcc.exe"));
        p.paths.push(crate::path::PathEntry::new("tools/bin"));
        let x=portable_profile(&p,false);
        assert!(x.venv.is_empty() && x.pins.is_empty() && x.variables.is_empty());
        assert_eq!(x.variable_names,vec!["TOKEN".to_owned()]);
        assert_eq!(x.paths.len(),1);
    }
    #[test] fn duplicate_renews_ids() {
        let p=Project::new();
        let q=duplicate_project(&p);
        assert_ne!(p.id,q.id);
        assert_ne!(p.profiles[0].id,q.profiles[0].id);
    }
    #[test] fn port_protocol_and_ipv4() {
        use crate::workspace::{Protocol,PortExpectation,PortRow};
        let e=PortExpectation{port:80,address:"127.0.0.1".into(),..Default::default()};
        let mut r=PortRow{address:"0.0.0.0:80".parse().unwrap(),pids:vec![],protocol:Protocol::Tcp};
        assert!(e.matches(&r));
        r.protocol=Protocol::Udp;assert!(!e.matches(&r));
    }
}
