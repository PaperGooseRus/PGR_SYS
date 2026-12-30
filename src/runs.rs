//! Подтверждённые запуски сохранённых профилей, владение и ограниченная история.
use crate::{
    environments::model::{now, unique_id},
    state::{self, Settings},
    workspace::{self, Project, Running, MIB},
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    path::PathBuf,
    process::{Command, ExitStatus},
    time::{Duration, Instant, SystemTime},
};
use sysinfo::{Pid, System};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Record {
    pub id: String,
    pub project_id: String,
    pub profile_id: String,
    pub task_id: String,
    pub project_name: String,
    pub profile_name: String,
    pub task_name: String,
    pub revision: u64,
    pub time: u64,
    pub duration_ms: u64,
    pub pid: u32,
    pub creation: Option<u64>,
    pub code: Option<i32>,
    pub executable: String,
    pub working_directory: String,
    pub result: String,
    // История не содержит argv/переменных; вывод ограничен и известные значения маскированы.
    pub output: String,
}
#[derive(Clone, PartialEq, Eq)]
struct FileStamp { path: PathBuf, len: u64, modified: Option<SystemTime> }
impl FileStamp {
    fn new(path: PathBuf) -> Result<Self,String> {
        let canonical = path.canonicalize().map_err(|e| format!("Не удалось подтвердить файл: {e}"))?;
        let m = fs::metadata(&canonical).map_err(|e| e.to_string())?;
        if !m.is_file() || !crate::path::executable(&canonical) { return Err("Не подтверждён поддерживаемый исполняемый файл.".into()); }
        Ok(Self{path:canonical,len:m.len(),modified:m.modified().ok()})
    }
}
/// План принадлежит исходному сохранённому контексту. Запуск повторно проверяет
/// и настройки, и конкретный файл; это не полноценная защита от злонамеренного TOCTOU.
pub(crate) struct LaunchPlan {
    pub record: Record,
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub path: OsString,
    pub variable_names: Vec<String>,
    pub venv: String,
    pub resource: PathBuf,
    snapshot: Project,
    stamp: FileStamp,
    created: Instant,
    session: Vec<(String,String)>,
}
impl LaunchPlan {
    pub fn build(project: &Project, profile: usize, task: usize) -> Result<Self,String> {
        let p=project.profiles.get(profile).ok_or("Профиль не сохранён.")?;
        let t=p.tasks.get(task).ok_or("Задача не сохранена.")?;
        let c=workspace::task_command(project,p,t)?;
        let exe=PathBuf::from(c.get_program());
        let stamp=FileStamp::new(exe.clone())?;
        let cwd=c.get_current_dir().ok_or("Не задана рабочая папка.")?.to_owned();
        let path=c.get_envs().find(|(k,_)| k.to_string_lossy()=="PATH").and_then(|(_,v)|v).ok_or("Не разрешён PATH.")?.to_owned();
        // Запуск в общем корне проекта блокируется консервативно: даже разные
        // build dir могут писать одни project files. Независимые корни допустимы.
        let resource = project.root()?.canonicalize().map_err(|e|e.to_string())?;
        let variable_names=c.get_envs().map(|(k,_)|k.to_string_lossy().into_owned()).filter(|k|k!="PATH").collect();
        let args=c.get_args().map(|a|a.to_owned()).collect();
        Ok(Self{
            record:Record {id:unique_id(),project_id:project.id.clone(),profile_id:p.id.clone(),task_id:t.id.clone(),
                project_name:project.name.clone(),profile_name:p.name.clone(),task_name:t.name.clone(),
                revision:p.revision,time:now(),result:"План".into(),executable:exe.display().to_string(),working_directory:cwd.display().to_string(),..Record::default()},
            exe,args,cwd,path,variable_names,venv:p.venv.clone(),resource,snapshot:project.clone(),stamp,created:Instant::now(),session:Vec::new(),
        })
    }
    pub fn with_session(mut self, vars:&[(String,String)])->Result<Self,String>{
        let mut test=Command::new("unused");
        for (k,v) in vars{
            if k.is_empty()||!k.chars().all(|c|c.is_ascii_alphanumeric()||c=='_')||v.contains(['\n','\r','\0']){return Err("Временная переменная должна быть однострочной.".into());}
            workspace::add_variables(&mut test,&format!("{k}={v}"))?;
            if !self.variable_names.iter().any(|name|name.eq_ignore_ascii_case(k)){self.variable_names.push(k.clone());}
        }
        self.session=vars.to_vec();
        Ok(self)
    }
    pub fn redact_session(&self,text:&str)->String{
        mask(text,self.session.iter().map(|(_,v)|v.as_str()))
    }
    pub fn command(&self, projects: &[Project]) -> Result<Command,String> {
        if self.created.elapsed()>Duration::from_secs(300) { return Err("Срок плана истёк; создайте новый предпросмотр.".into()); }
        let p=projects.iter().find(|p|p.id==self.record.project_id).ok_or("Исходный проект удалён.")?;
        if p!=&self.snapshot { return Err("Настройки изменились; создайте новый предпросмотр.".into()); }
        let profile=p.profiles.iter().find(|x|x.id==self.record.profile_id).ok_or("Исходный профиль удалён.")?;
        let task=profile.tasks.iter().find(|x|x.id==self.record.task_id).ok_or("Исходная задача удалена.")?;
        let mut c=workspace::task_command(p,profile,task)?;
        let actual=FileStamp::new(PathBuf::from(c.get_program()))?;
        let path=c.get_envs().find(|(k,_)| k.to_string_lossy()=="PATH").and_then(|(_,v)|v).ok_or("Не разрешён PATH.")?;
        if actual!=self.stamp || c.get_current_dir()!=Some(self.cwd.as_path()) ||
            c.get_args().ne(self.args.iter().map(|a|a.as_os_str())) || path!=self.path.as_os_str() {
            return Err("Разрешённый файл, PATH, argv или каталог изменились; план устарел.".into());
        }
        c.envs(self.session.iter().map(|(k,v)|(k,v)));
        Ok(c)
    }
}
fn mask<'a>(text:&str,values:impl Iterator<Item=&'a str>)->String{
    let mut result=text.to_owned();
    let mut values:Vec<_>=values.filter(|v|!v.is_empty()).collect();values.sort_by_key(|v|std::cmp::Reverse(v.len()));
    for v in values{result=result.replace(v,"[скрыто]");}
    result
}
pub(crate) struct Active {
    pub record: Record,
    pub running: Running,
    pub resource: PathBuf,
    started: Instant,
    exit: Option<(ExitStatus,Instant)>,
    pub cpu: Vec<f32>,
    sensitive: Vec<String>,
}
impl Active {
    pub fn redact_output(&self,text:&str)->String{mask(text,self.sensitive.iter().map(String::as_str))}
    pub fn duration(&self) -> u64 { self.started.elapsed().as_millis().min(u64::MAX as u128) as u64 }
    pub fn owns_pid(&self, pid: u32, system: &System) -> bool {
        self.exit.is_none() && self.record.pid==pid && self.record.creation.is_some() &&
            system.process(Pid::from_u32(pid)).map(|p|p.start_time())==self.record.creation
    }
}
#[derive(Default)]
pub(crate) struct Service {
    pub active: Vec<Active>,
    pub history: Vec<Record>,
    pub changed: bool,
}
impl Service {
    pub fn conflict(&self, p: &LaunchPlan) -> bool {
        self.active.iter().any(|a| {
            (a.record.project_id==p.record.project_id&&a.record.profile_id==p.record.profile_id) ||
            a.resource.starts_with(&p.resource)||p.resource.starts_with(&a.resource)
        })
    }
    pub fn launch(&mut self, plan: LaunchPlan, projects: &[Project], settings: &Settings) -> Result<String,String> {
        if self.conflict(&plan) {return Err("Профиль или корень проекта занят другим запуском.".into());}
        let command=plan.command(projects)?;
        let sensitive:Vec<String>=command.get_envs().filter_map(|(k,v)|{
            if ["PATH","VIRTUAL_ENV","PYTHONHOME"].iter().any(|name|k.to_string_lossy().eq_ignore_ascii_case(name)){None}
            else{v.map(|v|v.to_string_lossy().into_owned())}
        }).collect();
        let mut record=plan.record.clone();
        let running=match Running::spawn_with_limit(command,format!("{} / {}",record.project_name,record.task_name),settings.log_kib*1024) {
            Ok(x)=>x,
            Err(error)=>{
                record.result="Ошибка запуска".into();
                record.output=state::redact(&mask(&error,sensitive.iter().map(String::as_str)),projects);
                self.history.insert(0,record);
                self.history.truncate(settings.history_entries);
                self.changed=true;
                return Err(error);
            }
        };
        record.pid=running.child.id();
        record.result="Выполняется".into();
        let id=record.id.clone();
        self.active.push(Active {record,running,resource:plan.resource,started:Instant::now(),exit:None,cpu:Vec::new(),sensitive});
        self.changed=true;
        Ok(id)
    }
    pub fn poll(&mut self, projects: &[Project], settings: &Settings) -> Vec<Record> {
        let mut completed=Vec::new();
        let mut i=0;
        while i<self.active.len() {
            let a=&mut self.active[i];
            if a.exit.is_none() {
                match a.running.child.try_wait() {
                    Ok(Some(status))=>{a.exit=Some((status,Instant::now()));a.record.result="Завершение вывода".into();},
                    Ok(None)=>{},
                    Err(_)=>{a.record.result="Неизвестный результат".into();},
                }
            }
            if a.exit.as_ref().is_some_and(|(_,time)|a.running.drained()||time.elapsed()>=Duration::from_millis(300)) {
                let mut a=self.active.remove(i);
                let (status,_)=a.exit.take().expect("checked exit");
                a.record.code=status.code();
                a.record.duration_ms=a.duration();
                a.record.result=if status.success() {"Завершено"} else {"Ошибка / прервано"}.into();
                // Не сохранять неизвестные секреты из вывода автоматически:
                // сохраняем только результат и редактированную информацию о коде.
                a.record.output=state::redact(&a.redact_output(&a.running.output()),projects);
                completed.push(a.record.clone());
                self.history.insert(0,a.record);
                self.history.truncate(settings.history_entries);
                self.changed=true;
            }else{i+=1;}
        }
        // Записи не содержат локальных значений, но имя задачи может содержать секрет.
        for r in &mut completed { r.task_name=state::redact(&r.task_name,projects); }
        completed
    }
    pub fn sample(&mut self,system:&System) {
        for a in &mut self.active {
            if let Some(p)=system.process(Pid::from_u32(a.record.pid)) {
                if a.record.creation.is_none(){a.record.creation=Some(p.start_time());self.changed=true;}
                if a.record.creation==Some(p.start_time()){
                    a.cpu.push(p.cpu_usage());
                    if a.cpu.len()>60 {a.cpu.remove(0);}
                }
            }
        }
    }
    pub fn owner(&self,pids:&[u32],system:&System) -> Option<&Active> {
        self.active.iter().find(|a|pids.iter().any(|pid|a.owns_pid(*pid,system)))
    }
    pub fn stop(&mut self,id:&str,force:bool)->Result<(),String>{
        let a=self.active.iter_mut().find(|a|a.record.id==id).ok_or("Запуск уже завершён.")?;
        if a.exit.is_some(){return Err("Запуск уже завершён.".into());}
        let result=if force {a.running.stop()}else{a.running.graceful_stop()};
        result.map_err(|e|e.to_string())?;
        a.record.result="Остановка запрошена".into();
        self.changed=true;
        Ok(())
    }
    pub fn snapshot(&self)->Vec<Record>{
        let mut records=self.history.clone();
        records.extend(self.active.iter().map(|a|{
            let mut r=a.record.clone();
            r.result="Активен при последнем сохранении; после перезапуска результат неизвестен".into();
            r.output.clear();
            r
        }));
        records
    }
    pub fn metrics(a:&Active,system:&System)->String{
        match system.process(Pid::from_u32(a.record.pid)).filter(|p|Some(p.start_time())==a.record.creation){
            Some(p)=>format!("CPU {:.1}% · ОЗУ {:.1} MiB",p.cpu_usage(),p.memory() as f64/MIB),
            None=>"Ресурсы неизвестны".into()
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn session_value_redaction(){assert_eq!(mask("prefix secret suffix",["secret"].into_iter()),"prefix [скрыто] suffix");}
    #[test] fn empty_argument_is_explicit(){
        let mut t=crate::workspace::Task::fresh("T");
        t.args="one\n\"\"\ntwo words\n".into();
        assert_eq!(t.argv(),vec!["one","\"\"","two words"]);
        t.empty_argument=true;assert_eq!(t.argv(),vec!["one","","two words"]);
    }
}
